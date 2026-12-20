use super::super::{Service, private_dir, read_job, write_job};
use super::export_orch::{ServiceHost, export_file, export_label, long_replay_note};
use super::lifecycle::stamps;
use super::persistence::*;
use super::script_tx::{
    SCRIPT_GENERATION, SCRIPT_JOURNAL, SCRIPT_MEMORY, SCRIPT_SESSION, ScriptCheckpoint,
    ScriptJournal, script_context,
};
use super::*;
use crate::canvas_api::script_ts;
use crate::canvas_api::{
    ExportFormat, Profile, geometry, live, look, plan, project, render, script,
};
use crate::export::spec;
use crate::scene::Document;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::sync::{Arc, Barrier, Mutex, atomic::AtomicUsize};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;

struct JobFixture {
    root: PathBuf,
    service: Service,
    id: String,
    path: PathBuf,
}

impl JobFixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("crtalo-p0-{}", Uuid::new_v4().simple()));
        private_dir(&root).unwrap();
        let root = fs::canonicalize(root).unwrap();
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
        let opened = run(&service, "canvas_open", json!({"title":"Original"})).unwrap();
        let id = opened["id"].as_str().unwrap().to_string();
        let path = PathBuf::from(opened["document_path"].as_str().unwrap());
        Self {
            root,
            service,
            id,
            path,
        }
    }
    fn record(&self) -> PathBuf {
        self.path.parent().unwrap().join("canvas.json")
    }
    fn call(&self, name: &str, mut args: Value) -> Result<Value, Value> {
        args["id"] = json!(self.id);
        run(&self.service, name, args)
    }
    fn shape(&self, revision: u64, id: &str) -> Result<Value, Value> {
        self.call("shapes", json!({"revision":revision,"shapes":[{"id":id,"kind":"rect","at":[5,5],"box":[80,50]}]}))
    }
    fn accept(&self, revision: u64) -> Result<Value, Value> {
        let digest = checksum(&fs::read(&self.path).unwrap());
        self.call(
            "canvas_open",
            json!({"accept_external":true,"revision":revision,"external_digest":digest}),
        )
    }
}

impl Drop for JobFixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).unwrap();
    }
}

/// A small PNG whose bytes depend on `colour`, so each test's image has its own name.
fn sample_png(colour: u8) -> Vec<u8> {
    let mut encoded = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
        3,
        2,
        image::Rgba([colour, 53, 241, 255]),
    ))
    .write_to(&mut encoded, image::ImageFormat::Png)
    .unwrap();
    encoded.into_inner()
}

#[test]
fn a_new_drawing_with_an_image_is_one_self_contained_file() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let f = JobFixture::new();
    let shared = f.root.join("fresh-shared-cache");
    let old_cache = crate::assets::EMBEDDED_FOLDER.with(|slot| slot.replace(Some(shared.clone())));
    let png = sample_png(19);
    let name = crate::assets::name_for(&png, "png");
    let placed = f
            .call(
                "place",
                json!({"revision":0,"image":format!("data:image/png;base64,{}", STANDARD.encode(&png)),"at":[50,60],"box":300}),
            )
            .unwrap();
    assert_eq!(placed["revision"], 1);

    // The editable file carries its image: nothing is left beside it to go missing.
    let saved: Value = serde_json::from_slice(&fs::read(&f.path).unwrap()).unwrap();
    assert_eq!(saved["embed_assets"], true);
    assert_eq!(saved["embedded_assets"][&name], STANDARD.encode(&png));

    // Only that file is copied somewhere else, and the app's loader reads it whole.
    let elsewhere = f.root.join("copied-elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    let copy = elsewhere.join("drawing.rune-canvas.json");
    fs::copy(&f.path, &copy).unwrap();
    let (doc, _) = crate::persistence::load(&copy).unwrap();
    assert!(doc.embed_assets);
    assert!(
        doc.elements
            .iter()
            .any(|e| e.image.as_ref().is_some_and(|image| image.asset == name))
    );
    assert!(
        crate::assets::missing_in(&doc, &[shared, elsewhere.join("drawing.assets")]).is_empty()
    );
    crate::assets::EMBEDDED_FOLDER.with(|slot| slot.replace(old_cache));
}

#[test]
fn a_legacy_sidecar_job_opens_and_is_embedded_by_its_next_save() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let f = JobFixture::new();
    let shared = f.root.join("legacy-shared-cache");
    let old_cache = crate::assets::EMBEDDED_FOLDER.with(|slot| slot.replace(Some(shared)));
    let png = sample_png(41);
    let name = crate::assets::name_for(&png, "png");
    // The form older builds saved: the image sits beside the file and the file is not embedded.
    let (mut doc, _) = crate::persistence::load(&f.path).unwrap();
    doc.embed_assets = false;
    let mut picture = crate::scene::Element::new("image", 10.0, 10.0);
    picture.id = "legacy-picture".into();
    picture.image = Some(crate::scene::ImageData {
        asset: name.clone(),
        natural: [3.0, 2.0],
        ..Default::default()
    });
    doc.elements.push(picture);
    fs::write(&f.path, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
    let folder = asset_dir(f.path.parent().unwrap());
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join(&name), &png).unwrap();
    assert_eq!(f.accept(0).unwrap()["revision"], 1);
    let before: Value = serde_json::from_slice(&fs::read(&f.path).unwrap()).unwrap();
    assert_ne!(before["embed_assets"], true);

    // It still opens with no conflict, and its first save writes the self-contained form.
    assert_eq!(f.call("get_state", json!({})).unwrap()["revision"], 1);
    assert_eq!(f.shape(1, "after-open").unwrap()["revision"], 2);
    let after: Value = serde_json::from_slice(&fs::read(&f.path).unwrap()).unwrap();
    assert_eq!(after["embed_assets"], true);
    assert_eq!(after["embedded_assets"][&name], STANDARD.encode(&png));
    // The record names the same file, so the next call is not a conflict.
    assert_eq!(f.shape(2, "again").unwrap()["revision"], 3);
    crate::assets::EMBEDDED_FOLDER.with(|slot| slot.replace(old_cache));
}

#[test]
fn an_imported_legacy_sidecar_copy_is_written_embedded() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let base = std::env::temp_dir().join(format!("crtalo-copy-{}", Uuid::new_v4().simple()));
    let import = base.join("imports");
    fs::create_dir_all(&import).unwrap();
    let import = fs::canonicalize(import).unwrap();
    // A drawing in the import folder in the older sidecar form, with its image beside it.
    let png = sample_png(77);
    let name = crate::assets::name_for(&png, "png");
    let source = import.join("plan.rune-canvas.json");
    let mut plan = Document::default();
    plan.meta.title = "Plan".into();
    let mut picture = crate::scene::Element::new("image", 10.0, 10.0);
    picture.id = "pic".into();
    picture.image = Some(crate::scene::ImageData {
        asset: name.clone(),
        natural: [3.0, 2.0],
        ..Default::default()
    });
    plan.elements.push(picture);
    fs::write(&source, serde_json::to_vec_pretty(&plan).unwrap()).unwrap();
    let sidecar = crate::assets::folder_for(&source);
    fs::create_dir(&sidecar).unwrap();
    fs::write(sidecar.join(&name), &png).unwrap();

    let service = Service {
        token: Arc::new(String::new()),
        root: Arc::new(base.join("jobs")),
        active: Arc::new(AtomicUsize::new(0)),
        prompt_lock: Arc::new(Mutex::new(())),
        prompt_client: Arc::new(Mutex::new(None)),
        catalogue_lock: Arc::new(Mutex::new(())),
        drawing_locks: Arc::new(Mutex::new(std::collections::HashMap::new())),
        live: Arc::new(Mutex::new(std::collections::HashMap::new())),
        live_directory: Arc::new(base.join("live")),
        import_root: Some(Arc::new(import)),
        leases: crate::file_lease::Registry::at(base.join("leases")),
        share: None,
        share_handle: None,
    };
    private_dir(&service.root).unwrap();
    let reply = run(
        &service,
        "import_copy",
        json!({"path": source.to_str().unwrap()}),
    )
    .unwrap();
    assert_eq!(reply["images"], 1);
    let copy = PathBuf::from(reply["document_path"].as_str().unwrap());
    let saved: Value = serde_json::from_slice(&fs::read(&copy).unwrap()).unwrap();
    assert_eq!(saved["embed_assets"], true);
    assert_eq!(saved["embedded_assets"][&name], STANDARD.encode(&png));
    // The copy opens by itself: its image is in the file, not in a folder beside it.
    assert_eq!(
        run(&service, "get_state", json!({"id": reply["id"]})).unwrap()["revision"],
        0
    );
    fs::remove_dir_all(&base).unwrap();
}

/// The first visible test base: project folders with a hidden name part are refused.
fn visible_temp() -> PathBuf {
    crate::test_folders::visible_base()
}

/// A service rooted in `root`, with no import folder.
fn plain_service(root: PathBuf) -> Service {
    Service {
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
    }
}

/// Whether any folder under `dir` is a `<name>.assets` sidecar folder.
fn has_assets_folder(dir: &Path) -> bool {
    fs::read_dir(dir).unwrap().any(|entry| {
        let entry = entry.unwrap();
        if !entry.file_type().unwrap().is_dir() {
            return false;
        }
        entry.file_name().to_string_lossy().ends_with(".assets") || has_assets_folder(&entry.path())
    })
}

#[test]
fn a_project_drawing_with_an_image_gets_no_sidecar_folder_and_stays_self_contained() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let base = visible_temp().join(format!("crtalo-project-{}", Uuid::new_v4().simple()));
    let project = base.join("project");
    fs::create_dir_all(&project).unwrap();
    let project = fs::canonicalize(project).unwrap();
    let root = base.join("jobs");
    private_dir(&root).unwrap();
    let service = plain_service(fs::canonicalize(root).unwrap());
    let shared = base.join("shared-cache");
    let old_cache = crate::assets::EMBEDDED_FOLDER.with(|slot| slot.replace(Some(shared)));

    let opened = run(
        &service,
        "canvas_open",
        json!({"title": "Fox", "folder": project.to_str().unwrap()}),
    )
    .unwrap();
    let id = opened["id"].as_str().unwrap().to_string();
    let path = PathBuf::from(opened["document_path"].as_str().unwrap());
    assert!(path.starts_with(&project));
    let png = sample_png(63);
    let name = crate::assets::name_for(&png, "png");
    let placed = run(
            &service,
            "place",
            json!({"id": id, "revision": 0, "image": format!("data:image/png;base64,{}", STANDARD.encode(&png)), "at": [50, 60], "box": 300}),
        )
        .unwrap();
    assert_eq!(placed["revision"], 1);

    // Nothing is made beside the project's drawing, and the file carries its image.
    assert!(
        !has_assets_folder(&project),
        "a project drawing made a sidecar folder"
    );
    let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["embed_assets"], true);
    assert_eq!(saved["embedded_assets"][&name], STANDARD.encode(&png));
    let elsewhere = base.join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    let copy = elsewhere.join("fox.rune-canvas.json");
    fs::copy(&path, &copy).unwrap();
    let (doc, _) = crate::persistence::load(&copy).unwrap();
    assert!(doc.embed_assets);
    assert!(
        doc.elements
            .iter()
            .any(|e| e.image.as_ref().is_some_and(|i| i.asset == name))
    );

    // A following edit succeeds without a conflict, and still leaves no sidecar.
    let edited = run(
            &service,
            "shapes",
            json!({"id": id, "revision": 1, "shapes": [{"id": "after", "kind": "rect", "at": [5, 5], "box": [80, 50]}]}),
        )
        .unwrap();
    assert_eq!(edited["revision"], 2);
    assert!(!has_assets_folder(&project));

    crate::assets::EMBEDDED_FOLDER.with(|slot| slot.replace(old_cache));
    fs::remove_dir_all(&base).unwrap();
}

#[test]
fn a_legacy_project_drawing_keeps_its_sidecar_and_embeds_on_its_next_edit() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let base = visible_temp().join(format!("crtalo-legacy-project-{}", Uuid::new_v4().simple()));
    let project = base.join("project");
    fs::create_dir_all(&project).unwrap();
    let project = fs::canonicalize(project).unwrap();
    let root = base.join("jobs");
    private_dir(&root).unwrap();
    let service = plain_service(fs::canonicalize(root).unwrap());
    let shared = base.join("shared-cache");
    let old_cache = crate::assets::EMBEDDED_FOLDER.with(|slot| slot.replace(Some(shared)));
    let opened = run(
        &service,
        "canvas_open",
        json!({"title": "Owl", "folder": project.to_str().unwrap()}),
    )
    .unwrap();
    let id = opened["id"].as_str().unwrap().to_string();
    let path = PathBuf::from(opened["document_path"].as_str().unwrap());

    // The older form, as already sitting in a project: the image in <name>.assets beside it.
    let png = sample_png(88);
    let name = crate::assets::name_for(&png, "png");
    let mut document = Document::default();
    let mut picture = crate::scene::Element::new("image", 10.0, 10.0);
    picture.id = "legacy-picture".into();
    picture.image = Some(crate::scene::ImageData {
        asset: name.clone(),
        natural: [3.0, 2.0],
        ..Default::default()
    });
    document.elements.push(picture);
    fs::write(&path, serde_json::to_vec_pretty(&document).unwrap()).unwrap();
    let sidecar = crate::assets::folder_for(&path);
    fs::create_dir(&sidecar).unwrap();
    fs::write(sidecar.join(&name), &png).unwrap();
    let digest = checksum(&fs::read(&path).unwrap());
    let adopted = run(
        &service,
        "canvas_open",
        json!({"id": id, "accept_external": true, "revision": 0, "external_digest": digest}),
    )
    .unwrap();
    assert_eq!(adopted["revision"], 1);
    let before: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_ne!(before["embed_assets"], true);

    // It opens with no conflict. Its first edit embeds the image; the sidecar stays as it was.
    assert_eq!(
        run(&service, "get_state", json!({"id": id})).unwrap()["revision"],
        1
    );
    let first = run(
            &service,
            "shapes",
            json!({"id": id, "revision": 1, "shapes": [{"id": "one", "kind": "rect", "at": [5, 5], "box": [80, 50]}]}),
        )
        .unwrap();
    assert_eq!(first["revision"], 2);
    let after: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(after["embed_assets"], true);
    assert_eq!(after["embedded_assets"][&name], STANDARD.encode(&png));
    assert_eq!(fs::read(sidecar.join(&name)).unwrap(), png);

    // The next edit is not a conflict, and the sidecar is still untouched.
    let second = run(
            &service,
            "shapes",
            json!({"id": id, "revision": 2, "shapes": [{"id": "two", "kind": "rect", "at": [5, 80], "box": [80, 50]}]}),
        )
        .unwrap();
    assert_eq!(second["revision"], 3);
    assert_eq!(fs::read(sidecar.join(&name)).unwrap(), png);

    crate::assets::EMBEDDED_FOLDER.with(|slot| slot.replace(old_cache));
    fs::remove_dir_all(&base).unwrap();
}

/// A service whose chat windows register in their own folder, so a test can stand in for one.
/// Returns the service, the window folder and the data root, which the caller removes.
pub(super) fn live_service() -> (Service, PathBuf, PathBuf) {
    let root = std::env::temp_dir().join(format!("crtalo-live-svc-{}", Uuid::new_v4().simple()));
    private_dir(&root).unwrap();
    let root = fs::canonicalize(root).unwrap();
    let windows = root.join("live");
    private_dir(&windows).unwrap();
    let service = Service {
        token: Arc::new(String::new()),
        root: Arc::new(root.clone()),
        active: Arc::new(AtomicUsize::new(0)),
        prompt_lock: Arc::new(Mutex::new(())),
        prompt_client: Arc::new(Mutex::new(None)),
        catalogue_lock: Arc::new(Mutex::new(())),
        drawing_locks: Arc::new(Mutex::new(std::collections::HashMap::new())),
        live: Arc::new(Mutex::new(std::collections::HashMap::new())),
        live_directory: Arc::new(windows.clone()),
        import_root: None,
        leases: crate::file_lease::Registry::at(root.join("leases")),
        share: None,
        share_handle: None,
    };
    (service, windows, root)
}

/// The JSON a tool reply carries in its first text item.
pub(super) fn reply_json(reply: &Value) -> Value {
    serde_json::from_str(reply["content"][0]["text"].as_str().unwrap()).unwrap()
}

#[test]
fn canvas_open_scope_and_wait_are_checked_like_every_other_argument() {
    let (service, _windows, root) = live_service();
    let refused = |args: Value| run(&service, "canvas_open", args).unwrap_err().to_string();
    // Only a live drawing has a scope or a wait.
    assert!(refused(json!({"scope":"whole"})).contains("only used with live:true"));
    assert!(refused(json!({"wait":true})).contains("only used with live:true"));
    // Every problem is reported with its path; an unknown key gets a suggestion.
    let typo = refused(json!({"live":true,"scope":{"regoin":[0,0,10,10]}}));
    assert!(
        typo.contains("scope.regoin") && typo.contains("did you mean"),
        "{typo}"
    );
    let empty = refused(json!({"live":true,"scope":{"region":[0,0,0,10]}}));
    assert!(empty.contains("scope.region"), "{empty}");
    assert!(
        refused(json!({"live":true,"scope":{"region":[0,0,5,5],"scene":"s"}}))
            .contains("exactly one")
    );
    assert!(refused(json!({"live":true,"scope":"everything"})).contains("scope"));
    assert!(refused(json!({"live":true,"scope":{"elements":[]}})).contains("scope.elements"));
    // Valid arguments get as far as the window list: this test has no window.
    let none = refused(json!({"live":true,"scope":{"scene":"s1"},"wait":true}));
    assert!(
        none.contains("No window currently allows drawing"),
        "{none}"
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn canvas_open_passes_scope_and_wait_to_the_window_and_its_refusal_comes_back_unchanged() {
    let (service, windows, root) = live_service();
    let mut bridge = live::LiveBridge::in_directory(windows.clone(), Arc::new(Mutex::new(None)));
    bridge.enable("Fake window").unwrap();
    let refusal = "This window is busy where you asked to draw: the left part is claimed by an AI run. Ask for a region that is free, or wait.";

    let asked = std::thread::spawn({
        let service = service.clone();
        move || {
            tool(
                &service,
                "canvas_open",
                &json!({"live":true,"scope":{"region":[0,0,100,100]},"wait":true}),
            )
            .unwrap()
        }
    });
    match bridge.wait_event(Duration::from_secs(5)) {
        Some(live::LiveEvent::Open {
            scope, wait, reply, ..
        }) => {
            assert_eq!(
                scope,
                Some(live::ChatScope::Region([0.0, 0.0, 100.0, 100.0]))
            );
            assert!(wait);
            reply.send(Err(refusal.into())).unwrap();
        }
        other => panic!("{other:?}"),
    }
    let refused = asked.join().unwrap();
    assert_eq!(refused["isError"], true, "{refused}");
    assert_eq!(reply_json(&refused)["error"], refusal);

    let scene = live::LiveScene {
        document: Document::default(),
        revision: 0,
        selection: vec![],
        pointer: [0.0, 0.0],
        window: [1200.0, 800.0],
        dark: false,
        assets: None,
        claim: Some(live::ClaimInfo {
            holder: "AI run".into(),
            label: "Left".into(),
            rect: Some([0.0, 0.0, 200.0, 200.0]),
        }),
        other_claims: vec![live::ClaimInfo {
            holder: "OpenCode chat".into(),
            label: "Right".into(),
            rect: Some([800.0, 0.0, 100.0, 100.0]),
        }],
    };
    let opened = std::thread::spawn({
        let service = service.clone();
        move || tool(&service, "canvas_open", &json!({"live":true})).unwrap()
    });
    match bridge.wait_event(Duration::from_secs(5)) {
        Some(live::LiveEvent::Open {
            scope, wait, reply, ..
        }) => {
            assert_eq!((scope, wait), (None, false));
            reply.send(Ok(scene)).unwrap();
        }
        other => panic!("{other:?}"),
    }
    let opened = opened.join().unwrap();
    assert!(opened.get("isError").is_none(), "{opened}");
    let id = reply_json(&opened)["id"].as_str().unwrap().to_owned();

    // get_state on the live drawing reports the claim and the others, served by the window.
    let state = std::thread::spawn({
        let service = service.clone();
        move || tool(&service, "get_state", &json!({"id":id})).unwrap()
    })
    .join()
    .unwrap();
    let state = reply_json(&state);
    assert_eq!(state["claim"]["label"], "Left");
    assert_eq!(state["other_claims"][0]["label"], "Right");
    assert!(state["you_may"].as_str().unwrap().contains("region"));

    bridge.disable();
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_chat_reaches_the_window_labelled_by_the_agent_that_opened_it() {
    let (service, windows, root) = live_service();
    let mut bridge = live::LiveBridge::in_directory(windows, Arc::new(Mutex::new(None)));
    bridge.enable("Fake window").unwrap();
    let asked = std::thread::spawn({
        let service = service.clone();
        move || {
            tool_as(
                &service,
                "script",
                &json!({"code": "return crtalo.open({title: 'Live', live: true})"}),
                &crate::agents::holder_label(Some("claude-code"), None),
            )
        }
    });
    match bridge.wait_event(Duration::from_secs(5)) {
        Some(live::LiveEvent::Open { client, reply, .. }) => {
            assert_eq!(client, "Claude Code chat");
            reply.send(Err("refused for this test".into())).unwrap();
        }
        other => panic!("{other:?}"),
    }
    let refused = asked.join().unwrap();
    assert_eq!(refused["isError"], true, "{refused}");
    bridge.disable();
    let _ = fs::remove_dir_all(root);
}

#[test]
fn two_live_chats_in_one_window_get_separate_ids_that_route_to_their_own_drawings() {
    let (service, windows, root) = live_service();
    let mut bridge = live::LiveBridge::in_directory(windows, Arc::new(Mutex::new(None)));
    bridge.enable("Fake window").unwrap();
    let mut ids = Vec::new();
    for label in ["Left", "Right"] {
        let asked = std::thread::spawn({
            let service = service.clone();
            move || tool(&service, "canvas_open", &json!({"live":true})).unwrap()
        });
        match bridge.wait_event(Duration::from_secs(5)) {
            Some(live::LiveEvent::Open { reply, .. }) => {
                reply
                    .send(Ok(live::LiveScene {
                        document: Document::default(),
                        revision: 0,
                        selection: vec![],
                        pointer: [0.0, 0.0],
                        window: [1200.0, 800.0],
                        dark: false,
                        assets: None,
                        claim: Some(live::ClaimInfo {
                            holder: "OpenCode chat".into(),
                            label: label.into(),
                            rect: Some([0.0, 0.0, 100.0, 100.0]),
                        }),
                        other_claims: vec![],
                    }))
                    .unwrap();
            }
            other => panic!("{other:?}"),
        }
        let opened = asked.join().unwrap();
        assert!(opened.get("isError").is_none(), "{opened}");
        ids.push(reply_json(&opened)["id"].as_str().unwrap().to_owned());
    }
    assert_ne!(ids[0], ids[1]);
    assert_eq!(bridge.drawings(), 2);
    for (id, label) in ids.iter().zip(["Left", "Right"]) {
        let state = std::thread::spawn({
            let service = service.clone();
            let id = id.clone();
            move || tool(&service, "get_state", &json!({"id": id})).unwrap()
        })
        .join()
        .unwrap();
        assert_eq!(reply_json(&state)["claim"]["label"], label);
    }
    bridge.disable();
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_live_drawings_script_call_delegates_to_the_window_and_preview_stays_headless_only() {
    // The window-side gate is process-wide in tests; hold the scoped lock so no other
    // scoped test flips it underneath this bridge.
    let _guard = crate::canvas_api::scoped_script::test_lock();
    crate::canvas_api::scoped_script::force_scoped_on(Some(true));
    let (service, windows, root) = live_service();
    let mut bridge = live::LiveBridge::in_directory(windows, Arc::new(Mutex::new(None)));
    bridge.enable("Fake window").unwrap();
    let asked = std::thread::spawn({
        let service = service.clone();
        move || tool(&service, "canvas_open", &json!({"live":true})).unwrap()
    });
    match bridge.wait_event(Duration::from_secs(5)) {
        Some(live::LiveEvent::Open { reply, .. }) => {
            reply
                .send(Ok(live::LiveScene {
                    document: Document::default(),
                    revision: 0,
                    selection: vec![],
                    pointer: [0.0, 0.0],
                    window: [1200.0, 800.0],
                    dark: false,
                    assets: None,
                    claim: None,
                    other_claims: vec![],
                }))
                .unwrap();
        }
        other => panic!("{other:?}"),
    }
    let opened = asked.join().unwrap();
    assert!(opened.get("isError").is_none(), "{opened}");
    let id = reply_json(&opened)["id"].as_str().unwrap().to_owned();
    script::force_enabled(Some(true));
    let script = |args: Value| {
        let mut args = args;
        args["id"] = json!(id);
        run(&service, "script", args)
    };
    // preview:true and apply_preview are refused at this gate and never delegated:
    // a dry run must not quietly become a real run in the window.
    let previewed = script(
        json!({"revision":0,"preview":true,"code":"canvas.shapes({shapes:[{id:'s1',kind:'rect',at:[10,10],box:[40,30]}]})"}),
    );
    assert!(
        previewed
            .as_ref()
            .unwrap_err()
            .to_string()
            .contains("preview:true is not supported for a drawing open in a window"),
        "{previewed:?}"
    );
    let applied = script(json!({"revision":0,"apply_preview":"tok"}));
    assert!(
        applied
            .as_ref()
            .unwrap_err()
            .to_string()
            .contains("apply_preview works on headless drawings"),
        "{applied:?}"
    );
    // A normal call delegates over the real bridge: the window runs it scoped, the
    // shape is staged in its draft and the job memory round-trips.
    let ran = script(json!({"revision":0,"code":"canvas.shapes({shapes:[{id:'s1',kind:'rect',at:[10,10],box:[40,30]}]}); memory.set('k','v'); return canvas.ids()"})).unwrap();
    assert_eq!(ran["value"], json!(["s1"]), "{ran}");
    assert_eq!(ran["scoped"], true, "{ran}");
    // preview:false is an ordinary call (the flag is stripped before delegating).
    let plain = script(json!({"preview":false,"code":"return memory.get('k')"})).unwrap();
    assert_eq!(plain["value"], json!("v"), "{plain}");
    // With agent scripting explicitly off in the window process the same headless
    // call is refused at the window gate and the draft (and its job memory)
    // survives untouched.
    crate::canvas_api::scoped_script::force_scoped_on(Some(false));
    let refused = script(json!({"code":"memory.set('k','x'); return 1"}));
    assert!(
        refused
            .as_ref()
            .unwrap_err()
            .to_string()
            .contains("turned off for agents"),
        "{refused:?}"
    );
    crate::canvas_api::scoped_script::force_scoped_on(Some(true));
    let still = script(json!({"code":"return [memory.get('k'), canvas.ids()]"})).unwrap();
    assert_eq!(still["value"], json!(["v", ["s1"]]), "{still}");
    script::force_enabled(None);
    crate::canvas_api::scoped_script::force_scoped_on(None);
    bridge.disable();
    let _ = fs::remove_dir_all(root);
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

fn editor_save(path: &Path, document: Document, original: Vec<u8>) -> Result<(), String> {
    let wake = Arc::new(Mutex::new(None));
    let worker = crate::persistence::Persistence::start(path.to_path_buf(), Some(original), wake);
    worker.save(document, 1);
    worker.flush()
}

#[test]
fn editor_save_cannot_be_overwritten_by_reads_open_edits_or_recovery() {
    let f = JobFixture::new();
    assert_eq!(f.shape(0, "headless").unwrap()["revision"], 1);
    let before_record = fs::read(f.record()).unwrap();
    let (mut editor, original) = crate::persistence::load(&f.path).unwrap();
    let mut shape = crate::scene::Element::new("rect", 20.0, 30.0);
    shape.id = "editor-change".into();
    editor.elements.push(shape);
    editor_save(&f.path, editor, original.unwrap()).unwrap();
    let edited = fs::read(&f.path).unwrap();

    for (name, args) in [
        ("get_state", json!({})),
        ("canvas_open", json!({})),
        ("finish", json!({})),
        (
            "shapes",
            json!({"revision":1,"shapes":[{"kind":"rect","at":[0,0],"box":[50,50]}]}),
        ),
        ("export", json!({"format":"svg"})),
    ] {
        let error = f.call(name, args).unwrap_err();
        assert!(
            error.to_string().contains("Drawing conflict"),
            "{name}: {error}"
        );
        assert_eq!(
            fs::read(&f.path).unwrap(),
            edited,
            "{name} overwrote the editor"
        );
        assert_eq!(fs::read(f.record()).unwrap(), before_record);
    }
    let listed = run(&f.service, "list", json!({"query":"Original"})).unwrap();
    assert_eq!(listed["drawings"][0]["status"], "conflict");
    assert!(f.accept(0).is_err());
    assert_eq!(fs::read(&f.path).unwrap(), edited);
    let accepted = f.accept(1).unwrap();
    assert_eq!(accepted["revision"], 2);
    assert_eq!(
        fs::read(accepted["previous_record_backup"].as_str().unwrap()).unwrap(),
        before_record
    );
    let previous: Document = serde_json::from_slice(
        &fs::read(accepted["previous_document_backup"].as_str().unwrap()).unwrap(),
    )
    .unwrap();
    assert!(previous.elements.iter().any(|e| e.id == "headless"));
    assert!(!previous.elements.iter().any(|e| e.id == "editor-change"));
    assert_eq!(
        fs::read(&f.path).unwrap(),
        edited,
        "recovery must not rewrite the editor file"
    );
    assert!(
        f.call("get_state", json!({}))
            .unwrap()
            .to_string()
            .contains("editor-change")
    );
    assert!(f.shape(1, "stale").is_err());
    assert_eq!(f.shape(2, "after-recovery").unwrap()["revision"], 3);
    let (doc, _) = crate::persistence::load(&f.path).unwrap();
    for id in ["headless", "editor-change", "after-recovery"] {
        assert!(doc.elements.iter().any(|e| e.id == id), "{id} was lost");
    }
}

#[test]
fn inspect_is_routed_by_the_service_and_finish_revalidates_it() {
    let f = JobFixture::new();
    let made = f
        .call(
            "shapes",
            json!({"revision": 0, "shapes": [{"id": "tiny", "kind": "rect", "at": [40, 40], "box": [160, 30], "label": "Quarterly results", "font_size": 40}]}),
        )
        .unwrap();
    assert_eq!(made["revision"], 1, "{made}");
    // The tool routes through the service's internal route (what canvas.<tool> and crtalo.<fn> reach)
    // and reads the saved drawing, without needing a revision.
    let report = f.call("inspect", json!({})).unwrap();
    let clipped = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|finding| finding["code"] == "text_clipped")
        .expect("clipped text finding through the service");
    assert_eq!(clipped["severity"], "blocking", "{clipped}");
    assert_eq!(clipped["ids"], json!(["tiny"]), "{clipped}");
    let paged = f.call("inspect", json!({"limit": 1, "offset": 0})).unwrap();
    assert_eq!(paged["returned"], 1, "{paged}");
    assert!(paged["summary"]["total"].as_u64().unwrap() >= 1, "{paged}");
    // Finish revalidates the actual document and refuses around the finding
    // until it is fixed or explicitly accepted.
    let refused = f.call("finish", json!({})).unwrap();
    assert_eq!(refused["finished"], false, "{refused}");
    assert!(
        refused["warnings"].to_string().contains("text_clipped"),
        "{refused}"
    );
    let kept = f
        .call("finish", json!({"accept": ["text_clipped"]}))
        .unwrap();
    assert_eq!(kept["finished"], true, "{kept}");
}

#[test]
fn reads_do_not_rewrite_either_drawing_or_revision_record() {
    let f = JobFixture::new();
    f.shape(0, "box").unwrap();
    assert!(
        fs::read_dir(f.path.parent().unwrap())
            .unwrap()
            .filter_map(Result::ok)
            .all(|entry| !entry
                .file_name()
                .to_string_lossy()
                .starts_with("drawing-before-save-"))
    );
    let file = fs::read(&f.path).unwrap();
    let record = fs::read(f.record()).unwrap();
    for name in ["get_state", "finish", "canvas_open"] {
        f.call(name, json!({})).unwrap();
        assert_eq!(fs::read(&f.path).unwrap(), file);
        assert_eq!(fs::read(f.record()).unwrap(), record);
    }
}

#[test]
fn external_approval_is_bound_to_the_reviewed_exact_file() {
    let f = JobFixture::new();
    f.shape(0, "first").unwrap();
    let record = fs::read(f.record()).unwrap();
    let (mut outside, _) = crate::persistence::load(&f.path).unwrap();
    outside.meta.title = "Reviewed A".into();
    crate::persistence::write_private(&f.path, &outside).unwrap();
    let a = fs::read(&f.path).unwrap();
    let conflict_a = f.call("get_state", json!({})).unwrap_err();
    assert_eq!(conflict_a["recorded_revision"], 1);
    assert_eq!(conflict_a["external_digest"], checksum(&a));
    outside.meta.title = "Changed B".into();
    crate::persistence::write_private(&f.path, &outside).unwrap();
    let b = fs::read(&f.path).unwrap();
    let refused = f.call("canvas_open", json!({"accept_external":true,"revision":1,"external_digest":conflict_a["external_digest"]})).unwrap_err();
    assert_eq!(refused["external_digest"], checksum(&b));
    assert!(refused.to_string().contains("fresh owner approval"));
    assert_eq!(fs::read(&f.path).unwrap(), b);
    assert_eq!(fs::read(f.record()).unwrap(), record);
    assert!(
        f.call("canvas_open", json!({"accept_external":true,"revision":1}))
            .is_err(),
        "digest is mandatory"
    );
    let accepted = f.call("canvas_open", json!({"accept_external":true,"revision":1,"external_digest":refused["external_digest"]})).unwrap();
    assert_eq!(accepted["revision"], 2);
    assert_eq!(fs::read(&f.path).unwrap(), b);
}

#[test]
fn embedded_pixels_survive_cache_loss_export_edits_and_cross_cache_recovery() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use std::io::Cursor;
    let f = JobFixture::new();
    let cache_a = f.root.join("editor-cache-a");
    let cache_b = f.root.join("editor-cache-b");
    let old_cache = crate::assets::EMBEDDED_FOLDER.with(|slot| slot.replace(Some(cache_a)));
    let picture = image::RgbaImage::from_pixel(2, 2, image::Rgba([241, 53, 19, 255]));
    let mut encoded = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(picture)
        .write_to(&mut encoded, image::ImageFormat::Png)
        .unwrap();
    let png = encoded.into_inner();
    let name = crate::assets::name_for(&png, "png");
    let (mut document, _) = crate::persistence::load(&f.path).unwrap();
    document.embed_assets = true;
    document.version = crate::scene::EMBEDDED_VERSION;
    let mut image = crate::scene::Element::new("image", 10.0, 10.0);
    image.id = "red-picture".into();
    image.w = 40.0;
    image.h = 40.0;
    image.image = Some(crate::scene::ImageData {
        asset: name.clone(),
        natural: [2.0, 2.0],
        ..Default::default()
    });
    document.elements.push(image);
    document
        .embedded_assets
        .insert(name.clone(), STANDARD.encode(&png));
    fs::write(&f.path, serde_json::to_vec_pretty(&document).unwrap()).unwrap();
    assert_eq!(f.accept(0).unwrap()["revision"], 1);
    let dir = f.path.parent().unwrap();
    fs::remove_dir_all(embedded_cache(dir)).unwrap();
    crate::assets::EMBEDDED_FOLDER.with(|slot| {
        slot.replace(Some(cache_b));
    });
    let before = fs::read(&f.path).unwrap();
    f.call("get_state", json!({})).unwrap();
    assert_eq!(fs::read(&f.path).unwrap(), before);
    assert_eq!(fs::read(embedded_cache(dir).join(&name)).unwrap(), png);
    // The load an export performs must restore the image after the cache is pruned too.
    fs::remove_dir_all(embedded_cache(dir)).unwrap();
    let (draft, _, _, _) = load(&f.service, &f.id).unwrap();
    assert_eq!(fs::read(embedded_cache(dir).join(&name)).unwrap(), png);
    let host = ServiceHost {
        local: render::LocalHost::new(dir.to_path_buf(), asset_dir(dir), &draft.assets),
        dir: dir.to_path_buf(),
        exports: dir.to_path_buf(),
        location: None,
        crop: "drawing".into(),
        scope: "everything".into(),
        only: Vec::new(),
    };
    let folders = host.image_folders();
    assert!(folders.contains(&embedded_cache(dir)));
    let svg = crate::export::svg(
        &draft.document,
        &crate::export::Options {
            viewport: &draft.document.viewport,
            size: [400.0, 300.0],
            dark: false,
            paper: None,
            only: None,
            assets: &folders,
            mine: None,
        },
    );
    let encoded_image = svg
        .split("data:image/png;base64,")
        .nth(1)
        .expect("SVG embeds image")
        .split(['\'', '"'])
        .next()
        .unwrap();
    let pixel = image::load_from_memory(&STANDARD.decode(encoded_image).unwrap())
        .unwrap()
        .to_rgba8();
    assert_eq!(pixel.get_pixel(0, 0).0, [241, 53, 19, 255]);
    assert_eq!(f.shape(1, "unrelated").unwrap()["revision"], 2);
    let current: Document = serde_json::from_slice(&fs::read(&f.path).unwrap()).unwrap();
    assert_eq!(
        STANDARD.decode(&current.embedded_assets[&name]).unwrap(),
        png
    );

    // A cooperating editor with a different cache removes the picture after the headless save.
    // The prior baseline must remain recoverable without either cache or a sibling asset file.
    fs::remove_dir_all(embedded_cache(dir)).unwrap();
    let mut external = current;
    external.elements.retain(|e| e.id != "red-picture");
    external.embedded_assets.clear();
    fs::write(&f.path, serde_json::to_vec_pretty(&external).unwrap()).unwrap();
    let conflict = f.call("get_state", json!({})).unwrap_err();
    let accepted = f.call("canvas_open", json!({"accept_external":true,"revision":2,"external_digest":conflict["external_digest"]})).unwrap();
    let prior: Document = serde_json::from_slice(
        &fs::read(accepted["previous_document_backup"].as_str().unwrap()).unwrap(),
    )
    .unwrap();
    assert_eq!(STANDARD.decode(&prior.embedded_assets[&name]).unwrap(), png);
    assert!(prior.elements.iter().any(|e| e.id == "red-picture"));
    crate::assets::EMBEDDED_FOLDER.with(|slot| {
        slot.replace(old_cache);
    });
}

fn slide_settings(f: &JobFixture, revision: u64) -> Value {
    f.call(
        "scenes",
        json!({"revision": revision, "set": [
                {"at": [0, 0], "box": [300, 200], "show_for": 4.0},
                {"at": [400, 0], "box": [300, 200], "transition": "cut", "order": 2},
            ], "slides": {"auto_advance": true}}),
    )
    .expect("slide settings are accepted")
}

#[test]
fn scene_slide_settings_do_not_make_the_next_calls_report_a_conflict() {
    let f = JobFixture::new();
    let shaped = f.shape(0, "box").unwrap();
    let placed = slide_settings(&f, shaped["revision"].as_u64().unwrap());
    let revision = placed["revision"].as_u64().unwrap();
    let state = f.call("get_state", json!({})).unwrap();
    assert_eq!(state["revision"], revision);
    let next = f.shape(revision, "after slides").unwrap();
    assert_eq!(next["revision"], revision + 1);
    // The record written now names the tag, so it agrees with the file it describes.
    let record: Value = serde_json::from_slice(&fs::read(f.record()).unwrap()).unwrap();
    assert_eq!(record["document"]["requires"], json!(["scene-slides"]));
}

#[test]
fn a_drawing_recorded_before_the_slide_tag_was_stored_loads_again() {
    let f = JobFixture::new();
    let shaped = f.shape(0, "box").unwrap();
    let placed = slide_settings(&f, shaped["revision"].as_u64().unwrap());
    let revision = placed["revision"].as_u64().unwrap();
    // Reproduce the broken state: the editable file and baseline carry the tag, but the
    // revision record was written without it.
    let mut record: Value = serde_json::from_slice(&fs::read(f.record()).unwrap()).unwrap();
    record["document"]["requires"] = json!([]);
    fs::write(f.record(), serde_json::to_vec_pretty(&record).unwrap()).unwrap();
    let file: Value = serde_json::from_slice(&fs::read(&f.path).unwrap()).unwrap();
    assert_eq!(file["requires"], json!(["scene-slides"]));
    let state = f
        .call("get_state", json!({}))
        .expect("a drawing recorded without the tag loads again");
    assert_eq!(state["revision"], revision);
    assert!(f.shape(revision, "after recovery").is_ok());
    // Owner-approved recovery of the same drawing also reads its baseline.
    let accepted = f.accept(revision + 1).expect("recovery reads the baseline");
    assert_eq!(accepted["revision"], revision + 2);
}

#[test]
fn a_genuine_edit_to_a_drawing_with_slide_settings_still_conflicts() {
    let f = JobFixture::new();
    let shaped = f.shape(0, "box").unwrap();
    slide_settings(&f, shaped["revision"].as_u64().unwrap());
    let record = fs::read(f.record()).unwrap();
    let (mut outside, _) = crate::persistence::load(&f.path).unwrap();
    assert!(outside.requires.contains("scene-slides"));
    outside.meta.title = "Edited outside Crtalo".into();
    crate::persistence::write_private(&f.path, &outside).unwrap();
    let edited = fs::read(&f.path).unwrap();
    let conflict = f.call("get_state", json!({})).unwrap_err();
    assert!(
        conflict
            .to_string()
            .contains("Drawing conflict at recorded revision 2"),
        "{conflict}"
    );
    assert_eq!(conflict["external_digest"], checksum(&edited));
    assert_eq!(fs::read(&f.path).unwrap(), edited);
    assert_eq!(fs::read(f.record()).unwrap(), record);
}

#[test]
fn recordless_interrupted_save_requires_explicit_digest_bound_recovery() {
    let f = JobFixture::new();
    fs::remove_file(f.record()).unwrap();
    let original = fs::read(&f.path).unwrap();
    let backup = preserve_before_save(&f.path, f.path.parent().unwrap(), &original).unwrap();
    let mut document: Document = serde_json::from_slice(&original).unwrap();
    document.meta.title = "after interrupted first edit".into();
    crate::persistence::write_private(&f.path, &document).unwrap();
    let current = fs::read(&f.path).unwrap();
    let conflict = f.call("get_state", json!({})).unwrap_err();
    assert!(
        conflict
            .to_string()
            .contains("recordless legacy save was interrupted")
    );
    assert_eq!(conflict["external_digest"], checksum(&current));
    assert_eq!(fs::read(&backup).unwrap(), original);
    assert!(!f.record().exists());
    assert!(
        f.shape(
            conflict["recorded_revision"].as_u64().unwrap(),
            "unapproved"
        )
        .is_err()
    );
    let accepted = f.call("canvas_open", json!({"accept_external":true,"revision":conflict["recorded_revision"],"external_digest":conflict["external_digest"]})).unwrap();
    assert_eq!(fs::read(&f.path).unwrap(), current);
    assert_eq!(fs::read(&backup).unwrap(), original);
    assert!(
        accepted["interrupted_backups"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v.as_str() == backup.to_str())
    );
    assert_eq!(
        f.call("get_state", json!({})).unwrap()["revision"],
        accepted["revision"]
    );
}

#[cfg(unix)]
#[test]
fn editable_file_symlink_and_fifo_are_refused_without_following_or_blocking() {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::symlink;
    let mut f = JobFixture::new();
    f.service.token = Arc::new("unit-token".into());
    let original = fs::read(&f.path).unwrap();
    let outside = f.root.join("outside.rune-canvas.json");
    let mut secret = Document::default();
    secret.meta.title = "OUTSIDE_SECRET_NEVER_RETURN".into();
    fs::write(&outside, serde_json::to_vec(&secret).unwrap()).unwrap();
    fs::remove_file(&f.path).unwrap();
    symlink(&outside, &f.path).unwrap();
    for (name, args) in [
        ("get_state", json!({})),
        ("canvas_open", json!({})),
        ("export", json!({"format":"svg"})),
        ("open_in_editor", json!({})),
        (
            "canvas_open",
            json!({"accept_external":true,"revision":0,"external_digest":"0".repeat(64)}),
        ),
    ] {
        let error = f.call(name, args).unwrap_err();
        assert!(!error.to_string().contains("OUTSIDE_SECRET_NEVER_RETURN"));
    }
    let http = || {
        let mut headers = axum::http::HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            "Bearer unit-token".parse().unwrap(),
        );
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime
            .block_on(super::super::get_file(
                axum::extract::State(f.service.clone()),
                headers,
                axum::extract::Path((f.id.clone(), "drawing.rune-canvas.json".to_string())),
            ))
            .status()
    };
    assert_eq!(http(), axum::http::StatusCode::NOT_FOUND);
    assert_eq!(
        fs::read(&outside).unwrap(),
        serde_json::to_vec(&secret).unwrap()
    );
    fs::remove_file(&f.path).unwrap();
    let name = CString::new(f.path.as_os_str().as_bytes()).unwrap();
    // SAFETY: name is a valid, NUL-terminated path in this test's private directory.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let (tx, rx) = std::sync::mpsc::channel();
    let service = f.service.clone();
    let id = f.id.clone();
    std::thread::spawn(move || {
        let _ = tx.send(run(&service, "get_state", json!({"id":id})));
    });
    assert!(
        rx.recv_timeout(Duration::from_secs(2))
            .expect("FIFO blocked the canvas mutex")
            .is_err()
    );
    assert_eq!(http(), axum::http::StatusCode::NOT_FOUND);
    fs::remove_file(&f.path).unwrap();
    fs::write(&f.path, original).unwrap();
}

#[test]
fn invalid_missing_and_interrupted_files_are_preserved_and_cannot_be_adopted() {
    let f = JobFixture::new();
    f.shape(0, "first").unwrap();
    let old_record = fs::read(f.record()).unwrap();
    // Simulates a crash after the first rename: the new drawing exists, the old record does not match.
    let (mut doc, _) = crate::persistence::load(&f.path).unwrap();
    doc.meta.title = "Interrupted save".into();
    crate::persistence::write_private(&f.path, &doc).unwrap();
    let interrupted = fs::read(&f.path).unwrap();
    assert!(f.call("canvas_open", json!({})).is_err());
    assert_eq!(fs::read(&f.path).unwrap(), interrupted);
    assert_eq!(fs::read(f.record()).unwrap(), old_record);

    fs::write(&f.path, b"{invalid").unwrap();
    assert!(f.call("get_state", json!({})).is_err());
    assert!(f.accept(1).is_err());
    assert_eq!(fs::read(&f.path).unwrap(), b"{invalid");
    assert_eq!(fs::read(f.record()).unwrap(), old_record);
    fs::remove_file(&f.path).unwrap();
    assert!(f.call("get_state", json!({})).is_err());
    assert!(
        f.call(
            "canvas_open",
            json!({"accept_external":true,"revision":1,"external_digest":"0".repeat(64)})
        )
        .is_err()
    );
    assert!(!f.path.exists());
    assert_eq!(fs::read(f.record()).unwrap(), old_record);
}

#[test]
fn invalid_revision_record_never_falls_back_to_replacing_the_file() {
    let f = JobFixture::new();
    f.shape(0, "first").unwrap();
    let drawing = fs::read(&f.path).unwrap();
    fs::write(f.record(), b"{broken record").unwrap();
    for (name, args) in [
        ("get_state", json!({})),
        ("canvas_open", json!({})),
        (
            "canvas_open",
            json!({"accept_external":true,"revision":1,"external_digest":checksum(&drawing)}),
        ),
        (
            "shapes",
            json!({"revision":1,"shapes":[{"kind":"rect","at":[0,0],"box":[50,50]}]}),
        ),
    ] {
        assert!(f.call(name, args).is_err());
        assert_eq!(fs::read(&f.path).unwrap(), drawing);
        assert_eq!(fs::read(f.record()).unwrap(), b"{broken record");
    }
}

#[test]
fn interrupted_record_write_preserves_the_exact_file_and_embedded_assets() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let f = JobFixture::new();
    let image = format!("interrupted-image-{}", Uuid::new_v4());
    let name = crate::assets::name_for(image.as_bytes(), "png");
    let mut document = Document {
        embed_assets: true,
        ..Document::default()
    };
    let mut picture = crate::scene::Element::new("image", 10.0, 10.0);
    picture.id = "prior-picture".into();
    picture.image = Some(crate::scene::ImageData {
        asset: name.clone(),
        natural: [2.0, 2.0],
        ..Default::default()
    });
    document.elements.push(picture);
    let mut artifact = document.clone();
    artifact.version = crate::scene::EMBEDDED_VERSION;
    artifact
        .embedded_assets
        .insert(name.clone(), STANDARD.encode(image));
    let original = serde_json::to_vec_pretty(&artifact).unwrap();
    fs::write(&f.path, &original).unwrap();
    let mut stored = read_stored(f.path.parent().unwrap()).unwrap().unwrap();
    stored.document = document;
    stored.revision = 7;
    stored.artifact_sha256 = Some(checksum(&original));
    stored.baseline_sha256 = None;
    let old_record = serde_json::to_vec(&stored).unwrap();
    fs::write(f.record(), &old_record).unwrap();
    let (mut draft, _, dir, before) = load(&f.service, &f.id).unwrap();
    draft.document_mut().elements.clear();
    draft.revision = 8;
    // Make the second rename fail after the new editable file is written.
    let prior_record = dir.join("prior-record.json");
    fs::rename(f.record(), &prior_record).unwrap();
    fs::create_dir(f.record()).unwrap();
    let error = save(&draft, &dir, Some(&before)).unwrap_err();
    assert!(error.contains("previous file"), "{error}");
    assert_eq!(fs::read(prior_record).unwrap(), old_record);
    let backups: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("drawing-before-save-")
        })
        .collect();
    assert_eq!(backups.len(), 1);
    let backup = fs::read(backups[0].path()).unwrap();
    assert_eq!(backup, original);
    let restored: Document = serde_json::from_slice(&backup).unwrap();
    assert!(restored.embedded_assets.contains_key(&name));
    assert_ne!(fs::read(&f.path).unwrap(), original);
}

#[test]
fn every_advertised_headless_tool_is_routed_and_lists_each_field_once() {
    let f = JobFixture::new();
    // Every registered tool's schema (the catalogue): the one-tool MCP list would test only `script`.
    for advertised in crate::canvas_api::registry::catalogue(crate::canvas_api::Profile::Headless) {
        let name = advertised["name"].as_str().unwrap();
        let none = Vec::new();
        let required = advertised["inputSchema"]["required"]
            .as_array()
            .unwrap_or(&none);
        for (index, field) in required.iter().enumerate() {
            assert!(
                !required[..index].contains(field),
                "{name} lists {field} twice"
            );
        }
        // These are served by the service itself or by the editor's own list, not by tool().
        if matches!(
            name,
            "canvas_open"
                | "import_copy"
                | "export"
                | "wait"
                | "list"
                | "stamps"
                | "open_in_editor"
                | "create_drawing"
                | "get_drawing"
        ) {
            continue;
        }
        // An empty call reaches the drawing dispatch and fails on the missing id; it is not "Unknown".
        assert!(
            tool(&f.service, name, &json!({})).is_some(),
            "{name} is advertised but not routed"
        );
    }
}

#[test]
fn a_fresh_window_lease_refuses_writes_and_a_stale_one_does_not() {
    use crate::file_lease::Holder;
    let f = JobFixture::new();
    let shape =
        json!({"revision":0,"shapes":[{"id":"box","kind":"rect","at":[5,5],"box":[80,50]}]});
    // A window in another live process (pid 1), refreshed just now.
    f.service
        .leases
        .plant(&f.path, Holder::Window, 1, "Plan", 0);
    let refused = f.call("shapes", shape.clone()).unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("open in a Crtalo window (Plan)"),
        "{refused}"
    );
    assert!(f.call("get_state", json!({})).is_ok(), "reads keep working");
    // Nothing was written by the refused call.
    let (doc, _) = crate::persistence::load(&f.path).unwrap();
    assert!(doc.elements.is_empty());

    // Once the window's record is stale, the write goes through and this service records itself.
    f.service
        .leases
        .plant(&f.path, Holder::Window, 1, "Plan", 60);
    let written = f.call("shapes", shape).unwrap();
    assert_eq!(written["revision"], 1);
    assert_eq!(
        f.service.leases.current(&f.path).unwrap().holder,
        Holder::Headless
    );
}

#[test]
fn headless_routes_edit_content_and_timeline_edit_by_element_id() {
    let f = JobFixture::new();
    let placed = f
        .call(
            "place",
            json!({"revision":0,"markdown":"# Notes","at":[40,40],"element_id":"notes"}),
        )
        .unwrap();
    let card = f
        .call(
            "edit_content",
            json!({"revision":placed["revision"],"edits":[{"id":"notes","markdown":"# Changed"}]}),
        )
        .unwrap();
    assert_eq!(card["revision"], placed["revision"].as_u64().unwrap() + 1);

    let placed = f
            .call(
                "place",
                json!({"revision":card["revision"],"timeline":"timeline\nlane home Home\nlane work Work\ntrack ana #e03131 Ana\n1990 start ana home Born\n","at":[40,200],"element_id":"tl1"}),
            )
            .unwrap();
    let edited = f
            .call(
                "timeline_edit",
                json!({"revision":placed["revision"],"element_id":"tl1","ops":[{"op":"add_lane","id":"club","label":"Club"}]}),
            )
            .unwrap();
    assert_eq!(edited["revision"], placed["revision"].as_u64().unwrap() + 1);
    let (doc, _) = crate::persistence::load(&f.path).unwrap();
    let timeline = doc.elements.iter().find(|e| e.id == "tl1").unwrap();
    let source = &timeline.timeline.as_ref().unwrap().text;
    assert!(source.contains("lane club Club"), "{source}");
    // Without element_id there is no timeline to edit, so the call fails and changes nothing.
    let before = fs::read(&f.path).unwrap();
    assert!(
        f.call(
            "timeline_edit",
            json!({"revision":edited["revision"],"ops":[{"op":"add_lane","id":"x","label":"X"}]}),
        )
        .is_err()
    );
    assert_eq!(fs::read(&f.path).unwrap(), before);
}

#[test]
fn headless_routes_chart_edit_by_element_id() {
    let f = JobFixture::new();
    let placed = f
            .call(
                "place",
                json!({"revision":0,"chart":"chart bar\ntitle Sales\ndata\nQuarter,Sales\nQ1,120\nQ2,135\n","at":[40,40],"element_id":"c1"}),
            )
            .unwrap();
    let edited = f
            .call(
                "chart_edit",
                json!({"revision":placed["revision"],"element_id":"c1","ops":[{"op":"set_type","type":"line"}]}),
            )
            .unwrap();
    assert_eq!(edited["revision"], placed["revision"].as_u64().unwrap() + 1);
    let (doc, _) = crate::persistence::load(&f.path).unwrap();
    let chart = doc.elements.iter().find(|e| e.id == "c1").unwrap();
    let source = &chart.chart.as_ref().unwrap().text;
    assert!(source.starts_with("chart line"), "{source}");
    // Without element_id there is no chart to edit, so the call fails and changes nothing.
    let before = fs::read(&f.path).unwrap();
    assert!(
        f.call(
            "chart_edit",
            json!({"revision":edited["revision"],"ops":[{"op":"set_type","type":"pie"}]}),
        )
        .is_err()
    );
    assert_eq!(fs::read(&f.path).unwrap(), before);
}

#[test]
fn headless_routes_fill_by_element_id() {
    // The headless `id` is the drawing (the fixture inserts it), so the new colour
    // area is named by `element_id`, exactly as chart_edit and timeline_edit are.
    let f = JobFixture::new();
    let filled = f
        .call(
            "fill",
            json!({"revision":0,"element_id":"wash","region":"M0 0 L100 0 L100 100 Z","color":"#ff0000"}),
        )
        .unwrap();
    assert_eq!(filled["revision"], 1);
    assert!(filled["elements"]["wash"].is_array(), "{filled}");
    let (doc, _) = crate::persistence::load(&f.path).unwrap();
    let wash = doc.elements.iter().find(|e| e.id == "wash").unwrap();
    assert_eq!(wash.style.fill, "#ff0000");
    // Nested fill items keep their own ids below the top level, untouched by routing.
    let filled = f
        .call(
            "fill",
            json!({"revision":1,"fills":[{"id":"nested","region":"M200 0 L300 0 L300 100 Z","color":"#00ff00"}]}),
        )
        .unwrap();
    assert!(filled["elements"]["nested"].is_array(), "{filled}");
    let (doc, _) = crate::persistence::load(&f.path).unwrap();
    assert!(doc.elements.iter().any(|e| e.id == "nested"));
}

#[test]
fn headless_routes_picture_to_the_picture_it_names() {
    let f = JobFixture::new();
    let (mut doc, _) = crate::persistence::load(&f.path).unwrap();
    // The sidecar form older builds wrote: the image stays beside the file, not embedded.
    doc.embed_assets = false;
    let bytes = b"a screenshot by content hash";
    let name = crate::assets::name_for(bytes, "png");
    let mut shot = crate::scene::Element::new("image", 10.0, 10.0);
    shot.id = "shot1".into();
    (shot.x, shot.y, shot.w, shot.h) = (400.0, 150.0, 200.0, 100.0);
    shot.image = Some(crate::scene::ImageData {
        asset: name.clone(),
        natural: [200.0, 100.0],
        ..Default::default()
    });
    doc.elements.push(shot);
    fs::write(&f.path, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
    let folder = asset_dir(f.path.parent().unwrap());
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join(&name), bytes).unwrap();
    assert_eq!(f.accept(0).unwrap()["revision"], 1);
    let redacted = f
        .call(
            "picture",
            json!({"revision":1,"picture":"shot1","action":"redact","rect":[420,180,160,24]}),
        )
        .unwrap();
    assert_eq!(redacted["revision"], 2);
}

#[test]
fn headless_script_pixelates_the_picture_it_names() {
    let f = JobFixture::new();
    script::force_enabled(Some(true));
    let (mut doc, _) = crate::persistence::load(&f.path).unwrap();
    doc.embed_assets = false;
    let bytes = b"a screenshot by content hash";
    let name = crate::assets::name_for(bytes, "png");
    let mut shot = crate::scene::Element::new("image", 10.0, 10.0);
    shot.id = "shot1".into();
    (shot.x, shot.y, shot.w, shot.h) = (400.0, 150.0, 200.0, 100.0);
    shot.image = Some(crate::scene::ImageData {
        asset: name.clone(),
        natural: [200.0, 100.0],
        ..Default::default()
    });
    doc.elements.push(shot);
    fs::write(&f.path, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
    let folder = asset_dir(f.path.parent().unwrap());
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join(&name), bytes).unwrap();
    assert_eq!(f.accept(0).unwrap()["revision"], 1);

    let out = f
        .call(
            "script",
            json!({
                "revision": 1,
                "code": "const p = canvas.picture({picture:'shot1', action:'pixelate', rect:[420,180,40,30], strength:'strong'}); return [p.picture.obscured, p.picture.changed]"
            }),
        )
        .unwrap();
    assert_eq!(out["ok"], true, "{out}");
    assert_eq!(out["value"], json!([1, true]), "{out}");
    assert_eq!(out["revision"], 2, "{out}");
    let (saved, _) = crate::persistence::load(&f.path).unwrap();
    let shot = saved.elements.iter().find(|e| e.id == "shot1").unwrap();
    let data = shot.image.as_ref().unwrap();
    assert_eq!(data.obscure.len(), 1);
    assert_eq!(data.obscure[0].kind, crate::scene::ObscureKind::Pixelate);
    assert_eq!(data.obscure[0].strength, 0.03);
    script::force_enabled(None);
}

#[test]
fn reopening_with_a_paper_sets_it_and_one_export_side_is_enough() {
    let f = JobFixture::new();
    let opened = f
        .call("canvas_open", json!({"paper":"#bfe3ff","revision":0}))
        .unwrap();
    assert_eq!(opened["revision"], 1);
    let saved = fs::read_to_string(&f.path).unwrap();
    assert!(
        saved.contains("bfe3ff"),
        "the paper is saved with the drawing"
    );
    // A width alone is not refused for the missing height.
    if let Err(e) = f.call(
        "export",
        json!({"format":"png","width":800,"theme":"purple"}),
    ) {
        assert!(!e.to_string().contains("required when width"), "{e}");
    }
}

#[test]
fn reopening_with_a_size_resizes_the_page_and_keeps_the_mode() {
    let f = JobFixture::new();
    let first = f
        .call("canvas_open", json!({"mode":"diagram","revision":0}))
        .unwrap();
    let revision = first["revision"].clone();
    let resized = f
        .call(
            "canvas_open",
            json!({"size":[7040,1000],"revision":revision}),
        )
        .unwrap();
    assert_eq!(resized["resized"], true);
    assert_eq!(resized["mode"], "diagram");
    assert_eq!(resized["revision"], revision.as_u64().unwrap() + 1);
    assert_eq!(resized["canvas"][2], 7040.0);
    // The record keeps it, and the same size again is not a change.
    let again = f.call("canvas_open", json!({"size":[7040,1000]})).unwrap();
    assert_eq!(again["canvas"][2], 7040.0);
    assert!(again.get("resized").is_none(), "{again}");
}

#[test]
fn reopening_with_a_mode_switches_the_saved_drawing_and_reports_it() {
    let f = JobFixture::new();
    let (mut doc, _) = crate::persistence::load(&f.path).unwrap();
    // The sidecar form older builds wrote: the image stays beside the file, not embedded.
    doc.embed_assets = false;
    let bytes = b"a screenshot by content hash";
    let name = crate::assets::name_for(bytes, "png");
    let mut shot = crate::scene::Element::new("image", 10.0, 10.0);
    shot.id = "shot1".into();
    (shot.x, shot.y, shot.w, shot.h) = (400.0, 150.0, 200.0, 100.0);
    shot.image = Some(crate::scene::ImageData {
        asset: name.clone(),
        natural: [200.0, 100.0],
        ..Default::default()
    });
    doc.elements.push(shot);
    fs::write(&f.path, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
    let folder = asset_dir(f.path.parent().unwrap());
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join(&name), bytes).unwrap();
    assert_eq!(f.accept(0).unwrap()["revision"], 1);
    let spotlight = |revision: u64| json!({"revision":revision,"picture":"shot1","action":"spotlight","rect":[420,160,100,50]});

    // Reopened in diagram mode: the drawing is diagram now (a new revision), and a
    // picture is not changed.
    let diagram = f
        .call("canvas_open", json!({"mode":"diagram","revision":1}))
        .unwrap();
    assert_eq!(diagram["mode"], "diagram");
    assert_eq!(diagram["revision"], 2);
    let refused = f.call("picture", spotlight(2)).unwrap_err().to_string();
    assert!(refused.contains("draw mode"), "{refused}");

    // Reopened with draw: the switch is kept by the record, so a fresh reopen says so too.
    let draw = f
        .call("canvas_open", json!({"mode":"draw","revision":2}))
        .unwrap();
    assert_eq!(draw["mode"], "draw");
    assert_eq!(draw["revision"], 3);
    let again = f.call("canvas_open", json!({})).unwrap();
    assert_eq!(again["mode"], "draw");
    assert_eq!(again["revision"], 3);
    let lit = f.call("picture", spotlight(3)).unwrap();
    assert_eq!(lit["revision"], 4);
}

#[test]
fn reopening_without_a_mode_keeps_the_saved_mode() {
    let f = JobFixture::new();
    let diagram = f
        .call("canvas_open", json!({"mode":"diagram","revision":0}))
        .unwrap();
    assert_eq!(diagram["mode"], "diagram");
    assert_eq!(diagram["revision"], 1, "switching mode is a new revision");
    let kept = f.call("canvas_open", json!({})).unwrap();
    assert_eq!(kept["mode"], "diagram");
    assert_eq!(kept["revision"], 1);
    // Reopening with the mode it already has is not a change.
    let same = f.call("canvas_open", json!({"mode":"diagram"})).unwrap();
    assert_eq!(same["revision"], 1);
}

#[test]
fn metadata_changes_require_the_current_revision_and_keep_the_page() {
    let f = JobFixture::new();
    let before = fs::read(&f.path).unwrap();
    // Changing size, paper or mode is a change like any other: without the current
    // revision it is refused and nothing is written.
    for args in [
        json!({"size":[800,600]}),
        json!({"paper":"#ffe9b8"}),
        json!({"mode":"diagram"}),
    ] {
        let refused = f.call("canvas_open", args).unwrap_err().to_string();
        assert!(refused.contains("revision is required"), "{refused}");
        assert_eq!(fs::read(&f.path).unwrap(), before);
    }
    // A stale expected revision is refused even when nothing would change.
    let refused = f
        .call("canvas_open", json!({"size":[800,600],"revision":7}))
        .unwrap_err()
        .to_string();
    assert!(refused.contains("at revision 0, not 7"), "{refused}");
    assert_eq!(fs::read(&f.path).unwrap(), before);

    let resized = f
        .call("canvas_open", json!({"size":[800,600],"revision":0}))
        .unwrap();
    assert_eq!(resized["revision"], 1);
    assert_eq!(resized["canvas"][2], 800.0);
    assert_eq!(resized["canvas"][3], 600.0);

    // A mode-only change must not resize the page to the default size.
    let switched = f
        .call("canvas_open", json!({"mode":"diagram","revision":1}))
        .unwrap();
    assert_eq!(switched["revision"], 2);
    assert_eq!(switched["canvas"][2], 800.0);
    assert_eq!(switched["canvas"][3], 600.0);

    let repapered = f
        .call("canvas_open", json!({"paper":"#ffe9b8","revision":2}))
        .unwrap();
    assert_eq!(repapered["revision"], 3);
    assert_eq!(repapered["mode"], "diagram");
    assert_eq!(repapered["canvas"][2], 800.0);
    assert_eq!(repapered["canvas"][3], 600.0);

    let refused = f
        .call("canvas_open", json!({"revision":2}))
        .unwrap_err()
        .to_string();
    assert!(refused.contains("at revision 3, not 2"), "{refused}");
}

#[test]
fn metadata_and_edit_changes_invalidate_the_cached_preview() {
    let f = JobFixture::new();
    let dir = f.path.parent().unwrap().to_path_buf();
    // Fabricate the state a look leaves at revision 0.
    fs::write(dir.join("preview.png"), b"stale look").unwrap();
    fs::write(
        dir.join("review.json"),
        json!({"revision":0,"looks":1,"strokes_since_look":0}).to_string(),
    )
    .unwrap();
    let mut job = read_job(&f.service, &f.id).unwrap();
    job.png = Some(format!("/v1/jobs/{}/files/preview.png", f.id));
    job.png_path = Some(dir.join("preview.png").to_string_lossy().into_owned());
    write_job(&f.service, &job).unwrap();

    let opened = f
        .call("canvas_open", json!({"paper":"#d8ecff","revision":0}))
        .unwrap();
    assert_eq!(opened["revision"], 1);
    assert!(!dir.join("preview.png").exists(), "stale preview removed");
    assert!(!dir.join("review.json").exists(), "stale review removed");
    let job = read_job(&f.service, &f.id).unwrap();
    assert!(
        job.png.is_none() && job.png_path.is_none(),
        "job points at no preview: {job:?}"
    );

    // An ordinary edit invalidates a preview the same way.
    fs::write(dir.join("preview.png"), b"stale again").unwrap();
    assert_eq!(f.shape(1, "box").unwrap()["revision"], 2);
    assert!(!dir.join("preview.png").exists());
}

#[test]
fn a_busy_drawing_does_not_block_reads_of_an_unrelated_drawing() {
    let f = JobFixture::new();
    let other = run(&f.service, "canvas_open", json!({"title":"Second"})).unwrap();
    let other_id = other["id"].as_str().unwrap().to_owned();

    // Simulate a long script on the first drawing, and hold the catalogue too:
    // neither may block reading the second.
    let lock = f.service.drawing_lock(&f.id).unwrap();
    let guard = lock.lock().unwrap();
    let catalogue = f.service.catalogue_lock.lock().unwrap();

    let (tx, rx) = std::sync::mpsc::channel();
    let service = f.service.clone();
    let id = other_id.clone();
    std::thread::spawn(move || {
        let _ = tx.send(run(&service, "canvas_open", json!({"id": id})));
    });
    let opened = rx
        .recv_timeout(Duration::from_secs(10))
        .expect("reading an unrelated drawing blocked behind a busy one")
        .unwrap();
    assert_eq!(opened["id"], other_id);

    // The catalogue lists the busy drawing from its record instead of waiting.
    let listed = run(&f.service, "list", json!({})).unwrap();
    let entries = listed["drawings"].as_array().unwrap();
    let busy = entries
        .iter()
        .find(|e| e["id"] == json!(f.id))
        .expect("busy drawing is listed");
    assert_eq!(busy["status"], "busy");
    assert!(
        entries
            .iter()
            .any(|e| e["id"] == json!(other_id) && e["status"] != "busy"),
        "unrelated drawing listed normally: {entries:?}"
    );

    // The same drawing's read waits for its lock, then proceeds.
    let (tx, rx) = std::sync::mpsc::channel();
    let service = f.service.clone();
    let id = f.id.clone();
    std::thread::spawn(move || {
        let _ = tx.send(run(&service, "canvas_open", json!({"id": id})));
    });
    assert!(
        rx.recv_timeout(Duration::from_millis(300)).is_err(),
        "same-drawing read finished while its lock was held"
    );
    drop(guard);
    drop(catalogue);
    let opened = rx
        .recv_timeout(Duration::from_secs(10))
        .expect("same-drawing read never proceeded")
        .unwrap();
    assert_eq!(opened["id"], f.id);
}

#[test]
fn concurrent_edits_to_one_drawing_serialize_on_its_lock() {
    let f = JobFixture::new();
    let barrier = Arc::new(Barrier::new(3));
    let threads: Vec<_> = ["first", "second"]
            .into_iter()
            .map(|name| {
                let service = f.service.clone();
                let id = f.id.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    run(
                        &service,
                        "shapes",
                        json!({"id":id,"revision":0,"shapes":[{"id":name,"kind":"rect","at":[0,0],"box":[50,50]}]}),
                    )
                })
            })
            .collect();
    barrier.wait();
    let results: Vec<_> = threads.into_iter().map(|t| t.join().unwrap()).collect();
    assert_eq!(
        results.iter().filter(|r| r.is_ok()).count(),
        1,
        "{results:?}"
    );
    let error = results.iter().find_map(|r| r.as_ref().err()).unwrap();
    assert!(error.to_string().contains("revision"), "{error}");
    assert_eq!(f.call("get_state", json!({})).unwrap()["revision"], 1);
    assert_eq!(
        crate::persistence::load(&f.path).unwrap().0.elements.len(),
        1,
        "exactly one edit was saved"
    );
}

#[test]
fn a_published_project_claim_is_taken_before_its_file_exists() {
    let f = JobFixture::new();
    let base = visible_temp().join(format!("crtalo-claim-{}", Uuid::new_v4().simple()));
    let folder = base.join("project");
    fs::create_dir_all(&folder).unwrap();
    let folder = fs::canonicalize(folder).unwrap();
    project::prepare(&folder).unwrap();
    let first = claim_project_location(&f.service, &folder, "Fox").unwrap();
    assert_eq!(first.name, "fox");
    // Publish the claim the way a creation does, without writing the document yet:
    // the next claim must move on even though no file exists.
    let job_dir = f.root.join(Uuid::new_v4().simple().to_string());
    private_dir(&job_dir).unwrap();
    project::write(&job_dir, &first).unwrap();
    let second = claim_project_location(&f.service, &folder, "Fox").unwrap();
    assert_eq!(second.name, "fox-2");
    fs::remove_dir_all(&base).unwrap();
}

#[test]
fn recovery_and_edits_reject_missing_or_corrupted_assets_before_writing() {
    let f = JobFixture::new();
    let record = fs::read(f.record()).unwrap();
    let (mut doc, _) = crate::persistence::load(&f.path).unwrap();
    // The sidecar form older builds wrote: the image stays beside the file, not embedded.
    doc.embed_assets = false;
    let bytes = b"an image by content hash";
    let name = crate::assets::name_for(bytes, "png");
    let mut picture = crate::scene::Element::new("image", 10.0, 10.0);
    picture.id = "picture".into();
    picture.image = Some(crate::scene::ImageData {
        asset: name.clone(),
        natural: [2.0, 2.0],
        ..Default::default()
    });
    doc.elements.push(picture);
    fs::write(&f.path, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
    let mut external = fs::read(&f.path).unwrap();
    assert!(f.accept(0).is_err());
    assert_eq!(fs::read(&f.path).unwrap(), external);
    assert_eq!(fs::read(f.record()).unwrap(), record);
    let folder = asset_dir(f.path.parent().unwrap());
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join(&name), bytes).unwrap();
    assert_eq!(f.accept(0).unwrap()["revision"], 1);
    doc.meta.title = "Second external edit".into();
    fs::write(&f.path, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
    external = fs::read(&f.path).unwrap();
    let accepted = f.accept(1).unwrap();
    assert_eq!(accepted["revision"], 2);
    let previous: Document = serde_json::from_slice(
        &fs::read(accepted["previous_document_backup"].as_str().unwrap()).unwrap(),
    )
    .unwrap();
    assert!(previous.embed_assets);
    assert!(previous.embedded_assets.contains_key(&name));
    fs::write(folder.join(&name), b"corrupt").unwrap();
    let old_record = fs::read(f.record()).unwrap();
    assert!(f.shape(2, "must-not-save").is_err());
    assert_eq!(fs::read(&f.path).unwrap(), external);
    assert_eq!(fs::read(f.record()).unwrap(), old_record);
    assert_eq!(fs::read(folder.join(name)).unwrap(), b"corrupt");

    // Bad embedded content must not be silently skipped during adoption.
    doc.embed_assets = true;
    doc.embedded_assets
        .insert(crate::assets::name_for(bytes, "png"), "not-base64".into());
    fs::write(&f.path, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
    let invalid = fs::read(&f.path).unwrap();
    assert!(f.accept(2).is_err());
    assert_eq!(fs::read(&f.path).unwrap(), invalid);
    assert_eq!(fs::read(f.record()).unwrap(), old_record);
}

#[test]
fn legacy_job_without_record_uses_file_bound_revision() {
    let f = JobFixture::new();
    fs::remove_file(f.record()).unwrap();
    let revision = f.call("get_state", json!({})).unwrap()["revision"]
        .as_u64()
        .unwrap();
    let (mut doc, original) = crate::persistence::load(&f.path).unwrap();
    doc.meta.title = "Changed legacy".into();
    editor_save(&f.path, doc, original.unwrap()).unwrap();
    let external = fs::read(&f.path).unwrap();
    assert!(f.shape(revision, "stale").is_err());
    assert_eq!(fs::read(&f.path).unwrap(), external);
    let new_rev = f.call("canvas_open", json!({})).unwrap()["revision"]
        .as_u64()
        .unwrap();
    assert_ne!(revision, new_rev);
    assert_eq!(f.shape(new_rev, "fresh").unwrap()["revision"], new_rev + 1);
    assert_eq!(
        crate::persistence::load(&f.path).unwrap().0.meta.title,
        "Changed legacy"
    );
}

#[test]
fn legacy_job_with_invalid_embedded_assets_cannot_be_rewritten() {
    let f = JobFixture::new();
    fs::remove_file(f.record()).unwrap();
    let mut document = Document {
        embed_assets: true,
        ..Document::default()
    };
    document.embedded_assets.insert(
        crate::assets::name_for(b"image", "png"),
        "not-base64".into(),
    );
    let bytes = serde_json::to_vec_pretty(&document).unwrap();
    fs::write(&f.path, &bytes).unwrap();
    assert!(f.call("get_state", json!({})).is_err());
    assert!(f.shape(0, "not-written").is_err());
    assert_eq!(fs::read(&f.path).unwrap(), bytes);
    assert!(!f.record().exists());
}

#[test]
fn legacy_record_accepts_both_v2_and_v3_embedded_files_without_rewriting() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let f = JobFixture::new();
    let image = format!("legacy-image-{}", Uuid::new_v4());
    let name = crate::assets::name_for(image.as_bytes(), "png");
    let folder = asset_dir(f.path.parent().unwrap());
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join(&name), image.as_bytes()).unwrap();
    let mut document = Document {
        embed_assets: true,
        ..Document::default()
    };
    let mut picture = crate::scene::Element::new("image", 10.0, 10.0);
    picture.id = "legacy-picture".into();
    picture.image = Some(crate::scene::ImageData {
        asset: name.clone(),
        natural: [2.0, 2.0],
        ..Default::default()
    });
    document.elements.push(picture);
    let mut stored = read_stored(f.path.parent().unwrap()).unwrap().unwrap();
    stored.document = document.clone();
    stored.revision = 7;
    stored.artifact_sha256 = None;
    stored.baseline_sha256 = None;
    let record = serde_json::to_vec(&stored).unwrap();
    fs::write(f.record(), &record).unwrap();
    let mut artifact = document;
    artifact
        .embedded_assets
        .insert(name.clone(), STANDARD.encode(image));
    for version in [crate::scene::VERSION, crate::scene::EMBEDDED_VERSION] {
        artifact.version = version;
        let bytes = serde_json::to_vec_pretty(&artifact).unwrap();
        fs::write(&f.path, &bytes).unwrap();
        assert_eq!(f.call("get_state", json!({})).unwrap()["revision"], 7);
        assert_eq!(fs::read(&f.path).unwrap(), bytes);
        assert_eq!(fs::read(f.record()).unwrap(), record);
    }
    // Both migrations left a baseline at revision 7. A later external edit must still find a
    // content-checked recorded copy instead of failing as ambiguous.
    artifact.meta.title = "Legacy external".into();
    let external = serde_json::to_vec_pretty(&artifact).unwrap();
    fs::write(&f.path, &external).unwrap();
    let conflict = f.call("get_state", json!({})).unwrap_err();
    let accepted = f.call(
            "canvas_open",
            json!({"accept_external":true,"revision":7,"external_digest":conflict["external_digest"]}),
        )
        .unwrap();
    assert_eq!(accepted["revision"], 8);
    assert_eq!(fs::read(&f.path).unwrap(), external);
    let previous: Document = serde_json::from_slice(
        &fs::read(accepted["previous_document_backup"].as_str().unwrap()).unwrap(),
    )
    .unwrap();
    assert!(previous.elements.iter().any(|e| e.id == "legacy-picture"));
    assert!(previous.embedded_assets.contains_key(&name));
}

#[test]
fn legacy_record_reloads_embedded_bytes_after_the_shared_cache_is_pruned() {
    use std::io::Cursor;
    let f = JobFixture::new();
    let shared = f.root.join("pruned-shared-cache");
    let old_cache = crate::assets::EMBEDDED_FOLDER.with(|slot| slot.replace(Some(shared)));
    let picture = image::RgbaImage::from_pixel(2, 2, image::Rgba([19, 53, 241, 255]));
    let mut encoded = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(picture)
        .write_to(&mut encoded, image::ImageFormat::Png)
        .unwrap();
    let png = encoded.into_inner();
    let name = crate::assets::name_for(&png, "png");

    let (mut document, _) = crate::persistence::load(&f.path).unwrap();
    document.embed_assets = true;
    let mut image = crate::scene::Element::new("image", 10.0, 10.0);
    image.id = "legacy-picture".into();
    image.w = 40.0;
    image.h = 40.0;
    image.image = Some(crate::scene::ImageData {
        asset: name.clone(),
        natural: [2.0, 2.0],
        ..Default::default()
    });
    document.elements.push(image);
    crate::scene::retire_default_fills(&mut document);

    // Write the exact bytes the embedded writer produces, using a source folder that is then
    // discarded. Only the editable file carries the image; neither cache has it.
    let source = f.root.join("legacy-source");
    fs::create_dir(&source).unwrap();
    fs::write(source.join(&name), &png).unwrap();
    let embedded = crate::persistence::embedded(&document, std::slice::from_ref(&source)).unwrap();
    let bytes = serde_json::to_vec_pretty(&embedded).unwrap();
    fs::write(&f.path, &bytes).unwrap();

    let mut stored = read_stored(f.path.parent().unwrap()).unwrap().unwrap();
    stored.document = document;
    stored.revision = 9;
    stored.artifact_sha256 = None;
    stored.baseline_sha256 = None;
    fs::write(f.record(), serde_json::to_vec(&stored).unwrap()).unwrap();
    fs::remove_dir_all(&source).unwrap();

    let dir = f.path.parent().unwrap();
    assert!(!embedded_cache(dir).exists());
    assert_eq!(f.call("get_state", json!({})).unwrap()["revision"], 9);
    assert_eq!(fs::read(embedded_cache(dir).join(&name)).unwrap(), png);

    // The next load must not depend on the previous per-job cache either.
    fs::remove_dir_all(embedded_cache(dir)).unwrap();
    assert_eq!(f.call("canvas_open", json!({})).unwrap()["revision"], 9);
    assert_eq!(fs::read(embedded_cache(dir).join(&name)).unwrap(), png);
    assert_eq!(fs::read(&f.path).unwrap(), bytes, "a read rewrote the file");

    crate::assets::EMBEDDED_FOLDER.with(|slot| {
        slot.replace(old_cache);
    });
}

#[test]
fn editor_and_independent_headless_writers_do_not_both_commit_same_base() {
    for _ in 0..8 {
        let f = JobFixture::new();
        let (mut editor, original) = crate::persistence::load(&f.path).unwrap();
        let mut element = crate::scene::Element::new("rect", 20.0, 20.0);
        element.id = "editor".into();
        editor.elements.push(element);
        let original = original.unwrap();
        let barrier = Arc::new(Barrier::new(3));
        let path = f.path.clone();
        let b = barrier.clone();
        let a = std::thread::spawn(move || {
            b.wait();
            editor_save(&path, editor, original)
        });
        // A second service has no shared in-process catalogue_lock.
        let mut other = f.service.clone();
        other.catalogue_lock = Arc::new(Mutex::new(()));
        other.drawing_locks = Arc::new(Mutex::new(std::collections::HashMap::new()));
        let id = f.id.clone();
        let b = barrier.clone();
        let c = std::thread::spawn(move || {
            b.wait();
            run(
                &other,
                "shapes",
                json!({"id":id,"revision":0,"shapes":[{"id":"headless","kind":"rect","at":[0,0],"box":[50,50]}]}),
            )
        });
        barrier.wait();
        let editor_result = a.join().unwrap();
        let headless_result = c.join().unwrap();
        assert_ne!(
            editor_result.is_ok(),
            headless_result.is_ok(),
            "editor {editor_result:?}, headless {headless_result:?}"
        );
        let (doc, _) = crate::persistence::load(&f.path).unwrap();
        assert_eq!(
            doc.elements.iter().any(|e| e.id == "editor"),
            editor_result.is_ok()
        );
        assert_eq!(
            doc.elements.iter().any(|e| e.id == "headless"),
            headless_result.is_ok()
        );
    }
}

#[test]
fn independent_headless_services_serialize_revision_checks() {
    for _ in 0..8 {
        let f = JobFixture::new();
        let barrier = Arc::new(Barrier::new(3));
        let threads: Vec<_> = ["first", "second"].into_iter().map(|name| {
                let mut other = f.service.clone();
                other.catalogue_lock = Arc::new(Mutex::new(()));
            other.drawing_locks = Arc::new(Mutex::new(std::collections::HashMap::new()));
                let id = f.id.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    run(&other, "shapes", json!({"id":id,"revision":0,"shapes":[{"id":name,"kind":"rect","at":[0,0],"box":[50,50]}]}))
                })
            }).collect();
        barrier.wait();
        let results: Vec<_> = threads.into_iter().map(|t| t.join().unwrap()).collect();
        assert_eq!(
            results.iter().filter(|r| r.is_ok()).count(),
            1,
            "{results:?}"
        );
        assert_eq!(f.call("get_state", json!({})).unwrap()["revision"], 1);
        assert_eq!(
            crate::persistence::load(&f.path).unwrap().0.elements.len(),
            1
        );
    }
}

#[test]
fn live_commit_stays_in_editor_if_headless_saves_first() {
    let f = JobFixture::new();
    let (doc, original) = crate::persistence::load(&f.path).unwrap();
    let mut store = crate::scene::Store::new(doc).unwrap();
    let mut live = crate::scene::Element::new("rect", 20.0, 20.0);
    live.id = "live".into();
    let patch = crate::scene::Patch {
        base_revision: store.revision,
        operation_id: "live-test".into(),
        summary: "live commit".into(),
        delete_ids: vec![],
        upsert_elements: vec![live],
        components: None,
        tokens: None,
        named_styles: None,
        lineage: None,
    };
    assert!(
        crate::canvas_api::Scope::everything()
            .commit(&mut store, &patch)
            .unwrap()
    );
    f.shape(0, "headless").unwrap();
    let on_disk = fs::read(&f.path).unwrap();
    assert!(editor_save(&f.path, store.document.clone(), original.unwrap()).is_err());
    assert!(store.document.elements.iter().any(|e| e.id == "live"));
    assert_eq!(fs::read(&f.path).unwrap(), on_disk);
    let saved = crate::persistence::load(&f.path).unwrap().0;
    assert!(saved.elements.iter().any(|e| e.id == "headless"));
    assert!(!saved.elements.iter().any(|e| e.id == "live"));
}

#[test]
fn replay_drawing_crop_keeps_the_tool_and_its_shadow() {
    let mut d = Document::default();
    let mut e = crate::scene::Element::new("freehand", 0.0, 0.0);
    (e.x, e.y, e.w, e.h) = (100.0, 100.0, 100.0, 0.0);
    e.points = vec![[0.0, 0.0], [100.0, 0.0]];
    d.elements.push(e);
    let target = look::padded(look::ink_bounds(&d).unwrap());
    let target = plan::scope_video_target(
        &d,
        &spec::ExportScope::Everything,
        spec::Crop::Drawing,
        target,
        &[],
        true,
        None,
    );
    let shown = plan::frame(target, None, None, 1600).world;
    for time in [0.05, 0.2, 0.4, 0.6, 0.8] {
        let moment = crate::replay::moment(&d, time, Some(1.0), true);
        let [x, y, right, bottom] = crate::geometry::content_bounds(&moment, |_| true).unwrap();
        let ink = [x, y, right - x, bottom - y];
        assert!(
            geometry::inside(ink, shown, 1.0),
            "at {time}: {ink:?} outside {shown:?}"
        );
    }
}

#[test]
fn replay_crop_covers_intermediate_ink_and_travel_between_distant_strokes() {
    use crate::scene::{Brush, Hand};
    let mut d = Document::default();
    for (i, x) in [0.0, 3_000.0].into_iter().enumerate() {
        let mut e = crate::scene::Element::new("freehand", 0.0, 0.0);
        e.id = format!("stroke-{i}");
        (e.x, e.y, e.w, e.h) = (x, i as f32 * 2_000.0, 200.0, 0.0);
        e.points = vec![[0.0, 0.0], [200.0, 0.0]];
        e.hand = Some(Hand::Loose);
        e.brush = Some(Brush::Ink);
        e.style.stroke_width = 60.0;
        d.elements.push(e);
    }
    for show_tip in [false, true] {
        let target = look::padded(look::ink_bounds(&d).unwrap());
        let target = plan::scope_video_target(
            &d,
            &spec::ExportScope::Everything,
            spec::Crop::Drawing,
            target,
            &[],
            show_tip,
            None,
        );
        let shown = plan::frame(target, None, None, 1600).world;
        for step in 0..100 {
            let time = step as f32 * 0.12;
            let moment = crate::replay::moment(&d, time, Some(12.0), show_tip);
            if let Some([x, y, right, bottom]) = crate::geometry::content_bounds(&moment, |_| true)
            {
                let ink = [x, y, right - x, bottom - y];
                assert!(
                    geometry::inside(ink, shown, 1.0),
                    "tip {show_tip}, time {time}: {ink:?} outside {shown:?}"
                );
            }
        }
    }
}

#[test]
fn replay_crop_covers_the_clipped_marker_fill_pieces() {
    // A fill-tool region replays as marker pieces clipped to its outline, not as its boundary.
    use crate::scene::{Brush, FillStyle, Hand};
    let mut d = Document::default();
    let mut e = crate::scene::Element::new("freehand", 0.0, 0.0);
    e.id = "region".into();
    (e.x, e.y, e.w, e.h) = (100.0, 100.0, 300.0, 200.0);
    e.points = vec![
        [0.0, 0.0],
        [300.0, 0.0],
        [300.0, 200.0],
        [0.0, 200.0],
        [0.0, 0.0],
    ];
    e.closed = true;
    e.hand = Some(Hand::Sketch);
    e.brush = Some(Brush::Marker);
    e.style.stroke = "transparent".into();
    e.style.stroke_width = 12.0;
    e.style.fill = "#ef7f27".into();
    e.style.fill_style = FillStyle::Marker;
    d.elements.push(e);
    let target = look::padded(look::ink_bounds(&d).unwrap());
    let mut pieces = 0;
    for show_tip in [false, true] {
        let target = plan::scope_video_target(
            &d,
            &spec::ExportScope::Everything,
            spec::Crop::Drawing,
            target,
            &[],
            show_tip,
            None,
        );
        let shown = plan::frame(target, None, None, 1600).world;
        for step in 0..60 {
            let time = step as f32 * 0.1;
            let moment = crate::replay::moment(&d, time, Some(6.0), show_tip);
            pieces += moment
                .elements
                .iter()
                .filter(|e| e.id.starts_with("crtalo-replay-"))
                .count();
            if let Some([x, y, right, bottom]) = crate::geometry::content_bounds(&moment, |_| true)
            {
                let ink = [x, y, right - x, bottom - y];
                assert!(
                    geometry::inside(ink, shown, 1.0),
                    "tip {show_tip}, time {time}: {ink:?} outside {shown:?}"
                );
            }
        }
    }
    assert!(pieces > 0, "the marker fill never replayed");
}

#[test]
fn stamp_add_is_advertised_routed_and_saves_through_the_service() {
    let f = JobFixture::new();
    let folder = f.root.join("stamps");
    crate::stamps::set_test_dir(Some(folder.clone()));
    assert!(
        crate::canvas_api::registry::catalogue(crate::canvas_api::Profile::Headless)
            .iter()
            .any(|t| t["name"] == "stamp_add"),
        "stamp_add has a schema"
    );
    f.call(
        "shapes",
        json!({"revision": 0, "shapes": [{
            "id": "tile", "kind": "rect", "at": [200, 200], "box": [80, 50],
            "fill": "#ff8800", "color": "#222222"
        }]}),
    )
    .unwrap();

    let saved = f
        .call("stamp_add", json!({"ids": ["tile"], "name": "Tile"}))
        .unwrap();
    assert_eq!(saved["kind"], "shape");
    assert_eq!(saved["detail"], "Shape · Rect");
    assert_eq!(saved["palette"][0]["color"], "#ff8800");
    // The drawing is unchanged: the only edit was the shapes call, so the revision is 1.
    assert_eq!(f.call("get_state", json!({})).unwrap()["revision"], 1);

    // The stamps tool, routed through the service, lists it with its kind.
    let listed = run(&f.service, "stamps", json!({})).unwrap();
    assert_eq!(listed["stamps"][0]["name"], "Tile");
    assert_eq!(listed["stamps"][0]["kind"], "shape");
    crate::stamps::set_test_dir(None);
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn stamp_colours_are_placed_and_revised_through_the_service() {
    let f = JobFixture::new();
    let folder = f.root.join("stamps");
    crate::stamps::set_test_dir(Some(folder.clone()));
    f.call(
        "shapes",
        json!({"revision": 0, "shapes": [{
            "id": "tile", "kind": "rect", "at": [200, 200], "box": [80, 50], "fill": "#ff8800"
        }]}),
    )
    .unwrap();
    f.call("stamp_add", json!({"ids": ["tile"], "name": "Tile"}))
        .unwrap();
    // The stamp's one colour is named Colour 1; a copy placed in green is green, and the stamp is not.
    let placed = f
        .call(
            "place",
            json!({"revision": 1, "stamp": "Tile", "colors": {"Colour 1": "#00ff00"}, "at": [400, 300]}),
        )
        .unwrap();
    assert_eq!(placed["placed"], "stamp", "{placed}");
    let drawing =
        |f: &JobFixture| -> Value { serde_json::from_slice(&fs::read(&f.path).unwrap()).unwrap() };
    let copy = |f: &JobFixture| -> Value {
        drawing(f)["elements"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["palette"]["stamp"] == "Tile")
            .expect("the placed copy")
            .clone()
    };
    assert_eq!(copy(&f)["style"]["fill"], "#00ff00");
    let stamp = run(&f.service, "stamps", json!({})).unwrap();
    assert_eq!(
        stamp["stamps"][0]["palette"][0]["color"], "#ff8800",
        "the stamp keeps its colour"
    );

    // Revise recolours the placed copy by entry name, in one revision.
    let id = copy(&f)["id"].as_str().unwrap().to_owned();
    f.call(
        "revise",
        json!({"revision": 2, "recolor": [{"ids": [id.clone()], "colors": {"Colour 1": "#123456"}}]}),
    )
    .unwrap();
    assert_eq!(copy(&f)["style"]["fill"], "#123456");

    // A name the copy does not have is refused, and the copy keeps its colour.
    let refused = f.call(
        "revise",
        json!({"revision": 3, "recolor": [{"ids": [id], "colors": {"Nope": "#000000"}}]}),
    );
    assert!(refused.is_err() && refused.unwrap_err().to_string().contains("Colour 1"));
    assert_eq!(copy(&f)["style"]["fill"], "#123456");
    crate::stamps::set_test_dir(None);
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn stamps_lists_the_library_and_takes_no_drawing_id() {
    let root = std::env::temp_dir().join(format!(
        "crtalo-headless-stamps-{}",
        Uuid::new_v4().simple()
    ));
    let library = root.join("library");
    let source = crate::assets::Assets::at(root.join("source"));
    let mut e = crate::scene::Element::new("rect", 0.0, 0.0);
    (e.x, e.y, e.w, e.h) = (0.0, 0.0, 80.0, 40.0);
    crate::stamps::save(&library, "Crate box", vec![e], &source.folders(), None).unwrap();
    let text = |answer: Value| {
        answer
            .pointer("/content/0/text")
            .and_then(Value::as_str)
            .unwrap()
            .to_owned()
    };
    let listed: Value =
        serde_json::from_str(&text(stamps(&json!({}), Some(library.clone())).unwrap())).unwrap();
    assert_eq!(listed["stamps"][0]["name"], "Crate box");
    // The size is the painted one, so the outline's width is included.
    let size = listed["stamps"][0]["size"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect::<Vec<_>>();
    assert!(
        (size[0] - 80.0).abs() <= 4.0 && (size[1] - 40.0).abs() <= 4.0,
        "{size:?}"
    );
    let none: Value = serde_json::from_str(&text(stamps(&json!({}), None).unwrap())).unwrap();
    assert_eq!(none["stamps"], json!([]));
    let refused = stamps(
        &json!({"id": "0123456789abcdef0123456789abcdef"}),
        Some(library),
    )
    .unwrap_err();
    assert!(
        refused.to_string().contains("takes no arguments"),
        "{refused}"
    );
    let _ = fs::remove_dir_all(&root);
}

fn scratch(name: &str) -> PathBuf {
    // Hidden folders are refused, so the scratch folder must not be under one.
    let root = visible_temp().join(format!("crtalo-export-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    root
}

/// Three frames side by side: a drawing with no scene elements, which the camera follows.
fn three_frames(fixture: &JobFixture) {
    fixture
        .call(
            "shapes",
            json!({"revision":0,"shapes":[
                {"id":"f1","kind":"frame","at":[0,0],"box":[300,200]},
                {"id":"f2","kind":"frame","at":[400,0],"box":[300,200]},
                {"id":"f3","kind":"frame","at":[800,0],"box":[300,200]}
            ]}),
        )
        .unwrap();
}

#[test]
fn a_video_may_run_five_minutes_with_or_without_scenes() {
    let plain = JobFixture::new();
    // A plain two-minute replay is accepted now: the camera stays fixed and the job starts.
    let started = plain
        .call(
            "export",
            json!({"format":"mp4","seconds":120,"camera":"fixed"}),
        )
        .unwrap();
    assert_eq!(started["camera"], "fixed");
    let _ = plain.call("wait", json!({"seconds":30}));
    let long = plain
        .call(
            "export",
            json!({"format":"mp4","seconds":301,"camera":"fixed"}),
        )
        .unwrap_err();
    assert!(long.to_string().contains("300"), "{long}");

    let framed = JobFixture::new();
    three_frames(&framed);
    // Scenes share the same five-minute ceiling.
    let long = framed
        .call("export", json!({"format":"mp4","seconds":301}))
        .unwrap_err();
    assert!(long.to_string().contains("300"), "{long}");
}

#[test]
fn pages_per_scene_is_a_pdf_of_the_whole_drawing_and_is_refused_otherwise() {
    let plain = JobFixture::new();
    plain.shape(0, "box").unwrap();
    let none = plain
        .call("export", json!({"format":"pdf","pages":"scenes"}))
        .unwrap_err();
    assert!(none.to_string().contains("no scenes or frames"), "{none}");

    let framed = JobFixture::new();
    three_frames(&framed);
    let picture = framed
        .call("export", json!({"format":"png","pages":"scenes"}))
        .unwrap_err();
    assert!(picture.to_string().contains("PDF only"), "{picture}");
    // scope "scenes" with pages "scenes" is the deck itself, so it is not refused for its scope.
    if let Err(deck) = framed.call(
        "export",
        json!({"format":"pdf","pages":"scenes","scope":"scenes"}),
    ) {
        assert!(!deck.to_string().contains("\"scope\""), "{deck}");
    }
    let scoped = framed
        .call(
            "export",
            json!({"format":"pdf","pages":"scenes","scope":"outside"}),
        )
        .unwrap_err();
    assert!(scoped.to_string().contains("slide deck"), "{scoped}");
    let cropped = framed
        .call(
            "export",
            json!({"format":"pdf","pages":"scenes","crop":"page"}),
        )
        .unwrap_err();
    assert!(
        cropped.to_string().contains("crop does not apply"),
        "{cropped}"
    );
    let window = framed
        .call(
            "export",
            json!({"format":"pdf","pages":"scenes","chrome":true}),
        )
        .unwrap_err();
    assert!(
        window.to_string().contains("not the app window"),
        "{window}"
    );
    let replay = framed
        .call("export", json!({"format":"pdf","rest":"first"}))
        .unwrap_err();
    assert!(replay.to_string().contains("not a replay"), "{replay}");
    let unknown = framed
        .call("export", json!({"format":"pdf","pages":"slides"}))
        .unwrap_err();
    assert!(unknown.to_string().contains("pages"), "{unknown}");
}

#[test]
fn speed_and_scene_hold_are_validated_before_a_render_starts() {
    let plain = JobFixture::new();
    plain.shape(0, "box").unwrap();
    let both = plain
        .call("export", json!({"format":"mp4","seconds":8,"speed":2}))
        .unwrap_err();
    assert!(
        both.to_string().contains("either seconds or speed"),
        "{both}"
    );
    for speed in [0.1_f64, 11.0] {
        let error = plain
            .call("export", json!({"format":"mp4","speed":speed}))
            .unwrap_err();
        assert!(error.to_string().contains("0.25–10"), "{error}");
    }
    let picture = plain
        .call("export", json!({"format":"png","speed":2}))
        .unwrap_err();
    assert!(picture.to_string().contains("MP4 and GIF"), "{picture}");
    let fixed_hold = plain
        .call("export", json!({"format":"mp4","scene_hold":2}))
        .unwrap_err();
    assert!(
        fixed_hold.to_string().contains("follows scenes"),
        "{fixed_hold}"
    );
    let too_long = plain
        .call("export", json!({"format":"mp4","scene_hold":31}))
        .unwrap_err();
    assert!(too_long.to_string().contains("0–30"), "{too_long}");
    // A small drawing at 4x is under two seconds and is still a valid speed-driven video.
    let started = plain
        .call("export", json!({"format":"mp4","speed":4}))
        .expect("a short speed-driven video starts");
    assert_eq!(started["status"], "running");
    let _ = plain.call("wait", json!({"seconds":30}));
}

#[test]
fn the_scenes_camera_needs_scenes_or_frames_and_captions_need_scenes() {
    let empty = JobFixture::new();
    let error = empty
        .call("export", json!({"format":"mp4","camera":"scenes"}))
        .unwrap_err();
    assert!(error.to_string().contains("no scenes or frames"), "{error}");
    let captions = empty
        .call("export", json!({"format":"mp4","captions":true}))
        .unwrap_err();
    assert!(captions.to_string().contains("Captions"), "{captions}");
    let bad = empty
        .call("export", json!({"format":"mp4","camera":"zoom"}))
        .unwrap_err();
    assert!(bad.to_string().contains("camera"), "{bad}");
}

#[test]
fn the_export_style_is_draw_or_slides_and_slides_are_checked_before_a_render() {
    let fixture = JobFixture::new();
    let shaped = fixture.shape(0, "box").unwrap();
    let placed = fixture
        .call(
            "scenes",
            json!({"revision": shaped["revision"], "set": [
                {"at": [0, 0], "box": [300, 200]},
                {"at": [400, 0], "box": [300, 200]},
            ]}),
        )
        .unwrap();
    assert_eq!(placed["scenes"][0]["show_for"], 5.0);
    let refused = |args: Value| fixture.call("export", args).unwrap_err().to_string();
    // Slides draw nothing, so a speed is refused.
    let speed = refused(json!({"format":"mp4","camera":"scenes","style":"slides","speed":2}));
    assert!(speed.contains("Slides draw nothing"), "{speed}");
    // A picture is not a slideshow.
    let picture = refused(json!({"format":"png","style":"slides"}));
    assert!(picture.contains("MP4 or GIF"), "{picture}");
    // A fixed camera would be one still frame.
    let fixed = refused(json!({"format":"mp4","camera":"fixed","style":"slides"}));
    assert!(fixed.contains("fixed"), "{fixed}");
    // In slides, scene_hold is the time on screen: 0.5 to 120 seconds.
    let hold = refused(json!({"format":"mp4","camera":"scenes","style":"slides","scene_hold":0.2}));
    assert!(hold.contains("0.5"), "{hold}");
    // A length too short for the glides and the minimum slide times names the shortest.
    let short = refused(json!({"format":"mp4","camera":"scenes","style":"slides","seconds":2}));
    assert!(short.contains("need at least"), "{short}");
    let unknown = refused(json!({"format":"mp4","style":"dance"}));
    assert!(unknown.contains("style"), "{unknown}");
}

#[test]
fn each_export_gets_its_own_file() {
    let dir = scratch("own-file");
    let first = export_file(&dir, "drawing", "png");
    fs::write(&first, b"one").unwrap();
    let page = export_file(&dir, "page", "png");
    fs::write(&page, b"two").unwrap();
    let second = export_file(&dir, "drawing", "png");
    assert_ne!(first, second);
    assert_ne!(first, page);
    assert!(first.extension().is_some_and(|e| e == "png"));
    assert!(
        first
            .file_name()
            .unwrap()
            .to_string_lossy()
            .contains("drawing")
    );
    assert!(page.file_name().unwrap().to_string_lossy().contains("page"));
    assert_eq!(first.parent(), Some(dir.as_path()));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_crop_by_scene_id_exports_exactly_the_scene_wherever_it_sits() {
    let mut d = Document::default();
    let mut scene = crate::scene::Element::new("scene", 0.0, 0.0);
    scene.id = "c".into();
    (scene.x, scene.y, scene.w, scene.h) = (400.0, 300.0, 300.0, 200.0);
    d.elements.push(scene);
    // The export takes the scene's [x, y, w, h] as its target and frames exactly that.
    let target = crate::canvas_api::scenes::frame_of(&d, "c").unwrap();
    assert_eq!(target, [400.0, 300.0, 300.0, 200.0]);
    let shown = plan::frame(target, None, None, 1600).world;
    assert!(geometry::inside(target, shown, 0.5), "{shown:?}");
    assert!(
        (shown[0] - 400.0).abs() < 0.5 && (shown[1] - 300.0).abs() < 0.5,
        "{shown:?}"
    );
}

#[test]
fn a_paced_export_that_runs_past_a_minute_says_so_in_its_answer() {
    let f = JobFixture::new();
    // A long zigzag of ink: at a quarter of natural pace it plays for well over a minute.
    let points: Vec<[f32; 2]> = (0..3000)
        .map(|i| [(i * 37 % 1000) as f32, (i * 53 % 800) as f32])
        .collect();
    f.call("draw", json!({"revision":0,"strokes":[{"points": points}]}))
        .unwrap();
    let started = f
        .call(
            "export",
            json!({"format":"mp4","speed":0.25,"camera":"fixed"}),
        )
        .unwrap();
    let notes = started["notes"].to_string();
    assert!(
        notes.contains("At speed 0.25 this replay lasts") && notes.contains("pass seconds"),
        "{notes}"
    );
    // The export runs on in the background and writes into the job folder; let it end before the
    // fixture removes that folder, as the other video tests do.
    let _ = f.call("wait", json!({"seconds":30}));
}

#[test]
fn a_long_paced_video_says_how_long_it_lasts_and_how_to_fix_it() {
    assert_eq!(
        long_replay_note(Some(ExportFormat::Mp4), false, 124.0, Some(1.0)).as_deref(),
        Some("At speed 1 this replay lasts 124 s; pass seconds for a fixed length.")
    );
    // A slideshow's length comes from its slides, with no speed.
    assert_eq!(
        long_replay_note(Some(ExportFormat::Gif), false, 90.0, None).as_deref(),
        Some("This replay lasts 90 s; pass seconds for a fixed length.")
    );
    // Exactly a minute is not long; a length asked for is never noted; stills are not videos.
    assert_eq!(
        long_replay_note(Some(ExportFormat::Mp4), false, 60.0, Some(1.0)),
        None
    );
    assert_eq!(
        long_replay_note(Some(ExportFormat::Mp4), true, 124.0, Some(1.0)),
        None
    );
    assert_eq!(
        long_replay_note(Some(ExportFormat::Png), false, 124.0, Some(1.0)),
        None
    );
    assert_eq!(long_replay_note(None, false, 124.0, None), None);
}

#[test]
fn every_format_including_video_is_named_with_its_scope() {
    let dir = scratch("scoped-names");
    for extension in ["png", "svg", "pdf", "mp4", "gif"] {
        let scoped = export_file(&dir, &export_label("drawing", "scenes"), extension);
        fs::write(&scoped, b"x").unwrap();
        let name = scoped.file_name().unwrap().to_string_lossy().into_owned();
        assert!(
            name.starts_with("export-drawing-scenes-001."),
            "{extension}: {name}"
        );
        let whole = export_file(&dir, &export_label("drawing", "everything"), extension);
        let name = whole.file_name().unwrap().to_string_lossy().into_owned();
        assert!(
            name.starts_with("export-drawing-001."),
            "{extension}: {name}"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn export_names_cannot_escape_the_folder() {
    let dir = scratch("names");
    let path = export_file(&dir, "../../x y", "svg");
    assert_eq!(path.parent(), Some(dir.as_path()));
    assert!(
        path.file_name()
            .unwrap()
            .to_string_lossy()
            .ends_with(".svg")
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn script_is_listed_and_routed_only_when_enabled() {
    let f = JobFixture::new();
    let entry = |on: bool| {
        script::force_enabled(Some(on));
        crate::canvas_api::tools(Profile::Headless)
            .into_iter()
            .filter(|t| t["name"] == "script")
            .collect::<Vec<Value>>()
    };
    let code = json!({"id": f.id, "revision": 0, "code": "return 1"});

    // Listed whether or not scripting is on: the list never moves with the gate.
    assert_eq!(entry(false).len(), 1);
    // Off, the script tool still routes and fails closed with the reason (never a direct tool instead).
    script::force_enabled(Some(false));
    let refused = tool(&f.service, "script", &code).expect("the script tool routes while off");
    assert_eq!(refused["isError"], true, "{refused}");
    assert!(
        refused.to_string().contains("turned off"),
        "the refusal names the cause: {refused}"
    );
    assert!(crate::canvas_api::instructions(Profile::Headless).contains("script"));

    let listed = entry(true);
    assert_eq!(listed.len(), 1, "the script tool is listed once");
    // The id and revision are optional: a service-level run (no drawing) takes code alone.
    let required = listed[0]["inputSchema"]
        .get("required")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for name in ["id", "revision", "code"] {
        assert!(
            !required.contains(&json!(name)),
            "{name} is required: {required:?}"
        );
    }
    // No field is required: `script {cancel: job}` names a background job, not a drawing, and needs
    // no id or revision (headless/script_jobs.rs).
    assert!(
        listed[0]["inputSchema"].get("required").is_none(),
        "{}",
        listed[0]
    );
    assert_eq!(
        listed[0]["inputSchema"]["properties"]["code"]["maxLength"],
        200_000
    );
    assert!(crate::canvas_api::instructions(Profile::Headless).contains("script"));
    script::force_enabled(None);
}

#[test]
fn script_refuses_bad_arguments_before_it_runs_anything() {
    let f = JobFixture::new();
    script::force_enabled(Some(true));
    let revision = f.call("get_state", json!({})).unwrap()["revision"]
        .as_u64()
        .unwrap();
    let code = "canvas.shapes({shapes:[]}); return 1";

    let missing = f
        .call("script", json!({"code": code}))
        .unwrap_err()
        .to_string();
    assert!(missing.contains("revision is required"), "{missing}");

    // A stale revision runs the program read-only: its write is refused and nothing is saved.
    let stale = f
        .call("script", json!({"revision": revision + 7, "code": code}))
        .unwrap_or_else(|refusal| refusal);
    assert_eq!(stale["ok"], false, "{stale}");
    assert_eq!(stale["read_only"], true, "{stale}");
    assert!(
        stale.to_string().contains("only reads the drawing"),
        "{stale}"
    );

    let no_code = f
        .call("script", json!({"revision": revision}))
        .unwrap_err()
        .to_string();
    assert!(no_code.contains("code is required"), "{no_code}");

    let not_text = f
        .call("script", json!({"revision": revision, "code": 5}))
        .unwrap_err()
        .to_string();
    assert!(not_text.contains("code is required"), "{not_text}");

    let long = "x".repeat(script::MAX_SOURCE + 1);
    let too_long = f
        .call("script", json!({"revision": revision, "code": long}))
        .unwrap_err()
        .to_string();
    assert!(too_long.contains("longer than"), "{too_long}");

    assert_eq!(
        f.call("get_state", json!({})).unwrap()["revision"],
        revision
    );
    script::force_enabled(None);
}

#[test]
fn a_library_and_memory_carry_from_one_script_to_the_next_and_a_failure_keeps_neither() {
    let f = JobFixture::new();
    script::force_enabled(Some(true));
    let revision = f.call("get_state", json!({})).unwrap()["revision"].clone();
    let set = f
            .call(
                "script",
                json!({"revision": revision, "library": "function box(id, x) { return { id, kind: 'rect', at: [x, 0], box: [40, 30] } }"}),
            )
            .unwrap();
    assert_eq!(set["ok"], true, "{set}");
    assert_eq!(set["library_lines"], 1);
    let used = f
            .call(
                "script",
                json!({"revision": set["revision"], "code": "canvas.shapes({ shapes: [box('a', 0), box('b', 60)] }); memory.set('made', ['a', 'b']); return memory.get('made').length"}),
            )
            .unwrap();
    assert_eq!(used["value"], 2, "{used}");
    assert_eq!(used["memory_keys"][0], "made");
    // A failing run changes neither the library nor the memory.
    let failed = f
            .call(
                "script",
                json!({"revision": used["revision"], "library": "function box() { return 1 }", "code": "memory.set('made', []); throw new Error('no')", "on_error": "rollback"}),
            )
            .unwrap_err();
    assert_eq!(failed["rolled_back"], true, "{failed}");
    let after = f
            .call(
                "script",
                json!({"revision": used["revision"], "code": "return [box('c', 0).kind, memory.get('made').length]"}),
            )
            .unwrap();
    assert_eq!(after["value"], json!(["rect", 2]), "{after}");
    script::force_enabled(None);
}

#[test]
fn script_adds_three_shapes_as_one_saved_revision() {
    let f = JobFixture::new();
    script::force_enabled(Some(true));
    let before = f.call("get_state", json!({})).unwrap()["revision"]
        .as_u64()
        .unwrap();
    let code = "for (let i = 0; i < 3; i++) canvas.shapes({shapes:[{id:'b'+i, kind:'rect', at:[i*100,0], box:[80,50]}]}); return canvas.ids().length";
    let out = f
        .call("script", json!({"revision": before, "code": code}))
        .unwrap();
    assert_eq!(out["ok"], true, "{out}");
    assert_eq!(out["calls"], 4, "three shapes and one ids()");
    let revision = out["revision"].as_u64().unwrap();
    assert!(revision > before);

    let state = f.call("get_state", json!({})).unwrap();
    assert_eq!(state["revision"], revision);
    let shown = state.to_string();
    for id in ["b0", "b1", "b2"] {
        assert!(shown.contains(&format!("\"{id}\"")), "{id} is not shown");
    }
    // The save is on disk, so a fresh open reads the three elements back.
    let saved: Value = serde_json::from_slice(&fs::read(&f.path).unwrap()).unwrap();
    assert_eq!(saved["elements"].as_array().unwrap().len(), 3);
    script::force_enabled(None);
}

#[test]
fn by_default_a_script_that_throws_keeps_and_saves_what_ran_before() {
    let f = JobFixture::new();
    script::force_enabled(Some(true));
    script::force_engine(Some("rust"));
    let before = f.call("get_state", json!({})).unwrap()["revision"]
        .as_u64()
        .unwrap();
    let code = "canvas.shapes({shapes:[{id:'kept', kind:'rect', at:[0,0], box:[80,50]}]}); throw new Error('boom')";
    let err = f
        .call("script", json!({"revision": before, "code": code}))
        .unwrap_err();
    assert_eq!(err["kept"], true, "{err}");
    assert_eq!(err["rolled_back"], false);
    let revision = err["revision"].as_u64().unwrap();
    assert!(revision > before);
    let saved = fs::read_to_string(&f.path).unwrap();
    assert!(saved.contains("\"kept\""), "the kept shape is on disk");
    script::force_engine(None);
    script::force_enabled(None);
}

#[test]
fn interrupted_script_sidecars_follow_the_checked_drawing_revision() {
    let f = JobFixture::new();
    let dir = f.path.parent().unwrap();
    let rev = f.call("get_state", json!({})).unwrap()["revision"]
        .as_u64()
        .unwrap();
    let checkpoint = |label: &str| ScriptCheckpoint {
        library: format!("function {label}() {{}}"),
        memory: serde_json::from_value(json!({"which": label})).unwrap(),
        session: Some(STANDARD.encode(label.as_bytes())),
        spec: None,
    };
    let put = |before_revision, after_revision| {
        let journal = ScriptJournal::document(
            before_revision,
            after_revision,
            checkpoint("old"),
            checkpoint("new"),
        );
        fs::write(
            dir.join(SCRIPT_JOURNAL),
            serde_json::to_vec(&journal).unwrap(),
        )
        .unwrap();
    };
    // The document has not committed: even partially written new files go back.
    put(rev, rev + 1);
    fs::write(dir.join(SCRIPT_MEMORY), b"corrupt partial state").unwrap();
    f.call("get_state", json!({})).unwrap();
    let state = script_context(dir).unwrap();
    assert_eq!(state.memory["which"], "old");
    assert_eq!(state.session.as_deref(), Some(&b"old"[..]));
    assert!(!dir.join(SCRIPT_JOURNAL).exists());

    // The document committed: complete all sidecars from the new checkpoint.
    put(rev + 1, rev);
    // Simulate a filesystem error after the earlier sidecars have been written.
    fs::remove_file(dir.join(SCRIPT_SESSION)).unwrap();
    fs::create_dir(dir.join(SCRIPT_SESSION)).unwrap();
    assert!(f.call("get_state", json!({})).is_err());
    assert!(
        dir.join(SCRIPT_JOURNAL).exists(),
        "failed recovery lost its journal"
    );
    fs::remove_dir(dir.join(SCRIPT_SESSION)).unwrap();
    f.call("get_state", json!({})).unwrap();
    let state = script_context(dir).unwrap();
    assert_eq!(state.memory["which"], "new");
    assert_eq!(state.session.as_deref(), Some(&b"new"[..]));
    assert!(state.library.contains("function new"));

    // Neither revision matches: refuse rather than guessing or deleting evidence.
    put(rev + 1, rev + 2);
    assert!(f.call("get_state", json!({})).is_err());
    assert!(dir.join(SCRIPT_JOURNAL).exists());
}

#[test]
fn interrupted_sidecar_only_scripts_follow_the_sidecar_generation() {
    let f = JobFixture::new();
    let dir = f.path.parent().unwrap();
    let rev = f.call("get_state", json!({})).unwrap()["revision"]
        .as_u64()
        .unwrap();
    let checkpoint = |label: &str| ScriptCheckpoint {
        library: format!("function {label}() {{}}"),
        memory: serde_json::from_value(json!({"which": label})).unwrap(),
        session: Some(STANDARD.encode(label.as_bytes())),
        spec: None,
    };
    // A run that changed no element journals its sidecar generations at one drawing revision.
    let put = |revision: u64, before_generation, after_generation| {
        let journal = ScriptJournal {
            before_revision: revision,
            after_revision: revision,
            before_generation,
            after_generation,
            before: checkpoint("old"),
            after: checkpoint("new"),
        };
        fs::write(
            dir.join(SCRIPT_JOURNAL),
            serde_json::to_vec(&journal).unwrap(),
        )
        .unwrap();
    };
    let generation = |value: Option<&str>| match value {
        Some(text) => fs::write(dir.join(SCRIPT_GENERATION), text).unwrap(),
        None => {
            let _ = fs::remove_file(dir.join(SCRIPT_GENERATION));
        }
    };
    // The commit point (the generation file) was never written: the old checkpoint, even when
    // partly written new files are there.
    put(rev, 0, 1);
    generation(None);
    fs::write(dir.join(SCRIPT_MEMORY), b"corrupt partial state").unwrap();
    f.call("get_state", json!({})).unwrap();
    let state = script_context(dir).unwrap();
    assert_eq!(state.memory["which"], "old");
    assert_eq!(state.session.as_deref(), Some(&b"old"[..]));
    assert!(!dir.join(SCRIPT_JOURNAL).exists());
    assert!(!dir.join(SCRIPT_GENERATION).exists(), "nothing committed");

    // The generation was committed: the new checkpoint completes, whatever the files hold.
    put(rev, 0, 1);
    generation(Some("1"));
    fs::write(dir.join(SCRIPT_MEMORY), b"corrupt partial state").unwrap();
    f.call("get_state", json!({})).unwrap();
    let state = script_context(dir).unwrap();
    assert_eq!(state.memory["which"], "new");
    assert_eq!(state.session.as_deref(), Some(&b"new"[..]));
    assert!(state.library.contains("function new"));
    assert!(!dir.join(SCRIPT_JOURNAL).exists());
    assert_eq!(
        fs::read_to_string(dir.join(SCRIPT_GENERATION)).unwrap(),
        "1"
    );

    // The generation was committed and a sidecar file cannot be written during recovery: the open
    // refuses and keeps the journal; once the file can be written, the new checkpoint completes.
    put(rev, 1, 2);
    generation(Some("2"));
    fs::remove_file(dir.join(SCRIPT_MEMORY)).unwrap();
    fs::create_dir(dir.join(SCRIPT_MEMORY)).unwrap();
    assert!(f.call("get_state", json!({})).is_err());
    assert!(
        dir.join(SCRIPT_JOURNAL).exists(),
        "a failed recovery lost its journal"
    );
    fs::remove_dir(dir.join(SCRIPT_MEMORY)).unwrap();
    f.call("get_state", json!({})).unwrap();
    let state = script_context(dir).unwrap();
    assert_eq!(state.memory["which"], "new");
    assert!(!dir.join(SCRIPT_JOURNAL).exists());

    // A generation the journal names neither way: refuse, and keep the evidence.
    put(rev, 1, 2);
    generation(Some("7"));
    assert!(f.call("get_state", json!({})).is_err());
    assert!(dir.join(SCRIPT_JOURNAL).exists());

    // A corrupt generation file: refuse, and keep the journal.
    generation(Some("not a number"));
    assert!(f.call("get_state", json!({})).is_err());
    assert!(dir.join(SCRIPT_JOURNAL).exists());

    // The drawing is not where the sidecar-only run started: refuse rather than apply it.
    put(rev + 1, 1, 2);
    generation(Some("2"));
    assert!(f.call("get_state", json!({})).is_err());
    assert!(dir.join(SCRIPT_JOURNAL).exists());

    // Once the evidence is cleared by hand, the drawing opens again, on the generation it names.
    fs::remove_file(dir.join(SCRIPT_JOURNAL)).unwrap();
    generation(Some("1"));
    f.call("get_state", json!({})).unwrap();
}

#[test]
fn switching_to_rust_invalidates_a_stale_typescript_session() {
    let Some(fake) = script_ts::testing::fake() else {
        return;
    };
    let f = JobFixture::new();
    script::force_enabled(Some(true));
    script::force_engine(Some("ts"));
    script_ts::force_runtime(Some(Some(fake.runtime.clone())));
    script_ts::force_bundle(Some(fake.bundle.clone()));
    let rev = f.call("get_state", json!({})).unwrap()["revision"].clone();
    let first = f
        .call("script", json!({"revision":rev,"code":"first"}))
        .unwrap();
    let session = f.path.parent().unwrap().join(SCRIPT_SESSION);
    assert!(session.exists());
    script::force_engine(Some("rust"));
    let rust = f
        .call(
            "script",
            json!({"revision":first["revision"],"code":"memory.set('rust', true)"}),
        )
        .unwrap();
    assert!(!session.exists());
    script::force_engine(Some("ts"));
    let next = f
        .call("script", json!({"revision":rust["revision"],"code":"next"}))
        .unwrap();
    assert!(next["value"]["session_in"].is_null(), "{next}");
    script::force_enabled(None);
    script::force_engine(None);
    script_ts::force_runtime(None);
    script_ts::force_bundle(None);
}

#[test]
fn a_script_that_throws_saves_nothing() {
    let f = JobFixture::new();
    script::force_enabled(Some(true));
    let before = f.call("get_state", json!({})).unwrap()["revision"]
        .as_u64()
        .unwrap();
    let bytes = fs::read(&f.path).unwrap();
    let code = "canvas.shapes({shapes:[{id:'rolled-back', kind:'rect', at:[0,0], box:[80,50]}]}); throw new Error('boom')";
    let err = f
        .call(
            "script",
            json!({"revision": before, "code": code, "on_error": "rollback"}),
        )
        .unwrap_err();
    assert_eq!(err["ok"], false, "{err}");
    assert_eq!(err["rolled_back"], true);
    assert_eq!(err["revision"], before);

    let state = f.call("get_state", json!({})).unwrap();
    assert_eq!(state["revision"], before);
    assert!(!state.to_string().contains("rolled-back"));
    assert_eq!(fs::read(&f.path).unwrap(), bytes, "the file was rewritten");
    script::force_enabled(None);
}
#[test]
fn a_script_that_succeeds_keeps_its_engine_session_and_a_failure_keeps_the_old_one() {
    let Some(fake) = script_ts::testing::fake() else {
        eprintln!("skipped: no bun or node to run the fake engine");
        return;
    };
    let f = JobFixture::new();
    script::force_enabled(Some(true));
    script::force_engine(Some("ts"));
    script_ts::force_runtime(Some(Some(fake.runtime.clone())));
    script_ts::force_bundle(Some(fake.bundle.clone()));
    let session = f.path.parent().unwrap().join(SCRIPT_SESSION);
    let revision = f.call("get_state", json!({})).unwrap()["revision"].clone();

    let first = f
        .call("script", json!({"revision": revision, "code": "return 1"}))
        .unwrap();
    assert_eq!(first["ok"], true, "{first}");
    assert_eq!(first["engine"], "ts");
    assert_eq!(first["session"], true);
    let saved = fs::read(&session).unwrap();
    assert!(saved.starts_with(&b"bytes-of-run-"[..]));

    let failed = f
        .call(
            "script",
            json!({"revision": first["revision"], "code": "fail", "on_error": "rollback"}),
        )
        .unwrap_err();
    assert_eq!(failed["rolled_back"], true, "{failed}");
    assert_eq!(failed["engine"], "ts");
    assert!(failed.get("session").is_none(), "{failed}");
    assert_eq!(
        fs::read(&session).unwrap(),
        saved,
        "a failed run wrote the session"
    );

    let reset = f
        .call(
            "script",
            json!({"revision": first["revision"], "code": "return 3", "reset": true}),
        )
        .unwrap();
    assert_eq!(reset["value"]["reset_in"], true, "{reset}");
    assert_ne!(fs::read(&session).unwrap(), saved);

    script::force_enabled(None);
    script::force_engine(None);
    script_ts::force_runtime(None);
    script_ts::force_bundle(None);
}

#[test]
fn granular_clears_persist_with_their_checkpoint_only() {
    let f = JobFixture::new();
    script::force_enabled(Some(true));
    script::force_engine(Some("rust"));
    let mut revision = f.call("get_state", json!({})).unwrap()["revision"]
        .as_u64()
        .unwrap();
    let call = |args: Value| f.call("script", args);
    // Seed a library and a memory entry.
    let seeded = call(json!({"revision": revision, "code": "memory.set('a', 1); return helper()", "library": "function helper() { return 7 }"})).unwrap();
    assert_eq!(seeded["value"], 7, "{seeded}");
    assert_eq!(seeded["memory_keys"], json!(["a"]));
    revision = seeded["revision"].as_u64().unwrap();
    // Clearing memory alone leaves the library working.
    let cleared = call(json!({"revision": revision, "code": "return [memory.get('a'), helper()]", "clear": ["memory"]})).unwrap();
    assert_eq!(cleared["value"], json!([null, 7]), "{cleared}");
    assert_eq!(cleared["clear"], json!(["memory"]));
    assert_eq!(cleared["clear_persisted"], true);
    revision = cleared["revision"].as_u64().unwrap();
    // A rolled-back failure does not persist its clear: the library survives.
    let failed = call(json!({"revision": revision, "code": "return helper()", "clear": ["library"], "on_error": "rollback"})).unwrap_err();
    // helper still exists for this run (the clear applies to what the run starts from is
    // beside the point): with rollback the saved library is untouched either way below.
    let _ = failed;
    let still = call(json!({"revision": revision, "code": "return helper()"})).unwrap();
    assert_eq!(still["value"], 7, "{still}");
    revision = still["revision"].as_u64().unwrap();
    // A successful clear of the library persists on its own (no code needed).
    let gone = call(json!({"revision": revision, "clear": ["library"]})).unwrap();
    assert_eq!(gone["clear_persisted"], true, "{gone}");
    revision = gone["revision"].as_u64().unwrap();
    let broken = call(json!({"revision": revision, "code": "return helper()"}));
    assert!(broken.is_err(), "helper survived its clear: {broken:?}");
    // Bad clear values are refused before anything runs.
    for bad in [json!(["bogus"]), json!("memory"), json!([1])] {
        let refused = call(json!({"revision": revision, "code": "return 1", "clear": bad}));
        assert!(refused.is_err(), "{bad} accepted");
    }
    // Library and clear-library together conflict.
    let conflict = call(
        json!({"revision": revision, "code": "return 1", "library": "function g() {}", "clear": ["library"]}),
    );
    assert!(conflict.is_err(), "{conflict:?}");
    script::force_engine(None);
    script::force_enabled(None);
}

#[test]
fn scripts_on_two_drawings_run_in_parallel() {
    let Some(fake) = script_ts::testing::fake() else {
        eprintln!("skipped: no bun or node to run the fake engine");
        return;
    };
    // The rendezvous fake only answers once both drawings' runs have started, so a
    // serialized service (or a one-worker pool) cannot pass: the first run would time
    // out waiting for the second.
    let dir = fake.bundle.parent().unwrap().join("rendezvous");
    fs::create_dir_all(&dir).unwrap();
    let bundle = r#"import readline from "node:readline";
import fs from "node:fs";
const dir = "__DIR__";
const send = (m) => process.stdout.write(JSON.stringify(m) + "\n");
const runs = new Map();
send({ type: "ready", engine: "fake", version: "rendezvous", api: 2, pid: process.pid });
readline.createInterface({ input: process.stdin }).on("line", (line) => {
  const message = JSON.parse(line);
  if (message.type === "run") {
    fs.writeFileSync(dir + "/started-" + message.key, "x");
    let saw = false;
    const start = Date.now();
    while (Date.now() - start < 5000) {
      if (fs.readdirSync(dir).filter((n) => n.startsWith("started-")).length >= 2) { saw = true; break; }
      Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 10);
    }
    runs.set(message.run, saw);
    send({ type: "call", run: message.run, call: 1, tool: "shapes",
      args: { shapes: [{ id: "rr" + message.run + "-" + process.pid, kind: "rect", at: [0, 0], box: [80, 50] }] } });
  } else if (message.type === "reply") {
    send({ type: "done", run: message.run, ok: true,
      value: { saw_other: runs.get(message.run), pid: process.pid },
      logs: [], memory: {}, session: Buffer.from("s").toString("base64") });
    runs.delete(message.run);
  }
});
"#
        .replace("__DIR__", &dir.to_string_lossy());
    fs::write(&fake.bundle, bundle).unwrap();
    let f = JobFixture::new();
    let second = run(&f.service, "canvas_open", json!({"title": "Second"})).unwrap();
    let second_id = second["id"].as_str().unwrap().to_owned();
    script::force_enabled(Some(true));
    let first_rev = f.call("get_state", json!({})).unwrap()["revision"].clone();
    let second_rev =
        run(&f.service, "get_state", json!({"id": second_id.clone()})).unwrap()["revision"].clone();
    let first_id = f.id.clone();
    let runtime = fake.runtime.clone();
    let bundle_path = fake.bundle.clone();
    let service = &f.service;
    let (one, two) = std::thread::scope(|scope| {
        let first = scope.spawn(|| {
            script::force_enabled(Some(true));
            script_ts::force_runtime(Some(Some(runtime.clone())));
            script_ts::force_bundle(Some(bundle_path.clone()));
            script::force_engine(Some("ts"));
            run(
                service,
                "script",
                json!({"id": first_id.clone(), "revision": first_rev, "code": "return 1"}),
            )
        });
        let second = scope.spawn(|| {
            script::force_enabled(Some(true));
            script_ts::force_runtime(Some(Some(runtime.clone())));
            script_ts::force_bundle(Some(bundle_path.clone()));
            script::force_engine(Some("ts"));
            run(
                service,
                "script",
                json!({"id": second_id.clone(), "revision": second_rev, "code": "return 1"}),
            )
        });
        (first.join().unwrap(), second.join().unwrap())
    });
    let one = one.unwrap();
    let two = two.unwrap();
    assert_eq!(
        one["value"]["saw_other"], true,
        "first run never saw the second: {one}"
    );
    assert_eq!(
        two["value"]["saw_other"], true,
        "second run never saw the first: {two}"
    );
    assert_eq!(one["engine"], "ts");
    assert_eq!(one["engine_info"]["api"], 2);
    assert_eq!(one["engine_info"]["version"], "rendezvous");
    script::force_enabled(None);
    script::force_engine(None);
    script_ts::force_runtime(None);
    script_ts::force_bundle(None);
}

#[test]
fn a_crashing_runtime_fails_the_script_and_the_next_one_recovers() {
    let Some(fake) = script_ts::testing::fake() else {
        eprintln!("skipped: no bun or node to run the fake engine");
        return;
    };
    fs::write(
            &fake.bundle,
            "process.stdout.write(JSON.stringify({type:'ready',version:'x',api:2})+'\\n'); process.stdin.on('data', () => process.exit(3)); setInterval(() => {}, 1000);",
        )
        .unwrap();
    let f = JobFixture::new();
    script::force_enabled(Some(true));
    script::force_engine(Some("ts"));
    script_ts::force_runtime(Some(Some(fake.runtime.clone())));
    script_ts::force_bundle(Some(fake.bundle.clone()));
    let revision = f.call("get_state", json!({})).unwrap()["revision"].clone();
    let crashed = f
        .call("script", json!({"revision": revision, "code": "return 1"}))
        .unwrap_err();
    assert_eq!(crashed["rolled_back"], true, "{crashed}");
    assert_eq!(crashed["engine"], "ts");
    assert_eq!(
        f.call("get_state", json!({})).unwrap()["revision"],
        revision
    );
    let Some(good) = script_ts::testing::fake() else {
        return;
    };
    script_ts::force_runtime(Some(Some(good.runtime.clone())));
    script_ts::force_bundle(Some(good.bundle.clone()));
    let recovered = f
        .call("script", json!({"revision": revision, "code": "return 1"}))
        .unwrap();
    assert_eq!(recovered["ok"], true, "{recovered}");
    script::force_enabled(None);
    script::force_engine(None);
    script_ts::force_runtime(None);
    script_ts::force_bundle(None);
}

#[test]
fn a_live_get_state_reports_both_scripting_gates_and_the_gateway_advertisement() {
    // The window-side gate is process-wide in tests; hold the scoped lock so
    // no parallel scoped test flips it underneath this bridge. The gateway
    // gate is this thread's script force, and these calls run on this
    // thread, so the overlay reads exactly what dispatch would refuse on.
    let _guard = crate::canvas_api::scoped_script::test_lock();
    crate::canvas_api::scoped_script::force_scoped_on(Some(true));
    let (service, windows, root) = live_service();
    let mut bridge = live::LiveBridge::in_directory(windows, Arc::new(Mutex::new(None)));
    bridge.enable("Fake window").unwrap();
    let asked = std::thread::spawn({
        let service = service.clone();
        move || tool(&service, "canvas_open", &json!({"live": true})).unwrap()
    });
    match bridge.wait_event(Duration::from_secs(5)) {
        Some(live::LiveEvent::Open { reply, .. }) => {
            reply
                .send(Ok(live::LiveScene {
                    document: Document::default(),
                    revision: 0,
                    selection: vec![],
                    pointer: [0.0, 0.0],
                    window: [1200.0, 800.0],
                    dark: false,
                    assets: None,
                    claim: None,
                    other_claims: vec![],
                }))
                .unwrap();
        }
        other => panic!("{other:?}"),
    }
    let opened = asked.join().unwrap();
    assert!(opened.get("isError").is_none(), "{opened}");
    let id = reply_json(&opened)["id"].as_str().unwrap().to_owned();

    let state_caps = |service: &Service, id: &str| -> Value {
        let reply = tool(service, "get_state", &json!({"id": id})).expect("get_state routes");
        assert!(reply.get("isError").is_none(), "{reply}");
        reply_json(&reply)["capabilities"].clone()
    };
    let gateway_names = || -> Vec<String> {
        crate::canvas_api::tools(Profile::Headless)
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect()
    };

    // Both gates on: usable, and the MCP surface is the gateway's actual advertisement (`script`),
    // not the window's live list.
    script::force_enabled(Some(true));
    let expected_fp = crate::canvas_api::registry::fingerprint(Profile::Headless);
    let expected_names = gateway_names();
    let caps = state_caps(&service, &id);
    assert_eq!(caps["profile"], "live", "the draft is the window's: {caps}");
    assert_eq!(caps["connection_profile"], "headless");
    assert_eq!(caps["script"]["gateway_enabled"], true, "{caps}");
    assert_eq!(caps["script"]["window_enabled"], true, "{caps}");
    assert_eq!(caps["script"]["enabled"], true, "{caps}");
    assert_eq!(caps["script"]["usable"], true, "{caps}");
    assert!(caps["script"]["blocked_by"].is_null(), "{caps}");
    assert_eq!(caps["script"]["executor"], "window");
    assert_eq!(
        caps["script"]["engine"], "rust",
        "test runs use the Rust engine: {caps}"
    );
    assert_eq!(caps["mcp"]["fingerprint"], json!(expected_fp), "{caps}");
    assert_eq!(caps["mcp"]["tools"], json!(expected_names), "{caps}");

    // Gateway on, window off: refused at the window, and reported as such.
    crate::canvas_api::scoped_script::force_scoped_on(Some(false));
    let caps = state_caps(&service, &id);
    assert_eq!(caps["script"]["gateway_enabled"], true, "{caps}");
    assert_eq!(caps["script"]["window_enabled"], false, "{caps}");
    assert_eq!(caps["script"]["enabled"], false, "{caps}");
    assert_eq!(caps["script"]["blocked_by"], "window", "{caps}");
    assert_eq!(caps["script"]["engine"], "none", "{caps}");

    // Gateway off, window on: the gateway refuses before delegating (the
    // script tool unroutes), so usable must be false even though the
    // window executor itself is configured and reports its engine.
    crate::canvas_api::scoped_script::force_scoped_on(Some(true));
    script::force_enabled(Some(false));
    let caps = state_caps(&service, &id);
    assert_eq!(caps["script"]["gateway_enabled"], false, "{caps}");
    assert_eq!(caps["script"]["window_enabled"], true, "{caps}");
    assert_eq!(caps["script"]["enabled"], false, "{caps}");
    assert_eq!(caps["script"]["blocked_by"], "gateway", "{caps}");
    assert_eq!(
        caps["script"]["engine"], "rust",
        "executor facts survive: {caps}"
    );
    let refused = tool(
        &service,
        "script",
        &json!({"id": id, "revision": 0, "code": "return 1"}),
    )
    .expect("the script tool routes while the gateway is off");
    assert_eq!(refused["isError"], true, "{refused}");
    assert!(
        refused.to_string().contains("turned off"),
        "the refusal names the gateway's gate: {refused}"
    );

    // Both off: the gateway is the reported blocker.
    crate::canvas_api::scoped_script::force_scoped_on(Some(false));
    let caps = state_caps(&service, &id);
    assert_eq!(caps["script"]["enabled"], false, "{caps}");
    assert_eq!(caps["script"]["blocked_by"], "gateway", "{caps}");
    assert_eq!(caps["script"]["engine"], "none", "{caps}");

    // Scripting on again: the live get_state reports the one-tool list the client received.
    crate::canvas_api::scoped_script::force_scoped_on(Some(true));
    script::force_enabled(Some(true));
    let caps = state_caps(&service, &id);
    assert_eq!(caps["mcp"]["profile"], "script", "{caps}");
    assert_eq!(caps["mcp"]["tools"], json!(["script"]), "{caps}");
    assert_eq!(caps["mcp"]["fingerprint"], json!(expected_fp), "{caps}");
    assert_eq!(caps["script"]["enabled"], true, "{caps}");

    script::force_enabled(None);
    crate::canvas_api::scoped_script::force_scoped_on(None);
    bridge.disable();
    let _ = fs::remove_dir_all(root);
}

// --- the validation toolkit through the service's `script` tool (docs/next/script-workspaces.md
// sections 4 and 5). Each test runs on both engines: the Rust engine always, the TypeScript engine
// where a JavaScript runtime is installed (the committed bundle is what it runs).

/// The image items a raw tool reply carries after its text.
fn picture_count(reply: &Value) -> usize {
    reply["content"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["type"] == "image")
        .count()
}

/// Runs `each` once per engine that can run here, with scripting on, then restores the defaults.
fn on_each_engine(mut each: impl FnMut(&str)) {
    script::force_enabled(Some(true));
    for engine in ["rust", "ts"] {
        if engine == "ts" && script_ts::testing::fake().is_none() {
            eprintln!("skipped the ts engine: no bun or node here");
            continue;
        }
        script::force_engine(Some(engine));
        each(engine);
    }
    script::force_engine(None);
    script::force_enabled(None);
}

#[test]
fn a_try_then_restore_then_fallback_program_saves_only_the_fallback_on_both_engines() {
    on_each_engine(|engine| {
        let f = JobFixture::new();
        let rev = f.call("get_state", json!({})).unwrap()["revision"]
            .as_u64()
            .unwrap();
        let answer = f
            .call(
                "script",
                json!({"revision": rev, "code": "const sp = canvas.savepoint();
                    canvas.shapes({shapes:[{id:'a1', kind:'rect', at:[0,0], box:[100,60]},
                                           {id:'a2', kind:'rect', at:[200,0], box:[100,60]}]});
                    canvas.restore(sp);
                    canvas.shapes({shapes:[{id:'b1', kind:'rect', at:[0,0], box:[300,60], label:'Plan B'}]});
                    return canvas.ids();"}),
            )
            .unwrap();
        assert_eq!(answer["engine"], engine, "{answer}");
        assert_eq!(answer["ok"], true, "{engine}: {answer}");
        assert_eq!(answer["value"], json!(["b1"]), "{engine}: {answer}");
        // One run, one revision: the savepoint's work never reached the file.
        assert_eq!(answer["revision"].as_u64(), Some(rev + 1), "{engine}");
        let saved = fs::read_to_string(&f.path).unwrap();
        assert!(saved.contains("\"b1\""), "{engine}");
        assert!(
            !saved.contains("\"a1\"") && !saved.contains("\"a2\""),
            "{engine}: the tried layout leaked"
        );
    });
}

#[test]
fn an_apply_fixes_loop_lowers_the_score_before_the_run_saves_on_both_engines() {
    on_each_engine(|engine| {
        let f = JobFixture::new();
        let rev = f.call("get_state", json!({})).unwrap()["revision"]
            .as_u64()
            .unwrap();
        let answer = f
            .call(
                "script",
                json!({"revision": rev, "code": "canvas.shapes({shapes:[{id:'tiny', kind:'rect', at:[40,40], box:[160,30], label:'Quarterly results', font_size:40}]});
                    const before = canvas.score({}).score;
                    for (let pass = 0; pass < 3; pass++) {
                      const report = canvas.inspect({min_severity:'blocking'});
                      if (report.findings.length === 0) break;
                      canvas.applyFixes(report.findings, {});
                    }
                    return { before, after: canvas.score({}).score };"}),
            )
            .unwrap();
        assert_eq!(answer["engine"], engine, "{answer}");
        assert_eq!(answer["ok"], true, "{engine}: {answer}");
        let before = answer["value"]["before"].as_f64().unwrap();
        let after = answer["value"]["after"].as_f64().unwrap();
        assert!(
            after < before,
            "{engine}: the loop did not lower the score: {answer}"
        );
    });
}

#[test]
fn a_failing_checklist_refuses_finish_until_it_passes_on_both_engines() {
    on_each_engine(|engine| {
        let f = JobFixture::new();
        let rev = f.call("get_state", json!({})).unwrap()["revision"]
            .as_u64()
            .unwrap();
        let answer = f
            .call(
                "script",
                json!({"revision": rev, "code": "canvas.shapes({shapes:[{id:'box1', kind:'rect', at:[0,0], box:[120,60], label:'Start'}]});
                    canvas.spec.set({checks:[{check:'ids_exist', ids:['box1','box2'], name:'both boxes'}]});
                    return canvas.spec.check().passed;"}),
            )
            .unwrap();
        assert_eq!(answer["engine"], engine, "{answer}");
        assert_eq!(answer["value"], false, "{engine}: {answer}");
        // The checklist is saved beside the drawing, in the script transaction.
        let dir = f.path.parent().unwrap();
        assert!(
            dir.join(super::script_tx::SCRIPT_SPEC).exists(),
            "{engine}: no saved checklist"
        );
        let refused = f.call("finish", json!({})).unwrap();
        assert_eq!(refused["finished"], false, "{engine}: {refused}");
        let text = refused.to_string();
        assert!(
            text.contains("spec_failed") && text.contains("both boxes"),
            "{engine}: {text}"
        );
        // Adding the missing box lets the gate pass.
        let rev = f.call("get_state", json!({})).unwrap()["revision"]
            .as_u64()
            .unwrap();
        f.call(
            "script",
            json!({"revision": rev, "code": "canvas.shapes({shapes:[{id:'box2', kind:'rect', at:[300,0], box:[120,60], label:'End'}]});"}),
        )
        .unwrap();
        let passed = f.call("finish", json!({})).unwrap();
        assert!(
            !passed.to_string().contains("spec_failed"),
            "{engine}: {passed}"
        );
    });
}

#[test]
fn a_returned_handoff_answers_needs_decision_on_both_engines() {
    on_each_engine(|engine| {
        let f = JobFixture::new();
        let rev = f.call("get_state", json!({})).unwrap()["revision"]
            .as_u64()
            .unwrap();
        // The answer's shape. Crop pictures need the renderer's child process, which the test binary
        // cannot be, so a crop is reported as crop_errors here; its pictures are unit-tested.
        let raw = tool(
            &f.service,
            "script",
            &json!({"id": f.id, "revision": rev, "code": "canvas.shapes({shapes:[{id:'box1', kind:'rect', at:[0,0], box:[120,60], label:'Start'}]});
                    return canvas.handoff({ question: 'Shrink the label or widen the page?',
                      crops: [[0, 0, 160, 90], [0, 0, 60, 40]], findings: [{ code: 'text_clipped', ids: ['box1'] }],
                      tried: ['wrap to two lines'] });"}),
        )
        .unwrap();
        let body: Value =
            serde_json::from_str(raw["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(body["engine"], engine, "{body}");
        assert_eq!(body["ok"], true, "{engine}: {body}");
        assert_eq!(body["status"], "needs_decision", "{engine}: {body}");
        assert_eq!(
            body["question"], "Shrink the label or widen the page?",
            "{engine}"
        );
        assert_eq!(body["tried"][0], "wrap to two lines", "{engine}");
        assert_eq!(body["findings"][0]["code"], "text_clipped", "{engine}");
        let rendered = body["crops"].as_u64().unwrap() as usize;
        let failed = body["crop_errors"].as_array().map_or(0, Vec::len);
        assert_eq!(
            rendered + failed,
            2,
            "{engine}: each crop is rendered or reported: {body}"
        );
        assert_eq!(
            picture_count(&raw),
            rendered,
            "{engine}: the answer shows the rendered crops only"
        );
        // The run ended well, so its edit is saved.
        assert!(
            fs::read_to_string(&f.path).unwrap().contains("\"box1\""),
            "{engine}"
        );

        // With no crops at all, the decision still comes back, with no pictures.
        let plain = f
            .call(
                "script",
                json!({"revision": body["revision"], "code": "return canvas.handoff({ question: 'Which font?' });"}),
            )
            .unwrap();
        assert_eq!(plain["status"], "needs_decision", "{engine}: {plain}");
        assert_eq!(plain["crops"], 0, "{engine}: {plain}");
    });
}

#[test]
fn validate_changes_no_element_and_writes_no_element_on_both_engines() {
    on_each_engine(|engine| {
        let f = JobFixture::new();
        let rev = f.call("get_state", json!({})).unwrap()["revision"]
            .as_u64()
            .unwrap();
        let answer = f
            .call(
                "script",
                json!({"revision": rev, "code": "const before = canvas.ids();
                    const ok = canvas.validate('shapes', { shapes: [{ id: 'dry', kind: 'rect', at: [0, 0], box: [80, 40] }] });
                    const bad = canvas.validate('shapes', { shapes: [{ id: 'dry', kind: 'rect', at: 'nowhere' }] });
                    return { before, after: canvas.ids(), results: [ok.ok, bad.ok] };"}),
            )
            .unwrap();
        assert_eq!(answer["engine"], engine, "{answer}");
        assert_eq!(
            answer["value"]["results"],
            json!([true, false]),
            "{engine}: {answer}"
        );
        assert_eq!(
            answer["value"]["before"], answer["value"]["after"],
            "{engine}: a dry run changed the drawing"
        );
        assert_eq!(answer["value"]["after"], json!([]), "{engine}");
        // A dry check changes no element, so the revision holds on both engines. A TypeScript run still
        // re-saves its session, but that is a sidecar, saved at the same revision (script_tx.rs `save_sidecars`).
        assert_eq!(
            answer["revision"],
            json!(rev),
            "{engine}: a dry check moved the revision"
        );
        assert!(
            !fs::read_to_string(&f.path).unwrap().contains("\"dry\""),
            "{engine}: a dry run wrote an element"
        );
    });
}

#[test]
fn the_toolkit_is_listed_by_capabilities() {
    let f = JobFixture::new();
    let caps = f.call("get_state", json!({})).unwrap();
    let functions = caps["capabilities"]["script"]["functions"].to_string();
    assert!(
        functions.contains("applyFixes") && functions.contains("spec.set"),
        "{functions}"
    );
}

#[test]
fn a_checklist_set_in_a_preview_is_saved_only_when_the_preview_is_applied() {
    let f = JobFixture::new();
    script::force_enabled(Some(true));
    script::force_engine(Some("rust"));
    let rev = f.call("get_state", json!({})).unwrap()["revision"]
        .as_u64()
        .unwrap();
    let preview = f
        .call(
            "script",
            json!({"revision": rev, "preview": true, "on_error": "rollback",
                "code": "canvas.spec.set({checks:[{check:'ids_exist', ids:['nope'], name:'the box'}]});"}),
        )
        .unwrap();
    let token = preview["preview_token"].as_str().unwrap().to_owned();
    let dir = f.path.parent().unwrap().to_path_buf();
    assert!(
        !dir.join(super::script_tx::SCRIPT_SPEC).exists(),
        "a preview saves nothing"
    );
    f.call("apply_preview", json!({"preview_token": token}))
        .unwrap();
    assert!(
        dir.join(super::script_tx::SCRIPT_SPEC).exists(),
        "applying the preview saves the checklist"
    );
    let refused = f.call("finish", json!({})).unwrap();
    assert_eq!(refused["finished"], false, "{refused}");
    assert!(refused.to_string().contains("the box"), "{refused}");
    script::force_engine(None);
    script::force_enabled(None);
}
