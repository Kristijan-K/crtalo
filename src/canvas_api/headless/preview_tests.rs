use super::super::{Service, private_dir};
use super::preview::token_hash;
use crate::canvas_api::{Draft, Mode, Profile, call, script, script_ts};
use crate::scene::Document;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, atomic::AtomicUsize};
use std::{fs, path::PathBuf};
use uuid::Uuid;

struct Fixture {
    root: PathBuf,
    service: Service,
    id: String,
    path: PathBuf,
}

fn run_tool(service: &Service, name: &str, args: Value) -> Result<Value, Value> {
    let response = super::tool(service, name, &args).unwrap();
    let value = serde_json::from_str(response["content"][0]["text"].as_str().unwrap()).unwrap();
    if response["isError"] == true {
        Err(value)
    } else {
        Ok(value)
    }
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("crtalo-preview-{}", Uuid::new_v4().simple()));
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
        let opened = run_tool(&service, "canvas_open", json!({"title": "Original"})).unwrap();
        let id = opened["id"].as_str().unwrap().to_string();
        let path = PathBuf::from(opened["document_path"].as_str().unwrap());
        Self {
            root,
            service,
            id,
            path,
        }
    }
    fn call(&self, name: &str, args: Value) -> Result<Value, Value> {
        self.call_id(&self.id, name, args)
    }
    fn call_id(&self, id: &str, name: &str, mut args: Value) -> Result<Value, Value> {
        args["id"] = json!(id);
        run_tool(&self.service, name, args)
    }
    fn revision(&self) -> u64 {
        self.call("get_state", json!({})).unwrap()["revision"]
            .as_u64()
            .unwrap()
    }
    fn shape_preview(&self, revision: u64, shape: &str) -> Value {
        self.call(
            "shapes",
            json!({"revision": revision, "preview": true, "shapes": [{"id": shape, "kind": "rect", "at": [5, 5], "box": [80, 50]}]}),
        )
        .unwrap()
    }
    fn apply(&self, token: &str) -> Result<Value, Value> {
        self.call("apply_preview", json!({"preview_token": token}))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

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
fn a_drawing_preview_saves_nothing_and_apply_commits_exactly_it() {
    let f = Fixture::new();
    let before_bytes = fs::read(&f.path).unwrap();
    let preview = f.shape_preview(0, "box");
    assert_eq!(preview["preview"], true, "{preview}");
    assert_eq!(preview["revision"], 0, "{preview}");
    assert_eq!(preview["after_revision"], 1, "{preview}");
    assert_eq!(preview["added"], json!(["box"]), "{preview}");
    assert_eq!(preview["modified"], json!([]), "{preview}");
    assert_eq!(preview["deleted"], json!([]), "{preview}");
    assert_eq!(preview["changed"], json!(["box"]), "{preview}");
    let token = preview["preview_token"].as_str().unwrap().to_string();
    assert_eq!(token.len(), 64, "{token}");
    assert_eq!(preview["commit_id"], token.as_str(), "{preview}");
    assert_eq!(
        fs::read(&f.path).unwrap(),
        before_bytes,
        "preview rewrote the file"
    );
    assert_eq!(f.revision(), 0);
    assert!(
        !f.call("get_state", json!({}))
            .unwrap()
            .to_string()
            .contains("box")
    );

    let applied = f.apply(&token).unwrap();
    assert_eq!(applied["applied_preview"], true, "{applied}");
    assert_eq!(applied["revision"], 1, "{applied}");
    assert_eq!(applied["added"], json!(["box"]), "{applied}");
    assert_eq!(f.revision(), 1);
    assert!(
        f.call("get_state", json!({}))
            .unwrap()
            .to_string()
            .contains("box")
    );
    let reused = f.apply(&token).unwrap_err();
    assert!(reused.to_string().contains("No preview"), "{reused}");
}

#[test]
fn a_script_preview_saves_nothing_until_applied() {
    let f = Fixture::new();
    script::force_enabled(Some(true));
    script::force_engine(Some("rust"));
    let before_bytes = fs::read(&f.path).unwrap();
    let dir = f.path.parent().unwrap().to_path_buf();
    let preview = f
        .call(
            "script",
            json!({"revision": 0, "preview": true, "on_error": "rollback", "code": "canvas.shapes({shapes: [{id: 's0', kind: 'rect', at: [0, 0], box: [80, 50]}]}); memory.set('made', 'x'); return 1"}),
        )
        .unwrap();
    assert_eq!(preview["preview"], true, "{preview}");
    assert_eq!(preview["revision"], 0, "{preview}");
    assert_eq!(preview["added"], json!(["s0"]), "{preview}");
    let token = preview["preview_token"].as_str().unwrap().to_string();
    assert_eq!(
        fs::read(&f.path).unwrap(),
        before_bytes,
        "preview rewrote the file"
    );
    assert!(
        !dir.join("script-memory.json").exists(),
        "preview wrote memory"
    );
    assert_eq!(f.revision(), 0);

    let applied = f.call("script", json!({"apply_preview": token})).unwrap();
    assert_eq!(applied["applied_preview"], true, "{applied}");
    let revision = applied["revision"].as_u64().unwrap();
    assert_eq!(f.revision(), revision);
    let read_back = f
        .call(
            "script",
            json!({"revision": revision, "code": "return memory.get('made')"}),
        )
        .unwrap();
    assert_eq!(read_back["value"], "x", "{read_back}");
    script::force_engine(None);
    script::force_enabled(None);
}

#[test]
fn a_memory_only_script_keeps_the_revision() {
    let f = Fixture::new();
    script::force_enabled(Some(true));
    script::force_engine(Some("rust"));
    let first = f
        .call(
            "script",
            json!({"revision": 0, "code": "memory.set('one', 1); return 1"}),
        )
        .unwrap();
    assert_eq!(first["revision"], 0, "{first}");
    // A sidecar-only run keeps the drawing revision: nothing in the drawing changed.
    let preview = f
        .call(
            "script",
            json!({"revision": 0, "preview": true, "on_error": "rollback", "code": "memory.set('two', 2); return 2"}),
        )
        .unwrap();
    assert_eq!(preview["revision"], 0, "{preview}");
    assert_eq!(preview["after_revision"], 0, "{preview}");
    assert_eq!(f.revision(), 0);
    let token = preview["preview_token"].as_str().unwrap().to_string();
    let applied = f.apply(&token).unwrap();
    assert_eq!(applied["revision"], 0, "{applied}");
    let read_back = f
        .call(
            "script",
            json!({"revision": 0, "code": "return [memory.get('one'), memory.get('two')]"}),
        )
        .unwrap();
    assert_eq!(read_back["value"], json!([1, 2]), "{read_back}");
    script::force_engine(None);
    script::force_enabled(None);
}

#[test]
fn an_auto_layout_preview_is_native_plan_only_at_the_service() {
    // auto_layout's preview:true is native plan-only semantics in every mode: the
    // headless service must neither intercept it as a token preview nor strip it.
    // It returns positions, spends no revision, mints no token and saves nothing;
    // preview:false (or no flag) is the ordinary applying layout call.
    let f = Fixture::new();
    let drawn = f
        .call(
            "shapes",
            json!({"revision": 0, "shapes": [
                {"id": "a", "kind": "rect", "at": [600, 600], "box": [120, 50]},
                {"id": "b", "kind": "rect", "at": [0, 700], "box": [120, 50]},
            ]}),
        )
        .unwrap();
    assert_eq!(drawn["revision"], 1, "{drawn}");
    let before_bytes = fs::read(&f.path).unwrap();
    let preview = f
        .call(
            "auto_layout",
            json!({"revision": 1, "kind": "flow", "direction": "tb", "ids": ["a", "b"], "preview": true}),
        )
        .unwrap();
    assert_eq!(preview["preview"], true, "{preview}");
    assert_eq!(preview["revision"], 1, "{preview}");
    assert!(preview["positions"]["a"].is_array(), "{preview}");
    assert!(preview["positions"]["b"].is_array(), "{preview}");
    let planned_a = preview["positions"]["a"].clone();
    let planned_b = preview["positions"]["b"].clone();
    assert!(
        preview.get("preview_token").is_none(),
        "auto_layout preview was intercepted as a token preview: {preview}"
    );
    assert_eq!(fs::read(&f.path).unwrap(), before_bytes, "preview saved");
    assert_eq!(f.revision(), 1);
    // preview:false applies normally (it is not a dry run).
    let applied = f
        .call(
            "auto_layout",
            json!({"revision": 1, "kind": "flow", "direction": "tb", "ids": ["a", "b"], "preview": false}),
        )
        .unwrap();
    assert_eq!(applied["preview"], false, "{applied}");
    assert_eq!(applied["revision"], 2, "{applied}");
    assert_eq!(f.revision(), 2);
    let saved: Value = serde_json::from_slice(&fs::read(&f.path).unwrap()).unwrap();
    let at = |id: &str| {
        let e = saved["elements"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["id"] == id)
            .unwrap();
        (e["x"].as_f64().unwrap(), e["y"].as_f64().unwrap())
    };
    assert_eq!(
        at("a"),
        (
            planned_a[0].as_f64().unwrap(),
            planned_a[1].as_f64().unwrap()
        ),
        "applied layout is not the planned one: {saved}"
    );
    assert_eq!(
        at("b"),
        (
            planned_b[0].as_f64().unwrap(),
            planned_b[1].as_f64().unwrap()
        ),
        "applied layout is not the planned one: {saved}"
    );
    assert_ne!(at("a"), (600.0, 600.0), "preview:false did not move a");
}

#[test]
fn a_clear_preview_applies_the_cleared_sidecars_and_nothing_stale_replays() {
    let f = Fixture::new();
    script::force_enabled(Some(true));
    script::force_engine(Some("rust"));
    let dir = f.path.parent().unwrap().to_path_buf();
    let seeded = f
        .call(
            "script",
            json!({"revision": 0, "code": "memory.set('a', 1); return helper()", "library": "function helper() { return 7 }"}),
        )
        .unwrap();
    assert_eq!(seeded["revision"], 0, "{seeded}");
    // A run that changed only sidecars (library, memory) keeps the drawing revision (no element changed).
    // A clear-only preview (no code) saves nothing: the saved sidecars are still
    // there, byte for byte, until the token is applied.
    let preview = f
        .call(
            "script",
            json!({"revision": 0, "preview": true, "on_error": "rollback", "clear": ["library", "memory"]}),
        )
        .unwrap();
    assert_eq!(preview["clear"], json!(["library", "memory"]), "{preview}");
    assert_eq!(preview["clear_persisted"], false, "{preview}");
    assert_eq!(preview["revision"], 0, "{preview}");
    assert_eq!(preview["after_revision"], 0, "{preview}");
    let token = preview["preview_token"].as_str().unwrap().to_string();
    assert_eq!(f.revision(), 0);
    assert!(
        fs::read_to_string(dir.join("script-library.js"))
            .unwrap()
            .contains("helper"),
        "preview cleared the saved library"
    );
    assert!(
        fs::read_to_string(dir.join("script-memory.json"))
            .unwrap()
            .contains("\"a\":1"),
        "preview cleared the saved memory"
    );
    // Applying commits the cleared checkpoint, not the stale sidecars.
    let applied = f.apply(&token).unwrap();
    assert_eq!(applied["revision"], 0, "{applied}");
    let cleared = f
        .call(
            "script",
            json!({"revision": 0, "code": "return memory.get('a')"}),
        )
        .unwrap();
    assert_eq!(cleared["value"], Value::Null, "{cleared}");
    let helper = f.call("script", json!({"revision": 0, "code": "return helper()"}));
    assert!(
        helper.is_err(),
        "helper survived its applied clear: {helper:?}"
    );
    // A token previewed at revision 0 goes stale once a real run changes the sidecars (the
    // revision does not move for a sidecar change, so the sidecar checkpoint is what catches it);
    // applying it must not replay its checkpoint over the newer state.
    let stale_preview = f
        .call(
            "script",
            json!({"revision": 0, "preview": true, "on_error": "rollback", "code": "memory.set('c', 3); return 3"}),
        )
        .unwrap();
    let stale_token = stale_preview["preview_token"].as_str().unwrap().to_string();
    let moved = f
        .call(
            "script",
            json!({"revision": 0, "code": "memory.set('b', 2); return 2"}),
        )
        .unwrap();
    assert_eq!(moved["revision"], 0, "{moved}");
    let stale = f.apply(&stale_token).unwrap_err();
    assert!(
        stale.to_string().contains("changed since that preview"),
        "{stale}"
    );
    let read_back = f
        .call(
            "script",
            json!({"revision": 0, "code": "return [memory.get('b'), memory.get('c')]"}),
        )
        .unwrap();
    assert_eq!(read_back["value"], json!([2, null]), "{read_back}");
    script::force_engine(None);
    script::force_enabled(None);
}

#[test]
fn a_stale_preview_is_refused_and_discarded() {
    let f = Fixture::new();
    let preview = f.shape_preview(0, "previewed");
    let token = preview["preview_token"].as_str().unwrap().to_string();
    f.call(
        "shapes",
        json!({"revision": 0, "shapes": [{"id": "intervening", "kind": "rect", "at": [100, 5], "box": [80, 50]}]}),
    )
    .unwrap();
    let stale = f.apply(&token).unwrap_err();
    assert!(stale.to_string().contains("stale"), "{stale}");
    let state = f.call("get_state", json!({})).unwrap().to_string();
    assert!(state.contains("intervening"), "{state}");
    assert!(!state.contains("previewed"), "{state}");
    let again = f.apply(&token).unwrap_err();
    assert!(again.to_string().contains("No preview"), "{again}");
}

#[test]
fn a_token_for_another_drawing_is_refused_and_stays_valid() {
    let f = Fixture::new();
    let other = run_tool(&f.service, "canvas_open", json!({"title": "Second"})).unwrap();
    let other_id = other["id"].as_str().unwrap().to_string();
    let preview = f.shape_preview(0, "box");
    let token = preview["preview_token"].as_str().unwrap().to_string();
    let wrong = f
        .call_id(&other_id, "apply_preview", json!({"preview_token": token}))
        .unwrap_err();
    assert!(wrong.to_string().contains("No preview"), "{wrong}");
    assert_eq!(f.apply(&token).unwrap()["revision"], 1);
}

#[test]
fn preview_is_refused_where_it_cannot_mean_anything() {
    let f = Fixture::new();
    for name in ["look", "get_state", "finish"] {
        let refused = f
            .call(name, json!({"revision": 0, "preview": true}))
            .unwrap_err();
        assert!(
            refused
                .to_string()
                .contains("preview:true is only supported"),
            "{name}: {refused}"
        );
    }
    script::force_enabled(Some(true));
    script::force_engine(Some("rust"));
    let kept = f
        .call(
            "script",
            json!({"revision": 0, "preview": true, "on_error": "keep", "code": "return 1"}),
        )
        .unwrap_err();
    assert!(kept.to_string().contains("preview requires"), "{kept}");
    let failed = f
        .call(
            "script",
            json!({"revision": 0, "preview": true, "on_error": "rollback", "code": "canvas.shapes({shapes: [{id: 'gone', kind: 'rect', at: [0, 0], box: [80, 50]}]}); throw new Error('boom')"}),
        )
        .unwrap_err();
    assert_eq!(failed["preview"], true, "{failed}");
    assert_eq!(failed["rolled_back"], true, "{failed}");
    assert!(failed["preview_token"].is_null(), "{failed}");
    assert_eq!(f.revision(), 0);
    script::force_engine(None);
    script::force_enabled(None);
}

#[test]
fn a_preview_can_be_discarded_and_expires() {
    let f = Fixture::new();
    let first = f.shape_preview(0, "one");
    let token = first["preview_token"].as_str().unwrap().to_string();
    let discarded = f
        .call(
            "apply_preview",
            json!({"preview_token": token, "discard": true}),
        )
        .unwrap();
    assert_eq!(discarded["discarded"], true, "{discarded}");
    assert!(
        f.apply(&token)
            .unwrap_err()
            .to_string()
            .contains("No preview")
    );

    let second = f.shape_preview(0, "two");
    let token = second["preview_token"].as_str().unwrap().to_string();
    let record = f
        .path
        .parent()
        .unwrap()
        .join("previews")
        .join(format!("{}.json", token_hash(&token)));
    let mut stored: Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
    stored["expires_at"] = json!(1);
    fs::write(&record, serde_json::to_vec(&stored).unwrap()).unwrap();
    let expired = f.apply(&token).unwrap_err();
    assert!(expired.to_string().contains("expired"), "{expired}");
    assert!(!record.exists(), "expired preview was kept");
    assert_eq!(f.revision(), 0);
}

#[test]
fn the_oldest_preview_is_evicted_past_the_cap() {
    let f = Fixture::new();
    let mut tokens = Vec::new();
    for index in 0..5 {
        let preview = f.shape_preview(0, &format!("p{index}"));
        tokens.push(preview["preview_token"].as_str().unwrap().to_string());
    }
    let evicted = f.apply(&tokens[0]).unwrap_err();
    assert!(evicted.to_string().contains("No preview"), "{evicted}");
    let applied = f.apply(tokens.last().unwrap()).unwrap();
    assert_eq!(applied["revision"], 1, "{applied}");
    let state = f.call("get_state", json!({})).unwrap().to_string();
    assert!(state.contains("p4"), "{state}");
    assert!(!state.contains("p0"), "{state}");
}

#[test]
fn a_fresh_window_lease_refuses_apply_but_keeps_the_token() {
    use crate::file_lease::Holder;
    let f = Fixture::new();
    let preview = f.shape_preview(0, "box");
    let token = preview["preview_token"].as_str().unwrap().to_string();
    f.service
        .leases
        .plant(&f.path, Holder::Window, 1, "Plan", 0);
    let refused = f.apply(&token).unwrap_err();
    assert!(
        refused.to_string().contains("open in a Crtalo window"),
        "{refused}"
    );
    assert_eq!(f.revision(), 0);
    f.service
        .leases
        .plant(&f.path, Holder::Window, 1, "Plan", 60);
    assert_eq!(f.apply(&token).unwrap()["revision"], 1);
}

#[test]
fn an_external_file_change_is_not_overwritten_by_apply() {
    let f = Fixture::new();
    let preview = f.shape_preview(0, "box");
    let token = preview["preview_token"].as_str().unwrap().to_string();
    let (mut doc, _) = crate::persistence::load(&f.path).unwrap();
    let mut shape = crate::scene::Element::new("rect", 20.0, 30.0);
    shape.id = "external".into();
    doc.elements.push(shape);
    fs::write(&f.path, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
    let tampered = fs::read(&f.path).unwrap();
    let refused = f.apply(&token).unwrap_err();
    assert!(refused.to_string().contains("conflict"), "{refused}");
    assert_eq!(
        fs::read(&f.path).unwrap(),
        tampered,
        "apply overwrote the external file"
    );
}

#[test]
fn a_placed_image_is_staged_until_apply() {
    let f = Fixture::new();
    let png = sample_png(19);
    let name = crate::assets::name_for(&png, "png");
    let dir = f.path.parent().unwrap().to_path_buf();
    let cache = dir.join(".headless-embedded-assets");
    let preview = f
        .call(
            "place",
            json!({"revision": 0, "preview": true, "image": format!("data:image/png;base64,{}", STANDARD.encode(&png)), "at": [50, 60], "box": 300}),
        )
        .unwrap();
    let token = preview["preview_token"].as_str().unwrap().to_string();
    assert!(
        !preview["added"].as_array().unwrap().is_empty(),
        "{preview}"
    );
    assert!(
        !cache.join(&name).exists(),
        "preview placed the image in the real cache"
    );
    let staging = dir.join("preview-staging").join(token_hash(&token));
    assert!(
        staging.join(&name).exists(),
        "preview did not stage the image"
    );
    assert_eq!(f.revision(), 0);
    f.apply(&token).unwrap();
    let saved: Value = serde_json::from_slice(&fs::read(&f.path).unwrap()).unwrap();
    assert_eq!(
        saved["embedded_assets"][&name],
        STANDARD.encode(&png),
        "{saved}"
    );
    assert!(!staging.exists(), "applied preview kept its staging folder");
}

#[test]
fn a_no_change_preview_mints_no_token() {
    let f = Fixture::new();
    script::force_enabled(Some(true));
    script::force_engine(Some("rust"));
    let preview = f
        .call(
            "script",
            json!({"revision": 0, "preview": true, "on_error": "rollback", "code": "return 1"}),
        )
        .unwrap();
    assert_eq!(preview["preview"], true, "{preview}");
    assert!(preview["preview_token"].is_null(), "{preview}");
    assert_eq!(preview["nothing_to_apply"], true, "{preview}");
    assert_eq!(preview["added"], json!([]), "{preview}");
    assert_eq!(f.revision(), 0);
    script::force_engine(None);
    script::force_enabled(None);
}

#[test]
fn a_ts_preview_leaves_the_saved_session_alone_until_applied() {
    let Some(fake) = script_ts::testing::fake() else {
        eprintln!("skipped: no bun or node to run the fake engine");
        return;
    };
    let f = Fixture::new();
    script::force_enabled(Some(true));
    script::force_engine(Some("ts"));
    script_ts::force_runtime(Some(Some(fake.runtime.clone())));
    script_ts::force_bundle(Some(fake.bundle.clone()));
    let session = f.path.parent().unwrap().join("script-session.bin");
    let first = f
        .call("script", json!({"revision": 0, "code": "first"}))
        .unwrap();
    let saved_session = fs::read(&session).unwrap();
    let revision = first["revision"].as_u64().unwrap();
    let preview = f
        .call(
            "script",
            json!({"revision": revision, "preview": true, "on_error": "rollback", "code": "second"}),
        )
        .unwrap();
    assert_eq!(preview["revision"], revision, "{preview}");
    assert_eq!(
        fs::read(&session).unwrap(),
        saved_session,
        "preview rewrote the session"
    );
    let token = preview["preview_token"].as_str().unwrap().to_string();
    f.call(
        "apply_preview",
        json!({"preview_token": token, "discard": true}),
    )
    .unwrap();
    assert_eq!(
        fs::read(&session).unwrap(),
        saved_session,
        "discard rewrote the session"
    );
    let next = f
        .call("script", json!({"revision": revision, "code": "next"}))
        .unwrap();
    assert_eq!(
        next["value"]["session_in"],
        STANDARD.encode(&saved_session),
        "{next}"
    );
    script::force_enabled(None);
    script::force_engine(None);
    script_ts::force_runtime(None);
    script_ts::force_bundle(None);
}

/// A metadata-only components op (define_token) moves no element ids: its
/// preview must still mint a token, name the library change, save nothing,
/// and apply exactly once — the stored document, library included.
#[test]
fn a_metadata_only_components_preview_names_the_library_change_and_applies_once() {
    let f = Fixture::new();
    let before_bytes = fs::read(&f.path).unwrap();
    let preview = f
        .call(
            "components",
            json!({"revision": 0, "preview": true, "op": "define_token", "name": "brand", "kind": "color", "value": "#1971c2"}),
        )
        .unwrap();
    assert_eq!(preview["preview"], true, "{preview}");
    assert_eq!(preview["revision"], 0, "{preview}");
    assert_eq!(preview["after_revision"], 1, "{preview}");
    assert_eq!(preview["added"], json!([]), "{preview}");
    assert_eq!(preview["modified"], json!([]), "{preview}");
    assert_eq!(preview["deleted"], json!([]), "{preview}");
    assert_eq!(
        preview["library_changes"]["tokens_added"],
        json!(["brand"]),
        "{preview}"
    );
    let token = preview["preview_token"].as_str().unwrap().to_string();
    assert_eq!(token.len(), 64, "{token}");
    assert_eq!(
        fs::read(&f.path).unwrap(),
        before_bytes,
        "preview rewrote the file"
    );
    assert_eq!(f.revision(), 0);
    let listed = f
        .call("components", json!({"revision": 0, "op": "list"}))
        .unwrap();
    assert_eq!(listed["tokens"], json!([]), "{listed}");

    let applied = f.apply(&token).unwrap();
    assert_eq!(applied["applied_preview"], true, "{applied}");
    assert_eq!(applied["revision"], 1, "{applied}");
    assert_eq!(
        applied["library_changes"]["tokens_added"],
        json!(["brand"]),
        "{applied}"
    );
    assert_eq!(f.revision(), 1);
    let listed = f
        .call("components", json!({"revision": 1, "op": "list"}))
        .unwrap();
    assert_eq!(listed["tokens"][0]["name"], "brand", "{listed}");
    assert_eq!(listed["tokens"][0]["value"], "#1971c2", "{listed}");
    let reused = f.apply(&token).unwrap_err();
    assert!(reused.to_string().contains("No preview"), "{reused}");
}

/// Creating a master without replace also changes no canvas element: the
/// preview names the added master, and applying persists it.
#[test]
fn a_create_master_preview_names_the_added_master_and_applies() {
    let f = Fixture::new();
    let drawn = f
        .call(
            "shapes",
            json!({"revision": 0, "shapes": [
                {"id": "bg", "kind": "rect", "at": [100, 100], "box": [160, 48]},
                {"id": "cap", "kind": "text", "at": [110, 108], "box": [140, 32], "label": "Save"},
            ]}),
        )
        .unwrap();
    assert_eq!(drawn["revision"], 1, "{drawn}");
    let before_bytes = fs::read(&f.path).unwrap();
    let preview = f
        .call(
            "components",
            json!({"revision": 1, "preview": true, "op": "create", "name": "Button", "ids": ["bg", "cap"]}),
        )
        .unwrap();
    assert_eq!(preview["added"], json!([]), "{preview}");
    assert_eq!(
        preview["library_changes"]["masters_added"],
        json!(["Button"]),
        "{preview}"
    );
    let token = preview["preview_token"].as_str().unwrap().to_string();
    assert_eq!(fs::read(&f.path).unwrap(), before_bytes, "preview saved");
    assert_eq!(f.revision(), 1);
    let applied = f.apply(&token).unwrap();
    assert_eq!(applied["revision"], 2, "{applied}");
    let listed = f
        .call("components", json!({"revision": 2, "op": "list"}))
        .unwrap();
    assert_eq!(listed["masters"][0]["name"], "Button", "{listed}");
}

/// Read-only components ops change nothing to save: preview:true on them is
/// refused by name (no token, no write), while preview:false and no flag at
/// all remain the ordinary read.
#[test]
fn read_only_components_ops_refuse_preview_by_name() {
    let f = Fixture::new();
    let before_bytes = fs::read(&f.path).unwrap();
    for op in ["list", "get", "export_library"] {
        let refused = f
            .call(
                "components",
                json!({"revision": 0, "preview": true, "op": op}),
            )
            .unwrap_err();
        assert!(
            refused.to_string().contains("read-only components op"),
            "{op}: {refused}"
        );
    }
    assert_eq!(fs::read(&f.path).unwrap(), before_bytes, "refusal saved");
    assert_eq!(f.revision(), 0);
    let plain = f
        .call(
            "components",
            json!({"revision": 0, "preview": false, "op": "list"}),
        )
        .unwrap();
    assert_eq!(plain["masters"], json!([]), "{plain}");
    assert_eq!(f.revision(), 0, "a read spends no revision: {plain}");
}

/// A components preview made at one revision goes stale when a real edit
/// moves the drawing: applying it refuses, discards it, and the intervening
/// library state is the one that survives.
#[test]
fn a_stale_components_preview_is_refused_and_discarded() {
    let f = Fixture::new();
    let preview = f
        .call(
            "components",
            json!({"revision": 0, "preview": true, "op": "define_token", "name": "brand", "kind": "color", "value": "#1971c2"}),
        )
        .unwrap();
    let token = preview["preview_token"].as_str().unwrap().to_string();
    f.call(
        "components",
        json!({"revision": 0, "op": "define_token", "name": "other", "kind": "color", "value": "#000000"}),
    )
    .unwrap();
    assert_eq!(f.revision(), 1);
    let stale = f.apply(&token).unwrap_err();
    assert!(stale.to_string().contains("stale"), "{stale}");
    let again = f.apply(&token).unwrap_err();
    assert!(again.to_string().contains("No preview"), "{again}");
    let listed = f
        .call("components", json!({"revision": 1, "op": "list"}))
        .unwrap();
    let names: Vec<&str> = listed["tokens"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["other"], "{listed}");
}

/// The script preview path names library changes too: a program whose only
/// edit is a components token previews, stores and applies like a direct
/// call, saving nothing until the token is applied.
#[test]
fn a_script_components_preview_names_the_library_change_until_applied() {
    let f = Fixture::new();
    script::force_enabled(Some(true));
    script::force_engine(Some("rust"));
    let before_bytes = fs::read(&f.path).unwrap();
    let preview = f
        .call(
            "script",
            json!({"revision": 0, "preview": true, "on_error": "rollback",
                   "code": "canvas.components({op: 'define_token', name: 'brand', kind: 'color', value: '#1971c2'}); return 1"}),
        )
        .unwrap();
    assert_eq!(preview["preview"], true, "{preview}");
    assert_eq!(preview["added"], json!([]), "{preview}");
    assert_eq!(
        preview["library_changes"]["tokens_added"],
        json!(["brand"]),
        "{preview}"
    );
    let token = preview["preview_token"].as_str().unwrap().to_string();
    assert_eq!(
        fs::read(&f.path).unwrap(),
        before_bytes,
        "preview rewrote the file"
    );
    assert_eq!(f.revision(), 0);
    let applied = f.apply(&token).unwrap();
    assert_eq!(applied["revision"], 1, "{applied}");
    assert_eq!(
        applied["library_changes"]["tokens_added"],
        json!(["brand"]),
        "{applied}"
    );
    let listed = f
        .call("components", json!({"revision": 1, "op": "list"}))
        .unwrap();
    assert_eq!(listed["tokens"][0]["name"], "brand", "{listed}");
    script::force_engine(None);
    script::force_enabled(None);
}

#[test]
fn editor_and_live_drafts_refuse_preview_by_name() {
    let mut host = crate::canvas_api::testing::Recorder::default();
    for profile in [Profile::Editor, Profile::Live] {
        let mut draft = Draft::new(Document::default(), 0, profile, Mode::Draw);
        let refused = call(
            &mut draft,
            "shapes",
            &json!({"preview": true, "shapes": [{"id": "a", "kind": "rect", "at": [0, 0], "box": [10, 10]}]}),
            &mut host,
        );
        assert!(refused.error, "{profile:?}");
        let message = refused.value["error"].as_str().unwrap_or("");
        assert!(
            message.contains("preview:true is not supported"),
            "{message}"
        );
        assert!(draft.element("a").is_none());
    }
    let mut draft = Draft::new(Document::default(), 0, Profile::Editor, Mode::Draw);
    let allowed = call(
        &mut draft,
        "shapes",
        &json!({"preview": false, "shapes": [{"id": "a", "kind": "rect", "at": [0, 0], "box": [10, 10]}]}),
        &mut host,
    );
    assert!(!allowed.error, "{}", allowed.value);
    assert!(draft.element("a").is_some());
    // Components previews are headless-only too: the same refusal by name, and
    // the token is not defined.
    let refused_components = call(
        &mut draft,
        "components",
        &json!({"preview": true, "op": "define_token", "name": "brand", "value": "#1971c2"}),
        &mut host,
    );
    assert!(refused_components.error, "{}", refused_components.value);
    assert!(
        refused_components.value["error"]
            .as_str()
            .unwrap_or_default()
            .contains("preview:true is not supported"),
        "{}",
        refused_components.value
    );
    assert!(draft.document.tokens.is_empty());
}
