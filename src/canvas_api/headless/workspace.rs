//! Workspaces (docs/next/script-workspaces.md section 3): an uncommitted copy of a slice of a headless
//! drawing that scripts build up over many calls, and that one commit applies as one revision.
//!
//! A workspace is two files beside its drawing, in `<drawing>/workspaces/`:
//! - `<ws>.lease.json`: its area, lock, TTL and whether a background run holds it (small; read on every
//!   call, and what the other workspaces and direct runs check);
//! - `<ws>.json`: its record: the drawing as it was when the workspace began (`base`), the workspace's own
//!   changes (`own`, a patch measured from the drawing at the workspace's last save), and its script
//!   library, memory, session and checklist.
//!
//! A workspace's drawing is the drawing on disk with `own` applied on top, rebuilt at the start of every
//! run, so reads see the whole drawing. The drawing file itself changes only at commit, which applies
//! `own` through the same rebased path live runs use (`Scope::commit_rebased`), after the checklist passes.
//! Leases (leases.rs) keep other locked workspaces and direct runs out of the area while it is open.
//!
//! Ids are `<drawing id>-<12 hex>`, so `commit(ws)` finds the drawing from the id alone.
use super::super::Service;
use super::dispatch::split_id;
use super::leases::{self, Lease, StoredArea};
use super::persistence::{
    claim_for_writing, commit, dir, document_path, drawing_host, failure, load,
};
use super::preview;
use super::script_jobs;
use super::script_tx::{
    SCRIPT_JOURNAL, ScriptCheckpoint, ScriptJournal, recover_script_journal, save_sidecars,
    script_context,
};
use super::service_calls::WithServices;
use crate::canvas_api::geometry::element_bounds;
use crate::canvas_api::live::ClaimView;
use crate::canvas_api::{
    Draft, Edit, Mode, Profile, Scope, ToolResult, script, script_limits, script_ts,
};
use crate::claims::{self, Rect};
use crate::scene::{Document, Patch, Store, apply_patch};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

/// Open workspaces one drawing may hold at once.
pub(super) const MAX_OPEN: usize = 8;
/// A workspace's default time to live, and the longest a caller may ask for (24 hours).
const DEFAULT_TTL_MINUTES: u64 = 30;
const MAX_TTL_MINUTES: u64 = 24 * 60;
/// The most one workspace's record may hold: its base drawing, its changes, its session and memory.
pub(super) const MAX_RECORD_BYTES: u64 = 64 << 20;
/// A lease is a few hundred bytes; this is a ceiling, not an expectation.
pub(super) const LEASE_LIMIT: u64 = 1 << 20;
/// A drawing whose JSON is bigger than this cannot be the base of a workspace.
const MAX_BASE_BYTES: usize = 48 << 20;
/// The folder beside a drawing's record that holds its workspaces.
const FOLDER: &str = "workspaces";

/// Whether text is a workspace id (as `script {cancel}` and `crtalo.workspace.*` take them).
pub(super) fn is_workspace(text: &str) -> bool {
    drawing_of(text).is_some()
}

/// The drawing a workspace id belongs to, when the id has the form the service gives.
pub(super) fn drawing_of(workspace: &str) -> Option<&str> {
    let (drawing, rest) = workspace.split_at_checked(32)?;
    let hex = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_hexdigit());
    let tail = rest.strip_prefix('-')?;
    (hex(drawing) && tail.len() == 12 && hex(tail)).then_some(drawing)
}

pub(super) fn new_id(drawing: &str) -> String {
    format!(
        "{drawing}-{}",
        &uuid::Uuid::new_v4().simple().to_string()[..12]
    )
}

fn unknown(workspace: &str) -> String {
    format!(
        "No open workspace {workspace} on this drawing: it expired, was committed or was discarded. Begin a new one."
    )
}

/// Unix seconds. Tests move it with `testing::set_clock`, so expiry can be shown without waiting.
pub(super) fn now() -> u64 {
    #[cfg(test)]
    {
        if let Some(at) = testing::clock() {
            return at;
        }
    }
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The workspaces with a run in progress, interactive or background, each with its cancel flag. A
/// workspace listed here is busy: its commit and discard refuse, and a second run on it waits for none.
static RUNNING: OnceLock<Mutex<HashMap<String, Arc<AtomicBool>>>> = OnceLock::new();

fn running() -> MutexGuard<'static, HashMap<String, Arc<AtomicBool>>> {
    RUNNING
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Keeps a workspace busy until dropped.
pub(super) struct Busy(String);

impl Drop for Busy {
    fn drop(&mut self) {
        running().remove(&self.0);
    }
}

pub(super) fn enter(workspace: &str) -> Result<(Arc<AtomicBool>, Busy), String> {
    let mut map = running();
    if map.contains_key(workspace) {
        return Err(busy_message(workspace));
    }
    let flag = Arc::new(AtomicBool::new(false));
    map.insert(workspace.to_owned(), flag.clone());
    Ok((flag, Busy(workspace.to_owned())))
}

pub(super) fn is_running(workspace: &str) -> bool {
    running().contains_key(workspace)
}

fn busy_message(workspace: &str) -> String {
    format!(
        "workspace {workspace} is busy: a script is running in it. Wait for it (crtalo.workspace.status shows it), or cancel it with script {{\"cancel\": \"{workspace}\"}}."
    )
}

/// The record a workspace keeps beside its lease.
#[derive(Serialize, Deserialize)]
pub(super) struct Record {
    pub(super) base_revision: u64,
    /// The drawing as the workspace began.
    pub(super) base: Document,
    /// The workspace's own changes, as a patch measured from the drawing at its last save. For every
    /// element it touches, that is the drawing's version at begin (the conflict check proves it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) own: Option<Patch>,
    /// The workspace's library source, memory, session and checklist. They start as copies of the
    /// drawing's and never flow back to it: they end with the workspace.
    pub(super) library: String,
    pub(super) memory: Map<String, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) spec: Option<Value>,
    /// The draft's look counters when it was last saved here, so a run resumed after a pause still knows the
    /// ask crops showed the drawing (no stale no_look warning).
    #[serde(default)]
    pub(super) looks: u32,
    #[serde(default)]
    pub(super) strokes_since_look: u32,
    pub(super) saves: u64,
    /// The background run's record, when one was started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) job: Option<JobRecord>,
}

/// A background run's state and, once it ends, its answer.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct JobRecord {
    pub(super) status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) result: Option<Value>,
}

impl JobRecord {
    fn running() -> Self {
        Self {
            status: "running".into(),
            error: None,
            result: None,
        }
    }
}

/// What the workspace is told once the person has released its lease in the window: the area is no longer its.
/// Its own work stays in the workspace, which can still be discarded.
pub(super) fn released_message(workspace: &str) -> String {
    format!(
        "The person released this lease in the window: workspace {workspace} no longer holds its area. Discard it (crtalo.workspace.discard) and begin again if you still need that area."
    )
}

fn folder_of(folder: &Path) -> PathBuf {
    folder.join(FOLDER)
}

pub(super) fn lease_path(folder: &Path, workspace: &str) -> PathBuf {
    folder_of(folder).join(format!("{workspace}.lease.json"))
}

pub(super) fn record_path(folder: &Path, workspace: &str) -> PathBuf {
    folder_of(folder).join(format!("{workspace}.json"))
}

pub(super) fn write_json(path: &Path, value: &impl Serialize, limit: u64) -> Result<(), String> {
    let bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > limit {
        return Err(format!(
            "The workspace would hold {} MiB, more than the {} MiB a workspace may hold: commit it, or split the work into smaller workspaces.",
            bytes.len() >> 20,
            limit >> 20
        ));
    }
    crate::persistence::atomic_write(path, &bytes)
}

pub(super) fn read_lease(folder: &Path, workspace: &str) -> Result<Lease, String> {
    let bytes =
        crate::persistence::read_regular_bounded(&lease_path(folder, workspace), LEASE_LIMIT)?
            .ok_or_else(|| unknown(workspace))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("The workspace's lease is unreadable: {e}"))
}

pub(super) fn read_record(folder: &Path, workspace: &str) -> Result<Record, String> {
    let bytes = crate::persistence::read_regular_bounded(
        &record_path(folder, workspace),
        MAX_RECORD_BYTES,
    )?
    .ok_or_else(|| unknown(workspace))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("The workspace's record is unreadable: {e}"))
}

pub(super) fn remove_files(folder: &Path, workspace: &str) {
    // The lease goes first: once it is gone nothing holds the area.
    let _ = std::fs::remove_file(lease_path(folder, workspace));
    let _ = std::fs::remove_file(record_path(folder, workspace));
}

/// Every lease in a drawing's folder, by workspace id.
pub(super) fn list_leases(folder: &Path) -> Vec<Lease> {
    let Ok(entries) = std::fs::read_dir(folder_of(folder)) else {
        return Vec::new();
    };
    let mut leases: Vec<Lease> = entries
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".lease.json"))
        .filter_map(|entry| {
            let bytes =
                crate::persistence::read_regular_bounded(&entry.path(), LEASE_LIMIT).ok()??;
            serde_json::from_slice::<Lease>(&bytes).ok()
        })
        .collect();
    leases.sort_by(|a, b| a.workspace.cmp(&b.workspace));
    leases
}

/// Clears what has expired, and what a restart left running. An expired workspace that no run holds is
/// removed with its record; a background run the service lost is marked failed, and its lease released.
fn sweep(folder: &Path, now: u64) {
    super::pause::sweep(folder, now);
    for lease in list_leases(folder) {
        // A workspace that holds a paused run lives as long as the run does (pause.rs sweeps the run).
        if is_running(&lease.workspace) || super::pause::run_in(folder, &lease.workspace).is_some()
        {
            continue;
        }
        if lease.running {
            fail_lost_run(folder, &lease.workspace);
        }
        if lease.expires_at <= now {
            remove_files(folder, &lease.workspace);
        }
    }
}

fn fail_lost_run(folder: &Path, workspace: &str) {
    let (Ok(mut record), Ok(mut lease)) = (
        read_record(folder, workspace),
        read_lease(folder, workspace),
    ) else {
        return;
    };
    record.job = Some(JobRecord {
        status: "failed".into(),
        error: Some(
            "The service stopped while this background run went on, so nothing from it was saved. Run it again."
                .into(),
        ),
        result: None,
    });
    lease.running = false;
    let _ = write_json(&record_path(folder, workspace), &record, MAX_RECORD_BYTES);
    let _ = write_json(&lease_path(folder, workspace), &lease, LEASE_LIMIT);
}

/// Called whenever a drawing is loaded (under its lock): sweeps its workspaces and shows the locked ones
/// in `get_state` as other claims, so a reader sees what it may not touch.
pub(super) fn attach(folder: &Path, draft: &mut Draft) {
    sweep(folder, now());
    let others: Vec<_> = list_leases(folder)
        .iter()
        .filter(|lease| lease.holds())
        .map(Lease::claim_info)
        .collect();
    draft.claims = (!others.is_empty()).then_some(ClaimView {
        claim: None,
        others,
    });
}

/// At service start: sweeps every drawing, so a background run the restart lost is marked failed and
/// expired workspaces are gone before anyone asks.
pub(crate) fn sweep_all(root: &Path) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.len() == 32 && name.bytes().all(|b| b.is_ascii_hexdigit()) {
            let folder = entry.path();
            sweep(&folder, now());
            // A paused run saved by another build of the engine cannot resume: it goes now, and the log says so.
            for run in super::pause::sweep_builds(&folder) {
                eprintln!(
                    "Crtalo service: removed paused run {run}: the script engine was updated since it paused, so its saved state cannot be resumed."
                );
            }
        }
    }
}

/// Whether a drawing change saved outside any workspace is refused: it changes a leased area, or a shared
/// definition while one is leased. `folder` is the drawing's folder; the answer is the refusal message.
pub(super) fn direct_refusal(folder: &Path, before: &Document, after: &Document) -> Option<String> {
    let leases = list_leases(folder);
    if leases.iter().all(|lease| !lease.holds()) {
        return None;
    }
    leases::direct_refusal(before, after, &leases)
}

/// The scope a workspace's runs may change, over the drawing as it is now: the whole drawing for a whole
/// workspace; a region, or a scene's rectangle, for those; and for a selection the padded box, limited to
/// the elements the selection owns.
pub(super) fn scope_of(area: &StoredArea, document: &Document) -> Scope {
    match area {
        StoredArea::Whole => Scope::everything(),
        StoredArea::Region { rect } | StoredArea::Scene { rect, .. } => {
            Scope::everything().within(Some(*rect))
        }
        StoredArea::Elements { rect, .. } => Scope {
            add: true,
            edit: Edit::Only(claims::owned_ids(document, &area.area())),
            region: Some(*rect),
        },
    }
}

/// `[x, y, width, height]` of an area, for answers; null for the whole drawing.
fn region_value(area: &StoredArea) -> Value {
    match area.rect() {
        None => Value::Null,
        Some([l, t, r, b]) => json!([l, t, r - l, b - t]),
    }
}

/// The arguments of one `script` call on a workspace, read and checked.
#[derive(Clone)]
pub(super) struct Program {
    pub(super) code: String,
    pub(super) library: Option<String>,
    pub(super) clear: Vec<String>,
    pub(super) reset: bool,
    pub(super) keep: bool,
    pub(super) error_pause: bool,
    pub(super) timeout_ms: u64,
}

fn program_of(rest: &Value, timeout_ms: u64) -> Result<Program, Value> {
    let code = match rest.get("code") {
        Some(Value::String(code)) => code.clone(),
        None | Some(Value::Null) => String::new(),
        Some(_) => return Err(failure("code must be a string of JavaScript")),
    };
    let library = match rest.get("library") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) if text.chars().count() <= script::MAX_LIBRARY => {
            Some(text.clone())
        }
        Some(Value::String(_)) => {
            return Err(failure(format!(
                "library is longer than {} characters",
                script::MAX_LIBRARY
            )));
        }
        Some(_) => return Err(failure("library must be a string of JavaScript")),
    };
    let mut clear: Vec<String> = Vec::new();
    match rest.get("clear") {
        None | Some(Value::Null) => {}
        Some(Value::Array(items)) => {
            for item in items {
                match item.as_str() {
                    Some(name @ ("memory" | "library" | "declarations")) => {
                        if !clear.iter().any(|held| held == name) {
                            clear.push(name.to_owned());
                        }
                    }
                    Some(other) => {
                        return Err(failure(format!(
                            "clear: \"{other}\" is not one of memory, library, declarations"
                        )));
                    }
                    None => return Err(failure("clear must be a list of strings")),
                }
            }
        }
        Some(_) => return Err(failure("clear must be a list such as [\"memory\"]")),
    }
    if code.is_empty() && library.is_none() && clear.is_empty() {
        return Err(failure(
            "code is required: the JavaScript program to run, as a string",
        ));
    }
    if code.chars().count() > script::MAX_SOURCE {
        return Err(failure(format!(
            "code is longer than {} characters",
            script::MAX_SOURCE
        )));
    }
    let clears_library = clear.iter().any(|c| c == "library");
    if clears_library && library.as_deref().is_some_and(|text| !text.is_empty()) {
        return Err(failure(
            "library and clear: [\"library\"] conflict: give one or the other",
        ));
    }
    let mut error_pause = false;
    let keep = match rest.get("on_error") {
        None | Some(Value::Null) => true,
        Some(Value::String(mode)) if mode == "keep" => true,
        Some(Value::String(mode)) if mode == "rollback" => false,
        Some(Value::String(mode)) if mode == "pause" => {
            error_pause = true;
            true
        }
        Some(_) => return Err(failure("on_error must be keep, rollback or pause")),
    };
    let reset = match rest.get("reset") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(on)) => *on,
        Some(_) => return Err(failure("reset must be true or false")),
    };
    Ok(Program {
        code,
        library,
        clear,
        reset,
        keep,
        error_pause,
        timeout_ms,
    })
}

/// A workspace as one run starts from it.
pub(super) struct Opened {
    pub(super) workspace: String,
    pub(super) drawing: String,
    pub(super) folder: PathBuf,
    pub(super) record: Record,
    /// The drawing as it was when the run began: the run's own changes are measured from it.
    pub(super) start: Arc<Document>,
    /// The workspace as the run began: `start` with the workspace's changes on top.
    pub(super) view: Arc<Document>,
    pub(super) draft: Draft,
}

/// Reads a workspace for a run: the drawing as it is now, with the workspace's changes on top, and the
/// workspace's record. The drawing lock is held only for the read.
pub(super) fn open_for_run(s: &Service, drawing: &str, workspace: &str) -> Result<Opened, Value> {
    let lock = s.drawing_lock(drawing).map_err(failure)?;
    let _guard = lock.lock().map_err(|_| failure("Drawing unavailable"))?;
    let folder = dir(s, drawing).map_err(failure)?;
    let _file = crate::persistence::lock_document(&document_path(&folder)).map_err(failure)?;
    if s.live
        .lock()
        .map_err(|_| failure("Live canvas unavailable"))?
        .contains_key(drawing)
    {
        return Err(failure(
            "A workspace works on a headless drawing, and this one is open in a window. Close the window, then run the workspace again.",
        ));
    }
    let (mut current, _job, folder, _before) = load(s, drawing).map_err(|e| e.to_mcp())?;
    // A drawing job (drawing-wide, T3) may be running: reads and workspace runs go on from the last saved revision;
    // a save of the drawing by that job is checked against the leases when it lands.
    let lease = read_lease(&folder, workspace).map_err(failure)?;
    if lease.released {
        return Err(failure(format!(
            "{} The workspace was not run, and nothing changed.",
            released_message(workspace)
        )));
    }
    let record = read_record(&folder, workspace).map_err(failure)?;
    if let Some(message) = leases::conflict(
        &record.base,
        &current.document,
        record.own.as_ref(),
        lease.area.rect(),
    ) {
        return Err(failure(format!(
            "{message} The workspace was not run, and nothing changed."
        )));
    }
    let view = match &record.own {
        Some(own) => apply_patch(&current.document, own, &[], false).map_err(failure)?,
        None => (*current.document).clone(),
    };
    let start = current.document.clone();
    let view = Arc::new(view);
    current.document = view.clone();
    current.base = view.clone();
    current.scope = scope_of(&lease.area, &view);
    current.spec = record.spec.clone();
    current.looks = record.looks;
    current.strokes_since_look = record.strokes_since_look;
    current.claims = None;
    Ok(Opened {
        workspace: workspace.to_owned(),
        drawing: drawing.to_owned(),
        folder,
        record,
        start,
        view,
        draft: current,
    })
}

/// The run context: the workspace's own library, memory and session, under a key of their own, so the
/// drawing's session never sees what a workspace declares.
pub(super) fn context_for(open: &Opened, program: &Program) -> script::Context {
    let clears_library = program.clear.iter().any(|c| c == "library");
    script::Context {
        library: program
            .library
            .clone()
            .unwrap_or_else(|| open.record.library.clone()),
        memory: open.record.memory.clone(),
        session: open
            .record
            .session
            .as_deref()
            .and_then(|text| STANDARD.decode(text).ok()),
        reset: program.reset,
        library_given: program.library.is_some() || clears_library,
        clear_memory: program.clear.iter().any(|c| c == "memory"),
        clear_library: clears_library,
        clear_declarations: program.clear.iter().any(|c| c == "declarations"),
        key: format!("{}:{}", open.drawing, open.workspace),
        keep: program.keep,
        spec: open.record.spec.clone(),
        pausable: super::pause::has_room(&open.folder),
        error_pause: program.error_pause,
        ..script::Context::default()
    }
}

fn run_program(
    s: &Service,
    open: &mut Opened,
    program: &Program,
    context: &script::Context,
    budget: &script::Budget,
    slot: Option<script_ts::SlotGuard>,
    client: &str,
) -> script::ScriptOutcome {
    let mut host = drawing_host(&open.folder, &open.draft.assets);
    host.files = true;
    let mut calls = WithServices::for_drawing(&mut host, s, client, &open.drawing);
    script::run_budgeted(
        &mut open.draft,
        &program.code,
        context,
        &mut calls,
        budget,
        slot,
    )
}

fn outcome_message(outcome: &script::ScriptOutcome) -> String {
    outcome
        .error
        .as_ref()
        .and_then(|e| e["message"].as_str())
        .unwrap_or("the script failed")
        .to_owned()
}

/// The message a refusal carries, from its MCP answer.
fn message_of(reply: &Value) -> String {
    let text = reply["content"][0]["text"].as_str().unwrap_or_default();
    serde_json::from_str::<Value>(text)
        .ok()
        .and_then(|v| v["error"].as_str().map(str::to_owned))
        .unwrap_or_else(|| text.to_owned())
}

/// Ends one run: the run's changes since its start are checked against what the drawing changed meanwhile,
/// and saved in the workspace's record (never the drawing). A run that failed without keeping anything saves
/// nothing. The drawing lock is held for the check and the save.
pub(super) fn finish_run(
    s: &Service,
    open: &Opened,
    program: &Program,
    outcome: &script::ScriptOutcome,
) -> Result<ToolResult, Value> {
    // A run that paused keeps its draft in this workspace, saved but uncommitted, and waits (pause.rs).
    if outcome.paused.is_some() {
        return super::pause::park_workspace(s, open, program, outcome);
    }
    let lock = s.drawing_lock(&open.drawing).map_err(failure)?;
    let _guard = lock.lock().map_err(|_| failure("Drawing unavailable"))?;
    let folder = dir(s, &open.drawing).map_err(failure)?;
    let _file = crate::persistence::lock_document(&document_path(&folder)).map_err(failure)?;
    let (current, _job, folder, _before) = load(s, &open.drawing).map_err(|e| e.to_mcp())?;
    let own = leases::changes_between(&open.start, &open.draft.document);
    let (added, modified, deleted) = preview::diff_ids(&open.view, &open.draft.document);
    let mut answer = script::tool_result(outcome, current.revision);
    answer.value["workspace"] = json!(open.workspace);
    answer.value["id"] = json!(open.drawing);
    answer.value["base_revision"] = json!(open.record.base_revision);
    answer.value["drawing_revision"] = json!(current.revision);
    answer.value["engine"] = json!(outcome.engine);
    answer.value["changed"] = json!({"added": added, "modified": modified, "deleted": deleted});
    if !(outcome.ok || outcome.kept) {
        answer.value["saved"] = json!(false);
        answer.value["say"] =
            json!("The run failed and kept nothing, so the workspace did not change.");
        return Ok(answer);
    }
    let mut record = read_record(&folder, &open.workspace).map_err(failure)?;
    let mut lease = read_lease(&folder, &open.workspace).map_err(failure)?;
    if lease.released {
        return Err(failure(format!(
            "{} Nothing from this run was saved.",
            released_message(&open.workspace)
        )));
    }
    if let Some(message) = leases::conflict(
        &record.base,
        &current.document,
        own.as_ref(),
        lease.area.rect(),
    ) {
        return Err(failure(format!(
            "{message} Nothing from this run was saved."
        )));
    }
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
    record.session = outcome.session.as_ref().map(|bytes| STANDARD.encode(bytes));
    record.spec = open.draft.spec.clone();
    record.looks = open.draft.looks;
    record.strokes_since_look = open.draft.strokes_since_look;
    record.saves += 1;
    lease.expires_at = now() + lease.ttl_minutes * 60;
    write_json(
        &record_path(&folder, &open.workspace),
        &record,
        MAX_RECORD_BYTES,
    )
    .map_err(failure)?;
    write_json(&lease_path(&folder, &open.workspace), &lease, LEASE_LIMIT).map_err(failure)?;
    answer.value["saved"] = json!(true);
    answer.value["say"] = json!(format!(
        "Saved in workspace {}. The drawing is unchanged until the workspace is committed.",
        open.workspace
    ));
    Ok(answer)
}

/// The program a resumed run ends with: its flags, since its code ran in the segments before the pause.
pub(super) fn resumed_program(keep: bool, timeout_ms: u64, error_pause: bool) -> Program {
    Program {
        code: String::new(),
        library: None,
        clear: Vec::new(),
        reset: false,
        keep,
        error_pause,
        timeout_ms,
    }
}

/// `script {id, workspace, code}`: one run in a workspace, in the foreground, or with `background: true` as a
/// job that holds only this workspace.
pub(super) fn script_call(s: &Service, args: &Value, client: &str) -> Result<Value, Value> {
    let (drawing, rest) = split_id(args)?;
    let workspace = match rest.get("workspace") {
        Some(Value::String(text)) if !text.is_empty() => text.clone(),
        _ => {
            return Err(failure(
                "workspace is the workspace's id, as crtalo.workspace.begin answered it",
            ));
        }
    };
    if drawing_of(&workspace) != Some(drawing.as_str()) {
        return Err(failure(format!(
            "workspace {workspace} does not belong to drawing {drawing}: give the drawing it was begun on"
        )));
    }
    {
        let lock = s.drawing_lock(&drawing).map_err(failure)?;
        let _guard = lock.lock().map_err(|_| failure("Drawing unavailable"))?;
        let folder = dir(s, &drawing).map_err(failure)?;
        if let Some(run) = super::pause::run_in(&folder, &workspace) {
            return Err(failure(format!(
                "workspace {workspace} waits in paused run {run}: resume it with script {{\"resume\": \"{run}\", \"answer\": ...}}, or cancel it with script {{\"cancel\": \"{run}\"}}, before it runs again."
            )));
        }
    }
    for key in ["preview", "apply_preview", "preview_token"] {
        if rest
            .get(key)
            .is_some_and(|value| !value.is_null() && value != &Value::Bool(false))
        {
            return Err(failure(format!(
                "{key} does not combine with workspace: a workspace run saves nothing to the drawing until it is committed, so it is its own preview. Commit the workspace when it is right."
            )));
        }
    }
    let background = script_jobs::requested(&rest)?;
    let timeout_ms = match background {
        Some(seconds) => seconds * 1000,
        None => script_limits::timeout_ms(rest.get("timeout_ms")).map_err(failure)?,
    };
    let program = program_of(&rest, timeout_ms)?;
    match background {
        Some(seconds) => start_background(s, &drawing, &workspace, &program, seconds, client),
        None => run_now(s, &drawing, &workspace, &program, client),
    }
}

fn run_now(
    s: &Service,
    drawing: &str,
    workspace: &str,
    program: &Program,
    client: &str,
) -> Result<Value, Value> {
    let (flag, busy) = enter(workspace).map_err(failure)?;
    let mut open = open_for_run(s, drawing, workspace)?;
    let context = context_for(&open, program);
    if program.error_pause && !context.pausable {
        return Err(failure(
            "on_error pause needs a run that can pause, but this drawing already holds the most paused runs (8) or its workspace slots are full: cancel a waiting run first.",
        ));
    }
    let budget = script::Budget {
        timeout_ms: program.timeout_ms,
        cancel: Some(flag),
    };
    let outcome = run_program(s, &mut open, program, &context, &budget, None, client);
    let answer = finish_run(s, &open, program, &outcome)?;
    drop(busy);
    Ok(answer.to_mcp())
}

/// Sets a workspace's background job record and whether a run holds its lease, under the drawing lock.
fn set_job(
    s: &Service,
    drawing: &str,
    workspace: &str,
    job: Option<JobRecord>,
    running: bool,
) -> Result<(), String> {
    let lock = s.drawing_lock(drawing)?;
    let _guard = lock.lock().map_err(|_| "Drawing unavailable".to_owned())?;
    let folder = dir(s, drawing)?;
    let _file = crate::persistence::lock_document(&document_path(&folder))?;
    let mut record = read_record(&folder, workspace)?;
    let mut lease = read_lease(&folder, workspace)?;
    record.job = job;
    lease.running = running;
    write_json(&record_path(&folder, workspace), &record, MAX_RECORD_BYTES)?;
    write_json(&lease_path(&folder, workspace), &lease, LEASE_LIMIT)
}

fn fail_job(s: &Service, drawing: &str, workspace: &str, message: &str) {
    let _ = set_job(
        s,
        drawing,
        workspace,
        Some(JobRecord {
            status: "failed".into(),
            error: Some(message.to_owned()),
            result: None,
        }),
        false,
    );
}

fn start_background(
    s: &Service,
    drawing: &str,
    workspace: &str,
    program: &Program,
    seconds: u64,
    client: &str,
) -> Result<Value, Value> {
    let engine = script::effective_engine();
    let slot = if engine == "ts" {
        Some(script_ts::try_slot().ok_or_else(|| {
            failure(format!(
                "all {} script workers are busy, and a background run needs one. Wait for a run to finish, then start it again (CRTALO_SCRIPT_WORKERS raises the pool).",
                script_ts::pool_max()
            ))
        })?)
    } else {
        None
    };
    let (flag, busy) = enter(workspace).map_err(failure)?;
    let mut open = open_for_run(s, drawing, workspace)?;
    let context = context_for(&open, program);
    if program.error_pause && !context.pausable {
        return Err(failure(
            "on_error pause needs a run that can pause, but this drawing already holds the most paused runs (8) or its workspace slots are full: cancel a waiting run first.",
        ));
    }
    set_job(s, drawing, workspace, Some(JobRecord::running()), true).map_err(failure)?;
    let budget = script::Budget {
        timeout_ms: seconds * 1000,
        cancel: Some(flag),
    };
    let state = s.clone();
    let client = client.to_owned();
    let program = program.clone();
    let (drawing_id, workspace_id) = (drawing.to_owned(), workspace.to_owned());
    let spawned = std::thread::Builder::new()
        .name("crtalo-workspace-script".into())
        .spawn(move || {
            let _busy = busy;
            let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_program(
                    &state, &mut open, &program, &context, &budget, slot, &client,
                )
            }));
            match ran {
                Ok(outcome) => match finish_run(&state, &open, &program, &outcome) {
                    Ok(answer) => {
                        let cancelled = outcome.error.as_ref().and_then(|e| e["kind"].as_str())
                            == Some("Cancelled");
                        let status = if outcome.paused.is_some() {
                            "waiting"
                        } else if outcome.ok {
                            "succeeded"
                        } else if cancelled {
                            "cancelled"
                        } else {
                            "failed"
                        };
                        let job = JobRecord {
                            status: status.into(),
                            error: (!outcome.ok && outcome.paused.is_none())
                                .then(|| outcome_message(&outcome)),
                            result: Some(answer.value),
                        };
                        let _ = set_job(&state, &drawing_id, &workspace_id, Some(job), false);
                    }
                    Err(refusal) => {
                        fail_job(&state, &drawing_id, &workspace_id, &message_of(&refusal));
                    }
                },
                Err(_) => fail_job(
                    &state,
                    &drawing_id,
                    &workspace_id,
                    "the script worker crashed; nothing was saved",
                ),
            }
        });
    if let Err(error) = spawned {
        fail_job(
            s,
            drawing,
            workspace,
            &format!("could not start the background run: {error}"),
        );
        return Err(failure(format!(
            "could not start the background run: {error}"
        )));
    }
    Ok(ToolResult::ok(json!({
        "id": drawing,
        "job": workspace,
        "workspace": workspace,
        "status": "running",
        "max_seconds": seconds,
        "engine": engine,
        "say": "The run goes on in the background, in this workspace only: the drawing and the other workspaces stay open. Poll it with crtalo.workspace.status({workspace}) until its job is succeeded or failed; script {\"cancel\": workspace} stops it. Commit when it is right."
    }))
    .to_mcp())
}

/// `script {cancel: workspace}`: stops a background run in that workspace at its next canvas call.
pub(super) fn cancel(args: &Value) -> Result<Value, Value> {
    let workspace = args
        .get("cancel")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let map = running();
    let flag = map.get(workspace).ok_or_else(|| {
        failure(format!(
            "No script is running in workspace {workspace}; it may have finished, so check it with crtalo.workspace.status"
        ))
    })?;
    flag.store(true, Ordering::SeqCst);
    Ok(ToolResult::ok(json!({
        "job": workspace,
        "workspace": workspace,
        "status": "cancelling",
        "say": "The run stops at its next canvas call, or within 5 seconds if it makes none, then follows its on_error. Poll it with crtalo.workspace.status for the final answer."
    }))
    .to_mcp())
}

fn rect_of(value: &Value) -> Result<Rect, Value> {
    let bad =
        || failure("region is [x, y, width, height] in world units, with width and height above 0");
    let items = value
        .as_array()
        .filter(|items| items.len() == 4)
        .ok_or_else(bad)?;
    let mut numbers = [0f32; 4];
    for (slot, item) in numbers.iter_mut().zip(items) {
        *slot = item.as_f64().filter(|v| v.is_finite()).ok_or_else(bad)? as f32;
    }
    let [x, y, w, h] = numbers;
    if w <= 0.0 || h <= 0.0 {
        return Err(bad());
    }
    Ok([x, y, x + w, y + h])
}

fn scene_area(document: &Document, value: &Value) -> Result<StoredArea, Value> {
    let id = value
        .as_str()
        .ok_or_else(|| failure("scene is the id of a scene element in this drawing"))?;
    let scene = document
        .elements
        .iter()
        .find(|e| e.id == id && e.kind == "scene")
        .ok_or_else(|| failure(format!("No scene {id} in this drawing")))?;
    let [x, y, w, h] = element_bounds(document, scene);
    Ok(StoredArea::Scene {
        id: id.to_owned(),
        rect: [x, y, x + w, y + h],
    })
}

fn elements_area(document: &Document, value: &Value) -> Result<StoredArea, Value> {
    let ids: Vec<String> = value
        .as_array()
        .and_then(|items| {
            items
                .iter()
                .map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .filter(|ids: &Vec<String>| !ids.is_empty())
        .ok_or_else(|| failure("elements is a list of element ids, with at least one"))?;
    match claims::padded_selection(document, &ids) {
        Some(claims::Area::Elements { ids, rect }) => Ok(StoredArea::Elements { ids, rect }),
        _ => Err(failure("None of those elements is in this drawing")),
    }
}

/// `crtalo.workspace.begin({id, region | scene | elements | "whole", ttl_minutes, lock})`.
fn begin(s: &Service, args: &Value) -> Result<Value, Value> {
    let map = args.as_object().ok_or_else(|| {
        failure("crtalo.workspace.begin takes {id, region | scene | elements | \"whole\", ttl_minutes, lock}")
    })?;
    for key in map.keys() {
        if !matches!(
            key.as_str(),
            "id" | "region" | "scene" | "elements" | "ttl_minutes" | "lock"
        ) {
            return Err(failure(format!(
                "{key} is not a begin argument: id, region (or \"whole\"), scene, elements, ttl_minutes and lock"
            )));
        }
    }
    let drawing = map
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| failure("id is required: the drawing to begin on"))?
        .to_owned();
    let ttl_minutes = match map.get("ttl_minutes") {
        None | Some(Value::Null) => DEFAULT_TTL_MINUTES,
        Some(value) => value
            .as_u64()
            .filter(|m| (1..=MAX_TTL_MINUTES).contains(m))
            .ok_or_else(|| {
                failure(format!(
                    "ttl_minutes must be a whole number from 1 to {MAX_TTL_MINUTES}"
                ))
            })?,
    };
    let locks = match map.get("lock") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(on)) => *on,
        Some(_) => return Err(failure("lock must be true or false")),
    };
    let whole_asked = map.get("region").and_then(Value::as_str) == Some("whole");
    let region = map
        .get("region")
        .filter(|value| !value.is_null() && value.as_str() != Some("whole"));
    let scene = map.get("scene").filter(|value| !value.is_null());
    let elements = map.get("elements").filter(|value| !value.is_null());
    let chosen = [
        whole_asked,
        region.is_some(),
        scene.is_some(),
        elements.is_some(),
    ]
    .iter()
    .filter(|on| **on)
    .count();
    if chosen != 1 {
        return Err(failure(
            "give exactly one area: region [x, y, width, height], scene (a scene's id), elements (a list of ids), or region: \"whole\"",
        ));
    }
    if s.live
        .lock()
        .map_err(|_| failure("Live canvas unavailable"))?
        .contains_key(&drawing)
    {
        return Err(failure(
            "A workspace works on a headless drawing, and this one is open in a window. Close the window, then begin the workspace again.",
        ));
    }
    let lock = s.drawing_lock(&drawing).map_err(failure)?;
    let _guard = lock.lock().map_err(|_| failure("Drawing unavailable"))?;
    let folder = dir(s, &drawing).map_err(failure)?;
    let _file = crate::persistence::lock_document(&document_path(&folder)).map_err(failure)?;
    let (current, job, folder, _before) = load(s, &drawing).map_err(|e| e.to_mcp())?;
    // A background script job holds the whole drawing: a locked workspace begun during it would refuse the job's
    // one final save and lose all its work, so a locked begin waits until the job finishes or is cancelled.
    if locks && script_jobs::is_script_run(&job) {
        return Err(failure(format!(
            "background script job {} is running on this drawing, and a locked workspace ({}) would refuse its final save and lose the job's work. Wait for it with crtalo.wait({{id: \"{}\"}}), or cancel it with script {{\"cancel\": \"{}\"}}, before beginning a locked workspace. A workspace with lock: false can begin now, or begin after the job finishes.",
            drawing,
            if whole_asked {
                "the whole drawing".to_owned()
            } else {
                "any area".to_owned()
            },
            drawing,
            drawing
        )));
    }
    // A drawing job (drawing-wide, T3) may be running: reads and workspace runs go on from the last saved revision;
    // a save of the drawing by that job is checked against the leases when it lands.
    let leases = list_leases(&folder);
    if leases.len() >= MAX_OPEN {
        return Err(failure(format!(
            "This drawing already has {MAX_OPEN} open workspaces, the most it may hold. Commit or discard one first."
        )));
    }
    let document: &Document = &current.document;
    let area = if whole_asked {
        StoredArea::Whole
    } else if let Some(value) = region {
        StoredArea::Region {
            rect: rect_of(value)?,
        }
    } else if let Some(value) = scene {
        scene_area(document, value)?
    } else {
        elements_area(document, elements.unwrap_or(&Value::Null))?
    };
    let workspace = new_id(&drawing);
    if locks {
        let label = format!("workspace {workspace} ({})", area.describe());
        leases::refuse_overlap(document, &leases, &workspace, &area, &label).map_err(failure)?;
    }
    let base_bytes = serde_json::to_vec(document)
        .map_err(|e| failure(e.to_string()))?
        .len();
    if base_bytes > MAX_BASE_BYTES {
        return Err(failure(
            "This drawing is too large to be the base of a workspace (over 48 MiB as JSON). Work on it directly, in a drawing run.",
        ));
    }
    let saved = script_context(&folder).map_err(failure)?;
    let at = now();
    let lease = Lease {
        workspace: workspace.clone(),
        base_revision: current.revision,
        area: area.clone(),
        locks,
        ttl_minutes,
        created_at: at,
        expires_at: at + ttl_minutes * 60,
        running: false,
        run: None,
        released: false,
    };
    let record = Record {
        base_revision: current.revision,
        base: document.clone(),
        own: None,
        library: saved.library,
        memory: saved.memory,
        session: None,
        spec: saved.spec,
        looks: 0,
        strokes_since_look: 0,
        saves: 0,
        job: None,
    };
    write_json(&record_path(&folder, &workspace), &record, MAX_RECORD_BYTES).map_err(failure)?;
    write_json(&lease_path(&folder, &workspace), &lease, LEASE_LIMIT).map_err(failure)?;
    Ok(json!({
        "workspace": workspace,
        "id": drawing,
        "base_revision": current.revision,
        "region": region_value(&area),
        "scope": area.describe(),
        "lock": locks,
        "ttl_minutes": ttl_minutes,
        "expires_at": at + ttl_minutes * 60,
        "say": "The workspace is open. Its script runs change only this copy; the drawing does not change until crtalo.workspace.commit. Every call on it renews its time."
    }))
}

fn workspace_arg(args: &Value) -> Result<String, Value> {
    match args {
        Value::String(text) => Ok(text.clone()),
        _ => args
            .get("workspace")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| {
                failure("workspace is required: the id crtalo.workspace.begin answered")
            }),
    }
}

pub(super) fn accept_of(args: &Value) -> Vec<String> {
    args.get("accept")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// The checklist's failures on a drawing, as `finish` reports them: its blocking `spec_failed` warnings. Empty
/// when the checklist passes or none is saved. `finish` also runs the review checks; only that warning is kept.
pub(super) fn spec_failures(
    folder: &Path,
    document: &Document,
    revision: u64,
    spec: Option<Value>,
) -> Vec<Value> {
    let mut check = Draft::new(document.clone(), revision, Profile::Headless, Mode::Draw);
    check.spec = spec;
    let mut host = drawing_host(folder, &[]);
    let answer = crate::canvas_api::call(
        &mut check,
        "finish",
        &json!({"summary": "workspace commit"}),
        &mut host,
    );
    answer.value["warnings"]
        .as_array()
        .map(|warnings| {
            warnings
                .iter()
                .filter(|w| w["code"] == "spec_failed")
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

/// `crtalo.workspace.commit(ws)`: applies the workspace's changes as one revision, rebased on the drawing as it
/// is now. Refused, and left open, when the drawing changed what the workspace changed, or the checklist fails
/// (unless `accept: ["spec_failed"]`).
fn commit_workspace(s: &Service, workspace: &str, accept: &[String]) -> Result<Value, Value> {
    let drawing = drawing_of(workspace)
        .ok_or_else(|| failure(unknown(workspace)))?
        .to_owned();
    let (_flag, _busy) = enter(workspace).map_err(failure)?;
    let lock = s.drawing_lock(&drawing).map_err(failure)?;
    let _guard = lock.lock().map_err(|_| failure("Drawing unavailable"))?;
    // A window that opened on the drawing since the workspace began owns its file: the commit writes
    // the file itself, so it waits for the window to close (the workspace stays open).
    if s.live
        .lock()
        .map_err(|_| failure("Live canvas unavailable"))?
        .contains_key(&drawing)
    {
        return Err(failure(
            "This drawing is open in a window, so the workspace cannot be committed while the window owns the file. Close the window, then commit again; the workspace is still open.",
        ));
    }
    let folder = dir(s, &drawing).map_err(failure)?;
    let _file = crate::persistence::lock_document(&document_path(&folder)).map_err(failure)?;
    let (current, mut job, folder, before) = load(s, &drawing).map_err(|e| e.to_mcp())?;
    if matches!(job.status.as_str(), "queued" | "running") {
        return Err(failure("The drawing is busy; wait for its job to finish"));
    }
    if let Some(run) = super::pause::run_in(&folder, workspace) {
        return Err(failure(format!(
            "workspace {workspace} waits in paused run {run}, so it cannot be committed yet. Resume the run and let it finish, or cancel it (script {{\"cancel\": \"{run}\"}}); the workspace is still open."
        )));
    }
    let lease = read_lease(&folder, workspace).map_err(failure)?;
    if lease.released {
        return Err(failure(format!(
            "{} Nothing was committed; the workspace is still open.",
            released_message(workspace)
        )));
    }
    let record = read_record(&folder, workspace).map_err(failure)?;
    let saved = script_context(&folder).map_err(failure)?;
    if record.own.is_none() && record.spec == saved.spec {
        remove_files(&folder, workspace);
        return Ok(json!({
            "committed": false,
            "workspace": workspace,
            "id": drawing,
            "revision": current.revision,
            "say": "Nothing in the workspace differs from the drawing, so nothing was committed. The workspace is closed."
        }));
    }
    if let Some(message) = leases::conflict(
        &record.base,
        &current.document,
        record.own.as_ref(),
        lease.area.rect(),
    ) {
        return Err(failure(format!("{message} Nothing was committed.")));
    }
    let current_revision = current.revision;
    let mut store = Store::new((*current.document).clone()).map_err(failure)?;
    store.revision = current_revision;
    if let Some(own) = &record.own {
        let mut patch = own.clone();
        patch.base_revision = record.base_revision;
        scope_of(&lease.area, &current.document)
            .commit_rebased(&mut store, &record.base, &patch)
            .map_err(|message| {
                failure(format!(
                    "{message}. Nothing was committed; the workspace is still open."
                ))
            })?;
    }
    let warnings = spec_failures(
        &folder,
        &store.document,
        store.revision,
        record.spec.clone(),
    );
    let accepted = accept.iter().any(|name| name == "spec_failed");
    if let Some(warning) = warnings.first()
        && !accepted
    {
        return Err(failure(format!(
            "{} Nothing was committed. Fix the drawing, or commit with accept: [\"spec_failed\"] to keep it on purpose.",
            warning["say"]
                .as_str()
                .unwrap_or("The saved checklist does not pass.")
        )));
    }
    let (added, modified, deleted) = preview::diff_ids(&current.document, &store.document);
    let spec_changed = record.spec != saved.spec;
    // Only an element, scene, page, library or asset change moves the revision; a checklist change alone is a
    // sidecar change and keeps it (script_tx.rs `save_sidecars`).
    let content_changed = store.revision != current_revision;
    let next_revision = if content_changed {
        current_revision + 1
    } else {
        current_revision
    };
    // The checklist is a sidecar: it goes through the same journal a script run uses, so a crash
    // between the drawing and its sidecar is recovered, as it is for a run.
    let checklist = |spec: Option<Value>| ScriptCheckpoint {
        library: saved.library.clone(),
        memory: saved.memory.clone(),
        session: saved.session.as_ref().map(|bytes| STANDARD.encode(bytes)),
        spec,
    };
    let mut next = current;
    next.document = Arc::new(store.document);
    next.revision = next_revision;
    if content_changed {
        if spec_changed {
            let journal = ScriptJournal::document(
                current_revision,
                next_revision,
                checklist(saved.spec.clone()),
                checklist(record.spec.clone()),
            );
            let bytes = serde_json::to_vec(&journal).map_err(|e| failure(e.to_string()))?;
            crate::persistence::atomic_write(&folder.join(SCRIPT_JOURNAL), &bytes)
                .map_err(failure)?;
        }
        commit(s, &folder, &mut job, &next, &before)?;
        if spec_changed {
            recover_script_journal(&folder, next_revision).map_err(failure)?;
        }
    } else if spec_changed {
        claim_for_writing(s, &folder, &next.document.meta.title).map_err(failure)?;
        save_sidecars(
            &folder,
            current_revision,
            checklist(saved.spec.clone()),
            checklist(record.spec.clone()),
        )
        .map_err(failure)?;
    }
    remove_files(&folder, workspace);
    let say = if content_changed {
        "The workspace's changes are in the drawing as one revision. The workspace, its script session and its memory are closed; the drawing's own memory and library are unchanged."
    } else {
        "The workspace's checklist was saved. The drawing's elements did not change, so its revision did not move. The workspace, its script session and its memory are closed; the drawing's own memory and library are unchanged."
    };
    Ok(json!({
        "committed": true,
        "workspace": workspace,
        "id": drawing,
        "base_revision": record.base_revision,
        "revision": next_revision,
        "changed": {"added": added, "modified": modified, "deleted": deleted},
        "spec_failed_accepted": accepted && !warnings.is_empty(),
        "say": say
    }))
}

/// `crtalo.workspace.discard(ws)`: drops the workspace and everything in it. The drawing does not change.
fn discard_workspace(s: &Service, workspace: &str) -> Result<Value, Value> {
    let drawing = drawing_of(workspace)
        .ok_or_else(|| failure(unknown(workspace)))?
        .to_owned();
    let (_flag, _busy) = enter(workspace).map_err(failure)?;
    let lock = s.drawing_lock(&drawing).map_err(failure)?;
    let _guard = lock.lock().map_err(|_| failure("Drawing unavailable"))?;
    let folder = dir(s, &drawing).map_err(failure)?;
    let _file = crate::persistence::lock_document(&document_path(&folder)).map_err(failure)?;
    read_lease(&folder, workspace).map_err(failure)?;
    super::pause::discard_runs_in(&folder, workspace);
    remove_files(&folder, workspace);
    Ok(json!({
        "discarded": true,
        "workspace": workspace,
        "id": drawing,
        "say": "The workspace, its uncommitted changes and its script session are gone. The drawing did not change."
    }))
}

/// `crtalo.workspace.status(ws)`: the workspace's area, TTL, background job, and whether the drawing changed
/// what it changed since it began.
fn status(s: &Service, workspace: &str) -> Result<Value, Value> {
    let drawing = drawing_of(workspace)
        .ok_or_else(|| failure(unknown(workspace)))?
        .to_owned();
    let lock = s.drawing_lock(&drawing).map_err(failure)?;
    let _guard = lock.lock().map_err(|_| failure("Drawing unavailable"))?;
    let folder = dir(s, &drawing).map_err(failure)?;
    let _file = crate::persistence::lock_document(&document_path(&folder)).map_err(failure)?;
    let (current, _job, folder, _before) = load(s, &drawing).map_err(|e| e.to_mcp())?;
    let lease = read_lease(&folder, workspace).map_err(failure)?;
    let record = read_record(&folder, workspace).map_err(failure)?;
    let conflict = leases::conflict(
        &record.base,
        &current.document,
        record.own.as_ref(),
        lease.area.rect(),
    );
    let changed = record
        .own
        .as_ref()
        .map_or(0, |own| own.upsert_elements.len() + own.delete_ids.len());
    Ok(json!({
        "workspace": workspace,
        "id": drawing,
        "base_revision": record.base_revision,
        "drawing_revision": current.revision,
        "region": region_value(&lease.area),
        "scope": lease.area.describe(),
        "lock": lease.locks,
        "expires_at": lease.expires_at,
        "running": is_running(workspace),
        "released": lease.released,
        "holds": lease.holds(),
        "job": record.job,
        "saves": record.saves,
        "changed_elements": changed,
        "conflict": conflict,
        "paused_run": super::pause::run_in(&folder, workspace),
    }))
}

/// The background runs of one drawing's workspaces, as `crtalo.jobs.list` shows them: one entry per workspace whose
/// record holds a run, in progress or ended with its status until the workspace is committed or discarded. The job's
/// id is the workspace's id (`crtalo.workspace.status` polls it, `script {cancel}` and `crtalo.jobs.cancel` stop it).
/// Paired with when the record was last written, for the newest-first listing.
pub(super) fn job_entries(
    s: &Service,
    drawing: &str,
) -> Vec<(Option<std::time::SystemTime>, Value)> {
    let Ok(folder) = dir(s, drawing) else {
        return Vec::new();
    };
    list_leases(&folder)
        .into_iter()
        .filter_map(|lease| {
            let record = read_record(&folder, &lease.workspace).ok()?;
            let job = record.job?;
            let modified = std::fs::metadata(record_path(&folder, &lease.workspace))
                .and_then(|m| m.modified())
                .ok();
            let mut value = json!({
                "job": lease.workspace,
                "workspace": lease.workspace,
                "id": drawing,
                "status": job.status,
                "ok": job.status == "succeeded",
            });
            if let Some(error) = &job.error {
                value["error"] = json!(error);
            }
            Some((modified, value))
        })
        .collect()
}

/// `crtalo.workspace.list({id?})`: the open workspaces, of one drawing or of every drawing.
fn list(s: &Service, args: &Value) -> Result<Value, Value> {
    let folders: Vec<PathBuf> = match args.get("id").and_then(Value::as_str) {
        Some(id) => vec![dir(s, id).map_err(failure)?],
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
    let at = now();
    let mut open = Vec::new();
    for folder in folders {
        for lease in list_leases(&folder) {
            if lease.run.is_some() || (lease.expires_at <= at && !is_running(&lease.workspace)) {
                continue;
            }
            open.push(json!({
                "workspace": lease.workspace,
                "base_revision": lease.base_revision,
                "scope": lease.area.describe(),
                "region": region_value(&lease.area),
                "lock": lease.locks,
                "released": lease.released,
                "expires_at": lease.expires_at,
                "running": lease.running || is_running(&lease.workspace),
            }));
        }
    }
    Ok(json!({
        "workspaces": open,
        "count": open.len(),
        "max_open_per_drawing": MAX_OPEN,
        "say": "Each workspace is open until its TTL runs out (every call renews it), or until it is committed or discarded."
    }))
}

/// The operations behind `crtalo.workspace.<op>(args)`, and the direct `workspace` tool's.
pub(super) fn call(s: &Service, op: &str, args: &Value) -> Result<Value, Value> {
    let answer = match op {
        "begin" => begin(s, args),
        "commit" => commit_workspace(s, &workspace_arg(args)?, &accept_of(args)),
        "discard" => discard_workspace(s, &workspace_arg(args)?),
        "status" => status(s, &workspace_arg(args)?),
        "list" => list(s, args),
        other => Err(failure(format!(
            "workspace has no operation {other}: begin, commit, discard, list or status"
        ))),
    }?;
    // Answers travel as MCP results, as every session action's do (script_service::payload reads them).
    Ok(ToolResult::ok(answer).to_mcp())
}

/// The direct `workspace` tool: `{op, ...}`, where `op` names the operation.
pub(super) fn direct(s: &Service, args: &Value) -> Result<Value, Value> {
    let op = args
        .get("op")
        .and_then(Value::as_str)
        .ok_or_else(|| failure("op is required: begin, commit, discard, list or status"))?
        .to_owned();
    let mut rest = args.clone();
    if let Some(map) = rest.as_object_mut() {
        map.remove("op");
    }
    call(s, &op, &rest)
}

#[cfg(test)]
pub(crate) mod testing {
    use std::cell::Cell;

    thread_local! {
        static CLOCK: Cell<Option<u64>> = const { Cell::new(None) };
    }

    /// The clock this thread's workspaces read, if a test set one.
    pub(crate) fn clock() -> Option<u64> {
        CLOCK.with(Cell::get)
    }

    /// Sets the time workspaces read on this thread (None restores the real clock).
    pub(crate) fn set_clock(at: Option<u64>) {
        CLOCK.with(|c| c.set(at));
    }
}
