//! The parity test of the script functions (`functions_doc.rs`, `skills/crtalo/functions.md`). Each registry
//! operation is bound to a JavaScript function or exempt with a reason; each function has a section in the
//! committed sheet and an example; and each example runs as written through the script-only `script` tool, on
//! every engine this machine has (Rust always, TypeScript when a runtime is installed). A function that cannot
//! run here is listed with its reason and asserted to have one; nothing is skipped silently.

use super::super::{Service, private_dir};
use super::dispatch::tool;
use super::persistence::document_path;
use crate::canvas_api::functions_doc::{self, Group, Operation};
use crate::canvas_api::registry::{self};
use crate::canvas_api::{script, script_ts};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::AtomicUsize},
};
use uuid::Uuid;

/// The committed sheet, in the skill folder.
fn sheet_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("skills/crtalo/functions.md")
}

/// The engines this machine can run a script on: Rust always, TypeScript when its runtime is installed.
fn engines() -> Vec<&'static str> {
    let mut names = vec!["rust"];
    if script_ts::runtime().is_some() {
        names.push("ts");
    }
    names
}

/// Scripting on, on one engine, for this test thread.
fn scripting(engine: &str) {
    script::force_enabled(Some(true));
    script::force_engine(Some(engine));
}

/// A service over one private folder, with an import folder beside it (the way the service builds one).
fn service_in(root: &Path, import: &Path) -> Service {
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
        import_root: Some(Arc::new(import.to_path_buf())),
        leases: crate::file_lease::Registry::at(root.join("leases")),
        share: None,
        share_handle: None,
    }
}

/// One `script` call, as a client sees it: Ok for an answer, Err for an error answer.
fn script_call(service: &Service, args: Value) -> Result<Value, Value> {
    // A call refused only because every TypeScript worker is busy (other tests in this process hold the
    // shared pool) changed nothing, so it is asked again, as the other service tests do.
    let started = std::time::Instant::now();
    let response = loop {
        let response = tool(service, "script", &args).unwrap();
        let busy = response["content"][0]["text"]
            .as_str()
            .is_some_and(|text| text.contains("script workers are busy"));
        if busy && started.elapsed() < std::time::Duration::from_secs(60) {
            std::thread::sleep(std::time::Duration::from_millis(50));
            continue;
        }
        break response;
    };
    let value = serde_json::from_str(response["content"][0]["text"].as_str().unwrap()).unwrap();
    if response["isError"] == true {
        Err(value)
    } else {
        Ok(value)
    }
}

/// A private service for one example, so no example sees another's drawings.
struct Sandbox {
    root: PathBuf,
    import: PathBuf,
    service: Service,
    /// Kept alive while a share example runs: the runtime its share host's tasks live on.
    share_runtime: Option<tokio::runtime::Runtime>,
}

impl Sandbox {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("crtalo-fn-{}", Uuid::new_v4().simple()));
        private_dir(&root).unwrap();
        let root = fs::canonicalize(root).unwrap();
        let import = root.join("import");
        fs::create_dir_all(&import).unwrap();
        let service = service_in(&root, &import);
        Self {
            root,
            import,
            service,
            share_runtime: None,
        }
    }

    /// Gives this sandbox a share host on its own runtime, with the fake tunnel provider:
    /// a share example then publishes to a `*.test` origin on loopback, never to a real tunnel.
    fn enable_share(&mut self) {
        if self.service.share.is_some() {
            return;
        }
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let host = crate::collab::service_host::ServiceHost::new(
            crate::collab::links::LinkStore::at(self.root.join("share-store")),
            crate::file_lease::Registry::at(self.root.join("share-leases")),
            Arc::default(),
        );
        let fake = Arc::new(crate::collab::web_provider::FakeProvider::new(
            self.root.join("share-provider"),
        ));
        host.set_provider_for_test(fake);
        // A minimal browser build, so a share example's tunnel has assets to serve.
        let build = self.root.join("share-web-build");
        fs::create_dir_all(&build).unwrap();
        fs::write(build.join("index.html"), "<html>shell</html>").unwrap();
        fs::write(build.join("app-1234abcd.wasm"), b"wasm").unwrap();
        runtime.block_on(async {
            host.set_web_config(crate::collab::web::WebConfig {
                static_dir: Some(build),
                provider: crate::collab::web_provider::ProviderKind::OpenTunnel,
                ..Default::default()
            })
            .await
            .unwrap();
            host.start().await.unwrap();
        });
        self.service.share = Some(host);
        self.service.share_handle = Some(runtime.handle().clone());
        self.share_runtime = Some(runtime);
    }

    /// A drawing with the two boxes `left` and `right`, the drawing the canvas examples run on.
    /// Returns its id and its revision.
    fn seeded_drawing(&self) -> (String, u64) {
        let opened = script_call(
            &self.service,
            json!({"code": "return crtalo.open({title: 'Example', size: [1200, 800]})"}),
        )
        .unwrap();
        let id = opened["value"]["id"].as_str().unwrap().to_owned();
        let revision = opened["value"]["revision"].as_u64().unwrap();
        let seeded = script_call(
            &self.service,
            json!({"id": id, "revision": revision, "code": "canvas.shapes({shapes: [{id: 'left', kind: 'rect', at: [40, 40], box: [120, 80], label: 'Left'}, {id: 'right', kind: 'rect', at: [700, 40], box: [120, 80], label: 'Right'}]}); return canvas.ids()"}),
        )
        .unwrap();
        (id, seeded["revision"].as_u64().unwrap())
    }

    /// A preview on the drawing, whose token an example applies or discards.
    fn preview_token(&self, id: &str, revision: u64) -> String {
        let answer = script_call(
            &self.service,
            json!({"id": id, "revision": revision, "preview": true, "on_error": "rollback", "code": "canvas.shapes({shapes: [{id: 'preview_box', kind: 'rect', at: [400, 400], box: [80, 40]}]}); return 1"}),
        )
        .unwrap();
        answer["preview_token"]
            .as_str()
            .unwrap_or_else(|| panic!("the preview answered {answer}"))
            .to_owned()
    }
}

/// Runs one example on a drawing draft through the script engine, with the test host answering pictures.
/// Used for the functions whose picture the service renders in a child process (`functions_doc::DRAFT_RUN`).
fn check_on_draft(engine: &str, op: &Operation) -> Result<(), String> {
    use crate::canvas_api::testing::Recorder;
    use crate::canvas_api::{Draft, Mode, Profile, script};
    use crate::scene::Document;
    let mut draft = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
    draft.canvas = [0.0, 0.0, 1200.0, 800.0];
    let mut host = Recorder::default();
    let program = |draft: &mut Draft, code: &str, host: &mut Recorder| {
        let context = script::Context {
            library: String::new(),
            memory: serde_json::Map::new(),
            session: None,
            reset: false,
            library_given: false,
            key: op.js.clone(),
            keep: true,
            clear_memory: false,
            clear_library: false,
            clear_declarations: false,
            service: false,
            read_only: false,
            busy_job: None,
            spec: None,
            pausable: false,
            resume: None,
            error_pause: false,
        };
        script::run_in(draft, code, &context, host)
    };
    let seeded = program(
        &mut draft,
        "canvas.shapes({shapes: [{id: 'left', kind: 'rect', at: [40, 40], box: [120, 80], label: 'Left'}, {id: 'right', kind: 'rect', at: [700, 40], box: [120, 80], label: 'Right'}]}); return canvas.ids()",
        &mut host,
    );
    if !seeded.ok {
        return Err(format!(
            "{engine}: the seed drawing failed: {:?}",
            seeded.error
        ));
    }
    let outcome = program(&mut draft, op.example, &mut host);
    if !outcome.ok {
        return Err(format!(
            "{engine}: {} on a draft failed: {:?}",
            op.js, outcome.error
        ));
    }
    Ok(())
}

/// A pausing example (`functions_doc::PAUSES`), answered by the test suite, on either engine: the first call must
/// answer `waiting`, and a resume with a canned answer must end ok with that answer as its value.
fn check_pause(
    engine: &str,
    op: &Operation,
    service: &Service,
    first: Result<Value, Value>,
) -> Result<(), String> {
    let waiting = first.map_err(|error| {
        format!(
            "{engine}: {} failed before its pause: {}",
            op.js, error["error"]
        )
    })?;
    if waiting["status"] != json!("waiting") {
        return Err(format!("{engine}: {} did not pause: {waiting}", op.js));
    }
    let run = waiting["run"]
        .as_str()
        .ok_or_else(|| format!("{engine}: {} waiting answer names no run: {waiting}", op.js))?
        .to_owned();
    let resumed = script_call(
        service,
        json!({"resume": run, "answer": {"action": "keep"}}),
    )
    .map_err(|error| format!("{engine}: {} failed on resume: {error}", op.js))?;
    if resumed["value"] != json!({"action": "keep"}) {
        return Err(format!(
            "{engine}: {} resumed to {resumed}, not its answer",
            op.js
        ));
    }
    Ok(())
}

/// Runs one operation's example on one engine, as a `script` call, and asserts it succeeded.
fn check_example(engine: &str, op: &Operation) -> Result<(), String> {
    let mut sandbox = Sandbox::new();
    if op.js.starts_with("crtalo.share.") {
        sandbox.enable_share();
    }
    let mut code = op.example.to_owned();
    // A canvas, toolkit, shorthand or layout example runs in a drawing; a service example runs alone unless it
    // names a drawing, or needs one (an import copies a drawing file; a preview needs a drawing to preview on).
    let pauses = functions_doc::PAUSES.iter().any(|(name, _)| *name == op.js);
    let needs_drawing = op.group != Group::Service
        || code.contains("<drawing>")
        || code.contains("<preview_token>")
        || code.contains("import_copy")
        || code.contains("<import file>")
        || pauses;
    let drawing = needs_drawing.then(|| sandbox.seeded_drawing());
    if let Some((id, revision)) = &drawing {
        if code.contains("<preview_token>") {
            let token = sandbox.preview_token(id, *revision);
            code = code.replace("<preview_token>", &token);
        }
        code = code.replace("<drawing>", id);
        if code.contains("import_copy") || code.contains("<import file>") {
            let copied = sandbox.import.join("example.rune-canvas.json");
            fs::copy(document_path(&sandbox.root.join(id)), &copied).unwrap();
            code = code.replace("<import file>", &copied.to_string_lossy());
        }
    }
    let args = match (&drawing, op.group) {
        (Some((id, revision)), group) if group != Group::Service || pauses => {
            json!({"id": id, "revision": revision, "code": code})
        }
        _ => json!({"code": code}),
    };
    if pauses {
        return check_pause(
            engine,
            op,
            &sandbox.service,
            script_call(&sandbox.service, args),
        );
    }
    let answer = script_call(&sandbox.service, args)
        .map_err(|error| format!("{engine}: {} failed: {error}", op.js))?;
    if answer["ok"] == json!(false) {
        return Err(format!("{engine}: {} answered not ok: {answer}", op.js));
    }
    Ok(())
}

#[test]
fn every_registry_operation_is_bound_documented_and_its_example_runs() {
    // The recipes folder and the stamps folder are the user's: the examples that save into them use test folders.
    let _recipes = super::service_recipes_tests::recipes_for_test("functions-parity");
    // The styles folder is the user's too: the style examples read and compile a style in a test folder.
    let _styles = crate::styles::test_folder("functions-parity");
    crate::styles::create("Example", None).unwrap();
    let _templates = crate::templates::test_folder("functions-parity");
    crate::templates::create("Example", None, None).unwrap();
    crate::stamps::set_test_dir(Some(
        std::env::temp_dir().join(format!("crtalo-fn-stamps-{}", Uuid::new_v4().simple())),
    ));

    let ops = functions_doc::operations();

    // Every registry operation is bound (to a function the engines bind) or exempt with a reason, and every
    // binding has a section in the sheet.
    let bound = registry::script_functions();
    let names_of = |namespace: &str| -> Vec<String> {
        bound[namespace]
            .as_array()
            .unwrap_or_else(|| panic!("{namespace} is not a namespace"))
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect()
    };
    for op in &ops {
        let (namespace, name) = op.js.split_once('.').expect("a namespaced function");
        assert!(
            names_of(namespace).iter().any(|n| n == name),
            "{} has a section but no engine binding",
            op.js
        );
    }
    for entry in registry::ENTRIES {
        let bindings = functions_doc::bindings_of(entry);
        if bindings.is_empty() {
            assert!(
                functions_doc::UNBOUND
                    .iter()
                    .any(|(name, reason, _)| *name == entry.name && !reason.is_empty()),
                "registry operation {} is neither bound nor exempt with a reason",
                entry.name
            );
        }
        for js in bindings {
            assert!(
                ops.iter().any(|op| op.js == js),
                "{js} is bound but has no section in functions.md"
            );
        }
    }

    // Every function has a section in the committed sheet, and the sheet is the generated one.
    let committed = fs::read_to_string(sheet_path()).expect("skills/crtalo/functions.md");
    for op in &ops {
        assert!(
            committed.contains(&format!("### `{}`", op.js)),
            "functions.md has no section for {}",
            op.js
        );
    }

    // Every example runs as written, through the script tool, on every engine. A function that cannot run here
    // is asserted to have its reason and is not run.
    let mut failures = Vec::new();
    for engine in engines() {
        scripting(engine);
        for op in &ops {
            match op.untestable {
                Some(reason) => assert!(!reason.is_empty(), "{} has an empty reason", op.js),
                None => {
                    let run = if functions_doc::draft_reason(&op.js).is_some() {
                        check_on_draft(engine, op)
                    } else {
                        check_example(engine, op)
                    };
                    if let Err(message) = run {
                        failures.push(message);
                    }
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} example(s) do not run as written:\n{}",
        failures.len(),
        failures
            .iter()
            .map(|f| {
                let cut: String = f.chars().take(600).collect();
                format!("- {cut}")
            })
            .collect::<Vec<_>>()
            .join("\n")
    );
    script::force_engine(None);
    script::force_enabled(None);
}

/// The committed sheet is the generator's output. With `CRTALO_REGEN_DOCS=1` the file is rewritten instead.
#[test]
fn functions_md_matches_the_registry() {
    let generated = functions_doc::markdown();
    if std::env::var("CRTALO_REGEN_DOCS").as_deref() == Ok("1") {
        fs::write(sheet_path(), &generated).expect("write functions.md");
        return;
    }
    let committed = fs::read_to_string(sheet_path()).expect("skills/crtalo/functions.md");
    assert!(
        committed == generated,
        "skills/crtalo/functions.md is out of date with the registry: run CRTALO_REGEN_DOCS=1 cargo test --locked functions_md"
    );
}
