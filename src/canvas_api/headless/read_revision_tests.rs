//! The drawing revision under the script-only surface. Every drawing run is a `script` call, so a
//! read is one too: a run that changes no element must keep the revision (its sidecars move through
//! their own generation, `script_tx.rs` `save_sidecars`), or one agent's read would make another
//! agent's revision stale. Service-level through the MCP entry point, on both engines.
use super::super::Service;
use super::script_tx::{SCRIPT_GENERATION, SCRIPT_JOURNAL, SCRIPT_MEMORY};
use crate::canvas_api::registry::{self, Surface};
use crate::canvas_api::script;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, atomic::AtomicUsize};
use uuid::Uuid;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "crtalo-read-revision-{name}-{}",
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

/// One `script` call through the MCP entry point: the answer body and whether it was an error. A
/// call refused only because the TypeScript pool is busy is asked again (a refusal changes nothing).
fn script(s: &Service, arguments: Value) -> (Value, bool) {
    let started = std::time::Instant::now();
    loop {
        let reply = super::super::tool_call(
            s,
            &json!({"name": "script", "arguments": arguments}),
            "read-revision-test",
        );
        let text = reply["content"][0]["text"].as_str().unwrap_or("null");
        let body: Value = serde_json::from_str(text).unwrap_or_else(|_| json!(text));
        if body.to_string().contains("script workers are busy")
            && started.elapsed() < std::time::Duration::from_secs(60)
        {
            std::thread::sleep(std::time::Duration::from_millis(20));
            continue;
        }
        return (body, reply["isError"] == true);
    }
}

/// A drawing run that must succeed: its answer.
fn run(s: &Service, id: &str, revision: u64, code: &str) -> Value {
    let (answer, error) = script(s, json!({"id": id, "revision": revision, "code": code}));
    assert!(!error && answer["ok"] == true, "{code}: {answer}");
    answer
}

/// A new drawing, opened by a service-level run: its id and first revision.
fn open(s: &Service) -> (String, u64) {
    let (answer, error) = script(s, json!({"code": "return crtalo.open({title: 'Reads'})"}));
    assert!(!error && answer["ok"] == true, "{answer}");
    let value = &answer["value"];
    (
        value["id"].as_str().unwrap().to_owned(),
        value["revision"].as_u64().unwrap(),
    )
}

/// Adds one rectangle with the given id; the revision it answers with.
fn write_one(s: &Service, id: &str, revision: u64, shape: &str) -> u64 {
    let code = format!(
        "canvas.shapes({{shapes:[{{id:'{shape}', kind:'rect', at:[0,0], box:[50,40]}}]}}); return 1"
    );
    run(s, id, revision, &code)["revision"].as_u64().unwrap()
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

#[test]
fn two_reads_in_a_row_keep_the_revision() {
    registry::force_surface(Some(Surface::Script));
    let root = scratch("two-reads");
    let s = service_in(&root);
    on_each_engine(|engine| {
        let (id, revision) = open(&s);
        let written = write_one(&s, &id, revision, "a");
        assert_eq!(written, revision + 1, "{engine}");
        let first = run(&s, &id, written, "return canvas.ids()");
        let second = run(&s, &id, written, "return canvas.ids()");
        assert_eq!(first["revision"], written, "{engine}: {first}");
        assert_eq!(second["revision"], written, "{engine}: {second}");
        assert_eq!(first["value"], json!(["a"]), "{engine}: {first}");
        // The write made with the revision the reads named still lands, and moves it by one.
        assert_eq!(write_one(&s, &id, written, "b"), written + 1, "{engine}");
    });
    registry::force_surface(None);
}

#[test]
fn a_read_after_a_write_keeps_the_writes_revision() {
    registry::force_surface(Some(Surface::Script));
    let root = scratch("read-after-write");
    let s = service_in(&root);
    on_each_engine(|engine| {
        let (id, revision) = open(&s);
        let written = write_one(&s, &id, revision, "a");
        let read = run(
            &s,
            &id,
            written,
            "return [canvas.element('a').kind, canvas.ids()]",
        );
        assert_eq!(read["revision"], written, "{engine}: {read}");
        assert_eq!(read["value"], json!(["rect", ["a"]]), "{engine}: {read}");
    });
    registry::force_surface(None);
}

#[test]
fn a_read_that_sets_memory_keeps_the_revision_and_survives_a_fresh_service() {
    registry::force_surface(Some(Surface::Script));
    let root = scratch("memory-read");
    let s = service_in(&root);
    on_each_engine(|engine| {
        let (id, revision) = open(&s);
        let written = write_one(&s, &id, revision, "a");
        let read = run(
            &s,
            &id,
            written,
            "memory.set('kept', 'yes'); return canvas.ids()",
        );
        assert_eq!(read["revision"], written, "{engine}: {read}");
        // A fresh service on the same folder reads the saved memory back, at the same revision.
        let fresh = service_in(&root);
        let back = run(&fresh, &id, written, "return memory.get('kept')");
        assert_eq!(back["value"], "yes", "{engine}: {back}");
        assert_eq!(back["revision"], written, "{engine}: {back}");
        let saved = fs::read_to_string(
            super::persistence::dir(&s, &id)
                .unwrap()
                .join(SCRIPT_MEMORY),
        )
        .unwrap();
        assert!(saved.contains("\"kept\""), "{engine}: memory is on disk");
    });
    registry::force_surface(None);
}

#[test]
fn a_typescript_declaration_made_in_a_read_survives() {
    registry::force_surface(Some(Surface::Script));
    let root = scratch("declaration-read");
    let s = service_in(&root);
    on_each_engine(|engine| {
        // The Rust fallback keeps no top-level declarations between runs (scripting.md).
        if engine != "ts" {
            return;
        }
        let (id, revision) = open(&s);
        let written = write_one(&s, &id, revision, "a");
        let read = run(
            &s,
            &id,
            written,
            "function kept42() { return 42 } return canvas.ids()",
        );
        assert_eq!(read["revision"], written, "{engine}: {read}");
        let fresh = service_in(&root);
        let later = run(&fresh, &id, written, "return kept42()");
        assert_eq!(later["value"], 42, "{engine}: {later}");
        assert_eq!(later["revision"], written, "{engine}: {later}");
    });
    registry::force_surface(None);
}

#[test]
fn a_write_still_moves_the_revision_by_exactly_one() {
    registry::force_surface(Some(Surface::Script));
    let root = scratch("writes-move");
    let s = service_in(&root);
    on_each_engine(|engine| {
        let (id, revision) = open(&s);
        let one = write_one(&s, &id, revision, "a");
        assert_eq!(one, revision + 1, "{engine}");
        // Three shapes in one program are one revision.
        let three = run(
            &s,
            &id,
            one,
            "canvas.shapes({shapes:[{id:'b', kind:'rect', at:[0,0], box:[5,5]},{id:'c', kind:'rect', at:[9,0], box:[5,5]},{id:'d', kind:'rect', at:[18,0], box:[5,5]}]}); return 3",
        );
        assert_eq!(three["revision"], one + 1, "{engine}: {three}");
        // An element change and a memory change in one program are still one revision.
        let both = run(
            &s,
            &id,
            one + 1,
            "canvas.shapes({shapes:[{id:'e', kind:'rect', at:[0,40], box:[5,5]}]}); memory.set('m', 1); return 1",
        );
        assert_eq!(both["revision"], one + 2, "{engine}: {both}");
    });
    registry::force_surface(None);
}

#[test]
fn a_run_with_only_a_caught_refused_call_keeps_the_revision() {
    registry::force_surface(Some(Surface::Script));
    let root = scratch("caught-refusal");
    let s = service_in(&root);
    on_each_engine(|engine| {
        let (id, revision) = open(&s);
        let written = write_one(&s, &id, revision, "a");
        let answer = run(
            &s,
            &id,
            written,
            "let caught = 0; try { canvas.shapes({shapes:[{id:'bad', kind:'nope', at:[0,0], box:[1,1]}]}); } catch (e) { caught = 1; } return [caught, canvas.ids()]",
        );
        assert_eq!(answer["revision"], written, "{engine}: {answer}");
        assert_eq!(answer["value"], json!([1, ["a"]]), "{engine}: {answer}");
    });
    registry::force_surface(None);
}

#[test]
fn a_second_agents_write_with_the_revision_it_read_before_another_agents_read_succeeds() {
    registry::force_surface(Some(Surface::Script));
    let root = scratch("two-agents");
    let s = service_in(&root);
    on_each_engine(|engine| {
        let (id, revision) = open(&s);
        let current = write_one(&s, &id, revision, "a");
        // Agent one reads and keeps the revision it was told.
        let agent_one = run(&s, &id, current, "return canvas.ids()")["revision"]
            .as_u64()
            .unwrap();
        // Agent two reads the same drawing in between.
        let agent_two = run(&s, &id, agent_one, "return canvas.ids()");
        assert_eq!(agent_two["revision"], current, "{engine}: {agent_two}");
        // Agent one's write, with the revision it read before agent two's read, now succeeds.
        let (answer, error) = script(
            &s,
            json!({"id": id, "revision": agent_one, "code": "canvas.shapes({shapes:[{id:'z', kind:'rect', at:[0,0], box:[5,5]}]}); return 1"}),
        );
        assert!(!error && answer["ok"] == true, "{engine}: {answer}");
        assert_eq!(answer["revision"], current + 1, "{engine}: {answer}");
    });
    registry::force_surface(None);
}

#[test]
fn a_preview_with_a_read_in_between_applies_on_rust_and_is_refused_as_changed_on_typescript() {
    registry::force_surface(Some(Surface::Script));
    let root = scratch("preview-read");
    let s = service_in(&root);
    on_each_engine(|engine| {
        let (id, revision) = open(&s);
        let written = write_one(&s, &id, revision, "a");
        let (previewed, error) = script(
            &s,
            json!({"id": id, "revision": written, "preview": true, "on_error": "rollback", "code": "canvas.shapes({shapes:[{id:'p', kind:'rect', at:[0,40], box:[5,5]}]}); return 1"}),
        );
        assert!(!error && previewed["ok"] == true, "{engine}: {previewed}");
        let token = previewed["preview_token"].as_str().unwrap().to_owned();
        // The read itself moves nothing: the revision stays.
        let read = run(&s, &id, written, "return canvas.ids()");
        assert_eq!(read["revision"], written, "{engine}: {read}");
        let (applied, error) = script(&s, json!({"id": id, "preview_token": token}));
        if engine == "ts" {
            // The TypeScript session is re-saved by every run (psychoscript's per-run counters change its
            // bytes), so a preview is refused as changed by a run in between, as it always was. A later
            // preview on the same revision applies. This is a known limitation, not a revision move.
            assert!(error, "{engine}: {applied}");
            assert!(
                applied.to_string().contains("changed since that preview"),
                "{engine}: {applied}"
            );
            assert_eq!(read["revision"], written);
        } else {
            assert!(
                !error && applied["applied_preview"] == true,
                "{engine}: {applied}"
            );
            assert_eq!(applied["revision"], written + 1, "{engine}: {applied}");
        }
    });
    registry::force_surface(None);
}

#[test]
fn a_sidecar_only_run_leaves_no_journal_behind() {
    registry::force_surface(Some(Surface::Script));
    let root = scratch("no-journal");
    let s = service_in(&root);
    on_each_engine(|engine| {
        let (id, revision) = open(&s);
        let written = write_one(&s, &id, revision, "a");
        run(&s, &id, written, "memory.set('k', 1); return 1");
        let folder = super::persistence::dir(&s, &id).unwrap();
        assert!(!folder.join(SCRIPT_JOURNAL).exists(), "{engine}");
    });
    registry::force_surface(None);
}

#[test]
fn a_sidecar_only_save_interrupted_at_each_step_recovers_to_one_checkpoint() {
    registry::force_surface(Some(Surface::Script));
    script::force_enabled(Some(true));
    script::force_engine(Some("rust"));
    let root = scratch("interrupted");
    let s = service_in(&root);
    let (id, revision) = open(&s);
    let written = write_one(&s, &id, revision, "a");
    let folder = super::persistence::dir(&s, &id).unwrap();
    let journal = folder.join(SCRIPT_JOURNAL);
    let generation = folder.join(SCRIPT_GENERATION);
    let set = |value: u64| {
        script(
            &s,
            json!({"id": id, "revision": written, "code": format!("memory.set('k', {value}); return {value}")}),
        )
    };
    let kept = |s: &Service| run(s, &id, written, "return memory.get('k')")["value"].clone();

    // The committed state: k = 1, at generation 1, with the drawing still at its revision.
    let (answer, error) = set(1);
    assert!(!error && answer["revision"] == written, "{answer}");
    assert_eq!(fs::read_to_string(&generation).unwrap(), "1");
    assert_eq!(kept(&s), 1);

    // (a) The journal cannot be written: the run fails before anything else, and nothing changes.
    fs::create_dir(&journal).unwrap();
    let (answer, error) = set(2);
    assert!(
        error,
        "a journal that cannot be written must fail the run: {answer}"
    );
    fs::remove_dir(&journal).unwrap();
    assert_eq!(fs::read_to_string(&generation).unwrap(), "1");
    assert_eq!(kept(&s), 1);
    assert!(!journal.exists());

    // (b) The generation (the commit point) cannot be read: the run fails before it writes its journal,
    // and nothing changes. (A journal left behind with the commit not written is the unit test's case,
    // `interrupted_sidecar_only_scripts_follow_the_sidecar_generation`.) The committed file is put back.
    let committed = fs::read(&generation).unwrap();
    fs::remove_file(&generation).unwrap();
    fs::create_dir(&generation).unwrap();
    let (answer, error) = set(3);
    assert!(error, "{answer}");
    assert!(
        !journal.exists(),
        "no journal for a run that never reached its commit"
    );
    fs::remove_dir(&generation).unwrap();
    fs::write(&generation, &committed).unwrap();
    assert_eq!(kept(&s), 1, "nothing committed: the old checkpoint");
    assert!(!journal.exists());

    // (c) A committed run whose sidecar writes fail on the next open is the unit test's case
    // (`interrupted_sidecar_only_scripts_follow_the_sidecar_generation`): the journal stays, and the
    // checkpoint completes once the file can be written.
    let (answer, error) = set(4);
    assert!(!error && answer["revision"] == written, "{answer}");
    assert_eq!(kept(&s), 4);
    assert!(!journal.exists());

    // The next sidecar-only run is an ordinary one, at the same revision.
    let (answer, error) = set(5);
    assert!(!error && answer["revision"] == written, "{answer}");
    assert_eq!(kept(&s), 5);
    script::force_engine(None);
    script::force_enabled(None);
    registry::force_surface(None);
}
