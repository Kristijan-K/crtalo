//! Service-level tests of background script jobs (script_jobs.rs) and the `script` time limits
//! (script_limits.rs): what a client sees through the same tool entry the service routes.

use super::super::{Service, private_dir, read_job, recover_interrupted, write_job};
use super::dispatch::tool;
use super::script_jobs::testing;
use super::script_tx::{SCRIPT_JOURNAL, SCRIPT_SPEC};
use super::tests::{live_service, reply_json};
use crate::canvas_api::{Profile, live, script, script_ts};
use crate::scene::Document;
use serde_json::{Value, json};
use std::{
    fs,
    path::PathBuf,
    sync::{Arc, Mutex, atomic::AtomicUsize},
    time::{Duration, Instant},
};
use uuid::Uuid;

/// A headless drawing in a private folder, opened through canvas_open like a client would.
struct Fixture {
    root: PathBuf,
    service: Service,
    id: String,
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("crtalo-bg-{}", Uuid::new_v4().simple()));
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
        let opened = run(&service, "canvas_open", json!({"title": "Background"})).unwrap();
        let id = opened["id"].as_str().unwrap().to_owned();
        Self { root, service, id }
    }

    /// The drawing folder, where the job record, the journal and the sidecars live.
    fn dir(&self) -> PathBuf {
        self.root.join(&self.id)
    }

    fn call(&self, name: &str, mut args: Value) -> Result<Value, Value> {
        args["id"] = json!(self.id);
        run(&self.service, name, args)
    }

    /// The revision of the last saved state, which reads answer while a background run goes on.
    fn revision(&self) -> u64 {
        self.call("get_state", json!({})).unwrap()["revision"]
            .as_u64()
            .unwrap()
    }

    fn script(&self, args: Value) -> Result<Value, Value> {
        self.call("script", args)
    }

    /// Starts a background run, waiting out a moment when every TypeScript worker is busy: the other
    /// tests share the pool, and a client would retry the same way.
    fn start_background(&self, args: Value) -> Value {
        let started = Instant::now();
        loop {
            match self.script(args.clone()) {
                Ok(answer) => return answer,
                Err(error)
                    if said(&error).contains("script workers are busy")
                        && started.elapsed() < Duration::from_secs(60) =>
                {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(error) => panic!("the background run did not start: {error}"),
            }
        }
    }

    /// `wait` on the job (the drawing's id), for up to `seconds`.
    fn wait(&self, seconds: f64) -> Value {
        run(
            &self.service,
            "wait",
            json!({"id": self.id, "seconds": seconds, "preview": false}),
        )
        .unwrap()
    }

    /// Waits until the job is no longer running, and returns its record.
    fn finished(&self) -> Value {
        let job = self.wait(60.0);
        assert_ne!(job["status"], "running", "{job}");
        job
    }

    fn shape(&self, revision: u64, id: &str) -> Result<Value, Value> {
        self.call(
            "shapes",
            json!({"revision": revision, "shapes": [{"id": id, "kind": "rect", "at": [5, 5], "box": [80, 50]}]}),
        )
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// One tool call through the service's tool entry, as a client sees it: Ok for an answer, Err for an error.
fn run(service: &Service, name: &str, args: Value) -> Result<Value, Value> {
    let response = tool(service, name, &args).unwrap();
    let value = serde_json::from_str(response["content"][0]["text"].as_str().unwrap()).unwrap();
    if response["isError"] == true {
        Err(value)
    } else {
        Ok(value)
    }
}

/// The engines a service run can use here: Rust always, TypeScript when a runtime is installed.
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

fn unscripted() {
    script::force_enabled(None);
    script::force_engine(None);
}

/// A program of 900 shapes, each followed by an inspect of the drawing so far: long enough for a test
/// to cancel it in the middle, and every shape a mutating call.
const LONG: &str = "for (let i = 0; i < 900; i++) { canvas.shapes({shapes: [{id: 'c' + i, kind: 'rect', at: [(i % 30) * 40, 0], box: [30, 20]}]}); canvas.inspect({}); } return 'finished'";

/// The message of a refusal, whatever its shape.
fn said(value: &Value) -> String {
    value.to_string()
}

#[test]
fn the_script_tool_lists_its_time_limit_and_background_fields_and_needs_no_id_for_cancel() {
    script::force_enabled(Some(true));
    let entry = crate::canvas_api::tools(Profile::Headless)
        .into_iter()
        .find(|t| t["name"] == "script")
        .unwrap();
    let props = &entry["inputSchema"]["properties"];
    for name in ["timeout_ms", "background", "max_seconds", "cancel"] {
        assert!(props.get(name).is_some(), "{name} is not listed: {props}");
    }
    assert!(
        entry["inputSchema"].get("required").is_none(),
        "cancel names no drawing, so no field is required: {entry}"
    );
    unscripted();
}

#[test]
fn an_out_of_range_limit_is_refused_by_name_and_a_runaway_run_stops_at_its_own_limit() {
    for engine in engines() {
        scripting(engine);
        let f = Fixture::new();
        let base = f.revision();
        for (args, named) in [
            (json!({"timeout_ms": 120_001}), "from 1 to 120000"),
            (json!({"timeout_ms": 0}), "from 1 to 120000"),
            (json!({"timeout_ms": "20000"}), "from 1 to 120000"),
            (
                json!({"background": true, "max_seconds": 301}),
                "from 1 to 300",
            ),
            (
                json!({"background": true, "timeout_ms": 5000}),
                "takes max_seconds",
            ),
            (json!({"max_seconds": 10}), "only used with background"),
            (
                json!({"background": true, "preview": true}),
                "not a background job",
            ),
        ] {
            let mut args = args;
            args["revision"] = json!(base);
            args["code"] = json!("return 1");
            let refused = f.script(args.clone()).unwrap_err();
            assert!(said(&refused).contains(named), "{engine} {args}: {refused}");
        }
        assert_eq!(
            f.revision(),
            base,
            "{engine}: a refused call changed the drawing"
        );

        // A runaway program is stopped at the limit it was given, and the answer says what it was. With the
        // default on_error (keep) what it had drawn before the runaway is kept, as for any other failure.
        let stopped = f
            .script(json!({
                "revision": base,
                "timeout_ms": 300,
                "code": "canvas.shapes({shapes: [{id: 'before', kind: 'rect', at: [0, 0], box: [80, 50]}]}); while (true) {}"
            }))
            .unwrap_err();
        assert_eq!(stopped["ok"], false, "{engine}: {stopped}");
        assert_eq!(
            stopped["error"]["kind"], "TimeoutExceeded",
            "{engine}: {stopped}"
        );
        assert_eq!(stopped["kept"], true, "{engine}: {stopped}");
        assert_eq!(
            stopped["engine_info"]["timeout_ms"], 300,
            "{engine}: {stopped}"
        );
        assert_eq!(stopped["engine_info"]["budgets"]["timeout_ms"], 300);
        assert_eq!(
            f.revision(),
            base + 1,
            "{engine}: the kept checkpoint was not saved"
        );
        assert!(said(&f.call("get_state", json!({})).unwrap()).contains("before"));
    }
    unscripted();
}

#[test]
fn a_background_run_answers_at_once_refuses_writes_while_it_runs_and_its_result_is_waited_for() {
    for engine in engines() {
        scripting(engine);
        let f = Fixture::new();
        let base = f.revision();
        let held = testing::hold(&f.id);
        let started = f.start_background(json!({
                "revision": base,
                "background": true,
                "code": "canvas.shapes({shapes: [{id: 'bg1', kind: 'rect', at: [0, 0], box: [80, 50]}]}); return 42"
            }));
        assert_eq!(started["status"], "running", "{engine}: {started}");
        assert_eq!(started["job"], f.id.as_str(), "{engine}: {started}");

        // While it runs: the record says so, writes are refused at once and name the job, reads answer
        // from the last saved revision, and a second background run is refused too.
        assert_eq!(f.wait(0.0)["status"], "running");
        let refused = f.shape(base, "blocked").unwrap_err();
        assert!(
            said(&refused).contains(&format!("background script job {} is running", f.id)),
            "{engine}: {refused}"
        );
        // Reads answer while the job runs: a read-only program, from the last saved revision, nothing saved.
        let read = f
            .script(json!({"revision": base, "code": "const ids = canvas.ids(); return [ids.length, canvas.query({}).length, canvas.inspect({}).findings.length]"}))
            .unwrap();
        assert_eq!(read["ok"], true, "{engine}: {read}");
        assert_eq!(read["read_only"], true, "{engine}: {read}");
        assert_eq!(read["busy_job"], f.id.as_str(), "{engine}: {read}");
        assert_eq!(
            read["value"][0], 0,
            "{engine}: the reads saw the saved drawing: {read}"
        );
        // A background run cannot start while one runs, and a preview is a change, so it is refused too.
        let preview = f
            .script(json!({"revision": base, "preview": true, "code": "canvas.shapes({shapes: [{id: 'pv', kind: 'rect', at: [0, 0], box: [80, 50]}]}); return 1"}))
            .unwrap_err();
        assert!(
            said(&preview).contains(&format!("background script job {} is running", f.id)),
            "{engine}: {preview}"
        );
        assert_eq!(
            f.revision(),
            base,
            "{engine}: a read did not answer the saved revision"
        );
        let state = f.call("get_state", json!({})).unwrap();
        assert!(
            !said(&state).contains("bg1"),
            "{engine}: the run saved before it finished"
        );

        // Released, the run saves once, as one revision, and its answer is the job's result.
        held.release();
        let done = f.finished();
        assert_eq!(done["status"], "succeeded", "{engine}: {done}");
        assert_eq!(done["result"]["ok"], true, "{engine}: {done}");
        assert_eq!(done["result"]["value"], 42, "{engine}: {done}");
        assert_eq!(done["result"]["revision"], base + 1, "{engine}: {done}");
        assert_eq!(
            done["result"]["engine_info"]["timeout_ms"], 120_000,
            "{engine}"
        );
        assert_eq!(f.revision(), base + 1);
        assert!(said(&f.call("get_state", json!({})).unwrap()).contains("bg1"));
        assert!(
            !f.dir().join(SCRIPT_JOURNAL).exists(),
            "{engine}: the journal outlived the save"
        );
        // The next write goes on from the revision the run left.
        f.shape(base + 1, "after").unwrap();
    }
    unscripted();
}

#[test]
fn reads_during_a_background_run_ignore_a_workspace_lease_the_person_released() {
    use super::window_leases::{release_in, unix_now};
    for engine in engines() {
        scripting(engine);
        let f = Fixture::new();
        // A workspace holds a region, and the person releases its lease in the window.
        let begun = run(
            &f.service,
            "script",
            json!({"code": format!("return crtalo.workspace.begin({{id: '{}', region: [0, 0, 400, 400]}})", f.id)}),
        )
        .unwrap();
        let ws = begun["value"]["workspace"].as_str().unwrap().to_owned();
        release_in(&[f.dir()], &ws, unix_now()).unwrap();
        let base = f.revision();

        // A background run goes on in the drawing; reads answer from the saved drawing, and the released lease
        // neither refuses them nor shows as a claim.
        let held = testing::hold(&f.id);
        let started = f.start_background(json!({
            "revision": base,
            "background": true,
            "code": "canvas.shapes({shapes: [{id: 'bg1', kind: 'rect', at: [0, 0], box: [80, 50]}]}); return 7"
        }));
        assert_eq!(started["status"], "running", "{engine}: {started}");
        let read = f
            .script(json!({"revision": base, "code": "return [canvas.ids().length, canvas.inspect({}).findings.length]"}))
            .unwrap();
        assert_eq!(read["ok"], true, "{engine}: {read}");
        assert_eq!(read["read_only"], true, "{engine}: {read}");
        assert_eq!(read["busy_job"], f.id.as_str(), "{engine}: {read}");
        assert_eq!(read["value"][0], 0, "{engine}: {read}");
        let state = f.call("get_state", json!({})).unwrap();
        assert!(
            !said(&state["other_claims"]).contains(&ws),
            "{engine}: a released lease is no claim: {state}"
        );
        assert_eq!(f.revision(), base, "{engine}: the reads kept the revision");
        held.release();

        // The run saves into the released area: the lease no longer holds it.
        let done = f.finished();
        assert_eq!(done["status"], "succeeded", "{engine}: {done}");
        assert_eq!(done["result"]["revision"], base + 1, "{engine}: {done}");
        assert!(
            said(&f.call("get_state", json!({})).unwrap()).contains("bg1"),
            "{engine}"
        );
        unscripted();
    }
}

#[test]
fn a_background_run_cancelled_with_keep_keeps_what_ran_and_with_rollback_restores_the_drawing() {
    for engine in engines() {
        scripting(engine);
        for on_error in ["keep", "rollback"] {
            let f = Fixture::new();
            let base = f.revision();
            let started = f.start_background(json!({
                "revision": base,
                "background": true,
                "on_error": on_error,
                "code": LONG
            }));
            assert_eq!(
                started["status"], "running",
                "{engine} {on_error}: {started}"
            );
            std::thread::sleep(Duration::from_millis(500));
            let asked = f.script(json!({"cancel": f.id})).unwrap();
            assert_eq!(
                asked["status"], "cancelling",
                "{engine} {on_error}: {asked}"
            );
            let done = f.finished();
            assert_eq!(done["status"], "cancelled", "{engine} {on_error}: {done}");
            assert_eq!(
                done["result"]["rolled_back"],
                on_error == "rollback",
                "{engine} {on_error}: the cancel keeps kept/rolled_back info: {done}"
            );
            assert_eq!(
                done["result"]["error"]["kind"], "Cancelled",
                "{engine} {on_error}: {done}"
            );
            let now = f.revision();
            if on_error == "keep" {
                assert_eq!(done["result"]["kept"], true, "{engine}: {done}");
                let made = now - base;
                assert!(
                    made >= 1,
                    "{engine}: the cancel came before any shape was kept"
                );
                assert_eq!(done["result"]["revision"], now, "{engine}: {done}");
            } else {
                assert_eq!(done["result"]["rolled_back"], true, "{engine}: {done}");
                assert_eq!(
                    now, base,
                    "{engine}: a rolled-back cancel changed the drawing"
                );
                // The drawing holds nothing: checked on the canvas, since a hash in capabilities can contain "c0".
                let state = f.call("get_state", json!({})).unwrap();
                assert_eq!(state["canvas"]["total"], 0, "{engine}: {state}");
            }
            // A cancel names a run that is no longer listed: refused, with a clear reason.
            let late = f.script(json!({"cancel": f.id})).unwrap_err();
            assert!(
                said(&late).contains("No background script is running"),
                "{engine}: {late}"
            );
        }
    }
    unscripted();
}

#[test]
fn a_cancelled_run_that_makes_no_canvas_call_is_stopped_at_the_grace_and_rolled_back() {
    // Only the TypeScript engine can stop a program that never calls back: the Rust engine runs it inline.
    if script_ts::runtime().is_none() {
        return;
    }
    scripting("ts");
    let f = Fixture::new();
    let base = f.revision();
    f.start_background(json!({
        "revision": base,
        "background": true,
        "max_seconds": 60,
        "code": "while (true) {}"
    }));
    std::thread::sleep(Duration::from_millis(200));
    let started = Instant::now();
    f.script(json!({"cancel": f.id})).unwrap();
    let done = f.finished();
    assert_eq!(done["result"]["error"]["kind"], "Cancelled", "{done}");
    assert_eq!(done["result"]["rolled_back"], true, "{done}");
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(f.revision(), base);
    unscripted();
}

#[test]
fn a_background_run_that_is_interrupted_by_a_restart_is_failed_and_saves_nothing() {
    for engine in engines() {
        scripting(engine);
        let f = Fixture::new();
        let base = f.revision();
        let held = testing::hold(&f.id);
        f.start_background(json!({
            "revision": base,
            "background": true,
            "code": "canvas.shapes({shapes: [{id: 'lost', kind: 'rect', at: [0, 0], box: [80, 50]}]}); return 1"
        }));
        // The service stops: the record's owner is gone, and recovery runs at the next start.
        let mut job = read_job(&f.service, &f.id).unwrap();
        job.owner_pid = 0;
        write_job(&f.service, &job).unwrap();
        recover_interrupted(&f.service);
        let after = f.wait(0.0);
        assert_eq!(after["status"], "failed", "{engine}: {after}");
        assert!(
            after["error"]
                .to_string()
                .contains("Service stopped before this background script"),
            "{engine}: {after}"
        );
        // The run finishes in this process, after the restart's record: it must not save.
        held.release();
        let mut waited = 0;
        while testing::listed(&f.id) && waited < 1000 {
            std::thread::sleep(Duration::from_millis(10));
            waited += 1;
        }
        assert!(!testing::listed(&f.id), "{engine}: the run never ended");
        assert_eq!(f.revision(), base, "{engine}: the abandoned run saved");
        assert!(!said(&f.call("get_state", json!({})).unwrap()).contains("lost"));
        assert_eq!(
            f.wait(0.0)["status"],
            "failed",
            "{engine}: the abandoned run rewrote the record"
        );
        // The drawing takes writes again from the revision it had.
        f.shape(base, "after").unwrap();
    }
    unscripted();
}

#[test]
fn a_background_run_is_refused_when_no_script_worker_is_free_and_nothing_is_marked() {
    if script_ts::runtime().is_none() {
        return;
    }
    scripting("ts");
    let f = Fixture::new();
    let base = f.revision();
    let before = read_job(&f.service, &f.id).unwrap().status;
    script_ts::force_pool_max(Some(0));
    let refused = f
        .script(json!({"revision": base, "background": true, "code": "return 1"}))
        .unwrap_err();
    script_ts::force_pool_max(None);
    assert!(
        said(&refused).contains("script workers are busy"),
        "{refused}"
    );
    assert_eq!(read_job(&f.service, &f.id).unwrap().status, before);
    assert_eq!(f.revision(), base);
    unscripted();
}

#[test]
fn a_background_run_is_refused_for_a_drawing_open_in_a_window() {
    let _guard = crate::canvas_api::scoped_script::test_lock();
    crate::canvas_api::scoped_script::force_scoped_on(Some(true));
    scripting("rust");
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
    let id = reply_json(&opened)["id"].as_str().unwrap().to_owned();
    let refused = run(
        &service,
        "script",
        json!({"id": id, "background": true, "code": "return 1"}),
    )
    .unwrap_err();
    assert!(
        said(&refused).contains("background runs need a headless drawing"),
        "{refused}"
    );
    bridge.disable();
    crate::canvas_api::scoped_script::force_scoped_on(None);
    unscripted();
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_background_run_saves_its_checklist_keeps_its_handoff_and_gates_its_finish() {
    // save_run (shared with interactive runs) saves the checklist in the same journal; the stored job
    // result keeps the handoff status and the finish gate's answer.
    for engine in engines() {
        scripting(engine);
        let f = Fixture::new();
        let base = f.revision();
        let started = f.start_background(json!({
            "revision": base,
            "background": true,
            "code": "canvas.shapes({shapes:[{id:'a', kind:'rect', at:[0,0], box:[80,50]}]}); canvas.spec.set({checks:[{check:'ids_exist', ids:['missing']}]}); return canvas.finish({summary:'bg'})"
        }));
        assert_eq!(started["status"], "running", "{engine}: {started}");
        let done = f.finished();
        assert_eq!(done["status"], "succeeded", "{engine}: {done}");
        assert_eq!(
            done["result"]["value"]["finished"], false,
            "{engine}: {done}"
        );
        assert!(
            done["result"]["value"].to_string().contains("spec_failed"),
            "{engine}: the background finish is gated by the checklist: {done}"
        );
        assert!(
            f.dir().join(SCRIPT_SPEC).exists(),
            "{engine}: the background run did not save its checklist"
        );
        assert!(
            !f.dir().join(SCRIPT_JOURNAL).exists(),
            "{engine}: the journal outlived the save"
        );

        // An interactive run reads the checklist the background run saved.
        let read = f
            .script(json!({"revision": f.revision(), "code": "return canvas.spec.get()"}))
            .unwrap();
        assert!(
            read["value"].to_string().contains("missing"),
            "{engine}: {read}"
        );

        // A background run starts from that checklist: its finish is gated by it with no spec.set of its own.
        let gated = f.start_background(json!({
            "revision": f.revision(),
            "background": true,
            "code": "return canvas.finish({summary: 'again'})"
        }));
        assert_eq!(gated["status"], "running", "{engine}: {gated}");
        let again = f.finished();
        assert!(
            again["result"]["value"].to_string().contains("spec_failed"),
            "{engine}: the saved checklist did not gate the background finish: {again}"
        );

        // A handoff ends a background run as needs_decision, and the stored result keeps that status.
        let started = f.start_background(json!({
            "revision": f.revision(),
            "background": true,
            "code": "return canvas.handoff({question: 'Which layout?', findings: [], tried: ['wrap']})"
        }));
        assert_eq!(started["status"], "running", "{engine}: {started}");
        let done = f.finished();
        assert_eq!(
            done["result"]["status"], "needs_decision",
            "{engine}: {done}"
        );
        assert!(
            done["result"].to_string().contains("Which layout?"),
            "{engine}: {done}"
        );
    }
    unscripted();
}

#[test]
fn a_write_during_a_background_job_names_the_job_and_saves_nothing() {
    for engine in engines() {
        scripting(engine);
        let f = Fixture::new();
        let base = f.revision();
        let held = testing::hold(&f.id);
        let started = f.start_background(json!({
            "revision": base,
            "background": true,
            "code": "canvas.shapes({shapes: [{id: 'bg', kind: 'rect', at: [0, 0], box: [80, 50]}]}); return 1"
        }));
        assert_eq!(started["status"], "running", "{engine}: {started}");
        let write = match f.script(json!({
            "revision": base,
            "on_error": "keep",
            "code": "canvas.shapes({shapes: [{id: 'mine', kind: 'rect', at: [20, 20], box: [40, 30]}]}); return 1"
        })) {
            Ok(answer) | Err(answer) => answer,
        };
        assert_eq!(write["ok"], false, "{engine}: {write}");
        assert_eq!(write["rolled_back"], true, "{engine}: {write}");
        assert_ne!(write["kept"], true, "{engine}: {write}");
        assert_eq!(write["saved"], false, "{engine}: {write}");
        let failed = format!("{}{}", write["failed_call"], write["error"]);
        assert!(
            failed.contains(&format!("background script job {} is running", f.id)),
            "{engine}: expected the busy job message, got {write}"
        );
        assert!(
            !failed.contains("named a revision other than the current"),
            "{engine}: wrong message: {write}"
        );
        held.release();
        let done = f.finished();
        assert_eq!(done["status"], "succeeded", "{engine}: {done}");
    }
    unscripted();
}

#[test]
fn background_progress_records_steps_and_is_returned_by_wait_and_job() {
    for engine in engines() {
        scripting(engine);
        let f = Fixture::new();
        let base = f.revision();
        let held = testing::hold(&f.id);
        let started = f.start_background(json!({
            "revision": base,
            "background": true,
            "code": "crtalo.progress({note: 'one'}); const r = crtalo.progress({note: 'two', look: true}); return r"
        }));
        assert_eq!(started["status"], "running", "{engine}: {started}");
        let mut polled = f.wait(0.1);
        for _ in 0..100 {
            if polled["progress"]["step"] == 2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
            polled = f.wait(0.1);
        }
        assert_eq!(polled["progress"]["step"], 2, "{engine}: {polled}");
        assert_eq!(polled["progress"]["note"], "two", "{engine}: {polled}");
        assert!(
            polled["progress"]["revision"].is_u64(),
            "{engine}: {polled}"
        );
        assert!(polled["progress"]["at"].is_u64(), "{engine}: {polled}");
        let job = run(
            &f.service,
            "script",
            json!({"code": format!("return crtalo.job({{job_id: '{}'}})", f.id)}),
        )
        .unwrap();
        assert_eq!(job["value"]["progress"]["step"], 2, "{engine}: {job}");
        held.release();
        let done = f.finished();
        assert_eq!(done["status"], "succeeded", "{engine}: {done}");
        assert_eq!(done["progress"]["step"], 2, "{engine}: {done}");
        assert_eq!(done["result"]["value"]["step"], 2, "{engine}: {done}");
        assert_eq!(done["result"]["value"]["ok"], true, "{engine}: {done}");

        // With look:true the snapshot is served as an image content item by wait and crtalo.job.
        fs::write(
            f.dir().join("progress.png"),
            [137u8, 80, 78, 71, 13, 10, 26, 10],
        )
        .unwrap();
        let mut record = read_job(&f.service, &f.id).unwrap();
        record.progress.as_mut().unwrap()["look"] = json!(true);
        write_job(&f.service, &record).unwrap();
        let waited = tool(
            &f.service,
            "wait",
            &json!({"id": f.id, "seconds": 0, "preview": false}),
        )
        .unwrap();
        let content = waited["content"].as_array().unwrap();
        assert!(
            content
                .iter()
                .any(|item| item["type"] == "image" && item["mimeType"] == "image/png"),
            "{engine}: wait image {content:?}"
        );
        let job = tool(
            &f.service,
            "script",
            &json!({"code": format!("return crtalo.job({{job_id: '{}'}})", f.id)}),
        )
        .unwrap();
        let content = job["content"].as_array().unwrap();
        assert!(
            content
                .iter()
                .any(|item| item["type"] == "image" && item["mimeType"] == "image/png"),
            "{engine}: crtalo.job image {content:?}"
        );
    }
    unscripted();
}

#[test]
fn a_locked_workspace_is_refused_while_a_background_job_runs_and_a_lease_refusal_keeps_the_work() {
    for engine in engines() {
        scripting(engine);
        let f = Fixture::new();
        let base = f.revision();
        let held = testing::hold(&f.id);
        let started = f.start_background(json!({
            "revision": base,
            "background": true,
            "code": "canvas.shapes({shapes: [{id: 'job_work', kind: 'rect', at: [30, 30], box: [80, 50], label: 'Job work'}]}); return 7"
        }));
        assert_eq!(started["status"], "running", "{engine}: {started}");
        // A locked workspace begin during the job is refused, naming the job and how to proceed.
        let refused = run(
            &f.service,
            "script",
            json!({"code": format!("return crtalo.workspace.begin({{id: '{}', region: 'whole'}})", f.id)}),
        )
        .unwrap_err();
        assert!(
            said(&refused).contains(&format!("background script job {} is running", f.id))
                && said(&refused).contains("crtalo.wait")
                && said(&refused).contains("cancel"),
            "{engine}: {refused}"
        );
        // An unlocked workspace may begin; it holds no lease so the job still saves.
        let unlocked = run(
            &f.service,
            "script",
            json!({"code": format!("return crtalo.workspace.begin({{id: '{}', region: [0, 0, 100, 100], lock: false}})", f.id)}),
        )
        .unwrap();
        let unlocked_id = unlocked["value"]["workspace"].as_str().unwrap().to_owned();
        let _ = run(
            &f.service,
            "script",
            json!({"code": format!("return crtalo.workspace.discard({{workspace: '{unlocked_id}'}})")}),
        );
        held.release();
        let done = f.finished();
        assert_eq!(done["status"], "succeeded", "{engine}: {done}");

        // Now a lease already holds the whole drawing when a job saves: the work is kept in a workspace.
        let begun = run(
            &f.service,
            "script",
            json!({"code": format!("return crtalo.workspace.begin({{id: '{}', region: 'whole'}})", f.id)}),
        )
        .unwrap();
        let locked_id = begun["value"]["workspace"].as_str().unwrap().to_owned();
        let before = f.revision();
        let started = f.start_background(json!({
            "revision": before,
            "background": true,
            "code": "canvas.shapes({shapes: [{id: 'rescued', kind: 'rect', at: [300, 80], box: [90, 50], label: 'Rescued'}]}); return 9"
        }));
        assert_eq!(started["status"], "running", "{engine}: {started}");
        let done = f.finished();
        assert_eq!(done["status"], "failed", "{engine}: {done}");
        let ws = done["result"]["workspace"]
            .as_str()
            .or_else(|| done["result"]["rescued_workspace"].as_str())
            .unwrap_or_else(|| panic!("no rescued workspace: {done}"));
        assert!(ws.starts_with(&f.id), "{engine}: {done}");
        assert!(
            done["result"]["say"]
                .to_string()
                .contains("crtalo.workspace.commit")
                && done["result"]["say"].to_string().contains(ws),
            "{engine}: {done}"
        );
        // The drawing is unchanged until the rescued workspace is committed; after freeing the locked
        // one, committing it restores the job's shape.
        assert!(
            !said(&f.call("get_state", json!({})).unwrap()).contains("rescued"),
            "{engine}"
        );
        run(
            &f.service,
            "script",
            json!({"code": format!("return crtalo.workspace.discard({{workspace: '{locked_id}'}})")}),
        )
        .unwrap();
        let committed = run(
            &f.service,
            "script",
            json!({"code": format!("return crtalo.workspace.commit({{workspace: '{ws}'}})")}),
        )
        .unwrap();
        assert_eq!(
            committed["value"]["committed"], true,
            "{engine}: {committed}"
        );
        assert!(
            said(&f.call("get_state", json!({})).unwrap()).contains("rescued"),
            "{engine}"
        );
    }
    unscripted();
}
