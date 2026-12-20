//! Service-level tests for the components tool: routing through the headless
//! service, the revision requirement, persistence across a reopen, library
//! import/export as data only, and boolean through revise.
use super::super::{Service, private_dir};
use super::*;
use crate::canvas_api::project;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, atomic::AtomicUsize};
use std::{fs, path::Path, path::PathBuf};
use uuid::Uuid;

struct Tree(PathBuf);

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir = project::test_base().join(format!(
        "crtalo-components-{name}-{}",
        Uuid::new_v4().simple()
    ));
    fs::create_dir_all(&dir).unwrap();
    fs::canonicalize(dir).unwrap()
}

fn service() -> (Service, Tree) {
    let root = scratch("svc");
    private_dir(&root.join("live")).unwrap();
    let service = Service {
        token: Arc::new(String::new()),
        root: Arc::new(root.clone()),
        active: Arc::new(AtomicUsize::new(0)),
        prompt_lock: Arc::new(Mutex::new(())),
        prompt_client: Arc::new(Mutex::new(None)),
        catalogue_lock: Arc::new(Mutex::new(())),
        drawing_locks: Arc::new(Mutex::new(std::collections::HashMap::new())),
        live: Arc::new(Mutex::new(std::collections::HashMap::new())),
        live_directory: Arc::new(root.join("live")),
        import_root: None,
        leases: crate::file_lease::Registry::at(root.join("leases")),
        share: None,
        share_handle: None,
    };
    (service, Tree(root))
}

fn call(service: &Service, name: &str, args: Value) -> Result<Value, Value> {
    let response = tool(service, name, &args).unwrap();
    let value = serde_json::from_str(response["content"][0]["text"].as_str().unwrap()).unwrap();
    if response["isError"] == true {
        Err(value)
    } else {
        Ok(value)
    }
}

fn must(service: &Service, name: &str, args: Value) -> Value {
    call(service, name, args).unwrap_or_else(|e| panic!("{name} failed: {e}"))
}

fn open_in(service: &Service, folder: &Path, title: &str) -> Value {
    must(
        service,
        "canvas_open",
        json!({"title": title, "folder": folder.to_str().unwrap(), "mode": "diagram"}),
    )
}

#[test]
fn components_route_persist_and_reopen_through_the_service() {
    let (service, _root) = service();
    let guard = Tree(scratch("project"));
    let project = guard.0.clone();
    let opened = open_in(&service, &project, "Buttons");
    let id = opened["id"].as_str().unwrap().to_owned();
    let mut revision = opened["revision"].as_u64().unwrap();

    must(
        &service,
        "shapes",
        json!({"id": id, "revision": revision,
        "shapes": [
            {"id": "bg", "kind": "rect", "at": [100, 100], "box": [160, 48], "fill": "#1971c2"},
            {"id": "cap", "kind": "text", "at": [110, 108], "box": [140, 32], "label": "Save"},
            {"id": "sink", "kind": "ellipse", "at": [220, 120], "box": [90, 90]},
        ]}),
    );
    revision += 1;

    // The revision requirement is the service's, before any tool runs.
    let refused = call(&service, "components", json!({"id": id, "op": "list"})).unwrap_err();
    assert!(
        refused["error"]
            .as_str()
            .unwrap_or_default()
            .contains("revision"),
        "revision required: {refused}"
    );

    let created = must(
        &service,
        "components",
        json!({"id": id, "revision": revision, "op": "create", "name": "Button",
            "ids": ["bg", "cap"],
            "parameters": [{"name": "label", "default": "Save"}]}),
    );
    assert_eq!(created["master"]["name"], "Button", "{created}");
    revision = created["revision"].as_u64().unwrap();

    let inserted = must(
        &service,
        "components",
        json!({"id": id, "revision": revision, "op": "insert", "master": "Button",
            "at": [400, 300], "params": {"label": "Go"}}),
    );
    let root = inserted["root_id"].as_str().unwrap().to_owned();
    revision = inserted["revision"].as_u64().unwrap();

    // A stale revision refuses and changes nothing.
    let stale = call(
        &service,
        "components",
        json!({"id": id, "revision": revision - 1, "op": "set_param",
            "element_id": root, "name": "label", "value": "Stop"}),
    )
    .unwrap_err();
    assert!(
        stale["error"]
            .as_str()
            .unwrap_or_default()
            .contains("revision"),
        "{stale}"
    );
    let listed = must(
        &service,
        "components",
        json!({"id": id, "revision": revision, "op": "list"}),
    );
    assert_eq!(
        listed["revision"], revision,
        "list spends no revision: {listed}"
    );
    assert_eq!(listed["instances"][0]["params"]["label"], "Go");

    let changed = must(
        &service,
        "components",
        json!({"id": id, "revision": revision, "op": "set_param",
            "element_id": root, "name": "label", "value": "Run"}),
    );
    revision = changed["revision"].as_u64().unwrap();

    // Export as data, then import it back under rename: a second master lands.
    let exported = must(
        &service,
        "components",
        json!({"id": id, "revision": revision, "op": "export_library", "masters": ["Button"]}),
    );
    assert_eq!(exported["revision"], revision, "export spends no revision");
    let library = exported["library"].clone();
    assert_eq!(library["format"], "crtalo-components");
    let imported = must(
        &service,
        "components",
        json!({"id": id, "revision": revision, "op": "import_library",
            "library": library, "conflict": "rename"}),
    );
    assert_eq!(
        imported["report"]["masters_added"]
            .as_array()
            .unwrap()
            .len(),
        1,
        "{imported}"
    );
    revision = imported["revision"].as_u64().unwrap();

    // Boolean through revise, routed by the service like any edit.
    let booled = must(
        &service,
        "revise",
        json!({"id": id, "revision": revision,
            "boolean": [{"op": "union", "ids": ["bg", "sink"]}]}),
    );
    assert_eq!(
        booled["boolean"][0]["results"].as_array().unwrap().len(),
        1,
        "{booled}"
    );
    revision = booled["revision"].as_u64().unwrap();

    // The saved project file carries the masters, and reopening sees them.
    let document_path = project.join(".crtalo/drawings/buttons.rune-canvas.json");
    let (saved, _) = crate::persistence::load(&document_path).unwrap();
    assert_eq!(saved.components.len(), 2, "both masters persisted");
    assert!(
        saved.elements.iter().any(|e| e.component.is_some()),
        "links persisted"
    );
    assert!(
        saved
            .elements
            .iter()
            .any(|e| e.kind == "freehand" && e.closed),
        "boolean result persisted"
    );

    let reopened = must(&service, "canvas_open", json!({"id": id}));
    assert_eq!(reopened["revision"], revision, "reopen keeps the revision");
    let listed = must(
        &service,
        "components",
        json!({"id": id, "revision": revision, "op": "list"}),
    );
    assert_eq!(listed["masters"].as_array().unwrap().len(), 2);
    assert_eq!(listed["instances"].as_array().unwrap().len(), 1);
    assert_eq!(listed["instances"][0]["params"]["label"], "Run");
}
