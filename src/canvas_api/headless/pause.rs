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
/// The warning a resumed run carries when the drawing's session was saved meanwhile, so the run's own declarations
/// were not kept (the drawing keeps its newer session).
pub(super) const SESSION_KEPT_NEWER: &str = "session_kept_newer";
pub(super) const SESSION_KEPT_NEWER_SAY: &str = "The drawing's script session changed while this run was paused, so the run's own top-level declarations (its functions and variables) were not saved: the drawing keeps its newer session. The session is saved as one state, so the names are not listed.";

/// Adds a warning to an answer's `warnings` list, in the shape the other warnings have.
fn push_warning(answer: &mut ToolResult, code: &str, say: &str) {
    let warning =
        json!({"tool": "session", "warning": {"code": code, "say": say}, "when": "current"});
    match answer.value["warnings"].as_array_mut() {
        Some(list) => list.push(warning),
        None => answer.value["warnings"] = json!([warning]),
    }
}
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
    /// Drawing runs: the drawing's script state when the run began, which its final save merges onto the drawing's
    /// current state (`merged_state`), and the session generation it began at (`Base`).
    #[serde(default)]
    base: Option<Base>,
    /// Workspace runs: the state to return to on cancel or expiry.
    restore: Option<Restore>,
    /// The latest final save that was refused (the run stays waiting): what it was refused for, and when.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_refusal: Option<Refusal>,
    /// `ask` for `crtalo.ask`, `error` for `on_error: "pause"` (records written before this field are asks).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    wait_kind: String,
    /// The error an error pause waits on: `{kind, message, location?}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error: Option<Value>,
    /// The failed tool call of an error pause, when there was one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    failed_call: Option<Value>,
    /// Picture files of the waiting answer, beside this record (their names in the paused folder).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pictures: Vec<String>,
    /// Whether the run was started with `on_error: "pause"`, kept for its resumes.
    #[serde(default)]
    error_pause: bool,
}

/// The waiting kind of a record written before waiting kinds existed.
fn wait_kind(parked: &Parked) -> &str {
    if parked.wait_kind.is_empty() {
        "ask"
    } else {
        &parked.wait_kind
    }
}

/// A refused final save, kept on the waiting run so the person can see why it did not finish.
#[derive(Clone, Serialize, Deserialize)]
struct Refusal {
    /// `conflict` (the drawing changed what the run changed), `library_conflict`, `memory_conflict`,
    /// `checklist_conflict` or `spec_failed` (the checklist does not pass), or `workspace_released` (the person released
    /// the run's workspace lease in the window, so the run cannot resume: cancel it).
    code: String,
    message: String,
    at: u64,
}

/// Refuses a final save: records the refusal on the waiting run (`last_refusal`) and answers with its code, its
/// message and how to proceed. Nothing was saved, and the run stays waiting.
fn refused(folder: &Path, parked: &Parked, code: &str, message: String) -> Value {
    let refusal = Refusal {
        code: code.to_owned(),
        message: message.clone(),
        at: workspace::now(),
    };
    if let Ok(mut record) = read(folder, &parked.run) {
        record.last_refusal = Some(refusal.clone());
        let _ = write_record(folder, &record);
    }
    let say = if code == "spec_failed" {
        format!(
            "Nothing was saved, and run {} still waits. Resume it with accept: [\"spec_failed\"] to keep the failing checklist, or cancel it with script {{\"cancel\": \"{}\"}}.",
            parked.run, parked.run
        )
    } else {
        format!(
            "Nothing was saved, and run {} still waits. Cancel it with script {{\"cancel\": \"{}\"}}, then run the script again on the drawing as it is now.",
            parked.run, parked.run
        )
    };
    let mut answer = ToolResult::error(message);
    answer.value["code"] = json!(code);
    answer.value["run"] = json!(parked.run);
    answer.value["id"] = json!(parked.drawing);
    answer.value["saved"] = json!(false);
    answer.value["last_refusal"] = json!(refusal);
    answer.value["say"] = json!(say);
    answer.to_mcp()
}

/// The refusal for a waiting run whose workspace lease the person released in the window: nothing runs or saves,
/// the run stays waiting, and the refusal is recorded on it (`last_refusal`), so `crtalo.runs.list` says why. None
/// when the lease is still held.
fn released_refusal(folder: &Path, parked: &Parked) -> Option<Value> {
    let lease = workspace::read_lease(folder, &parked.workspace).ok()?;
    if !lease.released {
        return None;
    }
    Some(refused(
        folder,
        parked,
        "workspace_released",
        format!(
            "{} Nothing ran.",
            workspace::released_message(&parked.workspace)
        ),
    ))
}

/// A drawing run's script state when it began: the library, memory and checklist its final save merges onto, and the
/// sidecar generation its session was at. A later run that changed the session moves the generation, so the final
/// save sees it without comparing session bytes (every run re-saves its session, so the bytes always change).
#[derive(Clone, Serialize, Deserialize)]
struct Base {
    library: String,
    memory: Map<String, Value>,
    spec: Option<Value>,
    generation: u64,
}

/// The script state a drawing run began from.
fn base_of(drawing: &Path, saved: &script::Context) -> Result<Base, String> {
    Ok(Base {
        library: saved.library.clone(),
        memory: saved.memory.clone(),
        spec: saved.spec.clone(),
        generation: super::script_tx::read_generation(drawing)?,
    })
}

/// The script state a resumed drawing run saves, merged onto the drawing's current state.
struct Merged {
    library: String,
    memory: Map<String, Value>,
    spec: Option<Value>,
}

/// One value both sides may have changed: the run's value when only the run changed it, the drawing's when only the
/// drawing did (or both made the same change), and None when they changed it differently.
fn take_changed<T: PartialEq + Clone>(base: &T, run: &T, current: &T) -> Option<T> {
    if run == base {
        Some(current.clone())
    } else if current == base || current == run {
        Some(run.clone())
    } else {
        None
    }
}

/// Memory merged key by key: a key only the run changed takes the run's value (or is removed), and a key both
/// changed differently is a conflict, named.
fn merge_memory(
    base: &Map<String, Value>,
    run: &Map<String, Value>,
    current: &Map<String, Value>,
) -> Result<Map<String, Value>, Vec<String>> {
    let mut merged = current.clone();
    let mut conflicts = Vec::new();
    let keys: std::collections::BTreeSet<&String> = base.keys().chain(run.keys()).collect();
    for key in keys {
        let (before, after, now) = (base.get(key), run.get(key), current.get(key));
        if before == after {
            continue;
        }
        if now != before && now != after {
            conflicts.push(key.clone());
            continue;
        }
        match after {
            Some(value) => merged.insert(key.clone(), value.clone()),
            None => merged.remove(key),
        };
    }
    if conflicts.is_empty() {
        Ok(merged)
    } else {
        Err(conflicts)
    }
}

/// The script state a resumed drawing run's final save writes: its library, memory and checklist, merged onto the
/// drawing's current state (see `take_changed`, `merge_memory`). A conflict is named, and nothing is saved.
fn merged_state(
    run: &str,
    base: &Base,
    current: &script::Context,
    library: &str,
    memory: &Map<String, Value>,
    spec: &Option<Value>,
) -> Result<Merged, (&'static str, String)> {
    let leave = format!(
        "Nothing was saved, and run {run} stays paused: cancel it with script {{\"cancel\": \"{run}\"}}, then run the script again."
    );
    let library = take_changed(&base.library, &library.to_owned(), &current.library).ok_or_else(|| {
        (
            "library_conflict",
            format!("The drawing's script library changed while this run was paused, and the run changed it too. {leave}"),
        )
    })?;
    let memory = merge_memory(&base.memory, memory, &current.memory).map_err(|keys| {
        (
            "memory_conflict",
            format!(
                "The drawing's memory changed these keys while this run was paused, and the run changed them too: {}. {leave}",
                keys.join(", ")
            ),
        )
    })?;
    let spec = take_changed(&base.spec, spec, &current.spec).ok_or_else(|| {
        (
            "checklist_conflict",
            format!("The drawing's checklist changed while this run was paused, and the run changed it too. {leave}"),
        )
    })?;
    Ok(Merged {
        library,
        memory,
        spec,
    })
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
    pub(super) error_pause: bool,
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
    for name in &parked.pictures {
        let _ = std::fs::remove_file(folder_of(drawing).join(name));
    }
    let _ = std::fs::remove_file(record_path(drawing, &parked.run));
    let _ = std::fs::remove_file(state_path(drawing, &parked.run));
}

/// Writes the waiting answer's pictures beside the paused record, returning their names.
fn save_pictures(drawing: &Path, run: &str, pictures: &[Picture]) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    for (i, picture) in pictures.iter().enumerate() {
        if picture.mime != "image/png" || picture.bytes.len() > 4_000_000 {
            continue;
        }
        let name = format!("{run}.picture-{i}.png");
        crate::persistence::atomic_write(&folder_of(drawing).join(&name), &picture.bytes)?;
        names.push(name);
    }
    Ok(names)
}

/// Reads the pictures a paused run saved beside its record.
fn read_pictures(drawing: &Path, parked: &Parked) -> Vec<Picture> {
    parked
        .pictures
        .iter()
        .filter_map(|name| {
            let bytes =
                crate::persistence::read_regular_bounded(&folder_of(drawing).join(name), 4_000_000)
                    .ok()
                    .flatten()?;
            Some(Picture {
                mime: "image/png",
                bytes,
            })
        })
        .collect()
}

/// The crop pictures of a waiting run, for `wait` on a paused background job.
pub(super) fn job_pictures(drawing: &Path, run: &str) -> Vec<Picture> {
    read(drawing, run)
        .map(|parked| read_pictures(drawing, &parked))
        .unwrap_or_default()
}

/// Drops every paused run that holds a workspace's draft (a discard of that workspace).
pub(super) fn discard_runs_in(drawing: &Path, workspace: &str) {
    for parked in all(drawing) {
        if parked.workspace == workspace {
            discard(drawing, &parked);
        }
    }
}

/// At service start: drops the paused runs whose saved state another build of the engine wrote (the build pin no
/// longer matches), since they cannot resume. Returns the runs it removed, for the service log.
pub(super) fn sweep_builds(drawing: &Path) -> Vec<String> {
    let mut removed = Vec::new();
    for parked in all(drawing) {
        let current = script_pause::pin_of(script_pause::engine_of(&parked.engine));
        if parked.engine != current && !workspace::is_running(&parked.workspace) {
            discard(drawing, &parked);
            removed.push(parked.run);
        }
    }
    removed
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
    let wait_kind = wait_kind(parked);
    let mut value = if wait_kind == "error" {
        let error = parked.error.clone().unwrap_or_else(|| json!({}));
        let message = error["message"].as_str().unwrap_or("the script failed");
        let mut value = json!({
            "status": "waiting",
            "kind": "error",
            "run": parked.run,
            "id": parked.drawing,
            "error": error,
            "failed_call": parked.failed_call,
            "revision": parked.revision,
            "expires_at": parked.expires_at,
            "ttl_minutes": parked.ttl_minutes,
            "resumes": parked.resumes,
            "active_ms": parked.active_ms,
            "saved": false,
            "say": format!(
                "The run waited at an uncaught error, and nothing is saved: its draft is held uncommitted. {message} Send script {{\"resume\": \"{}\", \"answer\": {{\"retry\": true}}}} to run the failed statement again, or {{\"skip\": true}} to continue past it with undefined; script {{\"cancel\": \"{}\"}} discards it. It expires after {} minutes without a resume.",
                parked.run, parked.run, parked.ttl_minutes
            ),
        });
        if let Some(failed) = &parked.failed_call {
            value["failed_call"] = failed.clone();
        }
        value
    } else {
        json!({
            "status": "waiting",
            "kind": "ask",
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
        })
    };
    if parked.kind == "workspace" {
        value["workspace"] = json!(parked.workspace);
    }
    if let Some(refusal) = &parked.last_refusal {
        value["last_refusal"] = json!(refusal);
        value["say"] = json!(format!(
            "{} The last final save was refused ({}): {}",
            value["say"].as_str().unwrap_or_default(),
            refusal.code,
            refusal.message
        ));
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
        looks: pause.draft.looks,
        strokes_since_look: pause.draft.strokes_since_look,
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
        released: false,
    };
    let pictures = save_pictures(drawing, &run, &paused.pictures).map_err(failure)?;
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
        base: Some(base_of(drawing, pause.saved).map_err(failure)?),
        restore: None,
        last_refusal: None,
        wait_kind: paused.kind.clone(),
        error: paused.error.clone(),
        failed_call: paused.failed_call.clone(),
        pictures,
        error_pause: pause.error_pause || paused.error_pause,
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

fn ttl_of(paused: &Paused) -> u64 {
    if paused.kind == "error" {
        return script_pause::DEFAULT_TTL_MINUTES;
    }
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
    record.looks = open.draft.looks;
    record.strokes_since_look = open.draft.strokes_since_look;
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
    if let Some(old) = &earlier {
        for name in &old.pictures {
            let _ = std::fs::remove_file(folder_of(&folder).join(name));
        }
    }
    let pictures = save_pictures(&folder, &run, &paused.pictures).map_err(failure)?;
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
        base: None,
        restore: Some(restore),
        last_refusal: None,
        wait_kind: paused.kind.clone(),
        error: paused.error.clone(),
        failed_call: paused.failed_call.clone(),
        pictures,
        error_pause: program.error_pause || paused.error_pause,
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
        if let Some(refusal) = released_refusal(&folder, &parked) {
            return Err(refusal);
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
        if wait_kind(&parked) == "error" {
            let retry = parked_action(&answer, "retry");
            let skip = parked_action(&answer, "skip");
            if !retry && !skip {
                return Err(failure(format!(
                    "Run {run} waits at an error. Resume it with answer {{\"retry\": true}} to run the failed statement again, or {{\"skip\": true}} to continue past it with undefined."
                )));
            }
        }
        let state = read_state(&folder, &run).map_err(failure)?;
        (parked, state)
    };
    let drawing_dir = dir(s, &drawing).map_err(failure)?;
    let (flag, _busy) = workspace::enter(&parked.workspace).map_err(failure)?;
    // The draft as it waits: refused by name when the drawing changed what it changed since the pause.
    let mut open = workspace::open_for_run(s, &drawing, &parked.workspace)?;
    let error_pause = parked.error_pause || wait_kind(&parked) == "error";
    let program = workspace::resumed_program(parked.keep, parked.timeout_ms, error_pause);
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
        error_pause,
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
        let mut calls = WithServices::for_drawing(&mut host, s, client, &drawing);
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
        // The person may have released the lease while the program ran: nothing is saved then, and the run waits.
        if let Some(refusal) = released_refusal(&drawing_dir, &parked) {
            return Err(refusal);
        }
        let mut answer = workspace::finish_run(s, &open, &program, &outcome)?;
        remove_files(&drawing_dir, &parked);
        answer.value["run"] = json!(parked.run);
        answer.value["resumed"] = json!(true);
        answer.value["resumes"] = json!(outcome.resumes);
        answer
    };
    Ok(done.to_mcp())
}

/// Whether a resume answer asks for `retry` or `skip` (a boolean flag, true).
fn parked_action(answer: &Value, name: &str) -> bool {
    answer.get(name).and_then(Value::as_bool) == Some(true)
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
    record.looks = open.draft.looks;
    record.strokes_since_look = open.draft.strokes_since_look;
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
    for name in &parked.pictures {
        let _ = std::fs::remove_file(folder_of(&folder).join(name));
    }
    let pictures = save_pictures(&folder, &parked.run, &paused.pictures).map_err(failure)?;
    let next = Parked {
        ask: paused.ask.clone(),
        call: paused.call.clone(),
        engine: script_pause::pin_of(outcome.engine),
        expires_at,
        ttl_minutes: ttl,
        resumes: outcome.resumes,
        active_ms: outcome.active_ms,
        calls: outcome.calls as u64,
        wait_kind: paused.kind.clone(),
        error: paused.error.clone(),
        failed_call: paused.failed_call.clone(),
        pictures,
        error_pause: paused.error_pause,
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
        let base = parked.base.as_ref().ok_or_else(|| {
            failure("The paused run has no script state to save over: cancel it, then run the script again.")
        })?;
        let own = leases::changes_between(&open.start, &open.draft.document);
        let record = workspace::read_record(&folder, &parked.workspace).map_err(failure)?;
        if let Some(message) = leases::conflict(&record.base, &current.document, own.as_ref(), None)
        {
            return Err(refused(
                drawing_dir,
                parked,
                "conflict",
                format!(
                    "{message} Nothing was saved, and the run stays paused: cancel it, or run the script again."
                ),
            ));
        }
        // The script state: what the run changed is merged onto the drawing's current library, memory and checklist.
        // A conflict is refused by name, and nothing is saved (merged_state).
        let merged = merged_state(
            &parked.run,
            base,
            &saved,
            &record.library,
            &outcome.memory,
            &open.draft.spec,
        )
        .map_err(|(code, message)| refused(drawing_dir, parked, code, message))?;
        let mut store = Store::new((*current.document).clone()).map_err(failure)?;
        store.revision = current_revision;
        if let Some(own) = &own {
            let mut patch = own.clone();
            patch.base_revision = current_revision;
            crate::canvas_api::Scope::everything()
                .commit_rebased(&mut store, &open.start, &patch)
                .map_err(|message| {
                    refused(
                        drawing_dir,
                        parked,
                        "conflict",
                        format!("{message}. Nothing was saved, and the run stays paused."),
                    )
                })?;
        }
        let accepted = accept.iter().any(|name| name == "spec_failed");
        let warnings = workspace::spec_failures(
            &folder,
            &store.document,
            store.revision,
            merged.spec.clone(),
        );
        if let Some(warning) = warnings.first()
            && !accepted
        {
            return Err(refused(
                drawing_dir,
                parked,
                "spec_failed",
                format!(
                    "{} Nothing was saved, and the run stays paused: resume it with accept: [\"spec_failed\"] to keep the failing checklist, or cancel it.",
                    warning["say"]
                        .as_str()
                        .unwrap_or("The saved checklist does not pass.")
                ),
            ));
        }
        // Only an element, scene, page, library or asset change moves the revision; a checklist or
        // other sidecar change is saved by save_run at the same revision (script_tx.rs `save_sidecars`).
        let content_changed = store.revision != current_revision;
        let mut next = current;
        next.document = Arc::new(store.document);
        next.spec = merged.spec.clone();
        next.revision = if content_changed {
            current_revision + 1
        } else {
            current_revision
        };
        // The session: when the drawing's session was saved by another run meanwhile (its generation moved), the
        // drawing keeps that newer session and this run's declarations are not saved (`session_kept_newer`).
        let session_changed =
            super::script_tx::read_generation(&folder).map_err(failure)? != base.generation;
        let mut to_save = outcome.clone();
        to_save.memory = merged.memory.clone();
        let dropped = session_changed && outcome.session.is_some();
        if session_changed {
            to_save.session = saved.session.clone();
        }
        let library = Some(merged.library.clone());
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
        let mut answer = save_run(s, &attempt, &mut job, &mut next, &to_save)?;
        if dropped {
            push_warning(&mut answer, SESSION_KEPT_NEWER, SESSION_KEPT_NEWER_SAY);
        }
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
                "engine": script_pause::engine_of(&parked.engine),
                "kind": parked.kind,
                "wait_kind": wait_kind(&parked),
                "workspace": if parked.kind == "workspace" { json!(parked.workspace) } else { Value::Null },
                "question": parked.ask["question"],
                "error": parked.error,
                "created_at": parked.created_at,
                "expires_at": parked.expires_at,
                "resumes": parked.resumes,
                "active_ms": parked.active_ms,
                "last_refusal": parked.last_refusal,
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

    /// Gives a waiting run one picture file, as rendered crops would, and records it on the paused run.
    pub(crate) fn give_picture(drawing: &Path, run: &str, bytes: Vec<u8>) {
        if let Ok(mut parked) = read(drawing, run) {
            let pictures = vec![Picture {
                mime: "image/png",
                bytes,
            }];
            if let Ok(names) = save_pictures(drawing, run, &pictures) {
                for old in &parked.pictures {
                    let _ = std::fs::remove_file(folder_of(drawing).join(old));
                }
                parked.pictures = names;
                let _ = write_record(drawing, &parked);
            }
        }
    }
}
