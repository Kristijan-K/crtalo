//! Service-level tests of workspaces (workspace.rs, leases.rs), through the same tool entry a client uses:
//! the `script` tool, with `crtalo.workspace.*` functions in service-level runs (docs/next/script-workspaces.md
//! section 9, the workspace bullets). Engines: the core flow runs on both; the session test needs TypeScript.

use super::super::{Service, private_dir};
use super::dispatch::tool;
use super::persistence::document_path;
use super::workspace::testing::set_clock;
use crate::canvas_api::{script, script_ts};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::AtomicUsize},
    time::{Duration, Instant},
};
use uuid::Uuid;

/// A service over a private folder, the way the service builds one.
fn service_in(root: &Path) -> Service {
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
        import_root: None,
        leases: crate::file_lease::Registry::at(root.join("leases")),
        share: None,
        share_handle: None,
    }
}

/// One tool call, as a client sees it: Ok for an answer, Err for an error answer.
fn run(service: &Service, name: &str, args: Value) -> Result<Value, Value> {
    let response = tool(service, name, &args).unwrap();
    let value = serde_json::from_str(response["content"][0]["text"].as_str().unwrap()).unwrap();
    if response["isError"] == true {
        Err(value)
    } else {
        Ok(value)
    }
}

fn said(value: &Value) -> String {
    value.to_string()
}

/// Scripting on, on one engine, for this test thread.
fn scripting(engine: &str) {
    script::force_enabled(Some(true));
    script::force_engine(Some(engine));
}

/// The engines a run can use here: Rust always, TypeScript when a runtime is installed.
fn engines() -> Vec<&'static str> {
    let mut names = vec!["rust"];
    if script_ts::runtime().is_some() {
        names.push("ts");
    }
    names
}

/// A headless drawing with two boxes, in a private folder, opened the way a client opens one.
struct Fixture {
    root: PathBuf,
    service: Service,
    id: String,
}

impl Fixture {
    fn new(engine: &str) -> Self {
        let root = std::env::temp_dir().join(format!("crtalo-ws-{}", Uuid::new_v4().simple()));
        private_dir(&root).unwrap();
        let root = fs::canonicalize(root).unwrap();
        scripting(engine);
        let service = service_in(&root);
        let opened = run(
            &service,
            "canvas_open",
            json!({"title": "Workspaces", "size": [1200, 800]}),
        )
        .unwrap();
        let id = opened["id"].as_str().unwrap().to_owned();
        let fixture = Self { root, service, id };
        fixture
            .draw("canvas.shapes({shapes: [{id: 'left', kind: 'rect', at: [40, 40], box: [120, 80], label: 'Left'}, {id: 'right', kind: 'rect', at: [700, 40], box: [120, 80], label: 'Right'}]}); return canvas.ids()")
            .unwrap();
        fixture
    }

    /// The drawing's folder: its record, its workspaces and its sidecars.
    fn dir(&self) -> PathBuf {
        self.root.join(&self.id)
    }

    /// The drawing's revision now.
    fn revision(&self) -> u64 {
        run(&self.service, "get_state", json!({"id": self.id})).unwrap()["revision"]
            .as_u64()
            .unwrap()
    }

    /// A program on the drawing, at its current revision.
    fn draw(&self, code: &str) -> Result<Value, Value> {
        let revision = self.revision();
        run(
            &self.service,
            "script",
            json!({"id": self.id, "revision": revision, "code": code}),
        )
    }

    /// A service-level program (no drawing): `value` is what it returns.
    fn service_run(&self, code: &str) -> Result<Value, Value> {
        run(&self.service, "script", json!({"code": code}))
    }

    /// Begins a workspace; `args` are the begin arguments after the id, as JavaScript object members.
    fn begin(&self, args: &str) -> Result<String, Value> {
        let code = format!(
            "return crtalo.workspace.begin({{id: '{}', {args}}})",
            self.id
        );
        let answer = self.service_run(&code)?;
        Ok(answer["value"]["workspace"]
            .as_str()
            .unwrap_or_else(|| panic!("begin answered {answer}"))
            .to_owned())
    }

    /// A program in a workspace: the drawing on disk does not change.
    fn in_workspace(&self, workspace: &str, code: &str) -> Result<Value, Value> {
        run(
            &self.service,
            "script",
            json!({"id": self.id, "workspace": workspace, "code": code}),
        )
    }

    /// Commits a workspace, as the program that asks for it: `options` is a JavaScript argument, such as
    /// `'ws'` or `{workspace: 'ws', accept: ['spec_failed']}`.
    fn commit(&self, options: &str) -> Result<Value, Value> {
        let answer = self.service_run(&format!("return crtalo.workspace.commit({options})"))?;
        Ok(answer["value"].clone())
    }

    fn status(&self, workspace: &str) -> Value {
        let answer = self
            .service_run(&format!("return crtalo.workspace.status('{workspace}')"))
            .unwrap();
        answer["value"].clone()
    }

    /// The drawing file's bytes, to show a change did not reach the drawing.
    fn file_bytes(&self) -> Vec<u8> {
        fs::read(document_path(&self.dir())).unwrap()
    }

    /// The ids on the drawing now.
    fn ids(&self) -> Vec<String> {
        let answer = self.draw("return canvas.ids()").unwrap();
        answer["value"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect()
    }

    /// A new service over the same folder: what a restarted service would be.
    fn restarted(&self) -> Service {
        service_in(&self.root)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        set_clock(None);
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// A rectangle program for a workspace: `id` at `x`, `y`.
fn box_at(id: &str, x: u32, y: u32) -> String {
    format!(
        "canvas.shapes({{shapes: [{{id: '{id}', kind: 'rect', at: [{x}, {y}], box: [100, 60], label: '{id}'}}]}}); return canvas.ids().length"
    )
}

#[test]
fn begin_refuses_an_overlapping_locked_area_and_names_the_holder() {
    for engine in engines() {
        let fixture = Fixture::new(engine);
        let held = fixture.begin("region: [0, 0, 400, 400]").unwrap();
        let clash = fixture.begin("region: [100, 100, 100, 100]").unwrap_err();
        assert!(said(&clash).contains(&held), "{engine}: {clash}");
        // A free area begins, and an unlocked one may overlap a locked one.
        fixture.begin("region: [600, 0, 300, 200]").unwrap();
        fixture
            .begin("region: [0, 0, 400, 400], lock: false")
            .unwrap();
        // The drawing's get_state shows the lease among its other claims, as read-only.
        let state = run(&fixture.service, "get_state", json!({"id": fixture.id})).unwrap();
        assert!(
            said(&state["other_claims"]).contains(&held),
            "{engine}: {state}"
        );
    }
}

#[test]
fn a_workspace_takes_several_script_calls_and_commits_as_one_revision() {
    for engine in engines() {
        let fixture = Fixture::new(engine);
        let before_revision = fixture.revision();
        let ws = fixture.begin("region: [0, 0, 400, 300]").unwrap();
        // Several script calls, each seeing what the last one left in the workspace.
        fixture.in_workspace(&ws, &box_at("one", 40, 150)).unwrap();
        let second = fixture.in_workspace(&ws, &box_at("two", 200, 150)).unwrap();
        assert_eq!(second["value"], json!(4), "{engine}: {second}");
        fixture
            .in_workspace(&ws, "canvas.revise({style: [{ids: ['one'], fill: '#ff0000'}]}); return canvas.ids().length")
            .unwrap();
        assert_eq!(
            fixture.revision(),
            before_revision,
            "{engine}: scripts in a workspace change no revision"
        );
        let commit = fixture.commit(&format!("'{ws}'")).unwrap();
        assert_eq!(commit["committed"], json!(true), "{engine}: {commit}");
        assert_eq!(
            fixture.revision(),
            before_revision + 1,
            "{engine}: one commit is one revision"
        );
        let ids = fixture.ids();
        assert!(
            ids.contains(&"one".to_owned()) && ids.contains(&"two".to_owned()),
            "{engine}: {ids:?}"
        );
        // The workspace is closed: a second commit names it as unknown.
        let again = fixture.commit(&format!("'{ws}'")).unwrap_err();
        assert!(
            said(&again).contains("No open workspace"),
            "{engine}: {again}"
        );
    }
}

#[test]
fn the_drawing_file_is_unchanged_until_commit_and_a_failed_run_keeps_nothing() {
    for engine in engines() {
        let fixture = Fixture::new(engine);
        let ws = fixture.begin("region: [0, 0, 400, 300]").unwrap();
        let bytes = fixture.file_bytes();
        fixture
            .in_workspace(&ws, &box_at("draft", 40, 150))
            .unwrap();
        assert_eq!(
            fixture.file_bytes(),
            bytes,
            "{engine}: the drawing file is unchanged before commit"
        );
        assert!(!fixture.ids().contains(&"draft".to_owned()), "{engine}");
        // A failed run with on_error rollback leaves the workspace as it was; the default (keep) would keep 'extra'.
        let failed = run(
            &fixture.service,
            "script",
            json!({
                "id": fixture.id,
                "workspace": ws,
                "on_error": "rollback",
                "code": "canvas.shapes({shapes: [{id: 'extra', kind: 'rect', at: [40, 40], box: [80, 50]}]}); canvas.revise({delete: ['missing']})"
            }),
        )
        .unwrap_err();
        assert!(said(&failed).contains("missing"), "{engine}: {failed}");
        let status = fixture.status(&ws);
        assert_eq!(status["changed_elements"], json!(1), "{engine}: {status}");
        // A scope check holds: a box outside the region is refused by name.
        let outside = fixture
            .in_workspace(&ws, &box_at("far", 900, 500))
            .unwrap_err();
        assert!(said(&outside).contains("region"), "{engine}: {outside}");
    }
}

#[test]
fn commit_rebases_over_an_unrelated_change_outside_the_region() {
    for engine in engines() {
        let fixture = Fixture::new(engine);
        let ws = fixture.begin("region: [0, 0, 400, 300]").unwrap();
        fixture.in_workspace(&ws, &box_at("mine", 40, 150)).unwrap();
        // The drawing changes outside the region while the workspace is open.
        fixture
            .draw("canvas.shapes({shapes: [{id: 'theirs', kind: 'rect', at: [700, 300], box: [100, 60]}]}); return 1")
            .unwrap();
        let commit = fixture.commit(&format!("'{ws}'")).unwrap();
        assert_eq!(commit["committed"], json!(true), "{engine}: {commit}");
        let ids = fixture.ids();
        assert!(
            ids.contains(&"mine".to_owned()) && ids.contains(&"theirs".to_owned()),
            "{engine}: {ids:?}"
        );
    }
}

#[test]
fn a_conflicting_commit_is_refused_and_the_workspace_stays_open() {
    for engine in engines() {
        let fixture = Fixture::new(engine);
        // Two unlocked workspaces may both take the same element; the second commit must not merge over the first.
        let first = fixture
            .begin("region: [0, 0, 400, 300], lock: false")
            .unwrap();
        let second = fixture
            .begin("region: [0, 0, 400, 300], lock: false")
            .unwrap();
        fixture
            .in_workspace(
                &first,
                "canvas.revise({style: [{ids: ['left'], fill: '#00ff00'}]}); return 1",
            )
            .unwrap();
        fixture
            .in_workspace(
                &second,
                "canvas.revise({style: [{ids: ['left'], fill: '#0000ff'}]}); return 1",
            )
            .unwrap();
        fixture.commit(&format!("'{first}'")).unwrap();
        let refused = fixture.commit(&format!("'{second}'")).unwrap_err();
        assert!(said(&refused).contains("left"), "{engine}: {refused}");
        assert!(
            said(&refused).contains("Nothing was committed"),
            "{engine}: {refused}"
        );
        // Still open: discarding it is the way out.
        assert!(
            fixture.status(&second)["workspace"] == json!(second),
            "{engine}"
        );
        fixture
            .service_run(&format!("return crtalo.workspace.discard('{second}')"))
            .unwrap();
    }
}

#[test]
fn a_direct_write_into_a_leased_region_is_refused_naming_the_workspace() {
    for engine in engines() {
        let fixture = Fixture::new(engine);
        let ws = fixture.begin("region: [0, 0, 400, 300]").unwrap();
        let before = fixture.file_bytes();
        let refused = fixture.draw(&box_at("direct", 40, 150)).unwrap_err();
        assert!(said(&refused).contains(&ws), "{engine}: {refused}");
        assert_eq!(
            fixture.file_bytes(),
            before,
            "{engine}: a refused direct run saves nothing"
        );
        // Outside the area a direct run is fine.
        fixture.draw(&box_at("outside", 700, 400)).unwrap();
        // A shared definition needs the whole drawing: refused while any area is leased, even when the
        // elements it names lie outside the area.
        let library = fixture
            .draw("canvas.components({op: 'create', name: 'Dot', ids: ['right']}); return 1")
            .unwrap_err();
        assert!(said(&library).contains("masters"), "{engine}: {library}");
    }
}

#[test]
fn an_expired_lease_releases_its_area() {
    for engine in engines() {
        let fixture = Fixture::new(engine);
        set_clock(Some(10_000));
        let ws = fixture
            .begin("region: [0, 0, 400, 300], ttl_minutes: 1")
            .unwrap();
        assert!(
            fixture.begin("region: [0, 0, 400, 300]").is_err(),
            "{engine}: held before expiry"
        );
        // Every call renews the lease, so a call at 10 000 + 50 s keeps it past the first minute.
        set_clock(Some(10_050));
        fixture.in_workspace(&ws, &box_at("kept", 40, 150)).unwrap();
        set_clock(Some(10_100));
        assert!(
            fixture.begin("region: [0, 0, 400, 300]").is_err(),
            "{engine}: renewed by a call"
        );
        // A minute after the last call, the lease is gone and the area is free.
        set_clock(Some(10_050 + 61));
        fixture.begin("region: [0, 0, 400, 300]").unwrap();
        let expired = fixture
            .in_workspace(&ws, &box_at("late", 40, 150))
            .unwrap_err();
        assert!(
            said(&expired).contains("No open workspace"),
            "{engine}: {expired}"
        );
        // The expired workspace changed nothing on the drawing.
        assert!(!fixture.ids().contains(&"kept".to_owned()), "{engine}");
    }
}

#[test]
fn a_restart_keeps_the_workspace_its_memory_and_its_library() {
    for engine in engines() {
        let fixture = Fixture::new(engine);
        let ws = fixture.begin("region: [0, 0, 400, 300]").unwrap();
        // A library is given with the call; its helper and the memory outlive the run.
        run(
            &fixture.service,
            "script",
            json!({
                "id": fixture.id,
                "workspace": ws,
                "library": "function twice(x) { return x * 2 }",
                "code": "memory.set('note', 'kept'); canvas.shapes({shapes: [{id: 'before', kind: 'rect', at: [40, 150], box: [100, 60]}]}); return twice(4)"
            }),
        )
        .unwrap();
        // The record on disk holds the workspace's memory, and a fresh service over the same folder finds it.
        let record = fixture.dir().join("workspaces").join(format!("{ws}.json"));
        let bytes: Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
        assert_eq!(bytes["memory"]["note"], json!("kept"), "{engine}");
        assert_eq!(bytes["saves"], json!(1), "{engine}: {bytes}");
        let restarted = fixture.restarted();
        let answer = run(
            &restarted,
            "script",
            json!({
                "id": fixture.id,
                "workspace": ws,
                "code": "return [memory.get('note'), twice(5), canvas.ids().includes('before')]"
            }),
        )
        .unwrap();
        assert_eq!(
            answer["value"],
            json!(["kept", 10, true]),
            "{engine}: {answer}"
        );
        let status = run(
            &restarted,
            "script",
            json!({"code": format!("return crtalo.workspace.status('{ws}')")}),
        )
        .unwrap();
        assert_eq!(status["value"]["workspace"], json!(ws), "{engine}");
    }
}

#[test]
fn a_workspace_library_and_its_session_persist_in_its_record() {
    // The session is TypeScript's: only that engine keeps top-level declarations.
    if script_ts::runtime().is_none() {
        return;
    }
    let fixture = Fixture::new("ts");
    let ws = fixture.begin("region: [0, 0, 400, 300]").unwrap();
    fixture
        .in_workspace(&ws, "const answer = 42; return answer")
        .unwrap();
    let record = fixture.dir().join("workspaces").join(format!("{ws}.json"));
    let bytes: Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
    assert!(
        bytes["session"].as_str().is_some_and(|s| !s.is_empty()),
        "{bytes}"
    );
    let carried = fixture.in_workspace(&ws, "return answer").unwrap();
    assert_eq!(carried["value"], json!(42), "{carried}");
}

#[test]
fn each_workspace_has_its_own_script_session() {
    // Declarations live in the TypeScript engine's session, one per key: a workspace's never leaks.
    if script_ts::runtime().is_none() {
        return;
    }
    let fixture = Fixture::new("ts");
    let first = fixture.begin("region: [0, 0, 400, 300]").unwrap();
    let second = fixture.begin("region: [600, 0, 300, 300]").unwrap();
    let own = fixture
        .in_workspace(&first, "const secret = 42; return typeof secret")
        .unwrap();
    assert_eq!(own["value"], json!("number"));
    let other = fixture
        .in_workspace(&second, "return typeof secret")
        .unwrap();
    assert_eq!(other["value"], json!("undefined"));
    let drawing = fixture.draw("return typeof secret").unwrap();
    assert_eq!(drawing["value"], json!("undefined"));
    assert_eq!(
        fixture
            .in_workspace(&first, "return typeof secret")
            .unwrap()["value"],
        json!("number")
    );
}

#[test]
fn two_workspaces_on_separate_regions_commit_independently() {
    for engine in engines() {
        let fixture = Fixture::new(engine);
        let before = fixture.revision();
        let left = fixture.begin("region: [0, 0, 400, 300]").unwrap();
        let right = fixture.begin("region: [600, 0, 500, 300]").unwrap();
        fixture.in_workspace(&left, &box_at("l1", 40, 150)).unwrap();
        fixture
            .in_workspace(&right, &box_at("r1", 800, 150))
            .unwrap();
        fixture.commit(&format!("'{right}'")).unwrap();
        fixture.commit(&format!("'{left}'")).unwrap();
        assert_eq!(
            fixture.revision(),
            before + 2,
            "{engine}: one revision each"
        );
        let ids = fixture.ids();
        assert!(
            ids.contains(&"l1".to_owned()) && ids.contains(&"r1".to_owned()),
            "{engine}: {ids:?}"
        );
    }
}

#[test]
fn the_checklist_gates_the_commit_until_it_passes_or_is_accepted() {
    for engine in engines() {
        let fixture = Fixture::new(engine);
        let ws = fixture.begin("region: [0, 0, 400, 300]").unwrap();
        fixture
            .in_workspace(
                &ws,
                "canvas.spec.set({checks: [{check: 'ids_exist', ids: ['never'], name: 'the never box exists'}]}); return 1",
            )
            .unwrap();
        let refused = fixture.commit(&format!("'{ws}'")).unwrap_err();
        assert!(
            said(&refused).contains("the never box exists"),
            "{engine}: {refused}"
        );
        assert!(
            said(&refused).contains("spec_failed") || said(&refused).contains("does not pass"),
            "{engine}: {refused}"
        );
        let accepted = fixture
            .commit(&format!("{{workspace: '{ws}', accept: ['spec_failed']}}"))
            .unwrap();
        assert_eq!(accepted["committed"], json!(true), "{engine}: {accepted}");
        // The checklist the workspace held is now the drawing's, saved with it.
        let saved = fixture
            .draw("return canvas.spec.get() === null ? 'none' : 'saved'")
            .unwrap();
        assert_eq!(saved["value"], json!("saved"), "{engine}: {saved}");
    }
}

#[test]
fn a_workspace_that_only_saves_a_checklist_keeps_the_revision() {
    for engine in engines() {
        let fixture = Fixture::new(engine);
        let before_revision = fixture.revision();
        let ws = fixture.begin("region: [0, 0, 400, 300]").unwrap();
        fixture
            .in_workspace(
                &ws,
                "canvas.spec.set({checks: [{check: 'ids_exist', ids: [], name: 'no ids to check'}]}); return 1",
            )
            .unwrap();
        let commit = fixture.commit(&format!("'{ws}'")).unwrap();
        assert_eq!(commit["committed"], json!(true), "{engine}: {commit}");
        // The checklist is a sidecar: no element changed, so the revision does not move.
        assert_eq!(commit["revision"], before_revision, "{engine}: {commit}");
        assert_eq!(
            fixture.revision(),
            before_revision,
            "{engine}: a checklist-only commit is no revision"
        );
        let saved = fixture
            .draw("return canvas.spec.get() === null ? 'none' : 'saved'")
            .unwrap();
        assert_eq!(saved["value"], json!("saved"), "{engine}: {saved}");
    }
}

#[test]
fn a_background_run_holds_only_its_workspace() {
    for engine in engines() {
        let fixture = Fixture::new(engine);
        let slow = fixture.begin("region: [0, 0, 400, 300]").unwrap();
        let quick = fixture.begin("region: [600, 0, 500, 300]").unwrap();
        // A long program in the first workspace: its loop of inspects keeps it running for a while.
        // The TypeScript pool is shared with the other tests: wait out a moment when every worker is busy.
        let started = Instant::now();
        let job = loop {
            match run(
                &fixture.service,
                "script",
                json!({
                    "id": fixture.id,
                    "workspace": slow,
                    "background": true,
                    "max_seconds": 120,
                    "code": "for (let i = 0; i < 1500; i++) { canvas.inspect({}); } canvas.shapes({shapes: [{id: 'slow', kind: 'rect', at: [40, 150], box: [100, 60]}]}); return 'done'"
                }),
            ) {
                Ok(answer) => break answer,
                Err(error)
                    if said(&error).contains("script workers are busy")
                        && started.elapsed() < Duration::from_secs(60) =>
                {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(error) => panic!("{engine}: the background run did not start: {error}"),
            }
        };
        assert_eq!(job["status"], json!("running"), "{engine}: {job}");
        // While it runs: this workspace is busy, and another workspace on the same drawing still runs.
        let busy = fixture.commit(&format!("'{slow}'")).unwrap_err();
        assert!(said(&busy).contains("busy"), "{engine}: {busy}");
        let other = fixture
            .in_workspace(&quick, &box_at("quick", 800, 150))
            .unwrap();
        assert_eq!(other["saved"], json!(true), "{engine}: {other}");
        assert_eq!(
            fixture.status(&slow)["running"],
            json!(true),
            "{engine}: the background run still holds its workspace"
        );
        // Poll the job until it ends: it succeeds, and its change is in its workspace.
        let deadline = Instant::now() + Duration::from_secs(90);
        loop {
            let status = fixture.status(&slow);
            if status["job"]["status"] != json!("running") {
                assert_eq!(
                    status["job"]["status"],
                    json!("succeeded"),
                    "{engine}: {status}"
                );
                break;
            }
            assert!(
                Instant::now() < deadline,
                "{engine}: the background run did not end"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(
            fixture.status(&slow)["changed_elements"],
            json!(1),
            "{engine}"
        );
        fixture.commit(&format!("'{slow}'")).unwrap();
        fixture.commit(&format!("'{quick}'")).unwrap();
    }
}

#[test]
fn list_discard_and_the_open_workspace_limit() {
    for engine in engines() {
        let fixture = Fixture::new(engine);
        let mut open = Vec::new();
        for i in 0..8 {
            open.push(
                fixture
                    .begin(&format!("region: [0, 0, {}, 100], lock: false", 100 + i))
                    .unwrap(),
            );
        }
        let refused = fixture
            .begin("region: [0, 0, 50, 50], lock: false")
            .unwrap_err();
        assert!(
            said(&refused).contains("already has 8 open workspaces"),
            "{engine}: {refused}"
        );
        let listed = fixture
            .service_run(&format!(
                "return crtalo.workspace.list({{id: '{}'}})",
                fixture.id
            ))
            .unwrap();
        assert_eq!(listed["value"]["count"], json!(8), "{engine}: {listed}");
        fixture
            .service_run(&format!("return crtalo.workspace.discard('{}')", open[0]))
            .unwrap();
        assert_eq!(
            fixture
                .service_run(&format!(
                    "return crtalo.workspace.list({{id: '{}'}})",
                    fixture.id
                ))
                .unwrap()["value"]["count"],
            json!(7),
            "{engine}"
        );
        // Nothing a discard does reaches the drawing.
        assert_eq!(fixture.ids().len(), 2, "{engine}");
    }
}

#[test]
fn a_drawing_run_cannot_begin_or_commit_a_workspace() {
    let fixture = Fixture::new("rust");
    let refused = fixture
        .draw(&format!(
            "return crtalo.workspace.begin({{id: '{}', region: [0, 0, 10, 10]}})",
            fixture.id
        ))
        .unwrap_err();
    assert!(
        said(&refused).contains("own script call without id"),
        "{refused}"
    );
}

#[test]
fn a_workspace_run_refuses_a_drawing_it_does_not_belong_to() {
    let fixture = Fixture::new("rust");
    let ws = fixture.begin("region: [0, 0, 400, 300]").unwrap();
    let other = "0123456789abcdef0123456789abcdef";
    let refused = run(
        &fixture.service,
        "script",
        json!({"id": other, "workspace": ws, "code": "return 1"}),
    )
    .unwrap_err();
    assert!(said(&refused).contains("does not belong"), "{refused}");
}

#[test]
fn begin_takes_a_selection_a_scene_or_the_whole_drawing_as_its_area() {
    for engine in engines() {
        let fixture = Fixture::new(engine);
        fixture
            .draw("canvas.scenes({set: [{id: 'scene1', at: [600, 0], box: [500, 300], label: 'Right'}]}); return 1")
            .unwrap();
        // A selection holds its elements and the padded box around them: a direct write there is refused.
        let picked = fixture.begin("elements: ['left']").unwrap();
        assert!(
            said(&fixture.status(&picked)["scope"]).contains("1 selected elements"),
            "{engine}"
        );
        let refused = fixture.draw(&box_at("near", 60, 150)).unwrap_err();
        assert!(said(&refused).contains(&picked), "{engine}: {refused}");
        // A scene holds its rectangle.
        let scene = fixture.begin("scene: 'scene1'").unwrap();
        assert!(
            said(&fixture.status(&scene)["scope"]).contains("scene scene1"),
            "{engine}"
        );
        // A whole-drawing lock overlaps every other locked area, so it is refused while those are open.
        let whole = fixture.begin("region: 'whole'").unwrap_err();
        assert!(said(&whole).contains("overlaps"), "{engine}: {whole}");
        for ws in [&picked, &scene] {
            fixture
                .service_run(&format!("return crtalo.workspace.discard('{ws}')"))
                .unwrap();
        }
        let whole = fixture.begin("region: 'whole'").unwrap();
        assert!(
            fixture.draw(&box_at("anywhere", 700, 400)).is_err(),
            "{engine}: a whole lock keeps out direct runs"
        );
        let inside = fixture
            .in_workspace(&whole, &box_at("anywhere", 700, 400))
            .unwrap();
        assert_eq!(inside["saved"], json!(true), "{engine}: {inside}");
        fixture.commit(&format!("'{whole}'")).unwrap();
    }
}

#[test]
fn savepoints_and_restore_work_inside_a_workspace_run() {
    let fixture = Fixture::new("rust");
    let ws = fixture.begin("region: [0, 0, 400, 300]").unwrap();
    let answer = fixture
        .in_workspace(
            &ws,
            "const sp = canvas.savepoint(); canvas.shapes({shapes: [{id: 'tmp', kind: 'rect', at: [40, 150], box: [100, 60]}]}); canvas.restore(sp); return canvas.ids().length",
        )
        .unwrap();
    // The two drawing boxes, the temporary box undone by restore.
    assert_eq!(answer["value"], json!(2), "{answer}");
    assert_eq!(fixture.status(&ws)["changed_elements"], json!(0));
}

/// The guide's `js-workspace=<kind>` blocks, in the order the guide gives them.
fn guide_blocks() -> Vec<(String, String)> {
    let guide = include_str!("../../../skills/crtalo/scripting.md");
    let mut found = Vec::new();
    let mut current: Option<(String, String)> = None;
    for line in guide.lines() {
        match current.as_mut() {
            None => {
                if let Some(kind) = line.strip_prefix("```js-workspace=") {
                    current = Some((kind.trim().to_owned(), String::new()));
                }
            }
            Some((kind, code)) => {
                if line == "```" {
                    found.push((kind.clone(), code.clone()));
                    current = None;
                } else {
                    code.push_str(line);
                    code.push('\n');
                }
            }
        }
    }
    found
}

#[test]
fn the_guide_workspace_blocks_run_in_order_and_commit_one_revision() {
    for engine in engines() {
        let fixture = Fixture::new(engine);
        let before = fixture.revision();
        let mut workspace = String::new();
        let kinds: Vec<String> = guide_blocks().into_iter().map(|(kind, _)| kind).collect();
        assert_eq!(
            kinds,
            ["begin", "run", "check", "status", "commit"],
            "{engine}: the guide's workflow blocks"
        );
        for (kind, code) in guide_blocks() {
            let code = code
                .replace("<drawing>", &fixture.id)
                .replace("<workspace>", &workspace);
            match kind.as_str() {
                "begin" => {
                    let answer = fixture.service_run(&code).unwrap();
                    workspace = answer["value"]["workspace"].as_str().unwrap().to_owned();
                }
                "run" | "check" => {
                    let answer = fixture.in_workspace(&workspace, &code).unwrap();
                    assert_eq!(answer["saved"], json!(true), "{engine}: {kind}: {answer}");
                }
                "status" => {
                    let answer = fixture.service_run(&code).unwrap();
                    assert_eq!(answer["value"]["workspace"], json!(workspace), "{engine}");
                }
                "commit" => {
                    let answer = fixture.service_run(&code).unwrap();
                    assert_eq!(
                        answer["value"]["committed"],
                        json!(true),
                        "{engine}: {answer}"
                    );
                }
                other => panic!("unknown guide block {other}"),
            }
        }
        assert_eq!(
            fixture.revision(),
            before + 1,
            "{engine}: the guide's workflow is one revision"
        );
        let ids = fixture.ids();
        for step in ["step0", "step1", "step2"] {
            assert!(
                ids.contains(&step.to_owned()),
                "{engine}: {step} in {ids:?}"
            );
        }
    }
}

#[test]
fn an_applied_preview_is_refused_inside_a_leased_area() {
    // A preview made before a workspace leased its area writes nothing until it is applied; applying it then is
    // a direct write into the area, so it is refused by name and the drawing stays as it was.
    let fixture = Fixture::new("rust");
    let revision = fixture.revision();
    let preview = run(
        &fixture.service,
        "script",
        json!({
            "id": fixture.id,
            "revision": revision,
            "preview": true,
            "on_error": "rollback",
            "code": box_at("previewed", 40, 150)
        }),
    )
    .unwrap();
    let token = preview["preview_token"].as_str().unwrap().to_owned();
    let ws = fixture.begin("region: [0, 0, 400, 300]").unwrap();
    let refused = fixture
        .service_run(&format!(
            "return crtalo.preview.apply({{id: '{}', preview_token: '{token}'}})",
            fixture.id
        ))
        .unwrap_err();
    assert!(said(&refused).contains(&ws), "{refused}");
    assert!(!fixture.ids().contains(&"previewed".to_owned()));
    assert_eq!(fixture.revision(), revision);
}

#[test]
fn a_release_in_the_window_refuses_the_workspace_and_its_commit_and_frees_the_area() {
    use super::window_leases::{
        editor_notice, folders_of, held_in, release_in, short_id, unix_now,
    };
    for engine in engines() {
        let fixture = Fixture::new(engine);
        let ws = fixture.begin("region: [0, 0, 400, 400]").unwrap();
        fixture
            .in_workspace(&ws, &box_at("inside", 40, 200))
            .unwrap();
        let document = document_path(&fixture.dir());
        // A window reads the lease from the drawing's own folder: it is held, named, and shown among the claims.
        let folders = folders_of(&fixture.root, &document);
        assert_eq!(folders, vec![fixture.dir()], "{engine}");
        let now = unix_now();
        let held = held_in(&folders, now);
        assert_eq!(held.len(), 1, "{engine}: {held:?}");
        assert_eq!(held[0].workspace, ws);
        assert!(
            held[0].label().contains(&short_id(&ws)),
            "{}",
            held[0].label()
        );
        let notice = editor_notice(&fixture.root, &document).expect("a held lease is noticed");
        assert!(
            said(&notice["warnings"]).contains(&short_id(&ws)),
            "{engine}"
        );
        let state = run(&fixture.service, "get_state", json!({"id": fixture.id})).unwrap();
        assert!(said(&state["other_claims"]).contains(&ws), "{engine}");
        let status = fixture.status(&ws);
        assert_eq!(status["released"], false, "{engine}");
        assert_eq!(status["holds"], true, "{engine}");

        // The person releases it in the window.
        release_in(&folders, &ws, now).unwrap();
        assert!(
            held_in(&folders, now).is_empty(),
            "{engine}: a released lease holds nothing"
        );
        let status = fixture.status(&ws);
        assert_eq!(status["released"], true, "{engine}");
        assert_eq!(status["holds"], false, "{engine}");
        let state = run(&fixture.service, "get_state", json!({"id": fixture.id})).unwrap();
        assert!(!said(&state["other_claims"]).contains(&ws), "{engine}");

        // The workspace's next call is refused, and says why. Nothing ran.
        let refused = fixture
            .in_workspace(&ws, &box_at("again", 40, 240))
            .unwrap_err();
        assert!(
            said(&refused).contains("The person released this lease in the window"),
            "{engine}: {refused}"
        );
        // Its commit is refused the same way, and the workspace stays open, so it can be discarded.
        let commit = fixture.commit(&format!("'{ws}'")).unwrap_err();
        assert!(
            said(&commit).contains("The person released this lease in the window"),
            "{engine}: {commit}"
        );
        assert_eq!(fixture.status(&ws)["released"], true, "{engine}");
        assert!(
            said(
                &fixture
                    .service_run("return crtalo.workspace.list()")
                    .unwrap()
            )
            .contains(&ws)
        );

        // The area is free: the drawing takes a direct edit there, and another workspace begins on it.
        fixture.draw(&box_at("direct", 40, 240)).unwrap();
        assert!(fixture.ids().contains(&"direct".to_owned()), "{engine}");
        let again = fixture.begin("region: [0, 0, 400, 400]").unwrap();
        assert_ne!(again, ws);
        // Discarding the released workspace drops it and everything in it; the drawing keeps the direct edit.
        fixture
            .service_run(&format!("return crtalo.workspace.discard('{ws}')"))
            .unwrap();
        assert!(
            !said(
                &fixture
                    .service_run("return crtalo.workspace.list()")
                    .unwrap()
            )
            .contains(&ws)
        );
        assert!(fixture.ids().contains(&"direct".to_owned()), "{engine}");
    }
}

#[test]
fn a_workspace_begins_on_a_drawing_open_in_a_window_and_commits_once_the_window_lets_go() {
    use crate::file_lease::Holder;
    for engine in engines() {
        let fixture = Fixture::new(engine);
        let document = document_path(&fixture.dir());
        // A window has the drawing open: it holds the drawing's file, as another process.
        fixture
            .service
            .leases
            .plant(&document, Holder::Window, 1, "Checkout", 0);
        // Allowed: the window shows the lease and refuses edits in its area, so the begin is honoured there.
        let ws = fixture.begin("region: [0, 0, 400, 400]").unwrap();
        // Its runs save to the workspace only, so they work while the window is open.
        fixture
            .in_workspace(&ws, &box_at("inside", 40, 200))
            .unwrap();
        // The commit writes the file, which the window owns: it waits, and the workspace stays open.
        let refused = fixture.commit(&format!("'{ws}'")).unwrap_err();
        assert!(
            said(&refused).contains("open in a Crtalo window"),
            "{engine}: {refused}"
        );
        assert_eq!(fixture.status(&ws)["holds"], true, "{engine}");
        // The window closes (its record goes stale); the commit applies, once.
        fixture
            .service
            .leases
            .plant(&document, Holder::Window, 1, "Checkout", 60);
        let committed = fixture.commit(&format!("'{ws}'")).unwrap();
        assert_eq!(committed["committed"], true, "{engine}");
        assert!(fixture.ids().contains(&"inside".to_owned()), "{engine}");
    }
}
