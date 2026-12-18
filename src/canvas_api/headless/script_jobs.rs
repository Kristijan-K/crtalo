//! Background script jobs (docs/next/script-workspaces.md section 8): `script` with `background: true`
//! starts its run in a thread and answers at once with `{status: "running", job}`. The run's answer
//! lands in the drawing's job record, which `wait` polls.
//!
//! The job id is the drawing's id, as an export's is. The job record is the drawing's own, so `wait`,
//! `get_drawing` and the busy refusal every write already makes work for it unchanged. While the run
//! goes, the drawing lock is NOT held: reads answer from the last saved revision, and a write is
//! refused at once, naming the job, instead of queueing. The run holds one TypeScript worker from its
//! start, so it counts against the pool (a full pool refuses the job). It ends in one save through the
//! same path an interactive run uses (`script_tx::save_run`), under the drawing lock.
//!
//! `script {cancel: job}` sets the run's flag. The program stops at its next canvas call (which
//! answers with an error) and `on_error` decides what is kept; a program that makes no canvas call is
//! stopped after the grace and rolled back, since its state died with the engine.
//!
//! A service that stops mid-run leaves the record `running` with a dead owner: recovery (service.rs)
//! marks it failed, and `finish` never saves the outcome of a run whose record is no longer running.

use super::super::{Job, Service, process_start, read_job, write_job};
use super::persistence::{document_path, drawing_host, failure, load};
use super::script_tx::{Attempt, ScriptCheckpoint, run_context, save_run, script_context};
use super::service_calls;
use crate::canvas_api::{
    Draft, ToolResult,
    registry::{self, Revision},
    script, script_limits, script_ts,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

/// The cancel flags of the background runs in progress, by job id (the drawing's id). A run is listed
/// from its start until its outcome is written, so `cancel` finds exactly the runs that can still end.
static RUNNING: OnceLock<Mutex<HashMap<String, Arc<AtomicBool>>>> = OnceLock::new();

fn running() -> MutexGuard<'static, HashMap<String, Arc<AtomicBool>>> {
    RUNNING
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Keeps a run listed in `RUNNING` until dropped, which happens after its outcome is written.
struct Listed(String);

impl Drop for Listed {
    fn drop(&mut self) {
        running().remove(&self.0);
    }
}

/// The background request in a `script` call's arguments: `Some(max_seconds)` for `background: true`,
/// None for an interactive run. Refuses the fields that belong to the other kind of run.
pub(super) fn requested(rest: &Value) -> Result<Option<u64>, Value> {
    let background = match rest.get("background") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(Value::Bool(true)) => true,
        Some(_) => return Err(failure("background must be true or false")),
    };
    if !background {
        if rest.get("max_seconds").is_some_and(|v| !v.is_null()) {
            return Err(failure("max_seconds is only used with background: true"));
        }
        return Ok(None);
    }
    if rest.get("timeout_ms").is_some_and(|v| !v.is_null()) {
        return Err(failure(
            "a background run takes max_seconds (up to 300), not timeout_ms",
        ));
    }
    script_limits::max_seconds(rest.get("max_seconds"))
        .map(Some)
        .map_err(failure)
}

/// What a background run was asked to do, as `script_call` parsed it.
pub(super) struct Launch {
    pub(super) code: String,
    pub(super) library: Option<String>,
    pub(super) clear: Vec<String>,
    pub(super) reset: bool,
    pub(super) keep: bool,
    /// `on_error: "pause"`: an uncaught error waits instead of ending the job.
    pub(super) error_pause: bool,
    /// The run's time limit, in seconds (`max_seconds`).
    pub(super) seconds: u64,
    /// The drawing revision the run starts from; a save happens only while it still holds.
    pub(super) base: u64,
}

/// Whether a drawing's job record is a background script run in progress.
pub(super) fn is_script_run(job: &Job) -> bool {
    job.status == "running" && job.stage == "script"
}

/// Whether a tool may answer while a background run holds the drawing: the reads (they answer from
/// the last saved revision) and `wait`, which is how the run is polled.
fn reads_while_running(name: &str) -> bool {
    name == "wait" || registry::find(name).is_some_and(|e| e.revision == Revision::ReadOnly)
}

/// The refusal for a write to a drawing whose background run is in progress. It names the job and
/// says what to do instead, so an agent does not have to guess why the write failed.
pub(super) fn busy_message(id: &str) -> String {
    format!(
        "The drawing is busy: background script job {id} is running. Read it with get_state, look or inspect (they show the last saved revision); poll the job with wait; cancel it with script {{\"cancel\": \"{id}\"}}; or make this change after it finishes."
    )
}

/// Refuses a call that would write a drawing while its background run is in progress. Reads and
/// `wait` pass. The check reads the record without the drawing lock; `load` repeats it under the lock.
pub(super) fn refuse_while_running(s: &Service, id: &str, name: &str) -> Result<(), Value> {
    let Ok(job) = read_job(s, id) else {
        return Ok(());
    };
    if is_script_run(&job) && !reads_while_running(name) {
        return Err(failure(busy_message(id)));
    }
    Ok(())
}

/// The busy refusal a call under the drawing lock gets when the record is still queued or running:
/// None when it may go on (a read during a background run), else the named refusal for a background
/// run or the generic one for every other job.
pub(super) fn busy_for(job: &Job, id: &str, name: &str) -> Option<String> {
    if !matches!(job.status.as_str(), "queued" | "running") {
        return None;
    }
    if is_script_run(job) {
        return (!reads_while_running(name)).then(|| busy_message(id));
    }
    Some("The drawing is busy; wait for its job to finish".into())
}

/// Starts a background run for a drawing whose lock the caller holds and whose record it has read.
/// It claims a worker and marks the record running before it answers, so a refusal changes nothing.
pub(super) fn start(
    s: &Service,
    id: &str,
    launch: Launch,
    mut draft: Draft,
    mut job: Job,
    dir: PathBuf,
    client: &str,
) -> Result<Value, Value> {
    let engine = script::effective_engine();
    // A TypeScript run needs a worker; the Rust engine runs inline and takes none.
    let slot = if engine == "ts" {
        let slot = script_ts::try_slot().ok_or_else(|| {
            failure(format!(
                "all {} script workers are busy, and a background run needs one. Wait for a run to finish, then start it again (CRTALO_SCRIPT_WORKERS raises the pool).",
                script_ts::pool_max()
            ))
        })?;
        Some(slot)
    } else {
        None
    };
    let flag = Arc::new(AtomicBool::new(false));
    {
        let mut listed = running();
        if listed.contains_key(id) {
            return Err(failure(busy_message(id)));
        }
        listed.insert(id.to_owned(), flag.clone());
    }
    let listed = Listed(id.to_owned());
    let saved = script_context(&dir).map_err(failure)?;
    // The run starts from the drawing's saved checklist, as an interactive run does; save_run keeps what it leaves.
    draft.spec = saved.spec.clone();
    job.status = "running".into();
    job.stage = "script".into();
    job.error = None;
    job.owner_pid = std::process::id();
    job.owner_start = process_start(std::process::id()).unwrap_or(0);
    write_job(s, &job).map_err(failure)?;
    let budget = script::Budget {
        timeout_ms: launch.seconds * 1000,
        cancel: Some(flag),
    };
    let mut context = run_context(
        id,
        &saved,
        &launch.library,
        launch.reset,
        &launch.clear,
        launch.keep,
    );
    // A background run may ask the model and wait, like an interactive one (pause.rs).
    context.pausable = super::pause::has_room(&dir);
    context.error_pause = launch.error_pause;
    let answer = json!({
        "id": id,
        "job": id,
        "status": "running",
        "stage": "script",
        "engine": engine,
        "max_seconds": launch.seconds,
        "say": "The run goes on in the background. Poll it with wait (id = job); its result is the job's result once status is succeeded or failed. Reads still answer from the last saved revision; writes are refused until it finishes. script {cancel: job} stops it."
    });
    let state = s.clone();
    let client = client.to_owned();
    let id = id.to_owned();
    let job_id = id.clone();
    let worker = std::thread::Builder::new()
        .name("crtalo-background-script".into())
        .spawn(move || {
            let _listed = listed;
            let mut run = draft;
            let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut host = drawing_host(&dir, &run.assets);
                host.files = true;
                // The service functions answer here as in an interactive run (their refusals included).
                let mut calls =
                    service_calls::WithServices::for_background(&mut host, &state, &client, &id);
                script::run_budgeted(&mut run, &launch.code, &context, &mut calls, &budget, slot)
            }));
            pause_before_finish(&id);
            match ran {
                Ok(outcome) => finish(&state, &id, &dir, &saved, &launch, run, &outcome),
                Err(_) => fail(&state, &id, "the script worker crashed; nothing was saved"),
            }
        });
    if let Err(e) = worker {
        // The closure (and with it the listing and the worker) was dropped unrun; the record must not
        // stay running with no run behind it.
        fail(
            s,
            &job_id,
            &format!("could not start the background run: {e}"),
        );
        return Err(failure(format!("could not start the background run: {e}")));
    }
    Ok(ToolResult::ok(answer).to_mcp())
}

/// Saves a finished background run under the drawing lock, then writes its answer into the record.
/// Nothing is saved when the record is no longer this run's (a restart's recovery failed it first),
/// nor when the drawing moved on since the run began.
fn finish(
    s: &Service,
    id: &str,
    dir: &Path,
    saved: &script::Context,
    launch: &Launch,
    mut run: Draft,
    outcome: &script::ScriptOutcome,
) {
    let lock = match s.drawing_lock(id) {
        Ok(lock) => lock,
        Err(e) => return fail(s, id, &e),
    };
    let _guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
    let _file = match crate::persistence::lock_document(&document_path(dir)) {
        Ok(file) => file,
        Err(e) => return fail(s, id, &e),
    };
    let (current, mut job, dir, before) = match load(s, id) {
        Ok(loaded) => loaded,
        Err(e) => return fail(s, id, &e.to_string()),
    };
    if !is_script_run(&job) {
        return;
    }
    if current.revision != launch.base {
        return fail(
            s,
            id,
            "the drawing changed while the script ran, so nothing was saved; run the script again",
        );
    }
    // A sidecar-only change moves no revision, so the revision cannot show that the library, memory,
    // checklist or session moved under this run: compare them with what the run started from.
    let moved = match script_context(&dir) {
        Ok(now) => {
            super::preview::checkpoint_hash(&ScriptCheckpoint::from_context(&now))
                != super::preview::checkpoint_hash(&ScriptCheckpoint::from_context(saved))
        }
        Err(e) => return fail(s, id, &e),
    };
    if moved {
        return fail(
            s,
            id,
            "the drawing's library, memory, checklist or script session changed while the script ran, so nothing was saved; run the script again",
        );
    }
    // A run that asked the model ends here as waiting: its draft is held until it is resumed, and nothing is saved.
    if outcome.paused.is_some() {
        let pause = super::pause::DrawingPause {
            base: current.document.clone(),
            revision: launch.base,
            draft: &run,
            saved,
            library: &launch.library,
            clear: &launch.clear,
            keep: launch.keep,
            error_pause: launch.error_pause,
            timeout_ms: launch.seconds * 1000,
        };
        match super::pause::park_drawing(s, id, &dir, pause, outcome) {
            Ok(answer) => {
                job.status = "waiting".into();
                job.stage = "paused".into();
                job.error = None;
                job.result = Some(answer.value);
                let _ = write_job(s, &job);
            }
            Err(refusal) => {
                let message = refusal
                    .pointer("/content/0/text")
                    .and_then(Value::as_str)
                    .unwrap_or("the pause failed")
                    .to_owned();
                fail(s, id, &message);
            }
        }
        return;
    }
    // A leased area is not written by a background run either (docs/next/script-workspaces.md section 3.2).
    // Its draft is not thrown away: the work is kept as an unlocked workspace the agent can commit later.
    if let Some(message) = super::workspace::direct_refusal(&dir, &current.document, &run.document)
    {
        return salvage_lease_refusal(
            s, &mut job, id, &dir, &current, &run, saved, launch, outcome, &message,
        );
    }
    let attempt = Attempt {
        id,
        dir: &dir,
        before: &before,
        saved,
        library: &launch.library,
        clear: &launch.clear,
        revision: launch.base,
    };
    match save_run(s, &attempt, &mut job, &mut run, outcome) {
        Ok(answer) => {
            let cancelled = !outcome.ok
                && outcome.error.as_ref().and_then(|e| e["kind"].as_str()) == Some("Cancelled");
            job.status = if outcome.ok {
                "succeeded"
            } else if cancelled {
                "cancelled"
            } else {
                "failed"
            }
            .into();
            job.stage = if outcome.ok {
                "complete"
            } else if cancelled {
                "cancelled"
            } else {
                "failed"
            }
            .into();
            job.error = (!outcome.ok).then(|| outcome_message(outcome));
            job.result = Some(answer.value);
            let _ = write_job(s, &job);
        }
        Err(e) => {
            let message = e
                .pointer("/content/0/text")
                .and_then(Value::as_str)
                .unwrap_or("the save failed")
                .to_owned();
            fail(s, id, &message);
        }
    }
}

/// Keeps a background job's draft when a lease refuses its final save: writes it as an unlocked workspace
/// (whole drawing) the agent can commit after freeing the conflicting area, and records that in the job result.
#[allow(clippy::too_many_arguments)]
fn salvage_lease_refusal(
    s: &Service,
    job: &mut Job,
    id: &str,
    dir: &Path,
    current: &Draft,
    run: &Draft,
    saved: &script::Context,
    launch: &Launch,
    outcome: &script::ScriptOutcome,
    message: &str,
) {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let workspace = super::workspace::new_id(id);
    let at = super::workspace::now();
    let ttl = 30u64;
    let clears_library = launch.clear.iter().any(|c| c == "library");
    let library = if clears_library {
        String::new()
    } else {
        launch
            .library
            .clone()
            .unwrap_or_else(|| saved.library.clone())
    };
    let record = super::workspace::Record {
        base_revision: current.revision,
        base: (*current.document).clone(),
        own: super::leases::changes_between(&current.document, &run.document),
        library,
        memory: outcome.memory.clone(),
        session: outcome.session.as_ref().map(|bytes| STANDARD.encode(bytes)),
        spec: run.spec.clone(),
        looks: run.looks,
        strokes_since_look: run.strokes_since_look,
        saves: 1,
        job: None,
    };
    let lease = super::leases::Lease {
        workspace: workspace.clone(),
        base_revision: current.revision,
        area: super::leases::StoredArea::Whole,
        locks: false,
        ttl_minutes: ttl,
        created_at: at,
        expires_at: at + ttl * 60,
        running: false,
        run: None,
        released: false,
    };
    let saved = super::workspace::write_json(
        &super::workspace::record_path(dir, &workspace),
        &record,
        super::workspace::MAX_RECORD_BYTES,
    )
    .and_then(|()| {
        super::workspace::write_json(
            &super::workspace::lease_path(dir, &workspace),
            &lease,
            super::workspace::LEASE_LIMIT,
        )
    });
    if let Err(error) = saved {
        return fail(
            s,
            id,
            &format!("{message} Its work could not be kept as a workspace: {error}"),
        );
    }
    let say = format!(
        "{message} The job's work was not discarded: it is kept in workspace {workspace}. Commit or discard the workspace holding the area, then apply this work with crtalo.workspace.commit({{workspace: \"{workspace}\"}}); discard it with crtalo.workspace.discard({{workspace: \"{workspace}\"}})."
    );
    job.status = "failed".into();
    job.stage = "failed".into();
    job.error = Some(say.clone());
    job.result = Some(json!({
        "ok": false,
        "error": {"kind": "SaveRefused", "message": message},
        "workspace": workspace,
        "rescued_workspace": workspace,
        "saved": "workspace",
        "say": say,
    }));
    let _ = write_job(s, job);
}

/// The message an unsuccessful run failed with.
fn outcome_message(outcome: &script::ScriptOutcome) -> String {
    outcome
        .error
        .as_ref()
        .and_then(|e| e["message"].as_str())
        .unwrap_or("the script failed")
        .to_owned()
}

/// Marks the job failed with a message, keeping its record otherwise. The caller holds the drawing lock
/// (or the run is being abandoned), so nothing else writes the record meanwhile.
fn fail(s: &Service, id: &str, message: &str) {
    let Ok(mut job) = read_job(s, id) else {
        return;
    };
    job.status = "failed".into();
    job.stage = "failed".into();
    job.error = Some(message.to_owned());
    job.result = Some(json!({"ok": false, "error": {"kind": "Failed", "message": message}}));
    let _ = write_job(s, &job);
}

/// `script {cancel: job}`: sets the flag of a background run in progress. The run stops at its next
/// canvas call and then follows its own `on_error`. Refused when no such run is listed.
pub(super) fn cancel(args: &Value) -> Result<Value, Value> {
    let Some(id) = args.get("cancel").and_then(Value::as_str) else {
        return Err(failure(
            "cancel names a background job: its job id, which is the drawing's id",
        ));
    };
    let listed = running();
    let Some(flag) = listed.get(id) else {
        return Err(failure(format!(
            "No background script is running as job {id}; it may have finished, so check it with wait"
        )));
    };
    flag.store(true, Ordering::SeqCst);
    Ok(ToolResult::ok(json!({
        "job": id,
        "status": "cancelling",
        "say": "The run stops at its next canvas call, or within 5 seconds if it makes none, then follows its on_error. Poll it with wait for the final answer."
    }))
    .to_mcp())
}

/// Test hook: a background run waits here, after its program has finished and before it saves, while
/// a test holds it (see `testing`). A no-op in a service.
#[cfg(test)]
fn pause_before_finish(id: &str) {
    testing::pause(id);
}

#[cfg(not(test))]
fn pause_before_finish(_id: &str) {}

#[cfg(test)]
pub(crate) mod testing {
    use std::collections::HashMap;
    use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};

    type Gate = Arc<(Mutex<bool>, Condvar)>;

    static GATES: OnceLock<Mutex<HashMap<String, Gate>>> = OnceLock::new();

    fn gates() -> std::sync::MutexGuard<'static, HashMap<String, Gate>> {
        GATES
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Holds the background run of drawing `id` just before it saves, until released or dropped.
    /// While held, the job stays `running` after its program has finished.
    pub(crate) fn hold(id: &str) -> Hold {
        gates().insert(id.to_owned(), Arc::new((Mutex::new(false), Condvar::new())));
        Hold(id.to_owned())
    }

    /// Whether a background run of drawing `id` is still listed (its outcome not yet written).
    pub(crate) fn listed(id: &str) -> bool {
        super::running().contains_key(id)
    }

    pub(super) fn pause(id: &str) {
        let gate = gates().get(id).cloned();
        if let Some(gate) = gate {
            let mut released = gate.0.lock().unwrap_or_else(PoisonError::into_inner);
            while !*released {
                released = gate
                    .1
                    .wait(released)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        }
    }

    pub(crate) struct Hold(String);

    impl Hold {
        /// Lets the held run save.
        pub(crate) fn release(&self) {
            let gate = gates().get(&self.0).cloned();
            if let Some(gate) = gate {
                *gate.0.lock().unwrap_or_else(PoisonError::into_inner) = true;
                gate.1.notify_all();
            }
        }
    }

    impl Drop for Hold {
        fn drop(&mut self) {
            self.release();
            gates().remove(&self.0);
        }
    }
}
