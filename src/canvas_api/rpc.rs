//! JSON-RPC for the MCP endpoints.
use super::{Profile, guide, instructions, prompt, prompts, skill, tools};
use serde_json::{Value, json};

const VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const GUIDE: &str = "opendraw://guide/drawing";

pub struct Server {
    pub name: &'static str,
    pub profile: Profile,
}

/// The response to a request, or None for a notification.
pub fn respond(
    server: &Server,
    request: &Value,
    call: impl FnOnce(&Value) -> Value,
) -> Option<Value> {
    let id = request.get("id")?.clone();
    let empty = json!({});
    let params = request.get("params").unwrap_or(&empty);
    let method = request.get("method").and_then(Value::as_str).unwrap_or("");
    let result = match method {
        "initialize" => {
            let wanted = params.get("protocolVersion").and_then(Value::as_str);
            let version = VERSIONS
                .iter()
                .find(|v| Some(**v) == wanted)
                .copied()
                .unwrap_or(VERSIONS[1]);
            let mut capabilities = json!({"tools":{"listChanged":false}});
            if server.profile == Profile::Headless {
                capabilities["prompts"] = json!({"listChanged":false});
                capabilities["resources"] = json!({"listChanged":false,"subscribe":false});
            }
            Ok(json!({
                "protocolVersion": version,
                "capabilities": capabilities,
                "serverInfo": {"name":server.name,"title":"OpenDraw","version":env!("CARGO_PKG_VERSION")},
                "instructions": instructions(server.profile),
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools":tools(server.profile)})),
        "tools/call" => Ok(call(params)),
        "prompts/list" if server.profile == Profile::Headless => Ok(json!({"prompts":prompts()})),
        "prompts/get" if server.profile == Profile::Headless => prompt(
            params.get("name").and_then(Value::as_str).unwrap_or(""),
            params.get("arguments").unwrap_or(&empty),
        )
        .map_err(|e| (-32602, e)),
        "resources/list" if server.profile == Profile::Headless => {
            let mut list = vec![json!({
                "uri":GUIDE,"name":"drawing-guide","title":"How to draw with OpenDraw","mimeType":"text/markdown",
                "description":"Craft rules and tool use for hand drawing, annotation and diagrams."
            })];
            list.extend(skill::resources());
            Ok(json!({"resources":list}))
        }
        "resources/templates/list" if server.profile == Profile::Headless => {
            Ok(json!({"resourceTemplates":[]}))
        }
        "resources/read" if server.profile == Profile::Headless => {
            let uri = params.get("uri").and_then(Value::as_str).unwrap_or("");
            if uri == GUIDE {
                Ok(json!({"contents":[{"uri":GUIDE,"mimeType":"text/markdown","text":guide()}]}))
            } else if let Some(file) = uri.strip_prefix(skill::PREFIX).and_then(skill::file) {
                Ok(
                    json!({"contents":[{"uri":uri,"mimeType":skill::mime(file.path),"text":file.text}]}),
                )
            } else {
                Err((-32002, "Resource not found".to_owned()))
            }
        }
        _ => Err((-32601, "Method not found".to_owned())),
    };
    Some(match result {
        Ok(result) => json!({"jsonrpc":"2.0","id":id,"result":result}),
        Err((code, message)) => {
            json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(profile: Profile, method: &str, params: Value) -> Value {
        let server = Server {
            name: "test",
            profile,
        };
        respond(
            &server,
            &json!({"jsonrpc":"2.0","id":7,"method":method,"params":params}),
            |p| json!({"called":p["name"]}),
        )
        .unwrap()
    }

    #[test]
    fn initialize_negotiates_and_describes_the_server() {
        let reply = ask(
            Profile::Headless,
            "initialize",
            json!({"protocolVersion":"2025-03-26"}),
        );
        assert_eq!(reply["result"]["protocolVersion"], "2025-03-26");
        assert!(reply["result"]["capabilities"]["prompts"].is_object());
        assert!(
            reply["result"]["instructions"]
                .as_str()
                .unwrap()
                .contains("look")
        );
        let reply = ask(
            Profile::Editor,
            "initialize",
            json!({"protocolVersion":"1999-01-01"}),
        );
        assert_eq!(reply["result"]["protocolVersion"], VERSIONS[1]);
        assert!(reply["result"]["capabilities"].get("prompts").is_none());
    }

    #[test]
    fn skill_files_are_listed_and_read_as_resources() {
        let listed = ask(Profile::Headless, "resources/list", json!({}));
        let uris: Vec<&str> = listed["result"]["resources"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|entry| entry["uri"].as_str())
            .collect();
        assert!(
            uris.contains(&GUIDE) && uris.contains(&"opendraw://skill/SKILL.md"),
            "{uris:?}"
        );
        let read = ask(
            Profile::Headless,
            "resources/read",
            json!({"uri":"opendraw://skill/tools.md"}),
        );
        assert_eq!(read["result"]["contents"][0]["mimeType"], "text/markdown");
        assert!(
            read["result"]["contents"][0]["text"]
                .as_str()
                .unwrap()
                .contains("### `draw`")
        );
        let example = ask(
            Profile::Headless,
            "resources/read",
            json!({"uri":"opendraw://skill/examples/fox-sleeping.json"}),
        );
        assert_eq!(
            example["result"]["contents"][0]["mimeType"],
            "application/json"
        );
        assert_eq!(
            ask(
                Profile::Headless,
                "resources/read",
                json!({"uri":"opendraw://skill/../Cargo.toml"})
            )["error"]["code"],
            -32002
        );
    }

    #[test]
    fn guide_prompts_and_errors() {
        let reply = ask(Profile::Headless, "resources/read", json!({"uri":GUIDE}));
        assert!(
            reply["result"]["contents"][0]["text"]
                .as_str()
                .unwrap()
                .contains("far things before near things")
        );
        assert_eq!(
            ask(
                Profile::Headless,
                "resources/read",
                json!({"uri":"file:///etc/passwd"})
            )["error"]["code"],
            -32002
        );
        assert_eq!(
            ask(Profile::Headless, "prompts/get", json!({"name":"diagram"}))["error"]["code"],
            -32602
        );
        assert_eq!(
            ask(Profile::Editor, "prompts/list", json!({}))["error"]["code"],
            -32601
        );
        assert_eq!(
            ask(Profile::Headless, "tools/call", json!({"name":"x"}))["result"]["called"],
            "x"
        );
        assert!(
            respond(
                &Server {
                    name: "t",
                    profile: Profile::Editor
                },
                &json!({"method":"notifications/initialized"}),
                |_| json!({})
            )
            .is_none()
        );
    }
}
