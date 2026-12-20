use super::super::{Service, private_dir};
use super::export_orch::ServiceHost;
use super::persistence::*;
use super::*;
use crate::canvas_api::{project, render};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, atomic::AtomicUsize};
use std::{
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;

/// Removes a test folder when the test ends, even when an assertion fails.
struct Tree(PathBuf);
impl Drop for Tree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir =
        project::test_base().join(format!("crtalo-project-{name}-{}", Uuid::new_v4().simple()));
    fs::create_dir_all(&dir).unwrap();
    fs::canonicalize(dir).unwrap()
}

/// A service with its own job root. The project folders are made by each test.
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

fn run(service: &Service, name: &str, args: Value) -> Result<Value, Value> {
    let response = tool(service, name, &args).unwrap();
    let value = serde_json::from_str(response["content"][0]["text"].as_str().unwrap()).unwrap();
    if response["isError"] == true {
        Err(value)
    } else {
        Ok(value)
    }
}

fn open_in(service: &Service, folder: &Path, title: &str) -> Value {
    run(
        service,
        "canvas_open",
        json!({"title": title, "folder": folder.to_str().unwrap()}),
    )
    .unwrap()
}

fn id_of(reply: &Value) -> String {
    reply["id"].as_str().unwrap().to_owned()
}

fn rect(n: i64) -> Value {
    json!([{"id": format!("box{n}"), "kind": "rect", "at": [5, 5 + n * 60], "box": [80, 50]}])
}

#[test]
fn auto_layout_is_routed_by_the_headless_service() {
    let (service, root) = service();
    let guard = Tree(scratch("auto-layout"));
    let project = guard.0.clone();
    let opened = open_in(&service, &project, "Layout");
    let id = id_of(&opened);
    run(
        &service,
        "shapes",
        json!({"id": id, "revision": 0,
            "shapes": [
                {"id": "a", "kind": "rect", "at": [600, 600], "box": [120, 50]},
                {"id": "b", "kind": "rect", "at": [0, 700], "box": [120, 50]}],
            "arrows": [{"from": "a", "to": "b"}]}),
    )
    .unwrap();
    // Preview routes through the service and spends no revision.
    let preview = run(
        &service,
        "auto_layout",
        json!({"id": id, "revision": 1, "kind": "flow", "ids": ["a", "b"], "preview": true}),
    )
    .unwrap();
    assert_eq!(preview["preview"], json!(true), "{preview}");
    assert_eq!(preview["revision"], json!(1), "{preview}");
    assert!(preview["positions"]["a"].is_array(), "{preview}");
    // Applying moves the boxes and persists to the project file.
    let applied = run(
        &service,
        "auto_layout",
        json!({"id": id, "revision": 1, "kind": "flow", "ids": ["a", "b"]}),
    )
    .unwrap();
    assert_eq!(applied["revision"], json!(2), "{applied}");
    assert_eq!(applied["kind"], json!("flow"), "{applied}");
    let document = project.join(".crtalo/drawings/layout.rune-canvas.json");
    let (saved, _) = crate::persistence::load(&document).unwrap();
    let get = |name: &str| saved.elements.iter().find(|e| e.id == name).unwrap();
    assert!(get("a").y < get("b").y, "flow order persisted");
    assert_eq!(get("a").kind, "rect", "still an editable shape");
    let _ = &root;
}

#[test]
fn a_project_drawing_is_edited_in_the_project_and_its_job_keeps_no_copy() {
    let (service, root) = service();
    let guard = Tree(scratch("fox-chat"));
    let project = guard.0.clone();
    let opened = open_in(&service, &project, "Fox");
    let id = id_of(&opened);
    let document = project.join(".crtalo/drawings/fox.rune-canvas.json");
    assert_eq!(
        PathBuf::from(opened["document_path"].as_str().unwrap()),
        document
    );
    assert_eq!(
        opened["folder"].as_str().unwrap(),
        project.to_str().unwrap()
    );
    assert!(document.is_file());
    let job = root.0.join(&id);
    assert!(job.join(project::LOCATION_FILE).is_file());
    assert!(!job.join("drawing.rune-canvas.json").exists());
    let before = fs::read(&document).unwrap();
    let drawn = run(
        &service,
        "shapes",
        json!({"id": id, "revision": 0, "shapes": rect(0)}),
    )
    .unwrap();
    assert_eq!(drawn["revision"], 1);
    assert_ne!(fs::read(&document).unwrap(), before);
}

#[test]
fn two_drawings_with_the_same_title_get_numbered_files() {
    let (service, _root) = service();
    let guard = Tree(scratch("two-foxes"));
    let project = guard.0.clone();
    open_in(&service, &project, "Fox");
    let second = open_in(&service, &project, "Fox");
    assert_eq!(
        PathBuf::from(second["document_path"].as_str().unwrap()),
        project.join(".crtalo/drawings/fox-2.rune-canvas.json")
    );
    assert!(
        project
            .join(".crtalo/drawings/fox.rune-canvas.json")
            .is_file()
    );
}

#[test]
fn exports_of_a_project_drawing_are_numbered_in_its_export_folder() {
    // The service renders through the app binary, which unit tests cannot start, so the naming
    // is checked on the host that every export uses.
    let (service, root) = service();
    let guard = Tree(scratch("exports"));
    let project = guard.0.clone();
    let opened = open_in(&service, &project, "Fox");
    let dir = root.0.join(id_of(&opened));
    let host = ServiceHost {
        local: render::LocalHost::new(dir.clone(), asset_dir(&dir), &[]),
        dir: dir.clone(),
        exports: export_dir(&dir),
        location: location(&dir),
        crop: "drawing".into(),
        scope: "everything".into(),
        only: Vec::new(),
    };
    let first = host.export_path("drawing", "svg");
    assert_eq!(
        first,
        project.join(".crtalo/drawings/export/fox-drawing-001.svg")
    );
    fs::write(&first, b"one").unwrap();
    let second = host.export_path("drawing", "svg");
    assert_eq!(
        second,
        project.join(".crtalo/drawings/export/fox-drawing-002.svg")
    );
    let relative = host
        .location
        .as_ref()
        .and_then(|l| l.relative(&second))
        .unwrap();
    assert_eq!(relative, ".crtalo/drawings/export/fox-drawing-002.svg");
}

#[test]
fn a_drawing_without_a_folder_stays_in_the_job_folder_and_says_so() {
    let (service, root) = service();
    let opened = run(&service, "canvas_open", json!({"title": "Plain"})).unwrap();
    let job = root.0.join(id_of(&opened));
    assert!(!job.join(project::LOCATION_FILE).exists());
    assert_eq!(
        PathBuf::from(opened["document_path"].as_str().unwrap()),
        job.join("drawing.rune-canvas.json")
    );
    assert!(opened.get("folder").is_none());
    assert!(
        opened["warnings"][0]
            .as_str()
            .unwrap()
            .contains("private folder"),
        "{opened}"
    );
}

#[test]
fn a_folder_that_is_relative_missing_or_hidden_is_refused_and_nothing_is_created() {
    let (service, root) = service();
    let guard = Tree(scratch("refused"));
    let project = guard.0.clone();
    let hidden = project.join(".hidden").join("proj");
    fs::create_dir_all(&hidden).unwrap();
    let before = fs::read_dir(&root.0).unwrap().count();
    for folder in [
        "relative/dir".to_string(),
        project.join("missing").display().to_string(),
        hidden.display().to_string(),
    ] {
        let refused = run(
            &service,
            "canvas_open",
            json!({"title": "Fox", "folder": folder}),
        );
        assert!(refused.is_err(), "{folder} was accepted");
    }
    assert_eq!(
        fs::read_dir(&root.0).unwrap().count(),
        before,
        "no job was made"
    );
    assert!(
        !project.join(".crtalo").exists(),
        "no project folder was made"
    );
    let opened = open_in(&service, &project, "Fox");
    let refused = run(
        &service,
        "canvas_open",
        json!({"id": id_of(&opened), "folder": project.to_str().unwrap()}),
    )
    .unwrap_err();
    assert!(
        refused.to_string().contains("only used for a new drawing"),
        "{refused}"
    );
}

#[cfg(unix)]
#[test]
fn a_drawings_folder_replaced_by_a_symlink_is_refused_on_the_next_call() {
    let (service, root) = service();
    let guard = Tree(scratch("swap"));
    let project = guard.0.clone();
    let target = root.0.join("elsewhere");
    fs::create_dir_all(&target).unwrap();
    let opened = open_in(&service, &project, "Fox");
    let id = id_of(&opened);
    let drawings = project.join(".crtalo/drawings");
    fs::rename(&drawings, project.join(".crtalo/drawings-moved")).unwrap();
    std::os::unix::fs::symlink(&target, &drawings).unwrap();
    let refused = run(
        &service,
        "shapes",
        json!({"id": id, "revision": 0, "shapes": rect(0)}),
    )
    .unwrap_err();
    assert!(
        refused.to_string().contains("not a plain folder"),
        "{refused}"
    );
    assert_eq!(
        fs::read_dir(&target).unwrap().count(),
        0,
        "nothing written through the link"
    );
}

#[test]
fn an_edit_made_outside_crtalo_to_a_project_drawing_is_a_conflict() {
    let (service, _root) = service();
    let guard = Tree(scratch("external"));
    let project = guard.0.clone();
    let opened = open_in(&service, &project, "Fox");
    let id = id_of(&opened);
    run(
        &service,
        "shapes",
        json!({"id": id, "revision": 0, "shapes": rect(0)}),
    )
    .unwrap();
    let document = project.join(".crtalo/drawings/fox.rune-canvas.json");
    let (mut outside, _) = crate::persistence::load(&document).unwrap();
    outside.meta.title = "Edited outside".into();
    crate::persistence::write_private(&document, &outside).unwrap();
    let digest = checksum(&fs::read(&document).unwrap());
    let conflict = run(&service, "get_state", json!({"id": id})).unwrap_err();
    assert_eq!(conflict["external_digest"], digest);
}

#[test]
fn a_drawing_file_already_in_the_project_is_adopted_once_and_then_edited_in_place() {
    let (service, _root) = service();
    let guard = Tree(scratch("adopt"));
    let project = guard.0.clone();
    open_in(&service, &project, "Fox");
    let drawings = project.join(".crtalo/drawings");
    let plan = drawings.join("plan.rune-canvas.json");
    fs::copy(drawings.join("fox.rune-canvas.json"), &plan).unwrap();
    let folder = project.to_str().unwrap();
    let first = run(
        &service,
        "canvas_open",
        json!({"folder": folder, "file": "plan.rune-canvas.json"}),
    )
    .unwrap();
    assert_eq!(
        PathBuf::from(first["document_path"].as_str().unwrap()),
        plan
    );
    let again = run(
        &service,
        "canvas_open",
        json!({"folder": folder, "file": "plan.rune-canvas.json"}),
    )
    .unwrap();
    assert_eq!(
        again["id"], first["id"],
        "a second call reopens the same job"
    );
    let before = fs::read(&plan).unwrap();
    let drawn = run(
        &service,
        "shapes",
        json!({"id": id_of(&again), "revision": again["revision"], "shapes": rect(0)}),
    )
    .unwrap();
    assert_eq!(
        drawn["revision"],
        json!(again["revision"].as_u64().unwrap() + 1)
    );
    assert_ne!(
        fs::read(&plan).unwrap(),
        before,
        "the same file was rewritten"
    );
    let missing = run(
        &service,
        "canvas_open",
        json!({"folder": folder, "file": "nope.rune-canvas.json"}),
    )
    .unwrap_err();
    assert!(missing.to_string().contains("No such drawing"), "{missing}");
}

#[test]
fn list_with_a_folder_shows_its_drawings_and_the_files_nobody_opened() {
    let (service, _root) = service();
    let guard = Tree(scratch("list"));
    let project = guard.0.clone();
    let opened = open_in(&service, &project, "Fox");
    let drawings = project.join(".crtalo/drawings");
    fs::copy(
        drawings.join("fox.rune-canvas.json"),
        drawings.join("loose.rune-canvas.json"),
    )
    .unwrap();
    let listed = run(
        &service,
        "list",
        json!({"folder": project.to_str().unwrap()}),
    )
    .unwrap();
    let entries = listed["drawings"].as_array().unwrap();
    let ours = entries
        .iter()
        .find(|e| e["id"] == json!(id_of(&opened)))
        .expect("the project drawing is listed");
    assert_eq!(ours["folder"].as_str().unwrap(), project.to_str().unwrap());
    assert_eq!(
        PathBuf::from(ours["document_path"].as_str().unwrap()),
        drawings.join("fox.rune-canvas.json")
    );
    let loose = entries
        .iter()
        .find(|e| e["file"] == "loose.rune-canvas.json")
        .expect("the unopened file is listed");
    assert_eq!(loose["status"], "not opened");
    assert!(loose.get("id").is_none());
}

#[test]
fn before_save_backups_never_appear_beside_a_project_drawing() {
    let (service, root) = service();
    let guard = Tree(scratch("backups"));
    let project = guard.0.clone();
    let opened = open_in(&service, &project, "Fox");
    let id = id_of(&opened);
    let mut revision = opened["revision"].clone();
    for n in 0..3 {
        let drawn = run(
            &service,
            "shapes",
            json!({"id": id, "revision": revision, "shapes": rect(n)}),
        )
        .unwrap();
        revision = drawn["revision"].clone();
    }
    assert_eq!(revision, json!(3));
    let names: Vec<String> = fs::read_dir(project.join(".crtalo/drawings"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(names.iter().all(|n| !n.contains("before-")), "{names:?}");
    let job_names: Vec<String> = fs::read_dir(root.0.join(&id))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        job_names
            .iter()
            .all(|n| !n.starts_with("drawing-before-save-"))
    );
}

#[test]
fn a_project_drawings_lease_is_found_from_the_projects_file_by_scanning_the_job_folders() {
    use super::window_leases::{folders_of, held_in, unix_now};
    crate::canvas_api::script::force_enabled(Some(true));
    crate::canvas_api::script::force_engine(Some("rust"));
    let (service, root) = service();
    let guard = Tree(scratch("fox-lease"));
    let project = guard.0.clone();
    let opened = open_in(&service, &project, "Fox");
    let id = id_of(&opened);
    // The file is in the project, not in the job folder, so a window finds the job folder by looking at every one.
    let document = project.join(".crtalo/drawings/fox.rune-canvas.json");
    let job = root.0.join(&id);
    assert_eq!(folders_of(&root.0, &document), vec![job.clone()]);
    assert!(folders_of(&root.0, &project.join("other.rune-canvas.json")).is_empty());
    let begun = run(
        &service,
        "script",
        json!({"code": format!("return crtalo.workspace.begin({{id: '{id}', region: [0, 0, 300, 300]}})")}),
    )
    .unwrap();
    let workspace = begun["value"]["workspace"].as_str().unwrap().to_owned();
    let held = held_in(&folders_of(&root.0, &document), unix_now());
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(held[0].workspace, workspace);
    crate::canvas_api::script::force_enabled(None);
    crate::canvas_api::script::force_engine(None);
}
