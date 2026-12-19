//! JSON-RPC for the MCP endpoints.
use super::{Profile, guide, instructions, prompt, prompts, skill, tools};
use serde_json::{Value, json};

const VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const GUIDE: &str = "crtalo://guide/drawing";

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
                "serverInfo": {"name":server.name,"title":"Crtalo","version":crate::version::VERSION},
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
                "uri":GUIDE,"name":"drawing-guide","title":"How to draw with Crtalo","mimeType":"text/markdown",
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
        let _pin = crate::canvas_api::scoped_script::pin_scoped_on(true);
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
            uris.contains(&GUIDE) && uris.contains(&"crtalo://skill/SKILL.md"),
            "{uris:?}"
        );
        assert!(uris.contains(&"crtalo://skill/function-reference.md"));
        assert!(!uris.contains(&"crtalo://skill/tools.md"));
        let read = ask(
            Profile::Headless,
            "resources/read",
            json!({"uri":"crtalo://skill/function-reference.md"}),
        );
        assert_eq!(read["result"]["contents"][0]["mimeType"], "text/markdown");
        let text = read["result"]["contents"][0]["text"].as_str().unwrap();
        assert!(text.contains("### `canvas.draw`"), "{text:.300}");
        assert!(text.contains("### `crtalo.open`"), "{text:.300}");
        // The old resource URI still reads the same file under its canonical name.
        let legacy = ask(
            Profile::Headless,
            "resources/read",
            json!({"uri":"crtalo://skill/tools.md"}),
        );
        assert_eq!(legacy["result"]["contents"][0]["text"], text);
        let example = ask(
            Profile::Headless,
            "resources/read",
            json!({"uri":"crtalo://skill/examples/fox-sleeping.json"}),
        );
        assert_eq!(
            example["result"]["contents"][0]["mimeType"],
            "application/json"
        );
        assert_eq!(
            ask(
                Profile::Headless,
                "resources/read",
                json!({"uri":"crtalo://skill/../Cargo.toml"})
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

#[cfg(test)]
mod place_parity_tests {
    use super::*;
    use crate::canvas_api::{Draft, Mode, call, testing};
    use crate::scene::Document;
    use base64::{Engine as _, engine::general_purpose::STANDARD};

    /// Every option that tools/list advertises for place is sent through tools/call, the way a client does.
    /// A call that names an option the schema does not list would fail as an unknown field.
    #[test]
    fn every_advertised_place_option_is_accepted_through_tools_call() {
        let picture = format!(
            "data:image/png;base64,{}",
            STANDARD.encode(testing::png(40, 20))
        );
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20"/></svg>"#;
        let excalidraw = r#"{"type":"excalidraw","elements":[{"id":"a","type":"rectangle","x":0,"y":0,"width":40,"height":20}]}"#;
        let compose = "services:\n  web:\n    image: nginx\n";
        let openapi = "openapi: 3.0.0\ninfo:\n  title: Store\n  version: '1'\npaths:\n  /pets:\n    get:\n      summary: List pets\n";
        // Live stands in for the script-first editor (which advertises no direct
        // place tool): same place builder, same tools/list → tools/call path.
        for profile in [Profile::Headless, Profile::Live] {
            let headless = profile == Profile::Headless;
            let element_key = if headless { "element_id" } else { "id" };
            let server = Server {
                name: "test",
                profile,
            };
            // Every registered schema (the advertised list is `script` alone).
            let place = crate::canvas_api::registry::catalogue(profile)
                .into_iter()
                .find(|t| t["name"] == "place")
                .unwrap();
            let advertised: Vec<String> = place["inputSchema"]["properties"]
                .as_object()
                .unwrap()
                .keys()
                .cloned()
                .collect();
            // Each case is keyed by the option it exercises; aliases are sent too but need no key of their own.
            let cases: Vec<(&str, Value)> = vec![
                (
                    "image",
                    json!({"image": picture, "alt": "A pale square", "title": "Square", "box": 30}),
                ),
                ("image", json!({"image": {"data": picture}, "at": [10, 10]})),
                ("picture", json!({"picture": picture})),
                (
                    "code",
                    json!({"code": "fn main() {}", "lang": "rust", "highlight": [1], "group": "g", "hand": "clean"}),
                ),
                ("lang", json!({"code": "x", "language": "rust"})),
                ("markdown", json!({"markdown": "# Hi"})),
                ("plain", json!({"markdown": "*x*", "plain": true})),
                ("stamp", json!({"stamp": "Logo"})),
                (
                    "stamp",
                    json!({"stamp": "Logo", "colors": {"Colour 1": "#00ff00"}}),
                ),
                ("template", json!({"template": "Retro"})),
                ("mermaid", json!({"mermaid": "flowchart LR\nA-->B"})),
                (
                    "diagram",
                    json!({"diagram": {"lang": "mermaid", "text": "flowchart LR\nA-->B"}}),
                ),
                (
                    "diagram",
                    json!({"diagram": {"lang": "d2", "text": "a -> b: uses"}}),
                ),
                (
                    "keep",
                    json!({"mermaid": "flowchart LR\nA-->B", "keep": true}),
                ),
                ("svg", json!({"svg": svg})),
                ("sql", json!({"sql": "CREATE TABLE users (id INT);"})),
                ("sql", json!({"ddl": "CREATE TABLE users (id INT);"})),
                ("table", json!({"table": "a,b\n1,2"})),
                ("table", json!({"csv": "a,b\n1,2"})),
                (
                    "timeline",
                    json!({"timeline": crate::timeline::EXAMPLE, "at": [100, 100]}),
                ),
                (
                    "chart",
                    json!({"chart": crate::chart::EXAMPLE, "at": [100, 100]}),
                ),
                (
                    "uml_sequence",
                    json!({"uml_sequence": "sequenceDiagram\nparticipant A as Alice\nparticipant B as Bob\nA->>B: Hello", "at": [100, 100]}),
                ),
                (
                    "at",
                    json!({"timeline": crate::timeline::EXAMPLE, "position": [1, 1]}),
                ),
                (
                    "at",
                    json!({"timeline": crate::timeline::EXAMPLE, "pos": [1, 1]}),
                ),
                ("compose", json!({"compose": compose})),
                ("compose", json!({"docker_compose": compose})),
                ("openapi", json!({"openapi": openapi})),
                ("excalidraw", json!({"excalidraw": excalidraw})),
                ("box", json!({"code": "x", "box": [80, 40]})),
                ("box", json!({"code": "x", "size": [80, 40]})),
                ("box", json!({"code": "x", "wh": [80, 40]})),
                ("element", json!({"code": "x", element_key: "pinned"})),
                ("element_id", json!({"code": "x", "element_id": "pinned2"})),
            ];
            for name in advertised
                .iter()
                .filter(|n| !(headless && (*n == "id" || *n == "revision")))
            {
                assert!(
                    cases
                        .iter()
                        .any(|(_, args)| args.get(name.as_str()).is_some()),
                    "{profile:?}: no call passes advertised option {name}"
                );
            }
            for (key, args) in &cases {
                let mut draft = Draft::new(Document::default(), 0, profile, Mode::Draw);
                let mut host = testing::Recorder::default();
                let reply = respond(
                    &server,
                    &json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"place","arguments":args}}),
                    |params| {
                        let mut arguments = params["arguments"].clone();
                        if headless {
                            // The service takes the drawing id off and checks the revision before the drawing sees the call.
                            let map = arguments.as_object_mut().unwrap();
                            map.remove("id");
                            map.insert("revision".into(), json!(0));
                        }
                        call(&mut draft, "place", &arguments, &mut host).to_mcp()
                    },
                )
                .unwrap();
                let text = reply["result"]["content"][0]["text"].as_str().unwrap_or("");
                let failed = reply["result"]["isError"] == true;
                if *key == "stamp" {
                    // No stamp library exists in a unit test, so the stamp is refused by name, not as an unknown field.
                    assert!(
                        failed && text.contains("stamps"),
                        "{profile:?} stamp: {text}"
                    );
                } else if *key == "template" {
                    // A missing template is refused by name, not as an unknown field.
                    assert!(
                        failed && text.contains("template"),
                        "{profile:?} template: {text}"
                    );
                } else {
                    assert!(!failed, "{profile:?} {key} {args}: {text}");
                }
                if *key == "element" {
                    let value: Value = serde_json::from_str(text).unwrap();
                    assert_eq!(value["ids"], json!(["pinned"]), "{profile:?}");
                }
            }
        }
    }

    #[test]
    fn an_option_the_schema_does_not_list_is_refused_through_tools_call() {
        let server = Server {
            name: "test",
            profile: Profile::Editor,
        };
        let mut draft = Draft::new(Document::default(), 0, Profile::Editor, Mode::Draw);
        let mut host = testing::Recorder::default();
        let reply = respond(
            &server,
            &json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"place","arguments":{"code":"x","no_such_option":1}}}),
            |params| call(&mut draft, "place", &params["arguments"], &mut host).to_mcp(),
        )
        .unwrap();
        let text = reply["result"]["content"][0]["text"].as_str().unwrap();
        assert_eq!(reply["result"]["isError"], true);
        assert!(text.contains("unknown field"), "{text}");
    }
}
