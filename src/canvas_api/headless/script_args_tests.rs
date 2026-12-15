//! Placeholders for the optional fields of `script`, through the script-only surface (`tool_call`), on both
//! engines. A client holding an older schema, or a model that fills every optional field, sends an empty value
//! for a field it does not mean: each placeholder shape below is absent, so the call runs as it would without
//! the field. Real conflicts are still refused, and an id that names no drawing says how to open or find one.
use super::super::Service;
use crate::canvas_api::registry::{self, Surface};
use crate::canvas_api::script;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, atomic::AtomicUsize};
use uuid::Uuid;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "crtalo-script-args-{name}-{}",
        Uuid::new_v4().simple()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn service_in(root: &Path) -> Service {
    Service {
        token: Arc::new(String::new()),
        root: Arc::new(root.to_path_buf()),
        active: Arc::new(AtomicUsize::new(0)),
        prompt_lock: Arc::new(Mutex::new(())),
        prompt_client: Arc::new(Mutex::new(None)),
        catalogue_lock: Arc::new(Mutex::new(())),
        drawing_locks: Arc::new(Mutex::new(std::collections::HashMap::new())),
        live: Arc::new(Mutex::new(std::collections::HashMap::new())),
        live_directory: Arc::new(root.join("live")),
        import_root: None,
        leases: crate::file_lease::Registry::at(root.join("leases")),
    }
}

/// One MCP `tools/call` through the service, the reply as sent.
fn call(s: &Service, arguments: Value) -> Value {
    super::super::tool_call(
        s,
        &json!({"name": "script", "arguments": arguments}),
        "script-args-test",
    )
}

/// The JSON a tool reply carries in its text.
fn text_of(reply: &Value) -> Value {
    let text = reply["content"][0]["text"].as_str().unwrap_or("null");
    serde_json::from_str(text).unwrap_or_else(|_| json!(text))
}

/// A script call's answer body, and whether the reply was an error. The TypeScript workers are one pool
/// shared by every test in the binary, so a call refused only because they are busy is asked again.
fn script(s: &Service, arguments: Value) -> (Value, bool) {
    let started = std::time::Instant::now();
    loop {
        let reply = call(s, arguments.clone());
        let body = text_of(&reply);
        if body.to_string().contains("script workers are busy")
            && started.elapsed() < std::time::Duration::from_secs(60)
        {
            std::thread::sleep(std::time::Duration::from_millis(20));
            continue;
        }
        return (body, reply["isError"] == true);
    }
}

/// Runs `body` once on each engine, with scripting on, restoring the defaults after.
fn on_each_engine(body: impl Fn(&str)) {
    script::force_enabled(Some(true));
    for engine in ["ts", "rust"] {
        script::force_engine(Some(engine));
        body(engine);
    }
    script::force_engine(None);
    script::force_enabled(None);
}

/// Opens a drawing through a service-level run, answering its id and revision.
fn open_drawing(s: &Service) -> (String, u64) {
    let (answer, error) = script(
        s,
        json!({"code": "return crtalo.open({title: 'Placeholders', size: [800, 600]})"}),
    );
    assert!(!error && answer["ok"] == true, "{answer}");
    let id = answer["value"]["id"].as_str().unwrap().to_owned();
    let revision = answer["value"]["revision"].as_u64().unwrap();
    (id, revision)
}

/// Asserts that `arguments` runs as a service-level run on each engine: no drawing, the program's value, and
/// no revision in the answer.
fn runs_as_service_level(s: &Service, arguments: &Value) {
    on_each_engine(|engine| {
        let (answer, error) = script(s, arguments.clone());
        assert!(!error, "{engine}: {arguments} was refused: {answer}");
        assert_eq!(answer["ok"], true, "{engine}: {answer}");
        assert_eq!(answer["value"], json!(42), "{engine}: {answer}");
        assert!(answer.get("revision").is_none(), "{engine}: {answer}");
        assert_eq!(answer["engine_info"]["name"], engine, "{answer}");
    });
}

/// `{"code": "return 42", field: placeholder}` runs as a service-level run.
fn placeholder_runs_as_service_level(field: &str, placeholder: Value) {
    registry::force_surface(Some(Surface::Script));
    let root = scratch(field);
    let s = service_in(&root);
    let mut arguments = json!({"code": "return 42"});
    arguments[field] = placeholder;
    runs_as_service_level(&s, &arguments);
    registry::force_surface(None);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn an_empty_apply_preview_is_absent() {
    placeholder_runs_as_service_level("apply_preview", json!(""));
}

#[test]
fn an_empty_preview_token_is_absent() {
    placeholder_runs_as_service_level("preview_token", json!(""));
}

#[test]
fn an_empty_id_is_absent_so_the_run_is_service_level() {
    placeholder_runs_as_service_level("id", json!(""));
}

#[test]
fn an_empty_workspace_is_absent() {
    placeholder_runs_as_service_level("workspace", json!(""));
}

#[test]
fn an_empty_resume_is_absent() {
    placeholder_runs_as_service_level("resume", json!(""));
}

#[test]
fn an_empty_cancel_is_absent() {
    placeholder_runs_as_service_level("cancel", json!(""));
}

#[test]
fn an_empty_recipe_is_absent() {
    placeholder_runs_as_service_level("recipe", json!(""));
}

#[test]
fn an_empty_library_is_absent() {
    placeholder_runs_as_service_level("library", json!(""));
}

#[test]
fn an_empty_clear_list_is_absent() {
    placeholder_runs_as_service_level("clear", json!([]));
}

#[test]
fn an_empty_params_object_is_absent() {
    placeholder_runs_as_service_level("params", json!({}));
}

#[test]
fn revision_zero_with_no_drawing_is_absent() {
    placeholder_runs_as_service_level("revision", json!(0));
}

#[test]
fn preview_false_is_absent() {
    placeholder_runs_as_service_level("preview", json!(false));
}

#[test]
fn reset_false_is_absent() {
    placeholder_runs_as_service_level("reset", json!(false));
}

#[test]
fn the_observed_placeholder_call_opens_a_drawing_as_a_service_level_run() {
    registry::force_surface(Some(Surface::Script));
    let root = scratch("observed");
    let s = service_in(&root);
    // The call a model sent: a program that opens a drawing, with every optional field filled by a placeholder.
    let arguments = json!({
        "code": "return crtalo.open({title: 'Placeholder', size: [400, 300]})",
        "id": "",
        "revision": 0,
        "apply_preview": "",
        "preview_token": "",
        "workspace": "",
        "resume": "",
        "cancel": "",
        "recipe": "",
        "library": "",
        "clear": [],
        "params": {},
        "preview": false,
        "reset": false,
        "background": false,
        "on_error": "",
        "timeout_ms": null
    });
    on_each_engine(|engine| {
        let (answer, error) = script(&s, arguments.clone());
        assert!(!error, "{engine}: {answer}");
        assert_eq!(answer["ok"], true, "{engine}: {answer}");
        assert!(answer["value"]["id"].is_string(), "{engine}: {answer}");
        assert!(answer.get("revision").is_none(), "{engine}: {answer}");
    });
    registry::force_surface(None);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_placeholder_fields_are_absent_in_a_drawing_run_and_it_still_edits() {
    registry::force_surface(Some(Surface::Script));
    let root = scratch("drawing-run");
    let s = service_in(&root);
    on_each_engine(|engine| {
        // A drawing per engine: each run moves its drawing's revision on.
        let (id, revision) = open_drawing(&s);
        let (answer, error) = script(
            &s,
            json!({
                "id": id,
                "revision": revision,
                "code": "canvas.shapes({shapes: [{id: 'box', kind: 'rect', at: [40, 40], box: [120, 80]}]}); return canvas.ids()",
                "apply_preview": "",
                "preview_token": "",
                "workspace": "",
                "resume": "",
                "cancel": "",
                "recipe": "",
                "library": "",
                "clear": [],
                "params": {},
                "preview": false,
                "reset": false
            }),
        );
        assert!(!error, "{engine}: {answer}");
        assert_eq!(answer["ok"], true, "{engine}: {answer}");
        assert_eq!(answer["value"], json!(["box"]), "{engine}: {answer}");
        assert_eq!(answer["engine"], engine, "{answer}");
        assert!(
            answer["revision"].as_u64().unwrap() > revision,
            "{engine}: {answer}"
        );
    });
    registry::force_surface(None);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn an_id_that_names_no_drawing_is_refused_with_the_way_to_open_one() {
    registry::force_surface(Some(Surface::Script));
    let root = scratch("unknown");
    let s = service_in(&root);
    for (id, arguments) in [
        (
            "_service",
            json!({"id": "_service", "revision": 0, "code": "return crtalo.list()"}),
        ),
        (
            "missing",
            json!({"id": "missing", "revision": 1, "code": "canvas.ids()"}),
        ),
        ("missing", json!({"id": "missing", "apply_preview": "tok"})),
    ] {
        let (answer, error) = script(&s, arguments.clone());
        assert!(error, "{arguments}: {answer}");
        let text = answer.to_string();
        assert!(
            text.contains(&format!("Unknown drawing '{id}'")),
            "{arguments}: {text}"
        );
        assert!(text.contains("call script without id"), "{text}");
        assert!(text.contains("crtalo.open"), "{text}");
        assert!(text.contains("crtalo.list()"), "{text}");
    }
    registry::force_surface(None);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn real_conflicts_are_still_refused() {
    registry::force_surface(Some(Surface::Script));
    let root = scratch("conflicts");
    let s = service_in(&root);
    let (id, revision) = open_drawing(&s);
    script::force_enabled(Some(true));
    for (arguments, expected) in [
        // A non-empty token with a program is refused, whatever else is empty.
        (
            json!({"id": id, "revision": revision, "code": "return 1", "apply_preview": "tok"}),
            "apply_preview cannot be combined with code or library",
        ),
        (
            json!({"id": id, "revision": revision, "code": "return 1", "preview_token": "tok", "library": ""}),
            "apply_preview cannot be combined with code or library",
        ),
        (
            json!({"id": id, "revision": revision, "library": "const x = 1", "apply_preview": "tok"}),
            "apply_preview cannot be combined with code or library",
        ),
        (
            json!({"id": id, "revision": revision, "clear": ["library"], "library": "const x = 1", "code": "return 1"}),
            "conflict",
        ),
        (
            json!({"id": id, "revision": revision, "code": "return 1", "recipe": "no-such-recipe"}),
            "give recipe or code, not both",
        ),
        (
            json!({"id": id, "revision": revision, "code": "return 1", "preview": true, "on_error": "keep"}),
            "preview requires on_error",
        ),
        // Without a drawing id, a service-level run takes code only: a real value of any of these is refused by name.
        (
            json!({"code": "return 1", "apply_preview": "tok"}),
            "needs a drawing",
        ),
        (
            json!({"code": "return 1", "recipe": "no-such-recipe"}),
            "needs a drawing",
        ),
        (
            json!({"code": "return 1", "on_error": "keep"}),
            "needs a drawing",
        ),
        (
            json!({"code": "return 1", "revision": 3}),
            "needs a drawing",
        ),
        (
            json!({"code": "return 1", "preview": true}),
            "needs a drawing",
        ),
        (
            json!({"code": "return 1", "params": {"a": 1}}),
            "needs a drawing",
        ),
    ] {
        let (answer, error) = script(&s, arguments.clone());
        assert!(error, "{arguments} must be refused: {answer}");
        assert!(
            answer.to_string().contains(expected),
            "{arguments} names '{expected}': {answer}"
        );
    }
    registry::force_surface(None);
    let _ = fs::remove_dir_all(&root);
}
