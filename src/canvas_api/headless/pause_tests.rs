//! Service-level tests of paused runs (pause.rs, docs/next/script-workspaces.md section 7 and 9), through the `script`
//! tool a client calls: `crtalo.ask` in a drawing run, a workspace run and a background job; resume, cancel, expiry,
//! the build pin, the time limit across resumes, conflicts, and the refusals. They need the TypeScript engine (the
//! only one that can pause); without a JavaScript runtime each test says so and returns.

use super::super::{Service, private_dir};
use super::dispatch::tool;
use super::pause::testing as pause_test;
use super::persistence::document_path;
use super::window_leases::{editor_notice, folders_of, held_in, release_in, unix_now};
use super::workspace::testing::set_clock;
use crate::canvas_api::{script, script_ts};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::AtomicUsize},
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
fn call(service: &Service, name: &str, args: Value) -> Result<Value, Value> {
    let response = tool(service, name, &args).unwrap();
    let value = serde_json::from_str(response["content"][0]["text"].as_str().unwrap()).unwrap();
    if response["isError"] == true {
        Err(value)
    } else {
        Ok(value)
    }
}

/// Scripting on, on one engine, for this test thread.
fn scripting(engine: &str) {
    script::force_enabled(Some(true));
    script::force_engine(Some(engine));
}

/// A headless drawing with two boxes, `left` and `right`, in a private folder. None when no TypeScript runtime
/// is installed: a paused run needs it, so the test says so and returns.
struct Fixture {
    root: PathBuf,
    service: Service,
    id: String,
}

impl Fixture {
    /// A fixture whose runs use `engine`. The TypeScript engine needs a JavaScript runtime: without one that
    /// scenario says so and returns.
    fn new(engine: &str) -> Option<Self> {
        if engine == "ts" && script_ts::runtime().is_none() {
            eprintln!("skipped: no JavaScript runtime, so the TypeScript engine cannot run here");
            return None;
        }
        let root = std::env::temp_dir().join(format!("crtalo-pause-{}", Uuid::new_v4().simple()));
        private_dir(&root).unwrap();
        let root = fs::canonicalize(root).unwrap();
        scripting(engine);
        let service = service_in(&root);
        let opened = call(
            &service,
            "canvas_open",
            json!({"title": "Pauses", "size": [1200, 800]}),
        )
        .unwrap();
        let id = opened["id"].as_str().unwrap().to_owned();
        let fixture = Self { root, service, id };
        fixture
            .draw("canvas.shapes({shapes: [{id: 'left', kind: 'rect', at: [40, 40], box: [120, 80], label: 'Left'}, {id: 'right', kind: 'rect', at: [700, 40], box: [120, 80], label: 'Right'}]}); return canvas.ids()")
            .unwrap();
        Some(fixture)
    }

    /// The drawing's folder: its record, its workspaces, its paused runs and its sidecars.
    fn dir(&self) -> PathBuf {
        self.root.join(&self.id)
    }

    /// The drawing's revision now.
    fn revision(&self) -> u64 {
        call(&self.service, "get_state", json!({"id": self.id})).unwrap()["revision"]
            .as_u64()
            .unwrap()
    }

    /// A program on the drawing, at its current revision.
    fn draw(&self, code: &str) -> Result<Value, Value> {
        let revision = self.revision();
        call(
            &self.service,
            "script",
            json!({"id": self.id, "revision": revision, "code": code}),
        )
    }

    /// A program on the drawing with a time limit.
    fn draw_timed(&self, timeout_ms: u64, code: &str) -> Result<Value, Value> {
        let revision = self.revision();
        call(
            &self.service,
            "script",
            json!({"id": self.id, "revision": revision, "timeout_ms": timeout_ms, "code": code}),
        )
    }

    /// The drawing's element ids now.
    fn ids(&self) -> Vec<String> {
        let state = call(
            &self.service,
            "script",
            json!({"id": self.id, "revision": self.revision(), "code": "return canvas.ids()"}),
        )
        .unwrap();
        state["value"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect()
    }

    /// The drawing file's bytes, to show that a pause changed nothing on disk.
    fn file(&self) -> Vec<u8> {
        fs::read(document_path(&self.dir())).unwrap()
    }

    /// Resumes a waiting run with an answer.
    fn resume(&self, run: &str, answer: Value) -> Result<Value, Value> {
        call(
            &self.service,
            "script",
            json!({"resume": run, "answer": answer}),
        )
    }

    /// The waiting runs, as `crtalo.runs.list` answers them.
    fn runs(&self) -> Vec<Value> {
        let answer = call(
            &self.service,
            "script",
            json!({"code": format!("return crtalo.runs.list({{id: '{}'}})", self.id)}),
        )
        .unwrap();
        answer["value"]["runs"].as_array().unwrap().clone()
    }
}

/// The pause tests take turns: each drives the shared engine pool and the scripting switches of this thread.
fn serial() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Runs one scenario on both script engines, one after the other, in turn with the other pause tests.
fn each_engine(body: fn(&str)) {
    let _serial = serial();
    body("ts");
    body("rust");
}

/// The waiting answer's run id.
fn waiting_run(answer: &Value) -> String {
    assert_eq!(
        answer["status"], "waiting",
        "expected a pause, got {answer}"
    );
    answer["run"].as_str().unwrap().to_owned()
}

#[test]
fn a_paused_run_keeps_its_variables_and_the_answer_steers_its_branch() {
    each_engine(a_paused_run_keeps_its_variables_and_the_answer_steers_its_branch_body);
}

fn a_paused_run_keeps_its_variables_and_the_answer_steers_its_branch_body(engine: &str) {
    let Some(f) = Fixture::new(engine) else {
        return;
    };
    let before = f.file();
    let revision = f.revision();
    let waiting = f
        .draw("const before = 7; canvas.shapes({shapes: [{id: 'mid', kind: 'rect', at: [300, 40], box: [120, 80], label: 'Mid'}]}); const a = await crtalo.ask({question: 'Keep mid?', findings: ['label is short'], options: ['keep', 'drop']}); if (a.action === 'drop') canvas.erase({ids: ['mid']}); return {before, action: a.action}")
        .unwrap();
    let run = waiting_run(&waiting);
    assert_eq!(waiting["question"], "Keep mid?");
    assert_eq!(waiting["findings"], json!(["label is short"]));
    assert_eq!(waiting["options"], json!(["keep", "drop"]));
    assert_eq!(waiting["saved"], false);
    // While it waits, the drawing is exactly what it was: same revision, same file, no mid.
    assert_eq!(f.revision(), revision);
    assert_eq!(f.file(), before);
    assert!(!f.ids().contains(&"mid".to_owned()));
    assert_eq!(f.runs().len(), 1);
    assert_eq!(f.runs()[0]["question"], "Keep mid?");
    assert!(f.runs()[0]["expires_at"].as_u64().unwrap() > 0);

    let done = f.resume(&run, json!({"action": "drop"})).unwrap();
    assert_eq!(done["ok"], true, "{done}");
    assert_eq!(done["value"], json!({"before": 7, "action": "drop"}));
    assert!(!f.ids().contains(&"mid".to_owned()));
    assert!(f.runs().is_empty());
}

#[test]
fn a_keep_answer_saves_the_run_as_one_revision() {
    each_engine(a_keep_answer_saves_the_run_as_one_revision_body);
}

fn a_keep_answer_saves_the_run_as_one_revision_body(engine: &str) {
    let Some(f) = Fixture::new(engine) else {
        return;
    };
    let revision = f.revision();
    let waiting = f
        .draw("canvas.shapes({shapes: [{id: 'mid', kind: 'rect', at: [300, 40], box: [120, 80], label: 'Mid'}]}); const a = await crtalo.ask({question: 'Keep?'}); return a")
        .unwrap();
    let run = waiting_run(&waiting);
    let done = f.resume(&run, json!("yes")).unwrap();
    assert_eq!(done["ok"], true, "{done}");
    assert_eq!(done["revision"], revision + 1);
    assert_eq!(done["resumed"], true);
    assert!(f.ids().contains(&"mid".to_owned()));
    assert!(f.runs().is_empty());
}

#[test]
fn a_loop_over_answers_pauses_many_times_and_keeps_helpers_and_totals() {
    each_engine(a_loop_over_answers_pauses_many_times_and_keeps_helpers_and_totals_body);
}

fn a_loop_over_answers_pauses_many_times_and_keeps_helpers_and_totals_body(engine: &str) {
    let Some(f) = Fixture::new(engine) else {
        return;
    };
    let revision = f.revision();
    let code = "function step(n) { return n * 10 } let total = 0; let a; while (!(a = await crtalo.ask({question: 'next?'})).done) { total += step(a.n); canvas.shapes({shapes: [{id: 'p' + a.n, kind: 'rect', at: [40 + a.n * 130, 300], box: [100, 60], label: 'P' + a.n}]}); } return {total, asks: a.asked}";
    let mut answer = f.draw(code).unwrap();
    let mut pauses = 1;
    for n in 1..=3 {
        let run = waiting_run(&answer);
        answer = f.resume(&run, json!({"n": n})).unwrap();
        if answer["status"] == "waiting" {
            pauses += 1;
        }
    }
    let run = waiting_run(&answer);
    let done = f.resume(&run, json!({"done": true, "asked": 3})).unwrap();
    assert_eq!(done["ok"], true, "{done}");
    assert_eq!(done["value"], json!({"total": 60, "asks": 3}));
    assert_eq!(
        done["engine_info"]["resumes"], 4,
        "three answers, then the last one"
    );
    assert_eq!(
        pauses, 4,
        "the first pause and one after each of the three answers"
    );
    // Each shape is there once, and the whole loop is one revision.
    let ids = f.ids();
    for n in 1..=3 {
        assert_eq!(
            ids.iter().filter(|id| **id == format!("p{n}")).count(),
            1,
            "p{n}"
        );
    }
    assert_eq!(done["revision"], revision + 1);
}

#[test]
fn a_paused_run_resumes_in_a_fresh_service_and_a_fresh_engine() {
    each_engine(a_paused_run_resumes_in_a_fresh_service_and_a_fresh_engine_body);
}

fn a_paused_run_resumes_in_a_fresh_service_and_a_fresh_engine_body(engine: &str) {
    let Some(f) = Fixture::new(engine) else {
        return;
    };
    let waiting = f
        .draw("let n = 5; const a = await crtalo.ask({question: 'go?'}); return n + a")
        .unwrap();
    let run = waiting_run(&waiting);
    // The service restarts (a new service over the same folder) and the engine process is new.
    let restarted = service_in(&f.root);
    script_ts::stop_engines_for_test();
    let done = call(&restarted, "script", json!({"resume": run, "answer": 10})).unwrap();
    assert_eq!(done["ok"], true, "{done}");
    assert_eq!(done["value"], 15);
}

#[test]
fn a_mutating_call_before_the_pause_is_not_replayed_on_resume() {
    each_engine(a_mutating_call_before_the_pause_is_not_replayed_on_resume_body);
}

fn a_mutating_call_before_the_pause_is_not_replayed_on_resume_body(engine: &str) {
    let Some(f) = Fixture::new(engine) else {
        return;
    };
    let waiting = f
        .draw("canvas.shapes({shapes: [{id: 'once', kind: 'rect', at: [300, 300], box: [100, 60], label: 'Once'}]}); await crtalo.ask({question: 'q'}); canvas.shapes({shapes: [{id: 'after', kind: 'rect', at: [500, 300], box: [100, 60], label: 'After'}]}); return canvas.ids().filter((i) => i === 'once').length")
        .unwrap();
    let run = waiting_run(&waiting);
    let done = f.resume(&run, json!(null)).unwrap();
    assert_eq!(done["ok"], true, "{done}");
    assert_eq!(
        done["value"], 1,
        "the shape made before the pause was made once"
    );
    let ids = f.ids();
    assert_eq!(ids.iter().filter(|id| *id == "once").count(), 1);
    assert_eq!(ids.iter().filter(|id| *id == "after").count(), 1);
}

#[test]
fn a_snapshot_from_another_engine_build_is_refused_and_cleaned_up() {
    each_engine(a_snapshot_from_another_engine_build_is_refused_and_cleaned_up_body);
}

fn a_snapshot_from_another_engine_build_is_refused_and_cleaned_up_body(engine: &str) {
    let Some(f) = Fixture::new(engine) else {
        return;
    };
    let waiting = f
        .draw("await crtalo.ask({question: 'q'}); return 1")
        .unwrap();
    let run = waiting_run(&waiting);
    // The engine was updated since: the record names another build.
    pause_test::set_engine(&f.dir(), &run, &format!("{}:an-older-build", engine));
    let refused = f.resume(&run, json!(1)).unwrap_err();
    assert!(
        refused["error"]
            .as_str()
            .unwrap()
            .contains("The script engine was updated"),
        "{refused}"
    );
    assert!(f.runs().is_empty());
    assert!(!pause_test::exists(&f.dir(), &run));
    // A second resume finds nothing: the run was cleaned up.
    let gone = f.resume(&run, json!(1)).unwrap_err();
    assert!(
        gone["error"].as_str().unwrap().contains("No paused run"),
        "{gone}"
    );
}

#[test]
fn an_expired_run_takes_its_implicit_workspace_with_it() {
    each_engine(an_expired_run_takes_its_implicit_workspace_with_it_body);
}

fn an_expired_run_takes_its_implicit_workspace_with_it_body(engine: &str) {
    let Some(f) = Fixture::new(engine) else {
        return;
    };
    let waiting = f
        .draw("canvas.shapes({shapes: [{id: 'mid', kind: 'rect', at: [300, 40], box: [120, 80], label: 'Mid'}]}); await crtalo.ask({question: 'q', ttl_minutes: 1}); return 1")
        .unwrap();
    let run = waiting_run(&waiting);
    let workspaces_before = call(
        &f.service,
        "script",
        json!({"code": format!("return crtalo.workspace.list({{id: '{}'}})", f.id)}),
    )
    .unwrap();
    assert_eq!(
        workspaces_before["value"]["count"], 0,
        "the implicit workspace is not listed"
    );
    let later = super::workspace::now() + 3600;
    set_clock(Some(later));
    // Any load of the drawing sweeps what expired.
    let gone = f.resume(&run, json!(1)).unwrap_err();
    set_clock(None);
    assert!(
        gone["error"].as_str().unwrap().contains("No paused run"),
        "{gone}"
    );
    assert!(!pause_test::exists(&f.dir(), &run));
    assert!(!f.ids().contains(&"mid".to_owned()));
    let leftover = fs::read_dir(f.dir().join("workspaces"))
        .map(|entries| entries.flatten().count())
        .unwrap_or(0);
    assert_eq!(leftover, 0, "no implicit workspace file is left");
}

#[test]
fn an_expired_workspace_run_releases_its_lock_and_restores_its_draft() {
    each_engine(an_expired_workspace_run_releases_its_lock_and_restores_its_draft_body);
}

fn an_expired_workspace_run_releases_its_lock_and_restores_its_draft_body(engine: &str) {
    let Some(f) = Fixture::new(engine) else {
        return;
    };
    let begun = call(
        &f.service,
        "script",
        json!({"code": format!("return crtalo.workspace.begin({{id: '{}', region: [0, 0, 600, 400], ttl_minutes: 60}})", f.id)}),
    )
    .unwrap();
    let ws = begun["value"]["workspace"].as_str().unwrap().to_owned();
    let waiting = call(
        &f.service,
        "script",
        json!({"id": f.id, "workspace": ws, "code": "canvas.shapes({shapes: [{id: 'in-ws', kind: 'rect', at: [40, 200], box: [100, 60], label: 'In'}]}); await crtalo.ask({question: 'q', ttl_minutes: 1}); return 1"}),
    )
    .unwrap();
    let run = waiting_run(&waiting);
    assert_eq!(waiting["workspace"], ws);
    // Changes saved uncommitted; the drawing has not got them.
    assert!(!f.ids().contains(&"in-ws".to_owned()));
    set_clock(Some(super::workspace::now() + 3600));
    let expired = call(&f.service, "script", json!({"resume": run, "answer": 1})).unwrap_err();
    set_clock(None);
    assert!(
        expired["error"].as_str().unwrap().contains("No paused run"),
        "{expired}"
    );
    // The workspace's own changes went back to what they were before the run: nothing is left in it, and the
    // lock is gone, so a fresh workspace on the same region begins.
    let again = call(
        &f.service,
        "script",
        json!({"code": format!("return crtalo.workspace.begin({{id: '{}', region: [0, 0, 600, 400]}})", f.id)}),
    );
    assert!(again.is_ok(), "{again:?}");
}

#[test]
fn a_change_outside_the_run_is_rebased_on_resume() {
    each_engine(a_change_outside_the_run_is_rebased_on_resume_body);
}

fn a_change_outside_the_run_is_rebased_on_resume_body(engine: &str) {
    let Some(f) = Fixture::new(engine) else {
        return;
    };
    let waiting = f
        .draw("canvas.shapes({shapes: [{id: 'mid', kind: 'rect', at: [300, 40], box: [120, 80], label: 'Mid'}]}); await crtalo.ask({question: 'q'}); return 1")
        .unwrap();
    let run = waiting_run(&waiting);
    let paused_at = f.revision();
    // Someone else moves 'right' while the run waits: outside what the run changed.
    f.draw("canvas.revise({move: [{ids: ['right'], by: [0, 30]}]}); return 1")
        .unwrap();
    let done = f.resume(&run, json!(1)).unwrap();
    assert_eq!(done["ok"], true, "{done}");
    let ids = f.ids();
    assert!(ids.contains(&"mid".to_owned()));
    assert_eq!(
        done["revision"],
        paused_at + 2,
        "the other change, then the run's rebased save"
    );
}

#[test]
fn a_change_to_what_the_run_changed_is_refused_and_the_run_waits() {
    each_engine(a_change_to_what_the_run_changed_is_refused_and_the_run_waits_body);
}

fn a_change_to_what_the_run_changed_is_refused_and_the_run_waits_body(engine: &str) {
    let Some(f) = Fixture::new(engine) else {
        return;
    };
    let waiting = f
        .draw("canvas.revise({move: [{ids: ['left'], by: [0, 20]}]}); await crtalo.ask({question: 'q'}); return 1")
        .unwrap();
    let run = waiting_run(&waiting);
    f.draw("canvas.revise({move: [{ids: ['left'], by: [0, 50]}]}); return 1")
        .unwrap();
    let refused = f.resume(&run, json!(1)).unwrap_err();
    assert!(
        refused["error"].as_str().unwrap().contains("changed"),
        "{refused}"
    );
    // Still waiting: nothing ran, and the run can be cancelled.
    assert_eq!(f.runs().len(), 1);
    let cancelled = call(&f.service, "script", json!({"cancel": run})).unwrap();
    assert_eq!(cancelled["cancelled"], true);
    assert!(f.runs().is_empty());
}

#[test]
fn a_change_made_while_the_resumed_run_goes_on_is_refused_on_the_final_save() {
    each_engine(a_change_made_while_the_resumed_run_goes_on_is_refused_on_the_final_save_body);
}

fn a_change_made_while_the_resumed_run_goes_on_is_refused_on_the_final_save_body(engine: &str) {
    let Some(f) = Fixture::new(engine) else {
        return;
    };
    let waiting = f
        .draw("canvas.revise({move: [{ids: ['left'], by: [0, 20]}]}); await crtalo.ask({question: 'q'}); const t = Date.now(); while (Date.now() - t < 500) {} return 1")
        .unwrap();
    let run = waiting_run(&waiting);
    let service = f.service.clone();
    let id = f.id.clone();
    let revision = f.revision();
    // Another run edits the drawing while the resumed program is still busy (it holds no drawing lock meanwhile).
    let other = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(150));
        call(
            &service,
            "script",
            json!({"id": id, "revision": revision, "code": "canvas.revise({move: [{ids: ['left'], by: [0, 50]}]}); return 1"}),
        )
    });
    let refused = f.resume(&run, json!(1)).unwrap_err();
    other.join().unwrap().unwrap();
    assert!(
        refused["error"].as_str().unwrap().contains("Nothing"),
        "{refused}"
    );
    assert_eq!(
        f.runs().len(),
        1,
        "a refused final save leaves the run waiting"
    );
    call(&f.service, "script", json!({"cancel": run})).unwrap();
}

#[test]
fn a_cancelled_run_drops_its_draft() {
    each_engine(a_cancelled_run_drops_its_draft_body);
}

fn a_cancelled_run_drops_its_draft_body(engine: &str) {
    let Some(f) = Fixture::new(engine) else {
        return;
    };
    let before = f.file();
    let waiting = f
        .draw("canvas.shapes({shapes: [{id: 'mid', kind: 'rect', at: [300, 40], box: [120, 80], label: 'Mid'}]}); await crtalo.ask({question: 'q'}); return 1")
        .unwrap();
    let run = waiting_run(&waiting);
    let cancelled = call(&f.service, "script", json!({"cancel": run})).unwrap();
    assert_eq!(cancelled["cancelled"], true);
    assert_eq!(f.file(), before);
    assert!(f.runs().is_empty());
    let gone = f.resume(&run, json!(1)).unwrap_err();
    assert!(
        gone["error"].as_str().unwrap().contains("No paused run"),
        "{gone}"
    );
    assert!(!f.ids().contains(&"mid".to_owned()));
}

#[test]
fn a_run_that_runs_past_its_time_limit_across_resumes_is_stopped() {
    each_engine(a_run_that_runs_past_its_time_limit_across_resumes_is_stopped_body);
}

fn a_run_that_runs_past_its_time_limit_across_resumes_is_stopped_body(engine: &str) {
    let Some(f) = Fixture::new(engine) else {
        return;
    };
    // Each segment spends 150 ms of run time; the limit is 250 ms, so the second segment cannot finish. Waiting is free.
    let busy = "{ const t = Date.now(); while (Date.now() - t < 150) {} }";
    let waiting = f
        .draw_timed(
            250,
            &format!("{busy} await crtalo.ask({{question: 'q'}}); {busy} return 1"),
        )
        .unwrap();
    let run = waiting_run(&waiting);
    // The state carries the run's own limit, and the segments' time adds up across the pause.
    let state = pause_test::state_of(&f.dir(), &run).unwrap();
    let snapshot: Value = serde_json::from_slice(&state).unwrap();
    assert_eq!(snapshot["header"]["limits"]["timeoutMs"], 250);
    std::thread::sleep(std::time::Duration::from_millis(300));
    let stopped = f.resume(&run, json!(1)).unwrap_err();
    assert_eq!(stopped["ok"], false, "{stopped}");
    assert_eq!(stopped["error"]["kind"], "TimeoutExceeded", "{stopped}");
    assert!(
        stopped["engine_info"]["active_ms"].as_u64().unwrap() > 250,
        "{stopped}"
    );
}

#[test]
fn a_workspace_run_pauses_blocks_its_commit_and_commits_after_the_resume() {
    each_engine(a_workspace_run_pauses_blocks_its_commit_and_commits_after_the_resume_body);
}

fn a_workspace_run_pauses_blocks_its_commit_and_commits_after_the_resume_body(engine: &str) {
    let Some(f) = Fixture::new(engine) else {
        return;
    };
    let begun = call(
        &f.service,
        "script",
        json!({"code": format!("return crtalo.workspace.begin({{id: '{}', region: [0, 0, 600, 400]}})", f.id)}),
    )
    .unwrap();
    let ws = begun["value"]["workspace"].as_str().unwrap().to_owned();
    let waiting = call(
        &f.service,
        "script",
        json!({"id": f.id, "workspace": ws, "code": "canvas.shapes({shapes: [{id: 'in-ws', kind: 'rect', at: [40, 200], box: [100, 60], label: 'In'}]}); await crtalo.ask({question: 'keep?'}); return 1"}),
    )
    .unwrap();
    let run = waiting_run(&waiting);
    assert!(
        !f.ids().contains(&"in-ws".to_owned()),
        "the drawing file is unchanged"
    );
    // A paused run blocks the commit and a new run in the workspace.
    let blocked = call(
        &f.service,
        "script",
        json!({"code": format!("return crtalo.workspace.commit('{ws}')")}),
    )
    .unwrap_err();
    assert!(blocked.to_string().contains("paused run"), "{blocked}");
    let refused = call(
        &f.service,
        "script",
        json!({"id": f.id, "workspace": ws, "code": "return 1"}),
    )
    .unwrap_err();
    assert!(
        refused["error"].as_str().unwrap().contains("paused run"),
        "{refused}"
    );
    let done = f.resume(&run, json!("yes")).unwrap();
    assert_eq!(done["ok"], true, "{done}");
    assert_eq!(done["workspace"], ws);
    let committed = call(
        &f.service,
        "script",
        json!({"code": format!("return crtalo.workspace.commit('{ws}')")}),
    )
    .unwrap();
    assert_eq!(committed["value"]["committed"], true, "{committed}");
    assert!(f.ids().contains(&"in-ws".to_owned()));
}

#[test]
fn cancelling_a_workspace_run_puts_its_draft_back() {
    each_engine(cancelling_a_workspace_run_puts_its_draft_back_body);
}

fn cancelling_a_workspace_run_puts_its_draft_back_body(engine: &str) {
    let Some(f) = Fixture::new(engine) else {
        return;
    };
    let begun = call(
        &f.service,
        "script",
        json!({"code": format!("return crtalo.workspace.begin({{id: '{}', region: [0, 0, 600, 400]}})", f.id)}),
    )
    .unwrap();
    let ws = begun["value"]["workspace"].as_str().unwrap().to_owned();
    let waiting = call(
        &f.service,
        "script",
        json!({"id": f.id, "workspace": ws, "code": "canvas.shapes({shapes: [{id: 'in-ws', kind: 'rect', at: [40, 200], box: [100, 60], label: 'In'}]}); await crtalo.ask({question: 'keep?'}); return 1"}),
    )
    .unwrap();
    let run = waiting_run(&waiting);
    call(&f.service, "script", json!({"cancel": run})).unwrap();
    let status = call(
        &f.service,
        "script",
        json!({"code": format!("return crtalo.workspace.status('{ws}')")}),
    )
    .unwrap();
    assert_eq!(status["value"]["changed_elements"], 0, "{status}");
    assert_eq!(status["value"]["paused_run"], Value::Null);
}

#[test]
fn a_run_paused_in_a_workspace_the_person_released_is_refused_on_resume_and_stays_cancellable() {
    each_engine(
        a_run_paused_in_a_workspace_the_person_released_is_refused_on_resume_and_stays_cancellable_body,
    );
}

fn a_run_paused_in_a_workspace_the_person_released_is_refused_on_resume_and_stays_cancellable_body(
    engine: &str,
) {
    let Some(f) = Fixture::new(engine) else {
        return;
    };
    let begun = call(
        &f.service,
        "script",
        json!({"code": format!("return crtalo.workspace.begin({{id: '{}', region: [0, 0, 600, 400]}})", f.id)}),
    )
    .unwrap();
    let ws = begun["value"]["workspace"].as_str().unwrap().to_owned();
    let waiting = call(
        &f.service,
        "script",
        json!({"id": f.id, "workspace": ws, "code": "canvas.shapes({shapes: [{id: 'in-ws', kind: 'rect', at: [40, 200], box: [100, 60], label: 'In'}]}); await crtalo.ask({question: 'keep?'}); return 1"}),
    )
    .unwrap();
    let run = waiting_run(&waiting);
    // The person releases the workspace's lease in the window (the window writes it in the drawing's folder).
    release_in(&[f.dir()], &ws, unix_now()).unwrap();

    // The resume is refused by name before the program runs: nothing ran, nothing was saved.
    let refused = f.resume(&run, json!("yes")).unwrap_err();
    assert_eq!(refused["code"], "workspace_released", "{engine}: {refused}");
    assert!(
        refused["error"]
            .as_str()
            .unwrap()
            .contains("The person released this lease in the window"),
        "{engine}: {refused}"
    );
    assert!(!f.ids().contains(&"in-ws".to_owned()), "{engine}");

    // The run still waits, and runs.list says why.
    let listed = f.runs();
    let entry = listed
        .iter()
        .find(|r| r["run"] == run.as_str())
        .unwrap_or_else(|| panic!("{engine}: the run still waits: {listed:?}"));
    assert_eq!(
        entry["last_refusal"]["code"], "workspace_released",
        "{engine}: {entry}"
    );

    // It stays cancellable; the released workspace stays open until it is discarded, and the drawing is unchanged.
    let cancelled = call(&f.service, "script", json!({"cancel": run})).unwrap();
    assert_eq!(cancelled["cancelled"], true, "{engine}: {cancelled}");
    assert!(f.runs().is_empty(), "{engine}");
    assert!(!f.ids().contains(&"in-ws".to_owned()), "{engine}");
    let status = call(
        &f.service,
        "script",
        json!({"code": format!("return crtalo.workspace.status('{ws}')")}),
    )
    .unwrap();
    assert_eq!(status["value"]["released"], true, "{engine}: {status}");
    call(
        &f.service,
        "script",
        json!({"code": format!("return crtalo.workspace.discard('{ws}')")}),
    )
    .unwrap();
    let open = call(
        &f.service,
        "script",
        json!({"code": "return crtalo.workspace.list()"}),
    )
    .unwrap();
    assert!(!open.to_string().contains(&ws), "{engine}: {open}");
}

#[test]
fn a_drawing_run_paused_in_its_implicit_workspace_is_no_lease_in_a_window_and_blocks_no_edit() {
    each_engine(
        a_drawing_run_paused_in_its_implicit_workspace_is_no_lease_in_a_window_and_blocks_no_edit_body,
    );
}

fn a_drawing_run_paused_in_its_implicit_workspace_is_no_lease_in_a_window_and_blocks_no_edit_body(
    engine: &str,
) {
    let Some(f) = Fixture::new(engine) else {
        return;
    };
    let waiting = f
        .draw("canvas.shapes({shapes: [{id: 'mid', kind: 'rect', at: [300, 40], box: [120, 80], label: 'Mid'}]}); await crtalo.ask({question: 'q'}); return 1")
        .unwrap();
    let run = waiting_run(&waiting);
    let document = document_path(&f.dir());
    let folders = folders_of(&f.root, &document);
    assert_eq!(folders, vec![f.dir()], "{engine}");
    // Its implicit workspace is unlocked: no window holds or shows it, and get_state lists no claim.
    assert!(held_in(&folders, unix_now()).is_empty(), "{engine}");
    assert!(editor_notice(&f.root, &document).is_none(), "{engine}");
    let state = call(&f.service, "get_state", json!({"id": f.id})).unwrap();
    assert!(
        state["other_claims"].is_null()
            || state["other_claims"].as_array().is_some_and(Vec::is_empty),
        "{engine}: {state}"
    );
    // Nothing is blocked: a direct edit lands, and a locked workspace begins over the same area.
    f.draw("canvas.shapes({shapes: [{id: 'direct', kind: 'rect', at: [40, 200], box: [100, 60], label: 'Direct'}]}); return 1")
        .unwrap();
    assert!(f.ids().contains(&"direct".to_owned()), "{engine}");
    let begun = call(
        &f.service,
        "script",
        json!({"code": format!("return crtalo.workspace.begin({{id: '{}', region: [0, 0, 600, 400]}})", f.id)}),
    )
    .unwrap();
    assert!(begun["value"]["workspace"].is_string(), "{engine}: {begun}");
    // The paused run still resumes and saves its shape.
    let done = f.resume(&run, json!("yes")).unwrap();
    assert_eq!(done["ok"], true, "{engine}: {done}");
    assert!(f.ids().contains(&"mid".to_owned()), "{engine}");
}

#[test]
fn a_background_run_ends_waiting_and_resumes() {
    each_engine(a_background_run_ends_waiting_and_resumes_body);
}

fn a_background_run_ends_waiting_and_resumes_body(engine: &str) {
    let Some(f) = Fixture::new(engine) else {
        return;
    };
    let revision = f.revision();
    // Other tests share the engine pool: a background run waits for a free worker rather than failing at once.
    let mut started = None;
    for _ in 0..100 {
        match call(
            &f.service,
            "script",
            json!({"id": f.id, "revision": revision, "background": true, "max_seconds": 30, "code": "canvas.shapes({shapes: [{id: 'bg', kind: 'rect', at: [300, 300], box: [100, 60], label: 'Bg'}]}); const a = await crtalo.ask({question: 'bg?'}); return a"}),
        ) {
            Ok(answer) => {
                started = Some(answer);
                break;
            }
            Err(error)
                if error["error"]
                    .as_str()
                    .unwrap_or_default()
                    .contains("workers are busy") =>
            {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            Err(error) => panic!("{error}"),
        }
    }
    let started = started.expect("a free worker for the background run");
    assert_eq!(started["status"], "running");
    let polled = call(
        &f.service,
        "script",
        json!({"code": format!("return crtalo.wait({{id: '{}', seconds: 20}})", f.id)}),
    )
    .unwrap();
    assert_eq!(polled["value"]["status"], "waiting", "{polled}");
    assert_eq!(polled["value"]["question"], "bg?", "{polled}");
    assert_eq!(polled["value"]["result"]["question"], "bg?", "{polled}");
    assert_eq!(polled["value"]["saved"], false, "{polled}");
    let run = polled["value"]["result"]["run"]
        .as_str()
        .unwrap()
        .to_owned();
    // A crop picture saved with the paused run comes back as an image content item on wait,
    // and the waiting fields (question, options) are at the top level of the job answer.
    pause_test::give_picture(&f.dir(), &run, vec![137, 80, 78, 71, 13, 10, 26, 10]);
    let reply = tool(
        &f.service,
        "script",
        &json!({"code": format!("return crtalo.wait({{id: '{}', seconds: 1}})", f.id)}),
    )
    .unwrap();
    let content = reply["content"].as_array().unwrap();
    assert!(
        content
            .iter()
            .any(|item| item["type"] == "image" && item["mimeType"] == "image/png"),
        "{content:?}"
    );
    let value: Value = serde_json::from_str(content[0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(value["value"]["status"], "waiting", "{value}");
    assert_eq!(value["value"]["question"], "bg?", "{value}");
    assert!(run.starts_with("r_"));
    let done = f.resume(&run, json!("ok")).unwrap();
    assert_eq!(done["ok"], true, "{done}");
    assert!(f.ids().contains(&"bg".to_owned()));
}

#[test]
fn on_error_pause_waits_on_the_uncaught_error_and_skip_continues() {
    each_engine(on_error_pause_waits_on_the_uncaught_error_and_skip_continues_body);
}

fn on_error_pause_waits_on_the_uncaught_error_and_skip_continues_body(engine: &str) {
    let Some(f) = Fixture::new(engine) else {
        return;
    };
    let base = f.revision();
    let before = f.file();
    let answer = call(
        &f.service,
        "script",
        json!({
            "id": f.id,
            "revision": base,
            "on_error": "pause",
            "code": "canvas.shapes({shapes: [{id: 'kept', kind: 'rect', at: [300, 300], box: [100, 60], label: 'Kept'}]});\ncanvas.revise({delete: ['missing']});\nreturn 'after'"
        }),
    )
    .unwrap();
    let run = waiting_run(&answer);
    assert_eq!(answer["kind"], "error", "{engine}: {answer}");
    assert_eq!(answer["saved"], false, "{engine}: {answer}");
    assert!(
        answer["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("missing"),
        "{engine}: {answer}"
    );
    assert_eq!(answer["error"]["location"]["line"], 2, "{engine}: {answer}");
    assert_eq!(
        answer["failed_call"]["tool"], "revise",
        "{engine}: {answer}"
    );
    assert_eq!(f.revision(), base, "{engine}: a pause saves nothing");
    assert_eq!(
        f.file(),
        before,
        "{engine}: the drawing file did not change"
    );
    let listed = f.runs();
    assert_eq!(listed.len(), 1, "{engine}: {listed:?}");
    assert_eq!(listed[0]["wait_kind"], "error", "{engine}: {listed:?}");

    let done = f.resume(&run, json!({"skip": true})).unwrap();
    assert_eq!(done["ok"], true, "{engine}: {done}");
    assert_eq!(done["value"], "after", "{engine}: {done}");
    assert!(f.ids().contains(&"kept".to_owned()), "{engine}: {done}");
    assert!(f.revision() > base, "{engine}: the resumed run saved");
    assert_eq!(f.runs().len(), 0, "{engine}: the run ended");
}

#[test]
fn on_error_pause_retry_runs_the_failed_statement_again() {
    each_engine(on_error_pause_retry_runs_the_failed_statement_again_body);
}

fn on_error_pause_retry_runs_the_failed_statement_again_body(engine: &str) {
    let Some(f) = Fixture::new(engine) else {
        return;
    };
    let answer = call(
        &f.service,
        "script",
        json!({
            "id": f.id,
            "revision": f.revision(),
            "on_error": "pause",
            "code": "{\nmemory.set('tries', (memory.get('tries') || 0) + 1);\nif (memory.get('tries') < 2) throw new Error('try again');\n}\nreturn memory.get('tries')"
        }),
    )
    .unwrap();
    let run = waiting_run(&answer);
    assert_eq!(answer["kind"], "error", "{engine}: {answer}");
    assert!(
        answer["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("try again"),
        "{engine}: {answer}"
    );
    let done = f.resume(&run, json!({"retry": true})).unwrap();
    assert_eq!(done["ok"], true, "{engine}: {done}");
    assert_eq!(done["value"], 2, "{engine}: {done}");
}

#[test]
fn on_error_pause_refuses_a_bad_resume_answer_and_can_be_cancelled() {
    each_engine(on_error_pause_refuses_a_bad_resume_answer_and_can_be_cancelled_body);
}

fn on_error_pause_refuses_a_bad_resume_answer_and_can_be_cancelled_body(engine: &str) {
    let Some(f) = Fixture::new(engine) else {
        return;
    };
    let answer = call(
        &f.service,
        "script",
        json!({"id": f.id, "revision": f.revision(), "on_error": "pause", "code": "throw new Error('stop here'); return 1"}),
    )
    .unwrap();
    let run = waiting_run(&answer);
    let refused = f.resume(&run, json!({"action": "keep"})).unwrap_err();
    assert!(refused.to_string().contains("retry"), "{engine}: {refused}");
    assert_eq!(
        f.runs().len(),
        1,
        "{engine}: still waiting after a bad answer"
    );
    let cancelled = call(&f.service, "script", json!({"cancel": run})).unwrap();
    assert_eq!(cancelled["cancelled"], true, "{engine}: {cancelled}");
    assert_eq!(f.runs().len(), 0, "{engine}: cancel dropped it");
}

#[test]
fn on_error_pause_works_in_a_workspace_and_a_background_run() {
    each_engine(on_error_pause_works_in_a_workspace_and_a_background_run_body);
}

fn on_error_pause_works_in_a_workspace_and_a_background_run_body(engine: &str) {
    let Some(f) = Fixture::new(engine) else {
        return;
    };
    let begun = call(
        &f.service,
        "script",
        json!({"code": format!("return crtalo.workspace.begin({{id: '{}', region: 'whole'}})", f.id)}),
    )
    .unwrap();
    let workspace = begun["value"]["workspace"].as_str().unwrap().to_owned();
    let paused = call(
        &f.service,
        "script",
        json!({"id": f.id, "workspace": workspace, "on_error": "pause", "code": "throw new Error('workspace fail'); return 1"}),
    )
    .unwrap();
    let run = waiting_run(&paused);
    assert_eq!(paused["kind"], "error", "{engine}: {paused}");
    assert_eq!(
        paused["workspace"],
        workspace.as_str(),
        "{engine}: {paused}"
    );
    let done = f.resume(&run, json!({"skip": true})).unwrap();
    assert_eq!(done["ok"], true, "{engine}: {done}");
    assert_eq!(f.runs().len(), 0, "{engine}: {done}");
    call(
        &f.service,
        "script",
        json!({"code": format!("return crtalo.workspace.discard({{workspace: '{workspace}'}})")}),
    )
    .unwrap();

    let base = f.revision();
    let mut started = None;
    for _ in 0..100 {
        match call(
            &f.service,
            "script",
            json!({"id": f.id, "revision": base, "background": true, "max_seconds": 30, "on_error": "pause", "code": "canvas.shapes({shapes: [{id: 'bg', kind: 'rect', at: [300, 300], box: [90, 50], label: 'Bg'}]}); throw new Error('bg fail'); return 1"}),
        ) {
            Ok(answer) => {
                started = Some(answer);
                break;
            }
            Err(error)
                if error["error"]
                    .as_str()
                    .unwrap_or_default()
                    .contains("workers are busy") =>
            {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(error) => panic!("{error}"),
        }
    }
    let started = started.expect("a free worker");
    assert_eq!(started["status"], "running", "{engine}: {started}");
    let mut polled = call(
        &f.service,
        "script",
        json!({"code": format!("return crtalo.wait({{id: '{}', seconds: 20}})", f.id)}),
    )
    .unwrap();
    for _ in 0..50 {
        if polled["value"]["status"] == "waiting" {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
        polled = call(
            &f.service,
            "script",
            json!({"code": format!("return crtalo.wait({{id: '{}', seconds: 1}})", f.id)}),
        )
        .unwrap();
    }
    assert_eq!(polled["value"]["status"], "waiting", "{engine}: {polled}");
    assert_eq!(polled["value"]["kind"], "error", "{engine}: {polled}");
    assert!(
        polled["value"]["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("bg fail"),
        "{engine}: {polled}"
    );
    let run = polled["value"]["run"].as_str().unwrap().to_owned();
    let done = f.resume(&run, json!({"skip": true})).unwrap();
    assert_eq!(done["ok"], true, "{engine}: {done}");
    assert!(f.ids().contains(&"bg".to_owned()), "{engine}: {done}");
}

#[test]
fn a_drawing_holds_at_most_eight_paused_runs() {
    each_engine(a_drawing_holds_at_most_eight_paused_runs_body);
}

fn a_drawing_holds_at_most_eight_paused_runs_body(engine: &str) {
    let Some(f) = Fixture::new(engine) else {
        return;
    };
    for n in 0..8 {
        let answer = f
            .draw(&format!(
                "await crtalo.ask({{question: 'q{n}'}}); return {n}"
            ))
            .unwrap();
        waiting_run(&answer);
    }
    assert_eq!(f.runs().len(), 8);
    let ninth = f
        .draw("try { await crtalo.ask({question: 'q9'}); return 'paused' } catch (e) { return 'refused: ' + e.message }")
        .unwrap();
    assert_eq!(ninth["ok"], true, "{ninth}");
    assert!(
        ninth["value"].as_str().unwrap().contains("refused"),
        "{ninth}"
    );
    assert_eq!(f.runs().len(), 8);
}

#[test]
fn a_service_level_run_and_a_read_only_run_refuse_ask() {
    each_engine(a_service_level_run_and_a_read_only_run_refuse_ask_body);
}

fn a_service_level_run_and_a_read_only_run_refuse_ask_body(engine: &str) {
    let Some(f) = Fixture::new(engine) else {
        return;
    };
    let service_level = call(
        &f.service,
        "script",
        json!({"code": "try { await crtalo.ask({question: 'q'}); return 'paused' } catch (e) { return 'refused: ' + e.message }"}),
    )
    .unwrap();
    assert!(
        service_level["value"].as_str().unwrap().contains("refused"),
        "{service_level}"
    );
    assert!(
        service_level["value"]
            .as_str()
            .unwrap()
            .contains("drawing run"),
        "{service_level}"
    );
    // A stale revision reads only: it cannot pause.
    let stale = call(
        &f.service,
        "script",
        json!({"id": f.id, "revision": 0, "code": "try { await crtalo.ask({question: 'q'}); return 'paused' } catch (e) { return 'refused' }"}),
    )
    .unwrap();
    assert_eq!(stale["value"], "refused", "{stale}");
    assert!(f.runs().is_empty());
}

/// A run waits on one engine, and the other engine refuses to resume it by name: nothing runs, and the run stays
/// waiting for the engine that paused it.
#[test]
fn a_snapshot_from_one_engine_is_refused_by_name_on_the_other() {
    each_engine(a_snapshot_from_one_engine_is_refused_by_name_on_the_other_body);
}

fn a_snapshot_from_one_engine_is_refused_by_name_on_the_other_body(engine: &str) {
    let other = if engine == "ts" { "rust" } else { "ts" };
    if other == "ts" && script_ts::runtime().is_none() {
        return;
    }
    let Some(f) = Fixture::new(engine) else {
        return;
    };
    let waiting = f
        .draw("await crtalo.ask({question: 'q'}); return 1")
        .unwrap();
    let run = waiting_run(&waiting);
    scripting(other);
    let refused = f.resume(&run, json!(1)).unwrap_err();
    let text = refused["error"].as_str().unwrap();
    assert!(
        text.contains(&format!("paused on the {engine} script engine")),
        "{refused}"
    );
    assert_eq!(f.runs().len(), 1, "the run still waits: {refused}");
    scripting(engine);
    let resumed = f.resume(&run, json!(7)).unwrap();
    assert_eq!(resumed["value"], json!(1), "{resumed}");
}

#[test]
fn the_service_start_sweep_drops_a_run_whose_time_has_run_out() {
    each_engine(the_service_start_sweep_drops_a_run_whose_time_has_run_out_body);
}

fn the_service_start_sweep_drops_a_run_whose_time_has_run_out_body(engine: &str) {
    let Some(f) = Fixture::new(engine) else {
        return;
    };
    let waiting = f
        .draw("await crtalo.ask({question: 'q', ttl_minutes: 1}); return 1")
        .unwrap();
    let run = waiting_run(&waiting);
    // A restart sweeps every drawing's folder before anyone asks (workspace::sweep_all).
    set_clock(Some(super::workspace::now() + 3600));
    super::workspace::sweep_all(&f.root);
    set_clock(None);
    assert!(!pause_test::exists(&f.dir(), &run));
    assert!(f.runs().is_empty());
}

#[test]
fn a_question_must_be_given_and_the_ttl_must_be_sane() {
    each_engine(a_question_must_be_given_and_the_ttl_must_be_sane_body);
}

fn a_question_must_be_given_and_the_ttl_must_be_sane_body(engine: &str) {
    let Some(f) = Fixture::new(engine) else {
        return;
    };
    let bad = f
        .draw("try { await crtalo.ask({}); return 'paused' } catch (e) { return e.message }")
        .unwrap();
    assert!(bad["value"].as_str().unwrap().contains("question"), "{bad}");
    let long = f
        .draw("try { await crtalo.ask({question: 'q', ttl_minutes: 100000}); return 'paused' } catch (e) { return e.message }")
        .unwrap();
    assert!(
        long["value"].as_str().unwrap().contains("ttl_minutes"),
        "{long}"
    );
}

#[test]
fn a_resume_takes_no_new_program() {
    each_engine(a_resume_takes_no_new_program_body);
}

fn a_resume_takes_no_new_program_body(engine: &str) {
    let Some(f) = Fixture::new(engine) else {
        return;
    };
    let waiting = f
        .draw("await crtalo.ask({question: 'q'}); return 1")
        .unwrap();
    let run = waiting_run(&waiting);
    let refused = call(
        &f.service,
        "script",
        json!({"resume": run, "answer": 1, "code": "return 2"}),
    )
    .unwrap_err();
    assert!(
        refused["error"].as_str().unwrap().contains("takes no code"),
        "{refused}"
    );
    f.resume(&run, json!(1)).unwrap();
}

/// The guide's `js-pause=<name>` blocks, in the order the guide gives them.
fn guide_pause_blocks() -> Vec<(String, String)> {
    let guide = include_str!("../../../skills/crtalo/scripting.md");
    let mut found = Vec::new();
    let mut current: Option<(String, String)> = None;
    for line in guide.lines() {
        match current.as_mut() {
            None => {
                if let Some(name) = line.strip_prefix("```js-pause=") {
                    current = Some((name.trim().to_owned(), String::new()));
                }
            }
            Some((name, code)) => {
                if line == "```" {
                    found.push((name.clone(), code.clone()));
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
fn the_guide_pause_blocks_run_and_resume_to_the_end() {
    each_engine(the_guide_pause_blocks_run_and_resume_to_the_end_body);
}

fn the_guide_pause_blocks_run_and_resume_to_the_end_body(engine: &str) {
    let blocks = guide_pause_blocks();
    assert_eq!(blocks.len(), 2, "the guide gives a run and a loop");
    for (name, code) in blocks {
        let Some(f) = Fixture::new(engine) else {
            return;
        };
        let mut answer = f.draw(&code).unwrap_or_else(|e| panic!("{name}: {e}"));
        // The run answers the check's question with skip; the loop says one more note, then done.
        let answers = match name.as_str() {
            "run" => vec![json!({"action": "skip"})],
            "loop" => vec![json!({"done": false}), json!({"done": true, "asked": 2})],
            other => panic!("the guide has no replay for js-pause={other}"),
        };
        for ans in answers {
            if answer["status"] == "waiting" {
                let run = waiting_run(&answer);
                answer = f
                    .resume(&run, ans)
                    .unwrap_or_else(|e| panic!("{name}: {e}"));
            }
        }
        assert_eq!(answer["ok"], true, "{name}: {answer}");
        assert!(f.runs().is_empty(), "{name}: nothing waits at the end");
    }
}

/// A resumed run's declarations are saved when nothing else saved the drawing's session meanwhile (TypeScript).
#[test]
fn a_resumed_run_keeps_its_declarations_when_the_session_did_not_change() {
    each_engine(a_resumed_run_keeps_its_declarations_when_the_session_did_not_change_body);
}

fn a_resumed_run_keeps_its_declarations_when_the_session_did_not_change_body(engine: &str) {
    if engine != "ts" {
        return; // The Rust engine keeps no session between runs.
    }
    let Some(f) = Fixture::new(engine) else {
        return;
    };
    let waiting = f
        .draw("function paused_helper(x) { return x * 2 }; const r = await crtalo.ask({question: 'q'}); return paused_helper(r)")
        .unwrap();
    let run = waiting_run(&waiting);
    let resumed = f.resume(&run, json!(21)).unwrap();
    assert_eq!(resumed["value"], json!(42), "{resumed}");
    assert!(
        resumed["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|w| w["warning"]["code"] != "session_kept_newer"),
        "{resumed}"
    );
    let later = f.draw("return typeof paused_helper").unwrap();
    assert_eq!(later["value"], "function", "{later}");
}

/// Another run saves the drawing's session while a run waits: the drawing keeps that newer session, the resumed
/// run's declarations are not saved, and the answer carries `session_kept_newer` (TypeScript).
#[test]
fn a_resumed_run_keeps_the_newer_session_another_run_saved_meanwhile() {
    each_engine(a_resumed_run_keeps_the_newer_session_another_run_saved_meanwhile_body);
}

fn a_resumed_run_keeps_the_newer_session_another_run_saved_meanwhile_body(engine: &str) {
    if engine != "ts" {
        return;
    }
    let Some(f) = Fixture::new(engine) else {
        return;
    };
    let waiting = f
        .draw("function paused_helper(x) { return x * 2 }; const r = await crtalo.ask({question: 'q'}); return paused_helper(r)")
        .unwrap();
    let run = waiting_run(&waiting);
    let other = f
        .draw("function other_helper() { return 'other' }; return 1")
        .unwrap();
    assert_eq!(other["ok"], true, "{other}");
    let resumed = f.resume(&run, json!(21)).unwrap();
    assert_eq!(
        resumed["value"],
        json!(42),
        "the run still answers its own question: {resumed}"
    );
    let warning = resumed["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["warning"]["code"] == "session_kept_newer")
        .unwrap_or_else(|| panic!("no session_kept_newer warning: {resumed}"));
    assert!(
        warning["warning"]["say"]
            .as_str()
            .unwrap()
            .contains("not saved"),
        "{warning}"
    );
    let kept = f
        .draw("return [typeof other_helper, typeof paused_helper]")
        .unwrap();
    assert_eq!(kept["value"], json!(["function", "undefined"]), "{kept}");
}

/// Memory is merged key by key: the run's key and the key another run set meanwhile both survive.
#[test]
fn a_resumed_run_merges_its_memory_onto_the_drawings_newer_memory() {
    each_engine(a_resumed_run_merges_its_memory_onto_the_drawings_newer_memory_body);
}

fn a_resumed_run_merges_its_memory_onto_the_drawings_newer_memory_body(engine: &str) {
    let Some(f) = Fixture::new(engine) else {
        return;
    };
    let waiting = f
        .draw("memory.set('from_run', 1); await crtalo.ask({question: 'q'}); return 'done'")
        .unwrap();
    let run = waiting_run(&waiting);
    f.draw("memory.set('other', 2); return 1").unwrap();
    let resumed = f.resume(&run, json!(1)).unwrap();
    assert_eq!(resumed["ok"], true, "{resumed}");
    let all = f.draw("return memory.all()").unwrap();
    assert_eq!(all["value"]["from_run"], json!(1), "{all}");
    assert_eq!(all["value"]["other"], json!(2), "{all}");
}

/// A key both the run and another run changed differently is a conflict: the final save is refused by name, nothing
/// is saved, and the run stays waiting until it is cancelled.
#[test]
fn a_memory_key_changed_by_both_is_refused_by_name_and_the_run_waits() {
    each_engine(a_memory_key_changed_by_both_is_refused_by_name_and_the_run_waits_body);
}

fn a_memory_key_changed_by_both_is_refused_by_name_and_the_run_waits_body(engine: &str) {
    let Some(f) = Fixture::new(engine) else {
        return;
    };
    let waiting = f
        .draw("memory.set('shared', 'run'); await crtalo.ask({question: 'q'}); return 'done'")
        .unwrap();
    let run = waiting_run(&waiting);
    f.draw("memory.set('shared', 'other'); return 1").unwrap();
    let refused = f.resume(&run, json!(1)).unwrap_err();
    let text = refused["error"].as_str().unwrap();
    assert!(text.contains("shared"), "{refused}");
    assert_eq!(refused["code"], "memory_conflict", "{refused}");
    assert_eq!(
        refused["last_refusal"]["code"], "memory_conflict",
        "{refused}"
    );
    assert!(
        refused["say"].as_str().unwrap().contains("cancel"),
        "{refused}"
    );
    assert!(text.contains("Nothing was saved"), "{refused}");
    assert_eq!(f.runs().len(), 1, "the refused run still waits: {refused}");
    assert_eq!(
        f.runs()[0]["last_refusal"]["code"],
        "memory_conflict",
        "crtalo.runs.list shows the refusal"
    );
    let all = f.draw("return memory.all()").unwrap();
    assert_eq!(all["value"]["shared"], json!("other"), "{all}");
    call(&f.service, "script", json!({"cancel": run})).unwrap();
    assert!(f.runs().is_empty());
}

/// A checklist that fails at the final save refuses it: the run stays waiting with the refusal recorded, and the
/// resume that sends `accept: ["spec_failed"]` keeps the checklist and saves (TypeScript and Rust alike).
#[test]
fn a_failing_checklist_refuses_the_final_save_until_it_is_accepted() {
    each_engine(a_failing_checklist_refuses_the_final_save_until_it_is_accepted_body);
}

fn a_failing_checklist_refuses_the_final_save_until_it_is_accepted_body(engine: &str) {
    let Some(f) = Fixture::new(engine) else {
        return;
    };
    let waiting = f
        .draw("await crtalo.ask({question: 'q'}); canvas.spec.set({checks: [{check: 'ids_exist', ids: ['never'], name: 'the never box exists'}]}); return 'done'")
        .unwrap();
    let run = waiting_run(&waiting);
    let refused = f.resume(&run, json!(1)).unwrap_err();
    assert_eq!(refused["code"], "spec_failed", "{refused}");
    assert_eq!(refused["last_refusal"]["code"], "spec_failed", "{refused}");
    assert!(
        refused["say"].as_str().unwrap().contains("accept"),
        "{refused}"
    );
    assert_eq!(f.runs().len(), 1, "the refused run still waits: {refused}");
    let accepted = call(
        &f.service,
        "script",
        json!({"resume": run, "answer": 1, "accept": ["spec_failed"]}),
    )
    .unwrap();
    assert_eq!(accepted["ok"], true, "{accepted}");
    assert_eq!(accepted["value"], "done", "{accepted}");
    assert!(f.runs().is_empty());
}

/// `crtalo.runs.list` says which engine paused each run, its question, its times, how often it was resumed and its
/// active time, and a run resumed once more shows one more resume.
#[test]
fn runs_list_shows_the_engine_question_times_resumes_and_active_time() {
    each_engine(runs_list_shows_the_engine_question_times_resumes_and_active_time_body);
}

fn runs_list_shows_the_engine_question_times_resumes_and_active_time_body(engine: &str) {
    let Some(f) = Fixture::new(engine) else {
        return;
    };
    let waiting = f
        .draw("const a = await crtalo.ask({question: 'first?'}); const b = await crtalo.ask({question: 'second?'}); return [a, b]")
        .unwrap();
    let run = waiting_run(&waiting);
    let listed = &f.runs()[0];
    assert_eq!(listed["run"], run, "{listed}");
    assert_eq!(listed["engine"], engine, "{listed}");
    assert_eq!(listed["question"], "first?", "{listed}");
    assert_eq!(listed["resumes"], 0, "{listed}");
    assert!(listed["created_at"].as_u64().unwrap() > 0, "{listed}");
    assert!(
        listed["expires_at"].as_u64().unwrap() > listed["created_at"].as_u64().unwrap(),
        "{listed}"
    );
    assert!(listed.get("active_ms").is_some(), "{listed}");
    assert!(
        listed.get("last_refusal").is_none_or(Value::is_null),
        "{listed}"
    );
    let second = f.resume(&run, json!(1)).unwrap();
    let again = waiting_run(&second);
    assert_eq!(again, run, "the run keeps its id across resumes");
    let listed = &f.runs()[0];
    assert_eq!(listed["question"], "second?", "{listed}");
    assert_eq!(listed["resumes"], 1, "{listed}");
    let done = f.resume(&run, json!(2)).unwrap();
    assert_eq!(done["value"], json!([1, 2]), "{done}");
    assert!(f.runs().is_empty());
}

/// The start-up sweep removes a run whose saved state another build of the engine wrote, and leaves the others.
#[test]
fn the_service_start_sweep_removes_a_run_from_another_build() {
    each_engine(the_service_start_sweep_removes_a_run_from_another_build_body);
}

fn the_service_start_sweep_removes_a_run_from_another_build_body(engine: &str) {
    let Some(f) = Fixture::new(engine) else {
        return;
    };
    let stale = f
        .draw("await crtalo.ask({question: 'stale'}); return 1")
        .unwrap();
    let stale = waiting_run(&stale);
    pause_test::set_engine(&f.dir(), &stale, &format!("{engine}:an-older-build"));
    let current = f
        .draw("await crtalo.ask({question: 'current'}); return 2")
        .unwrap();
    let current = waiting_run(&current);
    super::workspace::sweep_all(&f.root);
    assert!(
        !pause_test::exists(&f.dir(), &stale),
        "the stale run is removed"
    );
    assert!(
        pause_test::exists(&f.dir(), &current),
        "the current run stays"
    );
    let runs = f.runs();
    assert_eq!(runs.len(), 1, "{runs:?}");
    assert_eq!(runs[0]["run"], current, "{runs:?}");
    let resumed = f.resume(&current, json!(5)).unwrap();
    assert_eq!(resumed["value"], json!(2), "{resumed}");
}

/// A run's logs from before its pause are kept: the answer of the resumed run carries them with the logs after it.
#[test]
fn a_pause_keeps_the_logs_of_the_segment_before_it() {
    each_engine(a_pause_keeps_the_logs_of_the_segment_before_it_body);
}

fn a_pause_keeps_the_logs_of_the_segment_before_it_body(engine: &str) {
    let Some(f) = Fixture::new(engine) else {
        return;
    };
    let waiting = f
        .draw("console.log('before the pause'); await crtalo.ask({question: 'q'}); console.log('after the pause'); return 1")
        .unwrap();
    let run = waiting_run(&waiting);
    let resumed = f.resume(&run, json!(1)).unwrap();
    let logs = resumed["logs"].to_string();
    assert!(logs.contains("before the pause"), "{engine}: {resumed}");
    assert!(logs.contains("after the pause"), "{engine}: {resumed}");
}
