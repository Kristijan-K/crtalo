//! Paused runs (docs/next/script-workspaces.md section 7): a run whose program calls `crtalo.ask` stops at that
//! line, and waits for `script {resume: run, answer}`, which continues the same program with the answer as the
//! call's result. The engine saves the run to bytes; nothing reaches the drawing file while it waits.
//!
//! Where the draft waits:
//! - a workspace run keeps its draft in that workspace: its own changes are saved in the workspace's record,
//!   uncommitted, and the commit refuses while the run waits;
//! - a drawing run keeps its draft in an implicit workspace that the run owns: the whole drawing, unlocked, and not
//!   listed by `crtalo.workspace.list`. When the resumed program ends, that workspace is saved the way a normal
//!   run ends: one revision, rebased on the drawing as it is then, with the checklist and the drawing's memory,
//!   library and session saved through the same journal (`save_run`).
//!
//! On disk, beside the drawing: `paused/<run>.json` (the record) and `paused/<run>.bin` (the saved state). A run lives
//! for its time to live, `ttl_minutes` from its latest pause (default 30, at most 24 hours); expiry and cancel drop it.
//! A drawing run's implicit workspace goes with it. A workspace run's draft goes back to what it was before the
//! run's current segment. At most `MAX_PAUSED` runs wait on one drawing.
//!
//! A refusal at the end (a conflict, a checklist that fails, a drawing whose script state changed) changes nothing
//! and leaves the run waiting: resume it again with `accept`, or cancel it.
use super::super::Service;
use super::leases::{self, Lease, StoredArea};
use super::persistence::{dir, document_path, drawing_host, failure, load};
use super::script_tx::{Attempt, save_run, script_context};
use super::service_calls::WithServices;
use super::workspace::{self, Opened, Program};
use crate::canvas_api::script_pause::{self, MAX_PAUSED, Paused, Resume};
use crate::canvas_api::{Draft, Picture, ToolResult, script};
use crate::scene::{Document, Patch, Store};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The folder beside a drawing's record that holds its paused runs.
const FOLDER: &str = "paused";
/// A paused run's record is small; this is a ceiling.
const MAX_RECORD_BYTES: u64 = 1 << 20;
/// A saved state is at most the engine's cap.
const MAX_STATE_BYTES: u64 = script_pause::MAX_SNAPSHOT_BYTES as u64;

/// What a workspace run's draft was before its current segment: the workspace's own changes, library, memory and
/// checklist. Cancel and expiry put these back.
#[derive(Clone, Serialize, Deserialize)]
struct Restore {
    own: Option<Patch>,
    library: String,
    memory: Map<String, Value>,
    spec: Option<Value>,
}

/// A paused run, as its record holds it.
#[derive(Clone, Serialize, Deserialize)]
struct Parked {
    run: String,
    drawing: String,
    /// `drawing` (the draft waits in an implicit workspace) or `workspace` (in a workspace the person began).
    kind: String,
    /// The workspace that holds the draft.
    workspace: String,
    /// The call that paused the run: the key psychoscript gives it, which its answer goes to.
    call: String,
    /// The request the program made, checked: question, crops, findings, options and ttl_minutes.
    ask: Value,
    /// The build that wrote the saved state (script_pause::engine_pin).
    engine: String,
    created_at: u64,
    expires_at: u64,
    ttl_minutes: u64,
    /// How many times it was resumed before this pause.
    resumes: u64,
    /// The engine's time across every segment so far, in milliseconds.
    active_ms: u64,
    /// The tool calls made by every segment so far.
    calls: u64,
    /// The run's time limit, which psychoscript sums across its segments.
    timeout_ms: u64,
    keep: bool,
    /// The drawing revision the run began on.
    revision: u64,
    /// Drawing runs: the drawing's script state when the run paused, so a final save never writes over a change
    /// another run made meanwhile.
    checkpoint: Option<String>,
    /// Workspace runs: the state to return to on cancel or expiry.
    restore: Option<Restore>,
}

/// A drawing run that paused, as the park needs it: the drawing as it began, the draft at the pause and the
/// script state the run began from.
pub(super) struct DrawingPause<'a> {
    pub(super) base: Arc<Document>,
    pub(super) revision: u64,
    pub(super) draft: &'a Draft,
    pub(super) saved: &'a script::Context,
    pub(super) library: &'a Option<String>,
    pub(super) clear: &'a [String],
    pub(super) keep: bool,
    pub(super) timeout_ms: u64,
}

fn folder_of(drawing: &Path) -> PathBuf {
    drawing.join(FOLDER)
}

fn record_path(drawing: &Path, run: &str) -> PathBuf {
    folder_of(drawing).join(format!("{run}.json"))
}

fn state_path(drawing: &Path, run: &str) -> PathBuf {
    folder_of(drawing).join(format!("{run}.bin"))
}

fn unknown_run(run: &str) -> String {
    format!(
        "No paused run {run}: it finished, was cancelled, or expired (a waiting run lasts its ttl_minutes from its last pause)."
    )
}

/// Every paused run of a drawing, by run id.
fn all(drawing: &Path) -> Vec<Parked> {
    let Ok(entries) = std::fs::read_dir(folder_of(drawing)) else {
        return Vec::new();
    };
    let mut parked: Vec<Parked> = entries
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".json"))
        .filter_map(|entry| {
            let bytes = crate::persistence::read_regular_bounded(&entry.path(), MAX_RECORD_BYTES)
                .ok()??;
            serde_json::from_slice::<Parked>(&bytes).ok()
        })
        .collect();
    parked.sort_by(|a, b| a.run.cmp(&b.run));
    parked
}

fn read(drawing: &Path, run: &str) -> Result<Parked, String> {
    let bytes =
        crate::persistence::read_regular_bounded(&record_path(drawing, run), MAX_RECORD_BYTES)?
            .ok_or_else(|| unknown_run(run))?;
    serde_json::from_slice(&bytes)
        .map_err(|e| format!("The paused run's record is unreadable: {e}"))
}

fn read_state(drawing: &Path, run: &str) -> Result<Vec<u8>, String> {
    crate::persistence::read_regular_bounded(&state_path(drawing, run), MAX_STATE_BYTES)?
        .ok_or_else(|| unknown_run(run))
}

fn write_record(drawing: &Path, parked: &Parked) -> Result<(), String> {
    workspace::write_json(&record_path(drawing, &parked.run), parked, MAX_RECORD_BYTES)
}

/// Whether a drawing has room for one more paused run: fewer than `MAX_PAUSED`, and an open slot for its draft.
pub(super) fn has_room(drawing: &Path) -> bool {
    all(drawing).len() < MAX_PAUSED && workspace::list_leases(drawing).len() < workspace::MAX_OPEN
}

/// The paused run that holds a workspace's draft, if one waits in it.
pub(super) fn run_in(drawing: &Path, workspace: &str) -> Option<String> {
    all(drawing)
        .into_iter()
        .find(|parked| parked.workspace == workspace)
        .map(|parked| parked.run)
}

/// Removes a paused run's files. A drawing run's implicit workspace goes too; a workspace run's draft is put back
/// to what it was before its current segment, in the workspace record.
fn discard(drawing: &Path, parked: &Parked) {
    if let Some(restore) = &parked.restore
        && let Ok(mut record) = workspace::read_record(drawing, &parked.workspace)
    {
        record.own = restore.own.clone();
        record.library = restore.library.clone();
        record.memory = restore.memory.clone();
        record.spec = restore.spec.clone();
        let _ = workspace::write_json(
            &workspace::record_path(drawing, &parked.workspace),
            &record,
            workspace::MAX_RECORD_BYTES,
        );
    }
    remove_files(drawing, parked);
}

/// Removes a paused run's files and, for a drawing run, its implicit workspace's; nothing is restored.
fn remove_files(drawing: &Path, parked: &Parked) {
    if parked.kind == "drawing" {
        workspace::remove_files(drawing, &parked.workspace);
    }
    let _ = std::fs::remove_file(record_path(drawing, &parked.run));
    let _ = std::fs::remove_file(state_path(drawing, &parked.run));
}

/// Drops every paused run that holds a workspace's draft (a discard of that workspace).
pub(super) fn discard_runs_in(drawing: &Path, workspace: &str) {
    for parked in all(drawing) {
        if parked.workspace == workspace {
            discard(drawing, &parked);
        }
    }
}

/// Drops the paused runs whose time has run out, when nothing is running in them. Called where workspaces are swept.
pub(super) fn sweep(drawing: &Path, now: u64) {
    for parked in all(drawing) {
        if parked.expires_at <= now && !workspace::is_running(&parked.workspace) {
            discard(drawing, &parked);
        }
    }
}

/// Writes a paused run: its state beside its record, both as files of their own.
fn write_parked(drawing: &Path, parked: &Parked, state: &[u8]) -> Result<(), String> {
    crate::persistence::atomic_write(&state_path(drawing, &parked.run), state)?;
    write_record(drawing, parked)
}

/// The arguments a resumed run must not carry: its program was written when it started.
fn refuse_program(args: &Value) -> Result<(), Value> {
    for key in [
        "code",
        "library",
        "clear",
        "reset",
        "background",
        "preview",
        "apply_preview",
        "preview_token",
        "workspace",
        "id",
        "recipe",
        "timeout_ms",
        "max_seconds",
    ] {
        let given = match args.get(key) {
            None | Some(Value::Null) | Some(Value::Bool(false)) => false,
            Some(Value::String(text)) => !text.is_empty(),
            Some(_) => true,
        };
        if given {
            return Err(failure(format!(
                "A resumed run takes no {key}: its program was written when it started, and its time limit is fixed. Send resume and answer only, or cancel the run and start a new one."
            )));
        }
    }
    Ok(())
}

/// The waiting answer: what the program asked, the crop pictures, and how to answer or cancel.
fn waiting(parked: &Parked, pictures: Vec<Picture>) -> ToolResult {
    let ask = &parked.ask;
    let mut value = json!({
        "status": "waiting",
        "run": parked.run,
        "id": parked.drawing,
        "question": ask["question"],
        "findings": ask["findings"],
        "options": ask["options"],
        "crops": ask["crops_rendered"],
        "crops_omitted": ask["crops_omitted"],
        "crop_errors": ask["crop_errors"],
        "revision": parked.revision,
        "expires_at": parked.expires_at,
        "ttl_minutes": parked.ttl_minutes,
        "resumes": parked.resumes,
        "active_ms": parked.active_ms,
        "saved": false,
        "say": format!(
            "The run waits for an answer, and nothing is saved: its draft is held uncommitted. Look at the pictures and findings, then send script {{\"resume\": \"{}\", \"answer\": <JSON>}}; the answer is what await crtalo.ask(...) returns. script {{\"cancel\": \"{}\"}} discards it. It expires after {} minutes without a resume.",
            parked.run, parked.run, parked.ttl_minutes
        ),
    });
    if parked.kind == "workspace" {
        value["workspace"] = json!(parked.workspace);
    }
    ToolResult {
        value,
        pictures,
        error: false,
    }
}

/// A run's first pause in a drawing: its draft is held in a new implicit workspace, and the run is saved beside it.
/// Called with the drawing's locks held (the foreground run's, or a background job's).
pub(super) fn park_drawing(
    _s: &Service,
    id: &str,
    drawing: &Path,
    pause: DrawingPause,
    outcome: &script::ScriptOutcome,
) -> Result<ToolResult, Value> {
    let paused = outcome
        .paused
        .as_ref()
        .ok_or_else(|| failure("the run did not pause"))?;
    if !has_room(drawing) {
        return Err(failure(format!(
            "The drawing already holds {MAX_PAUSED} paused runs, or its workspace slots are full: cancel one, then run the script again. Nothing was saved."
        )));
    }
    let run = script_pause::run_id(id);
    let workspace_id = workspace::new_id(id);
    let at = workspace::now();
    let ttl = ttl_of(paused);
    let clears_library = pause.clear.iter().any(|c| c == "library");
    let library = if clears_library {
        String::new()
    } else {
        pause
            .library
            .clone()
            .unwrap_or_else(|| pause.saved.library.clone())
    };
    let record = workspace::Record {
        base_revision: pause.revision,
        base: (*pause.base).clone(),
        own: leases::changes_between(&pause.base, &pause.draft.document),
        library,
        memory: paused.memory.clone(),
        session: None,
        spec: pause.draft.spec.clone(),
        saves: 0,
        job: None,
    };
    let lease = Lease {
        workspace: workspace_id.clone(),
        base_revision: pause.revision,
        area: StoredArea::Whole,
        locks: false,
        ttl_minutes: ttl,
        created_at: at,
        expires_at: at + ttl * 60,
        running: false,
        run: Some(run.clone()),
    };
    let parked = Parked {
        run: run.clone(),
        drawing: id.to_owned(),
        kind: "drawing".into(),
        workspace: workspace_id.clone(),
        call: paused.call.clone(),
        ask: paused.ask.clone(),
        engine: script_pause::pin_of(outcome.engine),
        created_at: at,
        expires_at: at + ttl * 60,
        ttl_minutes: ttl,
        resumes: outcome.resumes,
        active_ms: outcome.active_ms,
        calls: outcome.calls as u64,
        timeout_ms: pause.timeout_ms,
        keep: pause.keep,
        revision: pause.revision,
        checkpoint: Some(checkpoint_of(pause.saved)),
        restore: None,
    };
    workspace::write_json(
        &workspace::record_path(drawing, &workspace_id),
        &record,
        workspace::MAX_RECORD_BYTES,
    )
    .map_err(failure)?;
    workspace::write_json(
        &workspace::lease_path(drawing, &workspace_id),
        &lease,
        workspace::LEASE_LIMIT,
    )
    .map_err(failure)?;
    write_parked(drawing, &parked, &paused.state).map_err(failure)?;
    Ok(waiting(&parked, paused.pictures.clone()))
}

/// The digest a drawing run's state is checked against at its final save: the library, memory and checklist it began
/// from. The session is not in it: every drawing run saves its session (a read does too), so comparing it would refuse
/// any resume after an unrelated read. Declarations another run made while this one waited are replaced by the
/// resumed run's own, as its helpers continue as they paused.
/// What a paused run must find unchanged when it resumes: the drawing's library, memory and checklist. The
/// TypeScript session is left out on purpose: every run re-saves it, and psychoscript's per-run counters change its
/// bytes even when the run declares nothing, so a read during the pause would refuse every resume. The price: a
/// declaration another run makes during a pause is replaced when the paused run saves its own session.
fn checkpoint_of(context: &script::Context) -> String {
    let state = serde_json::json!({
        "library": context.library,
        "memory": context.memory,
        "spec": context.spec,
    });
    script_pause::sha256_hex(state.to_string().as_bytes())
}

fn ttl_of(paused: &Paused) -> u64 {
    paused.ask["ttl_minutes"]
        .as_u64()
        .unwrap_or(script_pause::DEFAULT_TTL_MINUTES)
}

/// A workspace run's pause, from `finish_run`: its own changes are saved in the workspace's record, uncommitted,
/// and the run waits. The first pause of a run takes a new run id; a later one keeps its id.
pub(super) fn park_workspace(
    s: &Service,
    open: &Opened,
    program: &Program,
    outcome: &script::ScriptOutcome,
) -> Result<ToolResult, Value> {
    let paused = outcome
        .paused
        .as_ref()
        .ok_or_else(|| failure("the run did not pause"))?;
    let lock = s.drawing_lock(&open.drawing).map_err(failure)?;
    let _guard = lock.lock().map_err(|_| failure("Drawing unavailable"))?;
    let folder = dir(s, &open.drawing).map_err(failure)?;
    let _file = crate::persistence::lock_document(&document_path(&folder)).map_err(failure)?;
    let (current, _job, folder, _before) = load(s, &open.drawing).map_err(|e| e.to_mcp())?;
    let earlier = all(&folder)
        .into_iter()
        .find(|parked| parked.workspace == open.workspace);
    let run = earlier.as_ref().map_or_else(
        || script_pause::run_id(&open.drawing),
        |parked| parked.run.clone(),
    );
    let own = leases::changes_between(&open.start, &open.draft.document);
    let mut lease = workspace::read_lease(&folder, &open.workspace).map_err(failure)?;
    let mut record = workspace::read_record(&folder, &open.workspace).map_err(failure)?;
    if let Some(message) = leases::conflict(
        &record.base,
        &current.document,
        own.as_ref(),
        lease.area.rect(),
    ) {
        if let Some(parked) = &earlier {
            discard(&folder, parked);
        }
        return Err(failure(format!(
            "{message} The run did not pause, and its workspace's changes from it were put back."
        )));
    }
    let restore = Restore {
        own: open.record.own.clone(),
        library: open.record.library.clone(),
        memory: open.record.memory.clone(),
        spec: open.record.spec.clone(),
    };
    let clears_library = program.clear.iter().any(|c| c == "library");
    record.library = if clears_library {
        String::new()
    } else {
        program
            .library
            .clone()
            .unwrap_or_else(|| record.library.clone())
    };
    record.own = own;
    record.memory = outcome.memory.clone();
    record.spec = open.draft.spec.clone();
    record.saves += 1;
    let ttl = ttl_of(paused);
    let expires_at = workspace::now() + ttl * 60;
    lease.expires_at = lease.expires_at.max(expires_at);
    workspace::write_json(
        &workspace::record_path(&folder, &open.workspace),
        &record,
        workspace::MAX_RECORD_BYTES,
    )
    .map_err(failure)?;
    workspace::write_json(
        &workspace::lease_path(&folder, &open.workspace),
        &lease,
        workspace::LEASE_LIMIT,
    )
    .map_err(failure)?;
    let parked = Parked {
        run,
        drawing: open.drawing.clone(),
        kind: "workspace".into(),
        workspace: open.workspace.clone(),
        call: paused.call.clone(),
        ask: paused.ask.clone(),
        engine: script_pause::pin_of(outcome.engine),
        created_at: earlier
            .as_ref()
            .map_or_else(workspace::now, |parked| parked.created_at),
        expires_at,
        ttl_minutes: ttl,
        resumes: outcome.resumes,
        active_ms: outcome.active_ms,
        calls: outcome.calls as u64,
        timeout_ms: program.timeout_ms,
        keep: program.keep,
        revision: open.record.base_revision,
        checkpoint: None,
        restore: Some(restore),
    };
    write_parked(&folder, &parked, &paused.state).map_err(failure)?;
    Ok(waiting(&parked, paused.pictures.clone()))
}

/// `script {resume: run, answer}`: continues a waiting run from its line, with the answer as the result of the
/// `crtalo.ask` it waits in. Its state is checked (the build, and whether the drawing changed what it holds), then
/// its program runs on, and the run ends (saved as a normal run's end is) or waits again.
pub(super) fn resume_call(s: &Service, args: &Value, client: &str) -> Result<Value, Value> {
    refuse_program(args)?;
    let run = args
        .get("resume")
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| {
            failure("resume is the paused run's id, as the waiting answer gave it (r_...)")
        })?
        .to_owned();
    let drawing = script_pause::drawing_of_run(&run)
        .ok_or_else(|| failure(unknown_run(&run)))?
        .to_owned();
    let answer = args.get("answer").cloned().unwrap_or(Value::Null);
    let accept = workspace::accept_of(args);
    // Read the run under the drawing's locks: the load sweeps what has expired, so an expired run is not found.
    let (parked, state) = {
        let lock = s.drawing_lock(&drawing).map_err(failure)?;
        let _guard = lock.lock().map_err(|_| failure("Drawing unavailable"))?;
        let folder = dir(s, &drawing).map_err(failure)?;
        let _file = crate::persistence::lock_document(&document_path(&folder)).map_err(failure)?;
        let (_current, job, folder, _before) = load(s, &drawing).map_err(|e| e.to_mcp())?;
        if matches!(job.status.as_str(), "queued" | "running") {
            return Err(failure("The drawing is busy; wait for its job to finish"));
        }
        let parked = read(&folder, &run).map_err(failure)?;
        if workspace::is_running(&parked.workspace) {
            return Err(failure(format!(
                "Run {run} is going on now: wait for it, or cancel it with script {{\"cancel\": \"{run}\"}} once it has paused."
            )));
        }
        // A state is resumed only by the engine that wrote it. The run stays waiting when this call would use the
        // other engine: the caller can run the resume on the engine that paused it, or cancel the run.
        let now = script::effective_engine();
        let wrote = script_pause::engine_of(&parked.engine);
        if wrote != now {
            return Err(failure(format!(
                "Run {run} paused on the {wrote} script engine, and this call would resume it on the {now} engine, which cannot read its saved state. Nothing ran, and the run still waits. Resume it on the {wrote} engine (CRTALO_SCRIPT_ENGINE={}), or cancel it with script {{\"cancel\": \"{run}\"}}.",
                if wrote == "rust" { "rust" } else { "unset" }
            )));
        }
        if parked.engine != script_pause::pin_of(wrote) {
            discard(&folder, &parked);
            return Err(failure(format!(
                "The script engine was updated since run {run} paused, so its saved state cannot be resumed. The paused run was cleaned up: run the script again."
            )));
        }
        let state = read_state(&folder, &run).map_err(failure)?;
        (parked, state)
    };
    let drawing_dir = dir(s, &drawing).map_err(failure)?;
    let (flag, _busy) = workspace::enter(&parked.workspace).map_err(failure)?;
    // The draft as it waits: refused by name when the drawing changed what it changed since the pause.
    let mut open = workspace::open_for_run(s, &drawing, &parked.workspace)?;
    let program = workspace::resumed_program(parked.keep, parked.timeout_ms);
    let key = if parked.kind == "drawing" {
        drawing.clone()
    } else {
        format!("{drawing}:{}", parked.workspace)
    };
    let context = script::Context {
        library: open.record.library.clone(),
        memory: open.record.memory.clone(),
        key,
        keep: parked.keep,
        spec: open.record.spec.clone(),
        pausable: true,
        resume: Some(Resume {
            state,
            call: parked.call.clone(),
            answer,
        }),
        ..script::Context::default()
    };
    let budget = script::Budget {
        timeout_ms: parked.timeout_ms,
        cancel: Some(flag),
    };
    let mut outcome = {
        let mut host = drawing_host(&open.folder, &open.draft.assets);
        host.files = true;
        let mut calls = WithServices::new(&mut host, s, client);
        script::run_budgeted(&mut open.draft, "", &context, &mut calls, &budget, None)
    };
    outcome.active_ms += parked.active_ms;
    outcome.calls += parked.calls as usize;
    outcome.resumes = parked.resumes + 1;
    if outcome.paused.is_some() {
        let answer = if parked.kind == "drawing" {
            park_again_drawing(s, &drawing, &open, &parked, &outcome)?
        } else {
            park_workspace(s, &open, &program, &outcome)?
        };
        return Ok(answer.to_mcp());
    }
    let done = if parked.kind == "drawing" {
        finish_drawing(s, &drawing, &drawing_dir, &open, &parked, &outcome, &accept)?
    } else {
        let mut answer = workspace::finish_run(s, &open, &program, &outcome)?;
        remove_files(&drawing_dir, &parked);
        answer.value["run"] = json!(parked.run);
        answer.value["resumed"] = json!(true);
        answer.value["resumes"] = json!(outcome.resumes);
        answer
    };
    Ok(done.to_mcp())
}

/// A drawing run's later pause: its implicit workspace keeps the new draft and the run waits again.
fn park_again_drawing(
    s: &Service,
    drawing: &str,
    open: &Opened,
    parked: &Parked,
    outcome: &script::ScriptOutcome,
) -> Result<ToolResult, Value> {
    let paused = outcome
        .paused
        .as_ref()
        .ok_or_else(|| failure("the run did not pause"))?;
    let lock = s.drawing_lock(drawing).map_err(failure)?;
    let _guard = lock.lock().map_err(|_| failure("Drawing unavailable"))?;
    let (current, _job, folder, _before) = load(s, drawing).map_err(|e| e.to_mcp())?;
    let own = leases::changes_between(&open.start, &open.draft.document);
    let mut record = workspace::read_record(&folder, &parked.workspace).map_err(failure)?;
    let lease = workspace::read_lease(&folder, &parked.workspace).map_err(failure)?;
    if let Some(message) = leases::conflict(&record.base, &current.document, own.as_ref(), None) {
        return Err(failure(format!(
            "{message} Nothing was saved, and the run stays paused: cancel it, or run the script again."
        )));
    }
    let ttl = ttl_of(paused);
    let expires_at = workspace::now() + ttl * 60;
    record.own = own;
    record.memory = outcome.memory.clone();
    record.spec = open.draft.spec.clone();
    record.saves += 1;
    let mut lease = lease;
    lease.expires_at = expires_at;
    workspace::write_json(
        &workspace::record_path(&folder, &parked.workspace),
        &record,
        workspace::MAX_RECORD_BYTES,
    )
    .map_err(failure)?;
    workspace::write_json(
        &workspace::lease_path(&folder, &parked.workspace),
        &lease,
        workspace::LEASE_LIMIT,
    )
    .map_err(failure)?;
    let next = Parked {
        ask: paused.ask.clone(),
        call: paused.call.clone(),
        engine: script_pause::pin_of(outcome.engine),
        expires_at,
        ttl_minutes: ttl,
        resumes: outcome.resumes,
        active_ms: outcome.active_ms,
        calls: outcome.calls as u64,
        ..parked.clone()
    };
    write_parked(&folder, &next, &paused.state).map_err(failure)?;
    Ok(waiting(&next, paused.pictures.clone()))
}

/// The end of a drawing run that was resumed: the implicit workspace's draft is saved as a normal run's end is, one
/// revision rebased on the drawing as it is now. Refusals change nothing and leave the run waiting.
fn finish_drawing(
    s: &Service,
    drawing: &str,
    drawing_dir: &Path,
    open: &Opened,
    parked: &Parked,
    outcome: &script::ScriptOutcome,
    accept: &[String],
) -> Result<ToolResult, Value> {
    let lock = s.drawing_lock(drawing).map_err(failure)?;
    let _guard = lock.lock().map_err(|_| failure("Drawing unavailable"))?;
    let (current, mut job, folder, before) = load(s, drawing).map_err(|e| e.to_mcp())?;
    if matches!(job.status.as_str(), "queued" | "running") {
        return Err(failure("The drawing is busy; wait for its job to finish"));
    }
    let current_revision = current.revision;
    let saved = script_context(&folder).map_err(failure)?;
    let saves_something = outcome.ok || outcome.kept;
    if saves_something {
        // The drawing's memory, library and session must be what the run paused on: another run's changes stay.
        if parked.checkpoint.as_deref() != Some(checkpoint_of(&saved).as_str()) {
            return Err(failure(
                "The drawing's memory, library or script session changed while this run was paused, so the run cannot be saved over them. Nothing was saved and the run stays paused: cancel it, then run the script again.",
            ));
        }
        let own = leases::changes_between(&open.start, &open.draft.document);
        let record = workspace::read_record(&folder, &parked.workspace).map_err(failure)?;
        if let Some(message) = leases::conflict(&record.base, &current.document, own.as_ref(), None)
        {
            return Err(failure(format!(
                "{message} Nothing was saved, and the run stays paused: cancel it, or run the script again."
            )));
        }
        let mut store = Store::new((*current.document).clone()).map_err(failure)?;
        store.revision = current_revision;
        if let Some(own) = &own {
            let mut patch = own.clone();
            patch.base_revision = current_revision;
            crate::canvas_api::Scope::everything()
                .commit_rebased(&mut store, &open.start, &patch)
                .map_err(|message| {
                    failure(format!(
                        "{message}. Nothing was saved, and the run stays paused."
                    ))
                })?;
        }
        let accepted = accept.iter().any(|name| name == "spec_failed");
        let warnings = workspace::spec_failures(
            &folder,
            &store.document,
            store.revision,
            open.draft.spec.clone(),
        );
        if let Some(warning) = warnings.first()
            && !accepted
        {
            return Err(failure(format!(
                "{} Nothing was saved, and the run stays paused: resume it with accept: [\"spec_failed\"] to keep the failing checklist, or cancel it.",
                warning["say"]
                    .as_str()
                    .unwrap_or("The saved checklist does not pass.")
            )));
        }
        // Only an element, scene, page, library or asset change moves the revision; a checklist or
        // other sidecar change is saved by save_run at the same revision (script_tx.rs `save_sidecars`).
        let content_changed = store.revision != current_revision;
        let mut next = current;
        next.document = Arc::new(store.document);
        next.spec = open.draft.spec.clone();
        next.revision = if content_changed {
            current_revision + 1
        } else {
            current_revision
        };
        let library = Some(record.library.clone());
        let none: Vec<String> = Vec::new();
        let attempt = Attempt {
            id: drawing,
            dir: &folder,
            before: &before,
            saved: &saved,
            library: &library,
            clear: &none,
            revision: current_revision,
        };
        let mut answer = save_run(s, &attempt, &mut job, &mut next, outcome)?;
        remove_files(drawing_dir, parked);
        answer.value["run"] = json!(parked.run);
        answer.value["resumed"] = json!(true);
        answer.value["resumes"] = json!(outcome.resumes);
        answer.value["active_ms"] = json!(outcome.active_ms);
        return Ok(answer);
    }
    // The resumed program failed and kept nothing: the run is over, and nothing is saved.
    remove_files(drawing_dir, parked);
    let mut answer = script::tool_result(outcome, current_revision);
    answer.value["run"] = json!(parked.run);
    answer.value["resumed"] = json!(true);
    answer.value["saved"] = json!(false);
    answer.value["say"] =
        json!("The resumed run failed and kept nothing, so the drawing did not change.");
    Ok(answer)
}

/// `script {cancel: run}`: drops a waiting run. A drawing run's draft goes with its implicit workspace; a workspace
/// run's draft goes back to what it was before the run's current segment.
pub(super) fn cancel(s: &Service, args: &Value) -> Result<Value, Value> {
    let run = args
        .get("cancel")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let drawing = script_pause::drawing_of_run(&run)
        .ok_or_else(|| failure(unknown_run(&run)))?
        .to_owned();
    let lock = s.drawing_lock(&drawing).map_err(failure)?;
    let _guard = lock.lock().map_err(|_| failure("Drawing unavailable"))?;
    let folder = dir(s, &drawing).map_err(failure)?;
    let _file = crate::persistence::lock_document(&document_path(&folder)).map_err(failure)?;
    let parked = read(&folder, &run).map_err(failure)?;
    if workspace::is_running(&parked.workspace) {
        return Err(failure(format!(
            "Run {run} is going on now: it can be cancelled once it has paused again, or cancel its workspace's run with script {{\"cancel\": \"{}\"}}.",
            parked.workspace
        )));
    }
    discard(&folder, &parked);
    Ok(ToolResult::ok(json!({
        "cancelled": true,
        "run": run,
        "id": drawing,
        "kind": parked.kind,
        "say": if parked.kind == "drawing" {
            "The paused run is dropped with its draft: the drawing did not change."
        } else {
            "The paused run is dropped, and its workspace holds what it held before the run's last segment. The drawing did not change."
        },
    }))
    .to_mcp())
}

/// `crtalo.runs.list({id?})`: the waiting runs, of one drawing or of every drawing.
pub(super) fn list(s: &Service, args: &Value) -> Result<Value, String> {
    let folders: Vec<PathBuf> = match args.get("id").and_then(Value::as_str) {
        Some(id) => vec![dir(s, id)?],
        None => {
            let mut folders = Vec::new();
            if let Ok(entries) = std::fs::read_dir(s.root.as_ref()) {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().to_string();
                    if name.len() == 32 && name.bytes().all(|b| b.is_ascii_hexdigit()) {
                        folders.push(entry.path());
                    }
                }
            }
            folders
        }
    };
    let now = workspace::now();
    let mut runs = Vec::new();
    for folder in folders {
        for parked in all(&folder) {
            if parked.expires_at <= now {
                continue;
            }
            runs.push(json!({
                "run": parked.run,
                "id": parked.drawing,
                "kind": parked.kind,
                "workspace": if parked.kind == "workspace" { json!(parked.workspace) } else { Value::Null },
                "question": parked.ask["question"],
                "created_at": parked.created_at,
                "expires_at": parked.expires_at,
                "resumes": parked.resumes,
                "active_ms": parked.active_ms,
            }));
        }
    }
    Ok(json!({
        "runs": runs,
        "count": runs.len(),
        "max_paused_per_drawing": MAX_PAUSED,
        "say": "Each waiting run is held until it is resumed or cancelled, or until its time to live runs out. script {resume: run, answer} continues it; script {cancel: run} drops it.",
    }))
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    /// Changes a waiting run's build pin, as an update of the engine would, for tests.
    pub(crate) fn set_engine(drawing: &Path, run: &str, engine: &str) {
        if let Ok(mut parked) = read(drawing, run) {
            parked.engine = engine.to_owned();
            let _ = write_record(drawing, &parked);
        }
    }

    /// Whether a run's files are still on disk, for tests.
    pub(crate) fn exists(drawing: &Path, run: &str) -> bool {
        record_path(drawing, run).exists()
    }

    /// The saved state of a waiting run, for tests (it is the engine's bytes).
    pub(crate) fn state_of(drawing: &Path, run: &str) -> Option<Vec<u8>> {
        read_state(drawing, run).ok()
    }
}
