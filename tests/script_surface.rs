//! The script-only surface, end to end: the real binary runs as the service on its own port, state
//! folders and token, and a client drives it over HTTP using only the `script` tool. It opens a
//! drawing, edits and finishes it, exports it, waits for the export job, and checks the file on disk.
//! Every other tool name is refused by name. Nothing here touches the installed service or the
//! user's state: HOME and the XDG folders point into a scratch folder, and the child gets no display.
use reqwest::blocking::Client;
use serde_json::{Value, json};
use std::fs;
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// A running service and the folders it owns. The child is killed when this is dropped.
struct Service {
    child: Child,
    port: u16,
    token: String,
    data: PathBuf,
    root: PathBuf,
}

impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn free_port() -> u16 {
    TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// Starts the binary as the service on the named script engine (`ts` or `rust`), with scripting at its
/// default (no CRTALO_SCRIPT), and waits until it answers on its port.
fn start(engine: &str) -> Service {
    start_with(engine, &[])
}

/// [`start`] with extra environment variables (the retired CRTALO_MCP_PROFILE is set this way, to show
/// it changes nothing).
fn start_with(engine: &str, extra_env: &[(&str, &str)]) -> Service {
    let root =
        std::env::temp_dir().join(format!("crtalo-script-surface-{}", Uuid::new_v4().simple()));
    let data = root.join("data");
    let home = root.join("home");
    private_dir(&data);
    for dir in [&home, &root.join("state"), &root.join("config")] {
        fs::create_dir_all(dir).unwrap();
    }
    let token = Uuid::new_v4().simple().to_string() + &Uuid::new_v4().simple().to_string();
    let token_file = root.join("service-token");
    fs::write(&token_file, &token).unwrap();
    set_owner_only(&token_file);
    let port = free_port();
    let child = Command::new(env!("CARGO_BIN_EXE_crtalo"))
        .arg("--serve")
        .arg("--token-file")
        .arg(&token_file)
        .arg("--port")
        .arg(port.to_string())
        .arg("--data-dir")
        .arg(&data)
        .env("HOME", &home)
        .env("XDG_STATE_HOME", root.join("state"))
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("XDG_DATA_HOME", root.join("data-home"))
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env("CRTALO_SCRIPT_ENGINE", engine)
        .env_remove("CRTALO_SCRIPT")
        .env_remove("CRTALO_MCP_PROFILE")
        .envs(extra_env.iter().copied())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the crtalo binary starts");
    let service = Service {
        child,
        port,
        token,
        data,
        root,
    };
    let started = Instant::now();
    while TcpStream::connect(("127.0.0.1", port)).is_err() {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the service did not start"
        );
        thread::sleep(Duration::from_millis(100));
    }
    service
}

#[cfg(unix)]
fn set_owner_only(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}

#[cfg(not(unix))]
fn set_owner_only(_path: &Path) {}

/// The service's data folder must be private (0700), as it refuses otherwise.
fn private_dir(path: &Path) {
    fs::create_dir_all(path).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }
}

/// One JSON-RPC request to the service's MCP endpoint, the reply's `result` (or its error).
fn rpc(service: &Service, method: &str, params: Value) -> Value {
    let client = Client::new();
    let reply: Value = client
        .post(format!("http://127.0.0.1:{}/mcp", service.port))
        .header("authorization", format!("Bearer {}", service.token))
        .json(&json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}))
        .send()
        .expect("the service answers")
        .json()
        .expect("a JSON reply");
    reply.get("result").cloned().unwrap_or(reply)
}

/// A `tools/call` reply: its text as JSON, and whether it was an error.
fn call(service: &Service, name: &str, arguments: Value) -> (Value, bool) {
    let result = rpc(
        service,
        "tools/call",
        json!({"name": name, "arguments": arguments}),
    );
    let text = result["content"][0]["text"].as_str().unwrap_or("null");
    let value = serde_json::from_str(text).unwrap_or_else(|_| json!(text));
    (value, result["isError"] == true)
}

/// A service-level or drawing script's answer body; panics unless the run succeeded.
fn run(service: &Service, arguments: Value) -> Value {
    let (answer, error) = call(service, "script", arguments.clone());
    assert!(!error && answer["ok"] == true, "{arguments}: {answer}");
    answer
}

/// Whether a file with this name is anywhere under `dir`.
fn file_under(dir: &Path, name: &str) -> Option<PathBuf> {
    for entry in fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = file_under(&path, name) {
                return Some(found);
            }
        } else if entry.file_name().to_string_lossy() == name {
            return Some(path);
        }
    }
    None
}

#[test]
fn a_drawing_is_opened_edited_finished_and_exported_through_script_alone_on_the_typescript_engine()
{
    flow("ts");
}

#[test]
fn a_drawing_is_opened_edited_finished_and_exported_through_script_alone_on_the_rust_engine() {
    flow("rust");
}

/// The retired `CRTALO_MCP_PROFILE` choice is ignored: whatever it is set to, `tools/list` is `script`
/// alone, every direct name is refused by name, and a program still draws.
#[test]
fn the_retired_profile_variable_is_ignored_and_the_list_stays_one_tool() {
    for profile in ["full", "compact"] {
        let service = start_with("rust", &[("CRTALO_MCP_PROFILE", profile)]);
        let listed = rpc(&service, "tools/list", json!({}));
        let names: Vec<&str> = listed["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["script"], "CRTALO_MCP_PROFILE={profile}: {listed}");
        let (text, error) = call(&service, "draw", json!({}));
        assert!(
            error && text.to_string().contains("script-only"),
            "CRTALO_MCP_PROFILE={profile}: {text}"
        );
        let opened = run(
            &service,
            json!({"code": "return crtalo.open({title: 'Profile ignored', mode: 'draw'})"}),
        );
        assert_eq!(opened["ok"], true, "CRTALO_MCP_PROFILE={profile}: {opened}");
    }
}

fn flow(engine: &str) {
    let service = start(engine);

    // The surface: one tool, script.
    let listed = rpc(&service, "tools/list", json!({}));
    let names: Vec<&str> = listed["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["script"], "{listed}");

    // Every other name is refused by name, the way a client with an old cached list would reach it.
    for name in [
        "canvas_open",
        "draw",
        "export",
        "get_drawing",
        "tool_reference",
    ] {
        let (text, error) = call(&service, name, json!({}));
        assert!(error, "{name} must be refused: {text}");
        assert!(text.to_string().contains("script-only"), "{name}: {text}");
    }

    // Open: a service-level run returns the drawing's id and revision.
    let opened = run(
        &service,
        json!({"code": "return crtalo.open({title: 'End to end', mode: 'diagram'})"}),
    )["value"]
        .clone();
    let id = opened["id"].as_str().expect("an id").to_owned();
    let revision = opened["revision"].clone();

    // Edit and finish: one drawing run against that id and revision.
    let edited = run(
        &service,
        json!({
            "id": id,
            "revision": revision,
            "code": "canvas.shapes({shapes:[{id:'a', kind:'rect', at:[40,40], box:[200,80], label:'Start'}, {id:'b', kind:'rect', at:[320,40], box:[200,80], label:'Done'}], arrows:[{id:'rel', from:'a', to:'b', relation:'generalization', start_label:'1', end_label:'0..*'}]}); return canvas.finish({summary:'two boxes'})"
        }),
    );
    assert_eq!(
        edited["engine_info"]["name"], engine,
        "the run used the engine it was started on"
    );
    assert!(edited["revision"].as_u64() > revision.as_u64(), "{edited}");

    // Export: its own service-level run. An SVG (like a PNG or PDF) is written by the call itself,
    // and its answer names the file; a video or GIF would start a job that crtalo.wait follows.
    let exported = run(
        &service,
        json!({"code": format!("return crtalo.export({})", json!({"id": id, "format": "svg"}))}),
    )["value"]
        .clone();
    assert_eq!(exported["id"], id, "{exported}");
    assert_eq!(exported["status"], "succeeded", "{exported}");
    let file = exported["export"]["file"]
        .as_str()
        .unwrap_or_else(|| panic!("the exported file: {exported}"))
        .to_owned();
    assert!(file.ends_with(".svg"), "{file}");
    let path = file_under(&service.data, &file).unwrap_or_else(|| panic!("{file} is on disk"));
    let svg = fs::read_to_string(&path).unwrap();
    assert!(svg.contains("<svg"), "the export is an SVG");
    assert!(
        svg.contains("Start") && svg.contains("Done"),
        "the labels are drawn"
    );
    assert!(
        svg.contains(">1</text>") && svg.contains(">0..*</text>"),
        "relation end labels are drawn: {svg}"
    );
    assert!(
        svg.matches("<path").count() >= 3,
        "a generalization arrow draws its shaft and head: {svg}"
    );
    // The service accepts relation edits through revise as well.
    let revised = run(
        &service,
        json!({
            "id": id,
            "revision": edited["revision"],
            "code": "canvas.revise({ style: [{ ids: ['rel'], relation: 'aggregation', start_label: 'whole', end_label: 'parts' }] }); return canvas.element('rel').connector"
        }),
    );
    assert_eq!(revised["value"]["relation"], "aggregation", "{revised}");

    // A drawing run refuses the outside effect, and its answer says where to run it instead.
    let (refused, error) = call(
        &service,
        "script",
        json!({"id": id, "revision": edited["revision"], "code": format!("return crtalo.export({})", json!({"id": id, "format": "png"})), "on_error": "rollback"}),
    );
    assert!(error || refused["ok"] == false, "{refused}");
    assert!(
        refused.to_string().contains("own script call without id"),
        "{refused}"
    );
}

#[test]
fn a_disabled_script_fails_closed_with_the_reason_on_a_running_service() {
    // A second service with scripting explicitly off: the surface is still one tool, and a call
    // fails with the reason instead of falling back to any direct tool.
    let root = std::env::temp_dir().join(format!("crtalo-script-off-{}", Uuid::new_v4().simple()));
    let data = root.join("data");
    let token = Uuid::new_v4().simple().to_string() + &Uuid::new_v4().simple().to_string();
    private_dir(&data);
    let token_file = root.join("service-token");
    fs::write(&token_file, &token).unwrap();
    set_owner_only(&token_file);
    let port = free_port();
    let child = Command::new(env!("CARGO_BIN_EXE_crtalo"))
        .arg("--serve")
        .arg("--token-file")
        .arg(&token_file)
        .arg("--port")
        .arg(port.to_string())
        .arg("--data-dir")
        .arg(&data)
        .env("HOME", &root)
        .env("XDG_STATE_HOME", root.join("state"))
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("CRTALO_SCRIPT", "off")
        // The retired profile choice is set on purpose: it must not change the list or the off answer.
        .env("CRTALO_MCP_PROFILE", "compact")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the crtalo binary starts");
    let service = Service {
        child,
        port,
        token,
        data,
        root,
    };
    let started = Instant::now();
    while TcpStream::connect(("127.0.0.1", port)).is_err() {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the service did not start"
        );
        thread::sleep(Duration::from_millis(100));
    }
    let listed = rpc(&service, "tools/list", json!({}));
    assert_eq!(listed["tools"].as_array().unwrap().len(), 1, "{listed}");
    let (text, error) = call(&service, "script", json!({"code": "return 1"}));
    assert!(error, "{text}");
    assert!(text.to_string().contains("CRTALO_SCRIPT"), "{text}");
    let (text, error) = call(&service, "draw", json!({}));
    assert!(error && text.to_string().contains("script-only"), "{text}");
}

#[test]
fn still_exports_never_draw_flow_particles() {
    let service = start("rust");
    let draw = |flow: bool| {
        let opened = run(
            &service,
            json!({"code": "return crtalo.open({title: 'Still export', mode: 'diagram'})"}),
        )["value"]
            .clone();
        let id = opened["id"].as_str().unwrap().to_owned();
        let revision = opened["revision"].clone();
        let arrow = if flow {
            r#"{ id: 'rel', from: 'a', to: 'b', color: '#112233', dash: 'dashed', flow: { look: 'comet', color: '#ff0000', delay: 0.4 } }"#
        } else {
            r#"{ id: 'rel', from: 'a', to: 'b', color: '#112233', dash: 'dashed' }"#
        };
        let code = format!(
            "canvas.shapes({{ shapes: [{{ id: 'a', kind: 'rect', at: [40, 40], box: [140, 70], label: 'A' }}, {{ id: 'b', kind: 'rect', at: [320, 40], box: [140, 70], label: 'B' }}], arrows: [{arrow}] }}); return canvas.ids()"
        );
        let edited = run(
            &service,
            json!({"id": id, "revision": revision, "code": code}),
        );
        assert!(edited["ok"] == true, "{edited}");
        id
    };
    let export = |id: &str, options: Value| {
        let mut args = json!({"id": id});
        if let Some(map) = options.as_object() {
            for (key, value) in map {
                args[key] = value.clone();
            }
        }
        let value = run(
            &service,
            json!({"code": format!("return crtalo.export({})", args)}),
        )["value"]
            .clone();
        assert_eq!(value["status"], "succeeded", "{value}");
        let output = if value.get("export").is_some() {
            &value["export"]
        } else {
            &value
        };
        let file = output["file"].as_str().expect("an export file").to_owned();
        let path = file_under(&service.data, &file).unwrap_or_else(|| panic!("{file} is on disk"));
        fs::read(path).unwrap()
    };
    let plain = draw(false);
    let flowing = draw(true);

    let plain_svg = export(&plain, json!({"format": "svg"}));
    let flowing_svg = export(&flowing, json!({"format": "svg"}));
    assert!(
        String::from_utf8_lossy(&flowing_svg).contains("stroke-dasharray"),
        "the dashed connector exported solid: {}",
        String::from_utf8_lossy(&flowing_svg)
    );
    assert_eq!(plain_svg, flowing_svg, "SVG drew connector flow particles");

    let plain_png = image::load_from_memory(&export(&plain, json!({"format": "png"})))
        .unwrap()
        .to_rgba8();
    let flowing_png = image::load_from_memory(&export(&flowing, json!({"format": "png"})))
        .unwrap()
        .to_rgba8();
    assert_eq!(
        plain_png.dimensions(),
        flowing_png.dimensions(),
        "the flowing PNG has another size"
    );
    assert_eq!(
        plain_png.as_raw(),
        flowing_png.as_raw(),
        "PNG drew connector flow particles"
    );

    // The window-framed PNG is a still export too: its rendered app window must not show the
    // editor's flow overlay.
    let plain_chrome =
        image::load_from_memory(&export(&plain, json!({"format": "png", "chrome": true})))
            .unwrap()
            .to_rgba8();
    let flowing_chrome =
        image::load_from_memory(&export(&flowing, json!({"format": "png", "chrome": true})))
            .unwrap()
            .to_rgba8();
    assert_eq!(plain_chrome.dimensions(), flowing_chrome.dimensions());
    assert_eq!(flowing_chrome.dimensions(), (1280, 800));
    assert_eq!(
        plain_chrome.as_raw(),
        flowing_chrome.as_raw(),
        "chrome PNG drew connector flow particles"
    );
}
