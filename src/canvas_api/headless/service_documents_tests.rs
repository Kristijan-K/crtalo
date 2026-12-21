//! Service-level tests of the document import functions (docs/next/smart-import.md section 10):
//! `crtalo.documents.inspect`, `status`, `prepare`, `discard` and `canvas.documents` reference and
//! import, through the real `script` tool on both engines, with a fixture backend standing in for a
//! document reader this build does not link. They cover admission and path refusals, the ticket
//! lifecycle, the backend budgets, preview/workspace staging and the drawing-side refusals.

use super::super::{Service, tool_call};
use super::document_stage::{check_prepared, check_probed};
use super::document_tickets as tickets;
use super::persistence::{dir, document_path, load};
use crate::canvas_api::doc_backend::{
    self, DocumentBackend, PrepareOptions, PreparedAsset, PreparedImport, PreparedPicture,
    PreparedUnit, Probed, UnitInfo, fixture::FixtureBackend,
};
use crate::canvas_api::testing::Recorder;
use crate::canvas_api::{self, Draft, Mode, Profile, script, script_ts};
use crate::scene::{Document, Element, ImageData};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, atomic::AtomicUsize};
use std::time::{Duration, Instant};
use uuid::Uuid;

fn service_in(root: &Path, import: Option<&Path>) -> Service {
    fs::create_dir_all(root).unwrap();
    Service {
        token: Arc::new(String::new()),
        root: Arc::new(root.to_path_buf()),
        active: Arc::new(AtomicUsize::new(0)),
        prompt_lock: Arc::new(Mutex::new(())),
        prompt_client: Arc::new(Mutex::new(None)),
        catalogue_lock: Arc::new(Mutex::new(())),
        drawing_locks: Arc::new(Mutex::new(HashMap::new())),
        live: Arc::new(Mutex::new(HashMap::new())),
        live_directory: Arc::new(root.join("live")),
        import_root: import.map(|path| Arc::new(path.to_path_buf())),
        leases: crate::file_lease::Registry::at(root.join("leases")),
        share: None,
        share_handle: None,
    }
}

/// A private service root and its import folder.
struct Sandbox {
    root: PathBuf,
    import: PathBuf,
    service: Service,
}

impl Sandbox {
    fn new() -> Self {
        let root = crate::test_folders::visible_root("documents")
            .join(Uuid::new_v4().simple().to_string());
        fs::create_dir_all(&root).unwrap();
        let root = fs::canonicalize(root).unwrap();
        let import = root.join("import");
        fs::create_dir_all(&import).unwrap();
        let import = fs::canonicalize(import).unwrap();
        let service = service_in(&root, Some(&import));
        Self {
            root,
            import,
            service,
        }
    }

    fn fixture(&self) {
        tickets::set_backend(&self.root, Arc::new(FixtureBackend::default()));
    }

    /// A file in the import folder. Its bytes are irrelevant to the fixture backend.
    fn source(&self, name: &str) -> PathBuf {
        let path = self.import.join(name);
        fs::write(&path, b"fixture document bytes").unwrap();
        path
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn engines() -> Vec<&'static str> {
    let mut names = vec!["rust"];
    if script_ts::runtime().is_some() {
        names.push("ts");
    }
    names
}

fn scripting(engine: &str) {
    script::force_enabled(Some(true));
    script::force_engine(Some(engine));
}

fn unscripted() {
    script::force_engine(None);
    script::force_enabled(None);
}

fn js(value: &str) -> String {
    serde_json::to_string(value).unwrap()
}

/// One `script` call through the MCP entry point, as a client sends it. A refusal because every
/// TypeScript worker is busy changed nothing, so it is asked again for up to a minute.
fn script_reply(s: &Service, arguments: Value) -> (Value, bool, Value) {
    let started = Instant::now();
    loop {
        let reply = tool_call(
            s,
            &json!({"name": "script", "arguments": arguments}),
            "documents-test",
        );
        let text = reply["content"][0]["text"].as_str().unwrap_or("null");
        let body = serde_json::from_str::<Value>(text).unwrap_or_else(|_| json!(text));
        if body.to_string().contains("script workers are busy")
            && started.elapsed() < Duration::from_secs(60)
        {
            std::thread::sleep(Duration::from_millis(20));
            continue;
        }
        return (body, reply["isError"] == true, reply);
    }
}

fn script(s: &Service, arguments: Value) -> (Value, bool) {
    let (body, error, _) = script_reply(s, arguments);
    (body, error)
}

fn value_of(s: &Service, code: &str) -> Value {
    let (body, error) = script(s, json!({ "code": code }));
    assert!(!error && body["ok"] == true, "{code}: {body}");
    body["value"].clone()
}

fn failed(s: &Service, code: &str) -> String {
    let (body, error) = script(s, json!({ "code": code }));
    assert!(
        error || body["ok"] != true,
        "{code} should have failed: {body}"
    );
    body.to_string()
}

fn open_drawing(s: &Service, title: &str) -> (String, u64) {
    let opened = value_of(s, &format!("return crtalo.open({{title: {}}})", js(title)));
    (
        opened["id"].as_str().unwrap().to_owned(),
        opened["revision"].as_u64().unwrap(),
    )
}

fn wait_state(s: &Service, ticket: &str, wanted: &str) -> Value {
    let started = Instant::now();
    loop {
        let state = value_of(
            s,
            &format!("return crtalo.documents.status({{ticket: {}}})", js(ticket)),
        );
        if state["state"] == wanted {
            return state;
        }
        if state["state"] == "failed" {
            panic!("ticket {ticket} failed while waiting for {wanted}: {state}");
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "timed out waiting for ticket {ticket} to be {wanted}: {state}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn prepare_plan(
    s: &Service,
    drawing: &str,
    source: &Path,
    selection: &str,
    options: Option<&str>,
) -> (String, String) {
    let path = source.to_string_lossy().into_owned();
    let inspected = value_of(
        s,
        &format!(
            "return crtalo.documents.inspect({{id: {}, path: {}}})",
            js(drawing),
            js(&path)
        ),
    );
    let ticket = inspected["ticket"].as_str().unwrap().to_owned();
    wait_state(s, &ticket, "probed");
    let options = options
        .map(|value| format!(", options: {value}"))
        .unwrap_or_default();
    let prepared = value_of(
        s,
        &format!(
            "return crtalo.documents.prepare({{ticket: {}, selection: {}{options}}})",
            js(&ticket),
            selection
        ),
    );
    assert_eq!(prepared["state"], "preparing", "{prepared}");
    let ready = wait_state(s, &ticket, "ready");
    let plan = ready["plan"]
        .as_str()
        .unwrap_or_else(|| panic!("ready status named no plan: {ready}"))
        .to_owned();
    (ticket, plan)
}

fn loaded_document(s: &Service, id: &str) -> Document {
    let (draft, _, _, _) = load(s, id).unwrap();
    (*draft.document).clone()
}

fn image_script() -> String {
    "return canvas.shapes({shapes: [{id: 'left', kind: 'rect', at: [40, 40], box: [120, 80]}]})"
        .into()
}

fn has_staged_file(folder: &Path, bytes: &[u8]) -> bool {
    let Ok(entries) = fs::read_dir(folder) else {
        return false;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if has_staged_file(&path, bytes) {
                return true;
            }
        } else if fs::read(&path).is_ok_and(|data| data == bytes) {
            return true;
        }
    }
    false
}

/// A backend with one page carrying one image and one asset, so staging can be observed.
struct AssetBackend {
    png: Vec<u8>,
}

impl AssetBackend {
    fn new() -> Self {
        Self {
            png: canvas_api::testing::png(8, 6),
        }
    }
}

impl DocumentBackend for AssetBackend {
    fn available(&self) -> bool {
        true
    }

    fn probe(&self, _source: &Path) -> Result<Probed, String> {
        Ok(Probed {
            format: "pdf".into(),
            units: vec![UnitInfo {
                ordinal: 1,
                key: "page-1".into(),
                label: "Page 1".into(),
                kind: "page".into(),
                hidden: false,
                size_pt: Some([400.0, 300.0]),
                objects: 1,
            }],
            issues: vec![],
            capabilities: json!({"reader": "asset-fixture"}),
        })
    }

    fn prepare(
        &self,
        _source: &Path,
        _probed: &Probed,
        selection: &[u32],
        options: &PrepareOptions,
    ) -> Result<PreparedImport, String> {
        if selection != [1] {
            return Err(format!("unexpected selection {selection:?}"));
        }
        let mut picture = Element::new("image", 10.0, 10.0);
        picture.id = "pic".into();
        picture.w = 80.0;
        picture.h = 60.0;
        picture.image = Some(ImageData {
            asset: "picture-1".into(),
            natural: [8.0, 6.0],
            ..Default::default()
        });
        Ok(PreparedImport {
            units: vec![PreparedUnit {
                ordinal: 1,
                key: "page-1".into(),
                label: "Page 1".into(),
                extent: [400.0, 300.0],
                first: 0,
                count: 1,
                reference: Some(PreparedPicture {
                    extension: "png".into(),
                    bytes: self.png.clone(),
                }),
                objects: vec![json!({"key": "pic", "kind": "image"})],
                notes: None,
            }],
            elements: vec![picture],
            assets: vec![PreparedAsset {
                key: "picture-1".into(),
                extension: "png".into(),
                bytes: self.png.clone(),
            }],
            scenes: options.scenes,
            issues: vec![],
        })
    }
}

#[test]
fn inspect_status_prepare_and_discard_flow_on_each_engine() {
    for engine in engines() {
        scripting(engine);
        let sb = Sandbox::new();
        sb.fixture();
        let (id, revision) = open_drawing(&sb.service, "Import Flow");
        let source = sb.source("deck.pptx");
        let path = source.to_string_lossy().into_owned();

        // The service-only functions are refused inside a drawing run by their effect.
        let (refused, error) = script(
            &sb.service,
            json!({"id": id, "revision": revision, "code": "return crtalo.documents.discard({ticket: 'x'})"}),
        );
        assert!(error || refused["ok"] != true, "{engine}: {refused}");
        assert!(
            refused.to_string().contains("own script call without id"),
            "{engine}: {refused}"
        );

        let inspected = value_of(
            &sb.service,
            &format!(
                "return crtalo.documents.inspect({{id: {}, path: {}}})",
                js(&id),
                js(&path)
            ),
        );
        let ticket = inspected["ticket"].as_str().unwrap().to_owned();
        assert_eq!(ticket.len(), 64, "{engine}: {inspected}");
        assert_eq!(inspected["state"], "probing", "{engine}: {inspected}");
        assert_eq!(inspected["name"], "deck.pptx", "{engine}: {inspected}");
        assert_eq!(inspected["drawing"], id.as_str(), "{engine}: {inspected}");
        assert!(
            inspected["expires_at"].as_u64().unwrap() > 0,
            "{engine}: {inspected}"
        );

        let probed = wait_state(&sb.service, &ticket, "probed");
        assert_eq!(probed["format"], "pptx", "{engine}: {probed}");
        assert_eq!(probed["unit_count"], 3, "{engine}: {probed}");
        assert_eq!(
            probed["capabilities"]["reader"], "fixture",
            "{engine}: {probed}"
        );
        let units = probed["units"].as_array().unwrap();
        assert_eq!(units.len(), 3, "{engine}: {probed}");
        assert_eq!(units[1]["ordinal"], 2, "{engine}: {probed}");
        assert_eq!(units[1]["hidden"], true, "{engine}: {probed}");
        assert_eq!(units[1]["label"], "Slide 2", "{engine}: {probed}");
        assert_eq!(units[1]["objects"], 1, "{engine}: {probed}");

        // Paging stays in source order, with 1-based ordinals.
        let page = value_of(
            &sb.service,
            &format!(
                "return crtalo.documents.status({{ticket: {}, offset: 1, limit: 1}})",
                js(&ticket)
            ),
        );
        assert_eq!(page["offset"], 1, "{engine}: {page}");
        assert_eq!(page["limit"], 1, "{engine}: {page}");
        assert_eq!(page["units"][0]["ordinal"], 2, "{engine}: {page}");
        assert!(
            failed(
                &sb.service,
                &format!(
                    "return crtalo.documents.status({{ticket: {}, limit: 101}})",
                    js(&ticket)
                )
            )
            .contains("limit"),
            "{engine}"
        );
        let unknown = failed(
            &sb.service,
            "return crtalo.documents.status({ticket: 'no-such-ticket'})",
        );
        assert!(unknown.contains("no_such_ticket"), "{engine}: {unknown}");

        // Argument and selection refusals leave the ticket probed.
        assert!(
            failed(
                &sb.service,
                &format!(
                    "return crtalo.documents.prepare({{ticket: {}, selection: []}})",
                    js(&ticket)
                )
            )
            .contains("selection is empty"),
            "{engine}"
        );
        assert!(
            failed(
                &sb.service,
                &format!(
                    "return crtalo.documents.prepare({{ticket: {}, selection: [4]}})",
                    js(&ticket)
                )
            )
            .contains("out of range"),
            "{engine}"
        );
        assert!(
            failed(
                &sb.service,
                &format!(
                    "return crtalo.documents.prepare({{ticket: {}, selection: [1], options: {{extra: 1}}}})",
                    js(&ticket)
                )
            )
            .contains("does not take"),
            "{engine}"
        );
        assert!(
            failed(
                &sb.service,
                &format!(
                    "return crtalo.documents.prepare({{ticket: {}, selection: [1], options: {{conversion: 'svg'}}}})",
                    js(&ticket)
                )
            )
            .contains("conversion"),
            "{engine}"
        );
        assert!(
            failed(
                &sb.service,
                &format!(
                    "return crtalo.documents.inspect({{id: {}, path: {}, extra: 1}})",
                    js(&id),
                    js(&path)
                )
            )
            .contains("does not take"),
            "{engine}"
        );

        // Source order wins over click order, duplicates are dropped, defaults are frozen.
        let prepared = value_of(
            &sb.service,
            &format!(
                "return crtalo.documents.prepare({{ticket: {}, selection: [3, 1, 3]}})",
                js(&ticket)
            ),
        );
        assert_eq!(prepared["state"], "preparing", "{engine}: {prepared}");
        assert_eq!(prepared["selection"], json!([1, 3]), "{engine}: {prepared}");
        assert_eq!(
            prepared["options"],
            json!({"conversion": "editable", "scenes": true, "notes": false}),
            "{engine}: {prepared}"
        );
        let ready = wait_state(&sb.service, &ticket, "ready");
        let plan = ready["plan"].as_str().unwrap().to_owned();
        assert_eq!(plan.len(), 64, "{engine}: {ready}");
        let busy = failed(
            &sb.service,
            &format!(
                "return crtalo.documents.prepare({{ticket: {}, selection: [1]}})",
                js(&ticket)
            ),
        );
        assert!(busy.contains("state_busy"), "{engine}: {busy}");

        let discarded = value_of(
            &sb.service,
            &format!(
                "return crtalo.documents.discard({{ticket: {}}})",
                js(&ticket)
            ),
        );
        assert_eq!(discarded, json!({"discarded": true}), "{engine}");
        assert_eq!(
            value_of(
                &sb.service,
                &format!(
                    "return crtalo.documents.discard({{ticket: {}}})",
                    js(&ticket)
                )
            ),
            json!({"discarded": true}),
            "{engine}: discard is idempotent"
        );
        assert!(
            failed(
                &sb.service,
                &format!(
                    "return crtalo.documents.status({{ticket: {}}})",
                    js(&ticket)
                )
            )
            .contains("no_such_ticket"),
            "{engine}: a discarded ticket is gone"
        );

        // A changed source is refused, not followed.
        let (ticket2, _) = {
            let inspected = value_of(
                &sb.service,
                &format!(
                    "return crtalo.documents.inspect({{id: {}, path: {}}})",
                    js(&id),
                    js(&path)
                ),
            );
            (inspected["ticket"].as_str().unwrap().to_owned(), ())
        };
        wait_state(&sb.service, &ticket2, "probed");
        fs::write(&source, b"fixture document bytes changed").unwrap();
        let changed = failed(
            &sb.service,
            &format!(
                "return crtalo.documents.prepare({{ticket: {}, selection: [1]}})",
                js(&ticket2)
            ),
        );
        assert!(changed.contains("source_changed"), "{engine}: {changed}");
        let failed_state = value_of(
            &sb.service,
            &format!(
                "return crtalo.documents.status({{ticket: {}}})",
                js(&ticket2)
            ),
        );
        assert_eq!(failed_state["state"], "failed", "{engine}: {failed_state}");
        assert!(
            failed_state["error"]
                .as_str()
                .unwrap()
                .contains("source_changed"),
            "{engine}: {failed_state}"
        );
        value_of(
            &sb.service,
            &format!(
                "return crtalo.documents.discard({{ticket: {}}})",
                js(&ticket2)
            ),
        );
    }
    unscripted();
}

#[test]
fn import_root_and_backend_refusals_and_path_policy() {
    scripting("rust");
    // No configured import folder: refused by name with the way to enable it.
    let no_root = Sandbox::new();
    let bare = service_in(&no_root.root, None);
    let (id, _) = open_drawing(&bare, "No Root");
    let path = no_root.source("deck.pptx");
    let refused = failed(
        &bare,
        &format!(
            "return crtalo.documents.inspect({{id: {}, path: {}}})",
            js(&id),
            js(&path.to_string_lossy())
        ),
    );
    assert!(refused.contains("import_disabled"), "{refused}");
    assert!(refused.contains("--import-root"), "{refused}");

    // A build with no reader refuses by name and admits no ticket.
    let off = Sandbox::new();
    tickets::set_backend(&off.root, Arc::new(doc_backend::Unavailable));
    let (id, _) = open_drawing(&off.service, "Unavailable");
    let path = off.source("deck.pptx");
    let unavailable = failed(
        &off.service,
        &format!(
            "return crtalo.documents.inspect({{id: {}, path: {}}})",
            js(&id),
            js(&path.to_string_lossy())
        ),
    );
    assert!(unavailable.contains("backend_unavailable"), "{unavailable}");
    assert!(
        unavailable.contains("Nothing was read or changed"),
        "{unavailable}"
    );

    // Path policy: absolute, inside the folder, regular file, no link below the root.
    let sb = Sandbox::new();
    sb.fixture();
    let (id, _) = open_drawing(&sb.service, "Paths");
    let source = sb.source("deck.pptx");
    let path = source.to_string_lossy().into_owned();
    let outside = sb.root.join("outside.pptx");
    fs::write(&outside, b"outside").unwrap();
    for (bad, wanted) in [
        ("deck.pptx".to_string(), "absolute"),
        (outside.to_string_lossy().into_owned(), "outside the folder"),
        (sb.import.to_string_lossy().into_owned(), "regular file"),
        ("/nope/deck.pptx".to_string(), "outside the folder"),
    ] {
        let refused = failed(
            &sb.service,
            &format!(
                "return crtalo.documents.inspect({{id: {}, path: {}}})",
                js(&id),
                js(&bad)
            ),
        );
        assert!(refused.contains(wanted), "{bad}: {refused}");
    }
    let bad_id = failed(
        &sb.service,
        &format!(
            "return crtalo.documents.inspect({{id: 'not-an-id', path: {}}})",
            js(&path)
        ),
    );
    assert!(bad_id.contains("id is a drawing id"), "{bad_id}");
    #[cfg(unix)]
    {
        let link = sb.import.join("linked.pptx");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        let refused = failed(
            &sb.service,
            &format!(
                "return crtalo.documents.inspect({{id: {}, path: {}}})",
                js(&id),
                js(&link.to_string_lossy())
            ),
        );
        assert!(refused.contains("Links are not imported"), "{refused}");
    }
    unscripted();
}

#[test]
fn canvas_documents_reference_and_import_on_each_engine() {
    let expected_png = canvas_api::testing::png(8, 6);
    let expected_data = STANDARD.encode(&expected_png);
    for engine in engines() {
        scripting(engine);
        let sb = Sandbox::new();
        sb.fixture();
        let (id, revision) = open_drawing(&sb.service, "Reference and Import");
        let seeded = script(
            &sb.service,
            json!({"id": id, "revision": revision, "code": image_script()}),
        );
        assert!(
            !seeded.1 && seeded.0["ok"] == true,
            "{engine}: {}",
            seeded.0
        );
        let revision = seeded.0["revision"].as_u64().unwrap();

        let source = sb.source("deck.pptx");
        let (ticket, plan) = prepare_plan(
            &sb.service,
            &id,
            &source,
            "[1, 3]",
            Some("{conversion: 'editable', scenes: true}"),
        );

        // Reference returns the approved picture through the picture channel and bounded facts.
        let (body, error, reply) = script_reply(
            &sb.service,
            json!({
                "id": id,
                "revision": revision,
                "code": format!("return canvas.documents({{op: 'reference', plan: {}, unit: 1}})", js(&plan))
            }),
        );
        assert!(!error && body["ok"] == true, "{engine}: {body}");
        let reference = &body["value"];
        assert_eq!(reference["unit"], 1, "{engine}: {reference}");
        assert_eq!(reference["label"], "Slide 1", "{engine}: {reference}");
        assert_eq!(reference["extent_pt"], json!([720, 405]), "{engine}");
        assert_eq!(
            reference["objects"][0]["kind"], "rect",
            "{engine}: {reference}"
        );
        assert_eq!(reference["objects_omitted"], 0, "{engine}: {reference}");
        assert_eq!(reference["picture"], "attached", "{engine}: {reference}");
        let picture = reply["content"]
            .as_array()
            .unwrap()
            .iter()
            .find(|part| part["type"] == "image")
            .unwrap_or_else(|| panic!("{engine}: reference returned no picture: {reply}"));
        assert_eq!(picture["mimeType"], "image/png", "{engine}");
        assert_eq!(picture["data"], expected_data.as_str(), "{engine}");
        assert_eq!(
            script(
                &sb.service,
                json!({"id": id, "revision": revision, "code": "return canvas.ids()"})
            )
            .0["value"],
            json!(["left"]),
            "{engine}: reference changed the drawing"
        );

        for bad in [
            "return canvas.documents({op: 'reference', plan: '<plan>', unit: 2})",
            "return canvas.documents({op: 'reference', plan: '<plan>'})",
            "return canvas.documents({op: 'reference', plan: '<plan>', unit: 1, at: [0, 0]})",
            "return canvas.documents({op: 'reference', plan: 'nope', unit: 1})",
        ] {
            let code = bad.replace("<plan>", &plan);
            let (refused, error) = script(
                &sb.service,
                json!({"id": id, "revision": revision, "code": code}),
            );
            assert!(
                error || refused["ok"] != true,
                "{engine}: {code} should fail: {refused}"
            );
            let text = refused.to_string();
            let wanted = if bad.contains("unit: 2") {
                "not selected"
            } else if bad.contains("at:") {
                "does not take at"
            } else if bad.contains("nope") {
                "no_such_ticket"
            } else {
                "1-based ordinal"
            };
            assert!(text.contains(wanted), "{engine}: {code}: {text}");
        }
        // Reference is read-only, so a stale revision may still read it.
        let (stale_read, error) = script(
            &sb.service,
            json!({
                "id": id,
                "revision": revision - 1,
                "code": format!("return canvas.documents({{op: 'reference', plan: {}, unit: 1}})", js(&plan))
            }),
        );
        assert!(
            !error && stale_read["ok"] == true,
            "{engine}: stale reference: {stale_read}"
        );
        assert_eq!(stale_read["read_only"], true, "{engine}: {stale_read}");
        assert_eq!(stale_read["value"]["unit"], 1, "{engine}");

        // Import is a change: a stale revision refuses it and changes nothing.
        let (stale_import, error) = script(
            &sb.service,
            json!({
                "id": id,
                "revision": revision - 1,
                "code": format!("return canvas.documents({{op: 'import', plan: {}, columns: 2}})", js(&plan))
            }),
        );
        assert!(
            error || stale_import["ok"] != true,
            "{engine}: {stale_import}"
        );
        assert!(
            stale_import.to_string().contains("only reads"),
            "{engine}: {stale_import}"
        );
        assert_eq!(
            script(
                &sb.service,
                json!({"id": id, "revision": revision, "code": "return canvas.ids()"})
            )
            .0["value"],
            json!(["left"]),
            "{engine}: stale import changed the drawing"
        );

        // A plan prepared for another drawing is refused by name.
        let (other_id, other_rev) = open_drawing(&sb.service, "Other Drawing");
        let (other, error) = script(
            &sb.service,
            json!({
                "id": other_id,
                "revision": other_rev,
                "code": format!("return canvas.documents({{op: 'import', plan: {}, columns: 2}})", js(&plan))
            }),
        );
        assert!(error || other["ok"] != true, "{engine}: {other}");
        assert!(
            other.to_string().contains("plan_for_other_drawing"),
            "{engine}: {other}"
        );

        // A preview stages the edit and its assets, saves nothing, and remains applyable after
        // the ticket (and its plan) is discarded.
        let folder = dir(&sb.service, &id).unwrap();
        let file = document_path(&folder);
        let before_bytes = fs::read(&file).unwrap();
        let (preview, error) = script(
            &sb.service,
            json!({
                "id": id,
                "revision": revision,
                "preview": true,
                "on_error": "rollback",
                "code": format!("return canvas.documents({{op: 'import', plan: {}, columns: 2}})", js(&plan))
            }),
        );
        assert!(!error && preview["ok"] == true, "{engine}: {preview}");
        assert_eq!(preview["preview"], true, "{engine}: {preview}");
        let token = preview["preview_token"].as_str().unwrap().to_owned();
        let value = &preview["value"];
        assert_eq!(value["columns"], 2, "{engine}: {value}");
        assert_eq!(value["added"], 4, "{engine}: {value}");
        assert_eq!(
            value["units"].as_array().unwrap().len(),
            2,
            "{engine}: {value}"
        );
        assert_eq!(
            value["scenes"].as_array().unwrap().len(),
            2,
            "{engine}: {value}"
        );
        assert_eq!(value["frame_scenes"], json!([]), "{engine}: {value}");
        assert_eq!(
            fs::read(&file).unwrap(),
            before_bytes,
            "{engine}: preview saved the drawing"
        );
        assert_eq!(
            script(
                &sb.service,
                json!({"id": id, "revision": revision, "code": "return canvas.ids()"})
            )
            .0["value"],
            json!(["left"]),
            "{engine}: preview changed the drawing"
        );
        assert_eq!(
            value_of(
                &sb.service,
                &format!(
                    "return crtalo.documents.discard({{ticket: {}}})",
                    js(&ticket)
                )
            ),
            json!({"discarded": true}),
            "{engine}"
        );
        let applied = value_of(
            &sb.service,
            &format!(
                "return crtalo.preview.apply({{id: {}, preview_token: {}}})",
                js(&id),
                js(&token)
            ),
        );
        assert_eq!(applied["applied_preview"], true, "{engine}: {applied}");
        assert_eq!(applied["revision"], revision + 1, "{engine}: {applied}");
        let doc = loaded_document(&sb.service, &id);
        let scenes: Vec<&Element> = doc.elements.iter().filter(|e| e.kind == "scene").collect();
        assert_eq!(scenes.len(), 2, "{engine}: {doc:?}");
        let mut orders: Vec<u32> = scenes
            .iter()
            .filter_map(|s| s.scene.as_ref().map(|s| s.order))
            .collect();
        orders.sort_unstable();
        assert_eq!(orders, [1, 2], "{engine}");
        let labels: Vec<Option<&str>> = scenes.iter().map(|s| s.label.as_deref()).collect();
        assert_eq!(labels, [Some("Slide 1"), Some("Slide 3")], "{engine}");
        assert_eq!(scenes[0].w, 960.0, "{engine}");
        assert_eq!(scenes[0].h, 540.0, "{engine}");
        // Default origin is right of the existing content, with an 80-unit gap; two columns
        // lay the second unit to the right of the first.
        assert_eq!(scenes[0].x, 160.0 + 80.0, "{engine}");
        assert_eq!(scenes[1].x, 160.0 + 80.0 + 960.0 + 80.0, "{engine}");
        let rects: Vec<&Element> = doc.elements.iter().filter(|e| e.kind == "rect").collect();
        assert_eq!(rects.len(), 3, "{engine}: {rects:?}");
    }
    unscripted();
}

#[test]
fn frames_need_a_decision_and_scenes_are_ordered_and_numbered() {
    for engine in engines() {
        scripting(engine);
        let sb = Sandbox::new();
        sb.fixture();
        let (id, revision) = open_drawing(&sb.service, "Frames");
        let seeded = script(
            &sb.service,
            json!({
                "id": id,
                "revision": revision,
                "code": "return canvas.shapes({shapes: [{id: 'deck', kind: 'frame', at: [0, 0], box: [640, 400], label: 'Deck'}]})"
            }),
        );
        assert!(
            !seeded.1 && seeded.0["ok"] == true,
            "{engine}: {}",
            seeded.0
        );
        let revision = seeded.0["revision"].as_u64().unwrap();
        let source = sb.source("deck.pptx");
        let (ticket, plan) = prepare_plan(
            &sb.service,
            &id,
            &source,
            "[1, 3]",
            Some("{conversion: 'editable', scenes: true}"),
        );

        let (refused, error) = script(
            &sb.service,
            json!({
                "id": id,
                "revision": revision,
                "code": format!("return canvas.documents({{op: 'import', plan: {}}})", js(&plan))
            }),
        );
        assert!(error || refused["ok"] != true, "{engine}: {refused}");
        assert!(
            refused.to_string().contains("needs_frames_decision"),
            "{engine}: {refused}"
        );
        assert!(
            refused.to_string().contains("preserve") && refused.to_string().contains("none"),
            "{engine}: {refused}"
        );
        let (invalid, error) = script(
            &sb.service,
            json!({
                "id": id,
                "revision": revision,
                "code": format!("return canvas.documents({{op: 'import', plan: {}, on_frames: 'keep'}})", js(&plan))
            }),
        );
        assert!(error || invalid["ok"] != true, "{engine}: {invalid}");
        assert!(
            invalid.to_string().contains("on_frames"),
            "{engine}: {invalid}"
        );
        assert_eq!(
            script(
                &sb.service,
                json!({"id": id, "revision": revision, "code": "return canvas.ids()"})
            )
            .0["value"],
            json!(["deck"]),
            "{engine}: a refused import changed the drawing"
        );

        // Preserving the frames makes them the first scenes; an overlapping `at` is moved clear.
        let (imported, error) = script(
            &sb.service,
            json!({
                "id": id,
                "revision": revision,
                "code": format!("return canvas.documents({{op: 'import', plan: {}, at: [0, 0], on_frames: 'preserve'}})", js(&plan))
            }),
        );
        assert!(!error && imported["ok"] == true, "{engine}: {imported}");
        let value = &imported["value"];
        assert_eq!(value["added"], 5, "{engine}: {value}");
        assert_eq!(value["columns"], 2, "{engine}: {value}");
        assert_eq!(
            value["scenes"].as_array().unwrap().len(),
            2,
            "{engine}: {value}"
        );
        assert_eq!(
            value["frame_scenes"].as_array().unwrap().len(),
            1,
            "{engine}: {value}"
        );
        assert!(
            value["warnings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|w| w["code"] == "moved_clear_of_content"),
            "{engine}: {value}"
        );
        let doc = loaded_document(&sb.service, &id);
        let mut scenes: Vec<&Element> = doc.elements.iter().filter(|e| e.kind == "scene").collect();
        scenes.sort_by_key(|s| s.scene.as_ref().map_or(0, |s| s.order));
        let orders: Vec<u32> = scenes
            .iter()
            .map(|s| s.scene.as_ref().unwrap().order)
            .collect();
        assert_eq!(orders, [1, 2, 3], "{engine}: {scenes:?}");
        assert_eq!(
            scenes
                .iter()
                .map(|s| s.label.as_deref())
                .collect::<Vec<_>>(),
            [Some("Deck"), Some("Slide 1"), Some("Slide 3")],
            "{engine}"
        );
        assert!(
            doc.elements
                .iter()
                .any(|e| e.id == "deck" && e.kind == "frame"),
            "{engine}: the frame was dropped"
        );
        let revision = imported["revision"].as_u64().unwrap();

        // scenes: false adds no scenes and needs no frames decision; a hidden unit can be opted in.
        let (ticket2, plan2) = prepare_plan(
            &sb.service,
            &id,
            &source,
            "[2]",
            Some("{conversion: 'editable', scenes: false}"),
        );
        let (imported2, error) = script(
            &sb.service,
            json!({
                "id": id,
                "revision": revision,
                "code": format!("return canvas.documents({{op: 'import', plan: {}, columns: 1}})", js(&plan2))
            }),
        );
        assert!(!error && imported2["ok"] == true, "{engine}: {imported2}");
        assert_eq!(
            imported2["value"]["added"], 1,
            "{engine}: {}",
            imported2["value"]
        );
        assert_eq!(imported2["value"]["scenes"], json!([]), "{engine}");
        assert_eq!(
            imported2["value"]["units"][0]["label"], "Slide 2",
            "{engine}: {}",
            imported2["value"]
        );
        let doc2 = loaded_document(&sb.service, &id);
        assert_eq!(
            doc2.elements.iter().filter(|e| e.kind == "scene").count(),
            3,
            "{engine}: scenes:false added a scene"
        );
        value_of(
            &sb.service,
            &format!(
                "return crtalo.documents.discard({{ticket: {}}})",
                js(&ticket)
            ),
        );
        value_of(
            &sb.service,
            &format!(
                "return crtalo.documents.discard({{ticket: {}}})",
                js(&ticket2)
            ),
        );

        // on_frames: 'none' imports without scenes and says the frames stay the presentation.
        let (fresh, fresh_rev) = open_drawing(&sb.service, "Frames None");
        let seeded = script(
            &sb.service,
            json!({
                "id": fresh,
                "revision": fresh_rev,
                "code": "return canvas.shapes({shapes: [{id: 'only', kind: 'frame', at: [0, 0], box: [640, 400], label: 'Only'}]})"
            }),
        );
        assert!(
            !seeded.1 && seeded.0["ok"] == true,
            "{engine}: {}",
            seeded.0
        );
        let fresh_rev = seeded.0["revision"].as_u64().unwrap();
        let (_ticket3, plan3) =
            prepare_plan(&sb.service, &fresh, &source, "[1]", Some("{scenes: true}"));
        let (no_scenes, error) = script(
            &sb.service,
            json!({
                "id": fresh,
                "revision": fresh_rev,
                "code": format!("return canvas.documents({{op: 'import', plan: {}, on_frames: 'none'}})", js(&plan3))
            }),
        );
        assert!(!error && no_scenes["ok"] == true, "{engine}: {no_scenes}");
        assert_eq!(
            no_scenes["value"]["added"], 1,
            "{engine}: {}",
            no_scenes["value"]
        );
        assert_eq!(no_scenes["value"]["scenes"], json!([]), "{engine}");
        assert!(
            no_scenes["value"]["warnings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|w| w["code"] == "frames_kept_without_scenes"),
            "{engine}: {}",
            no_scenes["value"]
        );
        assert_eq!(
            loaded_document(&sb.service, &fresh)
                .elements
                .iter()
                .filter(|e| e.kind == "scene")
                .count(),
            0,
            "{engine}: on_frames none added scenes"
        );
    }
    unscripted();
}

#[test]
fn preview_and_workspace_import_stage_assets_before_plan_release() {
    let backend = || Arc::new(AssetBackend::new()) as Arc<dyn DocumentBackend>;
    let png = canvas_api::testing::png(8, 6);
    for engine in engines() {
        scripting(engine);
        let sb = Sandbox::new();
        tickets::set_backend(&sb.root, backend());
        let (id, revision) = open_drawing(&sb.service, "Staging");
        let source = sb.source("page.pdf");
        let folder = dir(&sb.service, &id).unwrap();
        let file = document_path(&folder);

        // Preview stages the placed asset outside the drawing's asset cache.
        let (ticket, plan) =
            prepare_plan(&sb.service, &id, &source, "[1]", Some("{scenes: false}"));
        let preview = script(
            &sb.service,
            json!({
                "id": id,
                "revision": revision,
                "preview": true,
                "on_error": "rollback",
                "code": format!("return canvas.documents({{op: 'import', plan: {}, at: [100, 100]}})", js(&plan))
            }),
        );
        assert!(
            !preview.1 && preview.0["ok"] == true,
            "{engine}: {}",
            preview.0
        );
        let token = preview.0["preview_token"].as_str().unwrap().to_owned();
        assert_eq!(preview.0["value"]["added"], 1, "{engine}: {}", preview.0);
        assert!(
            has_staged_file(&folder.join("preview-staging"), &png),
            "{engine}: the preview did not stage the image"
        );
        assert!(fs::metadata(&file).is_ok(), "{engine}");
        let before = fs::read(&file).unwrap();
        assert_eq!(
            loaded_document(&sb.service, &id)
                .elements
                .iter()
                .filter(|e| e.kind == "image")
                .count(),
            0,
            "{engine}: preview changed the drawing"
        );
        value_of(
            &sb.service,
            &format!(
                "return crtalo.documents.discard({{ticket: {}}})",
                js(&ticket)
            ),
        );
        let applied = value_of(
            &sb.service,
            &format!(
                "return crtalo.preview.apply({{id: {}, preview_token: {}}})",
                js(&id),
                js(&token)
            ),
        );
        assert_eq!(applied["applied_preview"], true, "{engine}: {applied}");
        assert_eq!(applied["revision"], revision + 1, "{engine}: {applied}");
        let after_preview = loaded_document(&sb.service, &id);
        let images: Vec<&Element> = after_preview
            .elements
            .iter()
            .filter(|e| e.kind == "image")
            .collect();
        assert_eq!(images.len(), 1, "{engine}: {images:?}");
        assert!(
            images[0]
                .image
                .as_ref()
                .is_some_and(|i| !i.asset.is_empty()),
            "{engine}"
        );
        let saved: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert!(
            saved["embedded_assets"]
                .as_object()
                .is_some_and(|m| !m.is_empty()),
            "{engine}: imported asset was not embedded on save: {saved}"
        );
        assert_ne!(fs::read(&file).unwrap(), before, "{engine}");

        // A restricted workspace refuses the import by name; a whole-drawing workspace accepts it,
        // stages its asset, and commits it after the ticket is discarded.
        let (ticket2, plan2) =
            prepare_plan(&sb.service, &id, &source, "[1]", Some("{scenes: false}"));
        let revision = applied["revision"].as_u64().unwrap();
        let region = value_of(
            &sb.service,
            &format!(
                "return crtalo.workspace.begin({{id: {}, region: [0, 0, 400, 300]}})",
                js(&id)
            ),
        );
        let region = region["workspace"].as_str().unwrap().to_owned();
        let (restricted, error) = script(
            &sb.service,
            json!({
                "id": id,
                "workspace": region,
                "code": format!("return canvas.documents({{op: 'import', plan: {}, at: [40, 40]}})", js(&plan2))
            }),
        );
        assert!(error || restricted["ok"] != true, "{engine}: {restricted}");
        assert!(
            restricted.to_string().contains("scope_denied")
                && restricted.to_string().contains("whole-drawing"),
            "{engine}: {restricted}"
        );
        value_of(
            &sb.service,
            &format!("return crtalo.workspace.discard({})", js(&region)),
        );

        let whole = value_of(
            &sb.service,
            &format!(
                "return crtalo.workspace.begin({{id: {}, region: 'whole'}})",
                js(&id)
            ),
        );
        let whole = whole["workspace"].as_str().unwrap().to_owned();
        let bytes_before = fs::read(&file).unwrap();
        let in_workspace = script(
            &sb.service,
            json!({
                "id": id,
                "workspace": whole,
                "code": format!("return canvas.documents({{op: 'import', plan: {}, at: [400, 0]}})", js(&plan2))
            }),
        );
        assert!(
            !in_workspace.1 && in_workspace.0["ok"] == true,
            "{engine}: {}",
            in_workspace.0
        );
        assert_eq!(
            in_workspace.0["value"]["added"], 1,
            "{engine}: {}",
            in_workspace.0
        );
        assert_eq!(
            fs::read(&file).unwrap(),
            bytes_before,
            "{engine}: workspace wrote the drawing"
        );
        assert_eq!(
            loaded_document(&sb.service, &id)
                .elements
                .iter()
                .filter(|e| e.kind == "image")
                .count(),
            1,
            "{engine}: workspace changed the drawing before commit"
        );
        value_of(
            &sb.service,
            &format!(
                "return crtalo.documents.discard({{ticket: {}}})",
                js(&ticket2)
            ),
        );
        let committed = value_of(
            &sb.service,
            &format!("return crtalo.workspace.commit({})", js(&whole)),
        );
        assert_eq!(committed["committed"], true, "{engine}: {committed}");
        assert_eq!(committed["revision"], revision + 1, "{engine}: {committed}");
        let after_commit = loaded_document(&sb.service, &id);
        assert_eq!(
            after_commit
                .elements
                .iter()
                .filter(|e| e.kind == "image")
                .count(),
            2,
            "{engine}: workspace import was not committed"
        );
    }
    unscripted();
}

#[test]
fn a_background_drawing_run_can_import_a_plan() {
    for engine in engines() {
        scripting(engine);
        let sb = Sandbox::new();
        sb.fixture();
        let (id, revision) = open_drawing(&sb.service, "Background Import");
        let source = sb.source("deck.pptx");
        let (ticket, plan) =
            prepare_plan(&sb.service, &id, &source, "[1]", Some("{scenes: false}"));
        let started = script(
            &sb.service,
            json!({
                "id": id,
                "revision": revision,
                "background": true,
                "max_seconds": 30,
                "code": format!("return canvas.documents({{op: 'import', plan: {}, at: [50, 50]}})", js(&plan))
            }),
        );
        assert!(!started.1, "{engine}: {}", started.0);
        assert_eq!(started.0["status"], "running", "{engine}: {}", started.0);
        let waited = value_of(
            &sb.service,
            &format!("return crtalo.wait({{id: {}, seconds: 30}})", js(&id)),
        );
        assert_eq!(waited["status"], "succeeded", "{engine}: {waited}");
        assert_eq!(waited["result"]["ok"], true, "{engine}: {waited}");
        assert_eq!(waited["result"]["value"]["added"], 1, "{engine}: {waited}");
        assert_eq!(
            loaded_document(&sb.service, &id)
                .elements
                .iter()
                .filter(|e| e.kind == "rect")
                .count(),
            1,
            "{engine}"
        );
        value_of(
            &sb.service,
            &format!(
                "return crtalo.documents.discard({{ticket: {}}})",
                js(&ticket)
            ),
        );
    }
    unscripted();
}

#[test]
fn malformed_backend_answers_are_refused_before_they_are_shown_or_frozen() {
    let unit = |ordinal: u32, key: &str| UnitInfo {
        ordinal,
        key: key.into(),
        label: format!("Unit {ordinal}"),
        kind: "slide".into(),
        hidden: false,
        size_pt: None,
        objects: 0,
    };
    let good = Probed {
        format: "pptx".into(),
        units: vec![unit(1, "a"), unit(2, "b")],
        issues: vec![],
        capabilities: json!({}),
    };
    assert!(check_probed(&good).is_ok());
    let ordered = Probed {
        units: vec![unit(1, "a"), unit(3, "b")],
        ..good.clone()
    };
    assert!(check_probed(&ordered).unwrap_err().contains("ordinals"));
    let duplicate = Probed {
        units: vec![unit(1, "a"), unit(2, "a")],
        ..good.clone()
    };
    assert!(check_probed(&duplicate).unwrap_err().contains("same key"));
    let long_key = Probed {
        units: vec![unit(1, &"k".repeat(257))],
        ..good.clone()
    };
    assert!(check_probed(&long_key).unwrap_err().contains("longer than"));
    let too_many = Probed {
        units: (1..=2001).map(|n| unit(n, &format!("u{n}"))).collect(),
        ..good.clone()
    };
    assert!(
        check_probed(&too_many)
            .unwrap_err()
            .contains("budget_exceeded")
    );

    let empty = PreparedImport {
        units: vec![],
        elements: vec![],
        assets: vec![],
        scenes: false,
        issues: vec![],
    };
    assert!(check_prepared(&empty).is_ok());
    let bad_range = PreparedImport {
        units: vec![PreparedUnit {
            ordinal: 1,
            key: "a".into(),
            label: "A".into(),
            extent: [10.0, 10.0],
            first: 1,
            count: 1,
            reference: None,
            objects: vec![],
            notes: None,
        }],
        elements: vec![Element::new("rect", 0.0, 0.0)],
        ..empty.clone()
    };
    assert!(check_prepared(&bad_range).unwrap_err().contains("range"));
    let scene = PreparedImport {
        elements: vec![Element::new("scene", 0.0, 0.0)],
        ..empty.clone()
    };
    assert!(check_prepared(&scene).unwrap_err().contains("scenes"));
    let duplicate_assets = PreparedImport {
        assets: vec![
            PreparedAsset {
                key: "a".into(),
                extension: "png".into(),
                bytes: vec![1],
            },
            PreparedAsset {
                key: "a".into(),
                extension: "png".into(),
                bytes: vec![2],
            },
        ],
        ..empty.clone()
    };
    assert!(
        check_prepared(&duplicate_assets)
            .unwrap_err()
            .contains("share a key")
    );
    let too_many_elements = PreparedImport {
        elements: (0..doc_backend::MAX_PREPARED_ELEMENTS + 1)
            .map(|_| Element::new("rect", 0.0, 0.0))
            .collect(),
        ..empty
    };
    assert!(
        check_prepared(&too_many_elements)
            .unwrap_err()
            .contains("budget_exceeded")
    );
}

#[test]
fn production_backend_probes_prepares_and_imports_real_fixture_bytes() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/smart_import");
    if !fixtures.is_dir() {
        eprintln!("skipped: smart_import fixtures not present");
        return;
    }
    for (engine, file_name, selection, min_units) in [
        ("rust", "deck-basic.pptx", "[1]", 13usize),
        ("rust", "deck-basic.pptx", "[9]", 13),
        ("rust", "workbook-basic.xlsx", "[1]", 4),
        ("rust", "pages-rotated.pdf", "[4]", 5),
    ] {
        scripting(engine);
        let sb = Sandbox::new();
        let (id, revision) = open_drawing(&sb.service, file_name);
        let source = sb.import.join(file_name);
        fs::copy(fixtures.join(file_name), &source).unwrap();
        let path = source.to_string_lossy().into_owned();
        let inspected = value_of(
            &sb.service,
            &format!(
                "return crtalo.documents.inspect({{id: {}, path: {}}})",
                js(&id),
                js(&path)
            ),
        );
        let ticket = inspected["ticket"].as_str().unwrap().to_owned();
        let probed = wait_state(&sb.service, &ticket, "probed");
        assert_eq!(
            probed["unit_count"].as_u64().unwrap() as usize,
            min_units,
            "{file_name}: {probed}"
        );
        assert_eq!(
            probed["format"],
            if file_name.ends_with(".pptx") {
                "pptx"
            } else if file_name.ends_with(".xlsx") {
                "xlsx"
            } else {
                "pdf"
            }
        );
        let prepared = value_of(
            &sb.service,
            &format!(
                "return crtalo.documents.prepare({{ticket: {}, selection: {selection}, options: {{conversion: 'editable', scenes: true}}}})",
                js(&ticket)
            ),
        );
        assert_eq!(prepared["state"], "preparing", "{file_name}: {prepared}");
        let ready = wait_state(&sb.service, &ticket, "ready");
        let plan = ready["plan"].as_str().unwrap().to_owned();
        let preview = script(
            &sb.service,
            json!({
                "id": id,
                "revision": revision,
                "preview": true,
                "on_error": "rollback",
                "code": format!("return canvas.documents({{op: 'import', plan: {}, at: [40, 40]}})", js(&plan))
            }),
        );
        assert!(
            !preview.1 && preview.0["ok"] == true,
            "{file_name}: {}",
            preview.0
        );
        assert!(
            preview.0["value"]["added"].as_u64().unwrap_or(0) > 0,
            "{file_name}: {}",
            preview.0
        );
        let token = preview.0["preview_token"].as_str().unwrap().to_owned();
        let applied = value_of(
            &sb.service,
            &format!(
                "return crtalo.preview.apply({{id: {}, preview_token: {}}})",
                js(&id),
                js(&token)
            ),
        );
        assert_eq!(applied["applied_preview"], true, "{file_name}: {applied}");
        let after = loaded_document(&sb.service, &id);
        assert!(!after.elements.is_empty(), "{file_name}");
        after
            .validate()
            .unwrap_or_else(|e| panic!("{file_name}: {e}"));
    }
    unscripted();
}

#[test]
fn production_backend_reads_drawio_through_the_service() {
    scripting("rust");
    let sb = Sandbox::new();
    let (id, revision) = open_drawing(&sb.service, "Drawio");
    let source = sb.import.join("diagram.drawio");
    let xml = r##"<mxfile><diagram id="t1" name="Flow"><mxGraphModel><root>
      <mxCell id="0"/><mxCell id="1" parent="0"/>
      <mxCell id="a" value="Start" vertex="1" parent="1"><mxGeometry x="10" y="20" width="120" height="40" as="geometry"/></mxCell>
      <mxCell id="b" value="End" vertex="1" parent="1"><mxGeometry x="180" y="20" width="100" height="40" as="geometry"/></mxCell>
      <mxCell id="e" style="endArrow=classic;" edge="1" parent="1" source="a" target="b"><mxGeometry relative="1" as="geometry"/></mxCell>
    </root></mxGraphModel></diagram></mxfile>"##;
    fs::write(&source, xml).unwrap();
    let path = source.to_string_lossy().into_owned();
    let inspected = value_of(
        &sb.service,
        &format!(
            "return crtalo.documents.inspect({{id: {}, path: {}}})",
            js(&id),
            js(&path)
        ),
    );
    let ticket = inspected["ticket"].as_str().unwrap().to_owned();
    let probed = wait_state(&sb.service, &ticket, "probed");
    assert_eq!(probed["format"], "drawio");
    assert_eq!(probed["unit_count"], 1);
    let prepared = value_of(
        &sb.service,
        &format!(
            "return crtalo.documents.prepare({{ticket: {}, selection: [1], options: {{conversion: 'editable', scenes: false}}}})",
            js(&ticket)
        ),
    );
    assert_eq!(prepared["state"], "preparing", "{prepared}");
    let ready = wait_state(&sb.service, &ticket, "ready");
    let plan = ready["plan"].as_str().unwrap().to_owned();
    let preview = script(
        &sb.service,
        json!({
            "id": id,
            "revision": revision,
            "preview": true,
            "on_error": "rollback",
            "code": format!("return canvas.documents({{op: 'import', plan: {}, at: [40, 40]}})", js(&plan))
        }),
    );
    assert!(!preview.1 && preview.0["ok"] == true, "{}", preview.0);
    let token = preview.0["preview_token"].as_str().unwrap().to_owned();
    let applied = value_of(
        &sb.service,
        &format!(
            "return crtalo.preview.apply({{id: {}, preview_token: {}}})",
            js(&id),
            js(&token)
        ),
    );
    assert_eq!(applied["applied_preview"], true, "{applied}");
    let after = loaded_document(&sb.service, &id);
    assert_eq!(
        after.elements.iter().filter(|e| e.kind == "arrow").count(),
        1
    );
    after.validate().unwrap();
    unscripted();
}

#[test]
fn a_host_without_a_resolver_refuses_canvas_documents_by_name() {
    script::force_enabled(Some(true));
    script::force_engine(Some("rust"));
    for code in [
        "return canvas.documents({op: 'reference', plan: 'p', unit: 1})",
        "return canvas.documents({op: 'import', plan: 'p'})",
    ] {
        let mut draft = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        let out = script::run_in(
            &mut draft,
            code,
            &script::Context::default(),
            &mut Recorder::default(),
        );
        assert!(!out.ok, "{code} should fail without a resolver");
        let message = out
            .error
            .as_ref()
            .and_then(|error| error["message"].as_str())
            .unwrap_or_default();
        assert!(
            message.contains("no document resolver"),
            "{code}: {message}"
        );
        assert!(draft.document.elements.is_empty());
    }
    unscripted();
}

#[test]
fn import_keeps_local_points_copies_notes_and_adapts_contrast_on_dark_paper() {
    struct RichBackend;
    impl DocumentBackend for RichBackend {
        fn available(&self) -> bool {
            true
        }
        fn probe(&self, _source: &Path) -> Result<Probed, String> {
            Ok(Probed {
                format: "pptx".into(),
                units: vec![
                    UnitInfo {
                        ordinal: 1,
                        key: "s1".into(),
                        label: "Slide 1".into(),
                        kind: "slide".into(),
                        hidden: false,
                        size_pt: Some([300.0, 225.0]),
                        objects: 2,
                    },
                    UnitInfo {
                        ordinal: 2,
                        key: "s2".into(),
                        label: "Slide 2".into(),
                        kind: "slide".into(),
                        hidden: false,
                        size_pt: Some([300.0, 225.0]),
                        objects: 1,
                    },
                ],
                issues: vec![],
                capabilities: json!({"reader": "rich-fixture", "conversion": ["editable"]}),
            })
        }
        fn prepare(
            &self,
            _source: &Path,
            _probed: &Probed,
            selection: &[u32],
            options: &PrepareOptions,
        ) -> Result<PreparedImport, String> {
            let mut elements = Vec::new();
            let mut units = Vec::new();
            for &ordinal in selection {
                let first = elements.len();
                let mut line = Element::new("arrow", 10.0, 20.0);
                line.id = format!("arrow-{ordinal}");
                line.x = 10.0;
                line.y = 20.0;
                line.points = vec![[0.0, 0.0], [60.0, 40.0]];
                line.style.stroke = "#111111".into();
                line.w = 60.0;
                line.h = 40.0;
                elements.push(line);

                let mut text = Element::new("text", 10.0, 80.0);
                text.id = format!("txt-{ordinal}");
                text.x = 10.0;
                text.y = 80.0;
                text.label = Some("Dark text".into());
                text.style.text_color = Some("#111111".into());
                text.w = 120.0;
                text.h = 24.0;
                elements.push(text);

                units.push(PreparedUnit {
                    ordinal,
                    key: format!("s{ordinal}"),
                    label: format!("Slide {ordinal}"),
                    extent: [400.0, 300.0],
                    first,
                    count: 2,
                    reference: None,
                    objects: vec![],
                    notes: options.notes.then(|| format!("Speaker note {ordinal}")),
                });
            }
            Ok(PreparedImport {
                units,
                elements,
                assets: vec![],
                scenes: options.scenes,
                issues: vec![json!({
                    "code": "reference_unavailable",
                    "severity": "info",
                    "unit": "s1",
                    "count": 1,
                    "detail": "poppler pdftocairo not installed"
                })],
            })
        }
    }

    script::force_enabled(Some(true));
    script::force_engine(Some("rust"));
    let sb = Sandbox::new();
    tickets::set_backend(&sb.root, Arc::new(RichBackend));
    let (id, revision) = open_drawing(&sb.service, "Rich Import");
    // Persist dark paper on the target drawing so WCAG contrast adaptation runs on import.
    {
        let mut doc = loaded_document(&sb.service, &id);
        doc.meta.paper = Some("#111111".into());
        let (mut next, _, _, _) = load(&sb.service, &id).unwrap();
        next.document = Arc::new(doc);
        next.paper = Some("#111111".into());
        next.dark = true;
        let drawing_dir = dir(&sb.service, &id).unwrap();
        let before = fs::read(document_path(&drawing_dir)).unwrap();
        super::persistence::save(&next, &drawing_dir, Some(&before)).unwrap();
    }

    let source = sb.source("rich.pptx");
    let (_, plan) = prepare_plan(
        &sb.service,
        &id,
        &source,
        "[1, 2]",
        Some("{conversion: 'editable', scenes: true, notes: true}"),
    );
    let (ref_body, ref_err) = script(
        &sb.service,
        json!({
            "id": id,
            "revision": revision,
            "code": format!("return canvas.documents({{op: 'reference', plan: {}, unit: 1}})", js(&plan))
        }),
    );
    assert!(ref_err || ref_body["ok"] != true);
    assert!(
        ref_body.to_string().contains("poppler pdftocairo not installed"),
        "{ref_body}"
    );

    let (imported, error) = script(
        &sb.service,
        json!({
            "id": id,
            "revision": revision,
            "code": format!("return canvas.documents({{op: 'import', plan: {}, at: [200, 150]}})", js(&plan))
        }),
    );
    assert!(!error && imported["ok"] == true, "{imported}");
    let doc = loaded_document(&sb.service, &id);

    // Points must stay local offsets relative to (x, y), never shifted by (dx, dy).
    let mut arrows: Vec<&Element> = doc.elements.iter().filter(|e| e.kind == "arrow").collect();
    arrows.sort_by(|a, b| a.x.total_cmp(&b.x));
    assert_eq!(arrows.len(), 2);
    assert_eq!(arrows[0].x, 210.0);
    assert_eq!(arrows[0].y, 170.0);
    assert_eq!(arrows[0].points, vec![[0.0, 0.0], [60.0, 40.0]]);
    assert_eq!(arrows[1].x, 200.0 + 400.0 + 80.0 + 10.0);
    assert_eq!(arrows[1].y, 170.0);
    assert_eq!(arrows[1].points, vec![[0.0, 0.0], [60.0, 40.0]]);

    // Notes from PreparedUnit must be copied into SceneSettings.notes.
    let mut scenes: Vec<&Element> = doc.elements.iter().filter(|e| e.kind == "scene").collect();
    scenes.sort_by_key(|s| s.scene.as_ref().map_or(0, |s| s.order));
    assert_eq!(scenes.len(), 2);
    assert_eq!(
        scenes[0].scene.as_ref().and_then(|s| s.notes.as_deref()),
        Some("Speaker note 1")
    );
    assert_eq!(
        scenes[1].scene.as_ref().and_then(|s| s.notes.as_deref()),
        Some("Speaker note 2")
    );

    // Dark ink imported onto dark paper must be adapted by the contrast pass.
    let texts: Vec<&Element> = doc.elements.iter().filter(|e| e.kind == "text").collect();
    assert_eq!(texts.len(), 2);
    for t in texts {
        assert_ne!(
            t.style.text_color.as_deref(),
            Some("#111111"),
            "dark text should have been adapted on dark paper: {t:?}"
        );
    }
    unscripted();
}

#[test]
fn section_formats_default_scenes_off_in_mcp_prepare() {
    struct XlsxStub;
    impl DocumentBackend for XlsxStub {
        fn available(&self) -> bool {
            true
        }
        fn probe(&self, _source: &Path) -> Result<Probed, String> {
            Ok(Probed {
                format: "xlsx".into(),
                units: vec![UnitInfo {
                    ordinal: 1,
                    key: "sheet:1".into(),
                    label: "Sheet1".into(),
                    kind: "sheet".into(),
                    hidden: false,
                    size_pt: None,
                    objects: 3,
                }],
                issues: vec![],
                capabilities: json!({"reader": "stub", "conversion": ["editable"]}),
            })
        }
        fn prepare(
            &self,
            _source: &Path,
            _probed: &Probed,
            _selection: &[u32],
            options: &PrepareOptions,
        ) -> Result<PreparedImport, String> {
            Ok(PreparedImport {
                units: vec![],
                elements: vec![],
                assets: vec![],
                scenes: options.scenes,
                issues: vec![],
            })
        }
    }
    script::force_enabled(Some(true));
    script::force_engine(Some("rust"));
    let sb = Sandbox::new();
    tickets::set_backend(&sb.root, Arc::new(XlsxStub));
    let (id, _) = open_drawing(&sb.service, "Workbook Defaults");
    let source = sb.source("book.xlsx");
    let inspected = value_of(
        &sb.service,
        &format!(
            "return crtalo.documents.inspect({{id: {}, path: {}}})",
            js(&id),
            js(&source.to_string_lossy())
        ),
    );
    let ticket = inspected["ticket"].as_str().unwrap().to_owned();
    let probed = wait_state(&sb.service, &ticket, "probed");
    assert_eq!(probed["units"][0]["objects"], 3);
    let prepared = value_of(
        &sb.service,
        &format!(
            "return crtalo.documents.prepare({{ticket: {}, selection: [1]}})",
            js(&ticket)
        ),
    );
    assert_eq!(prepared["options"]["scenes"], false);
    assert_eq!(prepared["options"]["notes"], false);
    unscripted();
}
