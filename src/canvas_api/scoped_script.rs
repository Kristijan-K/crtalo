//! Safe scoped PsychoScript for drafts that live in this process: the editor's Ask AI run
//! (Profile::Editor, src/mcp.rs) and a chat drawing in an open window (Profile::Live,
//! live.rs). The headless service keeps its own persistent script sidecars and its own
//! script_call; this module is the scoped counterpart.
//!
//! Safety shape, all enforced here rather than by the program:
//! - two gates: agent sessions (the in-app Ask AI run and live window chats, marked
//!   with `for_agent`) run by default and are turned off only by an explicit off value
//!   in CRTALO_SCRIPT (`0`/`false`/`off`/`no`); plain sessions (the Automation panel's
//!   free-form scripts) follow the same CRTALO_SCRIPT off value (script::enabled()). A call
//!   while its gate is off changes nothing;
//! - the draft is the caller's existing draft, so its scope (selection/owned/region, or the
//!   live claim's rectangle), its locks and its working-mode tool list still check every
//!   inner call, and the result only ever reaches the canvas through the caller's existing
//!   one-step commit at finish;
//! - the host given to the program cannot read files by path, generate images or export,
//!   whatever the caller's host allows for direct tools, and stroke announcements are
//!   buffered until the run succeeds or is kept, so a rolled-back run announces nothing;
//! - library, memory and the TypeScript session live only in memory, in one
//!   ScopedScriptSession per job. Nothing is read from or written to the drawing's script
//!   sidecars, so opening a drawing can never execute code stored beside it;
//! - a failed run rolls the draft and the session back unless the caller asked for
//!   on_error "keep", in which case the kept checkpoint is saved in memory only.
//!
//! The Automation panel builder reuses this with a draft it scopes itself: build the draft
//! with scoped_draft (or set scope/selection on a Draft::new), keep one
//! ScopedScriptSession for the life of the panel job, and call run/run_console.

//! A few `script::Context` literals below use `..script::Context::default()` for the
//! fields this module does not set, so a newer Context field defaults instead of
//! breaking this module. The console-driving session APIs (`run_console`, `run_code`,
//! `ScopedRun`) carry targeted `dead_code` allows: the Automation panel runs through
//! its own worker with `run`, and Ask AI through the live/editor runners.

use super::args::{Problems, closest};
use super::geometry::Rect;
use super::{
    Change, Draft, Host, ImageSource, Mode, Profile, ToolResult, script, script_args, script_limits,
};
use serde_json::{Map, Value, json};
#[cfg(test)]
use std::sync::atomic::{AtomicU8, Ordering};

/// The most bytes a scoped TypeScript session may hold in memory. The headless service saves
/// its session beside the drawing under the same bound; a scoped session is only ever kept
/// in memory, and a run whose session exceeds the bound is rolled back.
pub const MAX_SESSION_BYTES: usize = 64 << 20;

/// Whether scoped scripting is on in this process for a plain (non-agent) session:
/// the CRTALO_SCRIPT off-value rule, exactly script::enabled(). In tests a process-wide
/// override (force_scoped_on) lets a server thread see the choice a test thread made.
#[cfg(test)]
static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Tests: serialise every test that flips scripting on or off, because the process-wide
/// override above is shared with server threads. Hold the guard for the whole test.
#[cfg(test)]
pub(crate) fn test_lock() -> std::sync::MutexGuard<'static, ()> {
    TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub fn enabled() -> bool {
    #[cfg(test)]
    match FORCED_SCOPED.load(Ordering::SeqCst) {
        1 => return false,
        2 => return true,
        _ => {}
    }
    script::enabled()
}

/// Whether an *agent* session (the in-app Ask AI run, a live window chat) may script.
/// Agents get `script` by default — it is their batched editing surface, confined to
/// the draft, its scope and locks — and the owner turns it off only by setting
/// CRTALO_SCRIPT to an explicit off value (`0`, `false`, `off` or `no`). Unset means
/// on, as does any other value (including `1`/`true`/`on`/`yes`/empty). The Automation
/// panel's free-form scripts are not agent sessions; they follow the same off-value rule
/// through `enabled()`, which is the same test.
/// Test overrides (force_scoped_on, then this thread's script::force_enabled) win
/// over the environment.
pub fn agent_enabled() -> bool {
    #[cfg(test)]
    {
        match FORCED_SCOPED.load(Ordering::SeqCst) {
            1 => return false,
            2 => return true,
            _ => {}
        }
        if let Some(on) = script::forced() {
            return on;
        }
    }
    match std::env::var("CRTALO_SCRIPT") {
        Err(_) => true,
        Ok(value) => !matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "0" | "false" | "off" | "no"
        ),
    }
}

#[cfg(test)]
static FORCED_SCOPED: AtomicU8 = AtomicU8::new(0);

/// Tests: turn scoped scripting on or off process-wide (server threads included), or clear
/// the override with None so the environment decides again.
#[cfg(test)]
pub(crate) fn force_scoped_on(on: Option<bool>) {
    FORCED_SCOPED.store(
        match on {
            Some(true) => 2,
            Some(false) => 1,
            None => 0,
        },
        Ordering::SeqCst,
    );
}

/// Tests: hold the scoped-script lock and pin the process-wide choice for the guard's life.
/// Dropping the guard clears the pin before the lock is released. A test that reads tool
/// lists, schemas or instructions must use this (or hold test_lock) so a parallel test
/// that flips the gate cannot change its answer mid-assertion. Never combine it with a
/// second test_lock in the same test: the lock is not reentrant.
#[cfg(test)]
pub(crate) struct PinnedScoped {
    _lock: std::sync::MutexGuard<'static, ()>,
}

#[cfg(test)]
pub(crate) fn pin_scoped_on(on: bool) -> PinnedScoped {
    let lock = test_lock();
    force_scoped_on(Some(on));
    PinnedScoped { _lock: lock }
}

#[cfg(test)]
impl Drop for PinnedScoped {
    fn drop(&mut self) {
        force_scoped_on(None);
    }
}

/// One job's in-memory script state: the helper library, memory and saved TypeScript
/// session, all bounded and all dropped with the job. One session belongs to one job's
/// draft (an editor run or a live draft); calls are serialised by the caller's serial
/// lock, so no extra locking lives here.
#[derive(Clone, Debug)]
pub struct ScopedScriptSession {
    context: script::Context,
    /// An agent's session (Ask AI / live chat): gated by `agent_enabled()` instead of
    /// the plain rule. Plain sessions (the Automation panel) follow the same CRTALO_SCRIPT
    /// off-value rule. Set with `for_agent` at the agent's session sites only.
    agent: bool,
}

impl Default for ScopedScriptSession {
    fn default() -> Self {
        Self::new(format!(
            "scoped-{}",
            &uuid::Uuid::new_v4().simple().to_string()[..16]
        ))
    }
}

/// What one scoped run did, for a caller that drives a console (the Automation panel).
/// Reserved console-driving API: the panel runs through its own worker with `run`,
/// and Ask AI through the live/editor runners; `run_console`/`run_code` stay for
/// console-driven callers.
#[derive(Debug)]
#[allow(dead_code)]
pub struct ScopedRun {
    /// The MCP-shaped tool result (script::tool_result plus scoped fields).
    pub result: ToolResult,
    pub ok: bool,
    /// A failed run whose earlier work was kept (on_error "keep").
    pub kept: bool,
    /// console.log lines, in order.
    pub logs: Vec<String>,
}

impl ScopedScriptSession {
    /// A fresh session under key (the engine keeps one saved session per key). The key is
    /// trimmed to 128 plain characters; an empty one falls back to a fresh unique key.
    pub fn new(key: impl Into<String>) -> Self {
        let key: String = key
            .into()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
            .take(128)
            .collect();
        let key = if key.is_empty() {
            format!(
                "scoped-{}",
                &uuid::Uuid::new_v4().simple().to_string()[..16]
            )
        } else {
            key
        };
        Self {
            context: script::Context {
                key,
                ..script::Context::default()
            },
            agent: false,
        }
    }

    /// Marks this session as an agent's (Ask AI run or live window chat), so its gate
    /// is `agent_enabled()` (on unless CRTALO_SCRIPT is set to an off value) instead
    /// of the plain rule. Callers that build sessions for people typing scripts
    /// (the Automation panel) must not call this.
    pub fn for_agent(mut self) -> Self {
        self.agent = true;
        self
    }

    /// The saved library source (run before the next program that starts a session).
    pub fn library(&self) -> &str {
        &self.context.library
    }

    /// The memory keys this job's programs left, in no particular order.
    pub fn memory_keys(&self) -> Vec<String> {
        self.context.memory.keys().cloned().collect()
    }

    /// Seeds or replaces the library without running it. Bounded like a call's library.
    pub fn set_library(&mut self, library: impl Into<String>) -> Result<(), String> {
        let library = library.into();
        if library.chars().count() > script::MAX_LIBRARY {
            return Err(format!(
                "library is longer than {} characters",
                script::MAX_LIBRARY
            ));
        }
        self.context.library = library;
        self.context.library_given = true;
        Ok(())
    }

    /// Forgets the library, memory and saved session, keeping this job's key. The next run
    /// starts clean, as a reset call does; nothing on disk is touched either way.
    pub fn forget(&mut self) {
        let key = self.context.key.clone();
        self.context = script::Context {
            key,
            ..script::Context::default()
        };
    }

    /// Runs one scoped program described by arguments (code, optional library, reset,
    /// on_error and revision), as the MCP/live boundary received it.
    pub fn run(&mut self, draft: &mut Draft, arguments: &Value, host: &mut dyn Host) -> ToolResult {
        self.run_inner(draft, arguments, host).0
    }

    /// Runs code and reports each console.log line to console as it is collected (lines
    /// arrive with the outcome; a run is bounded, so nothing streams unboundedly).
    /// Reserved for console-driven callers; the panel worker and live/editor use `run`.
    #[allow(dead_code)]
    pub fn run_console(
        &mut self,
        draft: &mut Draft,
        code: &str,
        host: &mut dyn Host,
        console: &mut dyn FnMut(&str),
    ) -> ScopedRun {
        let arguments = json!({"code": code});
        let (result, ok, kept, logs) = self.run_inner(draft, &arguments, host);
        for line in &logs {
            console(line);
        }
        ScopedRun {
            result,
            ok,
            kept,
            logs,
        }
    }

    /// Runs code with this session's saved library and memory.
    /// Reserved for console-driven callers; the panel worker and live/editor use `run`.
    #[allow(dead_code)]
    pub fn run_code(&mut self, draft: &mut Draft, code: &str, host: &mut dyn Host) -> ToolResult {
        self.run(draft, &json!({"code": code}), host)
    }

    fn run_inner(
        &mut self,
        draft: &mut Draft,
        arguments: &Value,
        host: &mut dyn Host,
    ) -> (ToolResult, bool, bool, Vec<String>) {
        let refused = |message: String| (ToolResult::error(message), false, false, Vec::new());
        if self.agent && !agent_enabled() {
            return refused(
                "Scoped scripting is turned off for agents in this process: CRTALO_SCRIPT is set to an off value (0/false/off). Nothing was changed. Unset it (or set it to 1) for the editor/window process to re-enable agent scripts."
                    .into(),
            );
        }
        if !self.agent && !enabled() {
            return refused(
                "Scoped scripting is not enabled in this process: CRTALO_SCRIPT is set to an off value (0, false, off or no). Nothing was changed. Unset it, or set it to 1, and relaunch the editor or window process."
                    .into(),
            );
        }
        if draft.profile == Profile::Headless {
            return refused(
                "This is a headless drawing, and the editor and live script run cannot edit it. Headless drawings are edited by script({id, revision, code}) in the headless service, with the drawing id and latest revision. Nothing was changed."
                    .into(),
            );
        }
        if draft.finished.is_some() {
            return refused(
                "This drawing was already finished. Do not run more scripts; end your turn.".into(),
            );
        }
        let parsed = match parse_arguments(arguments) {
            Ok(parsed) => parsed,
            Err(problems) => return (problems.into(), false, false, Vec::new()),
        };
        if let Some(expected) = parsed.revision
            && expected != draft.revision
        {
            return refused(format!(
                "The drawing is at revision {}, not {expected}: it changed since you last saw it. Look again, then repeat the call with the new revision.",
                draft.revision
            ));
        }
        // Snapshot for the size guard below: the engine already rolls a failed run back, so
        // this only matters if a successful run leaves an oversized memory/session behind.
        let before = draft.clone();
        let clear_library = parsed.clear.iter().any(|c| c == "library");
        let library = if clear_library {
            String::new()
        } else {
            parsed
                .library
                .clone()
                .unwrap_or_else(|| self.context.library.clone())
        };
        let context = script::Context {
            library: library.clone(),
            memory: self.context.memory.clone(),
            session: self.context.session.clone(),
            reset: parsed.reset,
            library_given: parsed.library.is_some() || self.context.library_given || clear_library,
            clear_memory: parsed.clear.iter().any(|c| c == "memory"),
            clear_library,
            clear_declarations: parsed.clear.iter().any(|c| c == "declarations"),
            key: self.context.key.clone(),
            keep: parsed.keep,
            service: false,
            read_only: false,
            busy_job: None,
            // A scoped run keeps its checklist on the draft for the job, not in a sidecar.
            spec: None,
            // An editor or live run is never paused: the editor's own model answers its questions.
            pausable: false,
            resume: None,
            error_pause: false,
        };
        let mut scoped = ScopedHost {
            inner: host,
            changes: Vec::new(),
            looks: Vec::new(),
            // Only the editor agent's own run may generate images, as the editor's direct tool could.
            generation: self.agent && draft.profile == Profile::Editor,
        };
        let budget = script::Budget {
            timeout_ms: parsed.timeout_ms,
            cancel: None,
        };
        let outcome =
            script::run_budgeted(draft, &parsed.code, &context, &mut scoped, &budget, None);
        let (ok, kept, logs) = (outcome.ok, outcome.kept, outcome.logs.clone());
        if ok || kept {
            if let Some(part) = oversized(&outcome.memory, outcome.session.as_ref()) {
                *draft = before;
                return refused(format!(
                    "The script left a {part} larger than the scoped limit; nothing was changed."
                ));
            }
            scoped.flush();
            self.context.library = library;
            self.context.library_given = false;
            self.context.memory = outcome.memory.clone();
            self.context.session = outcome.session.clone();
        } else {
            // run_in has already restored the draft; restoring again keeps the guarantee
            // (unsuccessful changes do not mutate the draft) independent of the engine.
            *draft = before;
            // The session is deliberately untouched: a rolled-back run saves no library,
            // memory or declarations, exactly as a rolled-back headless run does not.
        }
        let mut result = script::tool_result(&outcome, draft.revision);
        if let Some(map) = result.value.as_object_mut() {
            map.entry("engine").or_insert_with(|| json!(outcome.engine));
            if let Some(note) = &outcome.note {
                map.entry("note").or_insert_with(|| json!(note));
            }
            map.insert("scoped".into(), json!(true));
            map.insert("scope".into(), json!(draft.scope.describe()));
            if !parsed.clear.is_empty() {
                map.insert("clear".into(), json!(parsed.clear));
                map.insert("clear_persisted".into(), json!(ok || kept));
            }
        }
        (result, ok, kept, logs)
    }
}

/// Runs one scoped program: the free-function form of ScopedScriptSession::run, for
/// callers that hold the session beside the draft.
#[allow(dead_code)]
pub fn run_scoped_script(
    session: &mut ScopedScriptSession,
    draft: &mut Draft,
    arguments: &Value,
    host: &mut dyn Host,
) -> ToolResult {
    session.run(draft, arguments, host)
}

/// A draft scoped the editor way, for the Automation panel builder: selection may be
/// edited, owned elements an earlier turn of this job added may be edited, additions are
/// allowed anywhere when there is no selection or region, and everything stays inside
/// region ([left, top, right, bottom]) when there is one. This is
/// canvas_api::editor_scope; a live draft instead takes its scope from the window's claim
/// (see live::open_draft).
pub fn scoped_draft(
    document: crate::scene::Document,
    revision: u64,
    selection: &[String],
    owned: &[String],
    region: Option<[f32; 4]>,
) -> Draft {
    let mut draft = Draft::new(document, revision, Profile::Editor, Mode::Draw);
    draft.scope = super::editor_scope(selection, owned, region);
    draft.selection = selection.to_vec();
    draft
}

struct Parsed {
    code: String,
    library: Option<String>,
    reset: bool,
    keep: bool,
    revision: Option<u64>,
    clear: Vec<String>,
    /// The run's time limit in milliseconds: at most script_limits::SCOPED_MAX_MS (the default).
    timeout_ms: u64,
}

/// The scoped call's arguments. Unlike the headless tool there is no id (the draft is the
/// caller's), no finish/export/canvas_open of its own, and on_error defaults to rollback:
/// an unsuccessful scoped program changes nothing unless it asks to keep its checkpoint.
fn parse_arguments(arguments: &Value) -> Result<Parsed, Problems> {
    // A placeholder for an optional field is absent, as on the headless gate (script_args.rs).
    let arguments = &script_args::normalise(arguments);
    let known = [
        "code",
        "library",
        "reset",
        "on_error",
        "revision",
        "clear",
        "timeout_ms",
    ];
    let mut problems = Problems::default();
    let Some(map) = arguments.as_object() else {
        problems.add("", "arguments must be an object");
        return Err(problems);
    };
    for name in map.keys() {
        if !known.contains(&name.as_str()) {
            match closest(name, known.iter().copied()) {
                Some(suggestion) => {
                    problems.add(name, format!("unknown field; did you mean {suggestion}?"))
                }
                None => problems.add(name, "unknown field"),
            }
        }
    }
    let keep = match map.get("on_error") {
        None | Some(Value::Null) => false,
        Some(Value::String(mode)) if mode == "keep" => true,
        Some(Value::String(mode)) if mode == "rollback" => false,
        Some(_) => {
            problems.add("on_error", "must be keep or rollback");
            false
        }
    };
    let reset = match map.get("reset") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(on)) => *on,
        Some(_) => {
            problems.add("reset", "must be true or false");
            false
        }
    };
    // Granular clears, as in the headless tool: saved with this run's checkpoint only,
    // so a rolled-back run clears nothing in the session either.
    let mut clear: Vec<String> = Vec::new();
    match map.get("clear") {
        None | Some(Value::Null) => {}
        Some(Value::Array(items)) => {
            for item in items {
                match item.as_str() {
                    Some(name @ ("memory" | "library" | "declarations")) => {
                        if !clear.iter().any(|held| held == name) {
                            clear.push(name.to_owned());
                        }
                    }
                    Some(other) => problems.add(
                        "clear",
                        format!("\"{other}\" is not one of memory, library, declarations"),
                    ),
                    None => problems.add("clear", "must be a list of strings"),
                }
            }
        }
        Some(_) => problems.add("clear", "must be a list such as [\"memory\"]"),
    }
    let library = match map.get("library") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) if text.chars().count() <= script::MAX_LIBRARY => {
            Some(text.clone())
        }
        Some(Value::String(_)) => {
            problems.add(
                "library",
                format!("is longer than {} characters", script::MAX_LIBRARY),
            );
            None
        }
        Some(_) => {
            problems.add("library", "must be a string of JavaScript");
            None
        }
    };
    let code = match map.get("code") {
        Some(Value::String(code)) => code.clone(),
        None | Some(Value::Null) if library.is_some() || !clear.is_empty() => String::new(),
        _ => {
            problems.add(
                "code",
                "is required: the JavaScript program to run, as a string",
            );
            String::new()
        }
    };
    if code.chars().count() > script::MAX_SOURCE {
        problems.add(
            "code",
            format!("is longer than {} characters", script::MAX_SOURCE),
        );
    }
    let revision = match map.get("revision") {
        None | Some(Value::Null) => None,
        Some(Value::Number(n)) => n.as_u64().or_else(|| {
            n.as_f64()
                .filter(|f| f.fract() == 0.0 && *f >= 0.0)
                .map(|f| f as u64)
        }),
        Some(Value::String(text)) => text.trim().parse().ok(),
        Some(_) => None,
    };
    if map.contains_key("revision")
        && !matches!(map.get("revision"), None | Some(Value::Null))
        && revision.is_none()
    {
        problems.add("revision", "expected a whole number");
    }
    if clear.iter().any(|c| c == "library")
        && library.as_deref().is_some_and(|text| !text.is_empty())
    {
        problems.add(
            "clear",
            "library and clear: [\"library\"] conflict: give one or the other",
        );
    }
    // Editor and live runs keep the default unless they ask for less (script_limits.rs explains why).
    let timeout_ms = match script_limits::scoped_timeout_ms(map.get("timeout_ms")) {
        Ok(ms) => ms,
        Err(message) => {
            problems.add("timeout_ms", message);
            script::MAX_TIMEOUT_MS
        }
    };
    problems.check()?;
    Ok(Parsed {
        code,
        library,
        reset,
        keep,
        revision,
        clear,
        timeout_ms,
    })
}

/// Which kept state is over its bound, if either is.
fn oversized(memory: &Map<String, Value>, session: Option<&Vec<u8>>) -> Option<&'static str> {
    let bytes = serde_json::to_vec(&Value::Object(memory.clone())).map_or(usize::MAX, |b| b.len());
    if bytes > script::MAX_MEMORY_BYTES {
        return Some("memory");
    }
    if session.is_some_and(|s| s.len() > MAX_SESSION_BYTES) {
        return Some("session");
    }
    None
}

/// The host a scoped program sees. It wraps the caller's host (which keeps rendering and
/// storing assets for the draft) and removes everything a script must not reach.
struct ScopedHost<'a> {
    inner: &'a mut dyn Host,
    changes: Vec<Change>,
    looks: Vec<Rect>,
    /// Whether this run may call `canvas.generate_image`: the editor agent's run only (live
    /// windows and the Automation panel's scripts may not).
    generation: bool,
}

impl ScopedHost<'_> {
    /// Announces what a successful (or kept) run did. A rolled-back run flushes nothing.
    fn flush(&mut self) {
        for change in std::mem::take(&mut self.changes) {
            self.inner.strokes_added(&change);
        }
        for world in std::mem::take(&mut self.looks) {
            self.inner.looked(world);
        }
    }
}

impl Host for ScopedHost<'_> {
    fn look(&mut self, request: &super::LookRequest) -> Result<Vec<u8>, String> {
        self.inner.look(request)
    }

    fn export(
        &mut self,
        _document: &crate::scene::Document,
        _request: &super::ExportRequest,
    ) -> Result<Value, String> {
        Err("Export is not available inside a scoped script".into())
    }

    fn read_image(&mut self, source: &ImageSource) -> Result<Vec<u8>, String> {
        match source {
            ImageSource::Path(_) => Err(
                "Files cannot be read inside a scoped script; send image bytes or use an asset already in the drawing"
                    .into(),
            ),
            _ => self.inner.read_image(source),
        }
    }

    fn place_image(&mut self, bytes: &[u8], extension: &str) -> Result<String, String> {
        self.inner.place_image(bytes, extension)
    }

    fn strokes_added(&mut self, change: &Change) {
        self.changes.push(change.clone());
    }

    fn looked(&mut self, world: Rect) {
        self.looks.push(world);
    }

    fn stamp_folder(&self) -> Option<std::path::PathBuf> {
        self.inner.stamp_folder()
    }

    fn generate_image(&mut self, request: &super::GenerateImageRequest) -> Result<Vec<u8>, String> {
        if self.generation {
            return self.inner.generate_image(request);
        }
        Err("Image generation is not available inside a scoped script".into())
    }

    /// Only the read-only discovery calls are answered in a scoped run (crtalo.skill, crtalo.style,
    /// crtalo.styles.list, crtalo.templates.list, crtalo.packs, crtalo.help, crtalo.progress);
    /// every other service function changes outside the draft, so it is refused.
    fn service(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        match name {
            "skill" => super::script_service::skill(args),
            "style" => super::script_service::style(args),
            "styles.list" => super::script_service::styles_list(args),
            "templates.list" => super::script_service::templates_list(args),
            "packs" => super::script_service::packs(args),
            "help" => super::script_checks::help(args),
            "progress" => Ok(json!({"ok": true, "progress": false})),
            other => Err(format!(
                "crtalo.{other} is not available inside this scoped script. crtalo.skill, crtalo.style, crtalo.styles.list, crtalo.templates.list and crtalo.packs only read the skill, styles, templates and packs; open, export, import and other service calls change things outside this draft and are refused in this run. Nothing was changed."
            )),
        }
    }

    fn mark(&self) -> (usize, usize) {
        (self.changes.len(), self.looks.len())
    }

    fn rewind(&mut self, mark: (usize, usize)) {
        self.changes.truncate(mark.0);
        self.looks.truncate(mark.1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas_api::testing::Recorder;
    use crate::scene::{Document, Element};

    fn boxed(id: &str, x: f32, y: f32, locked: bool) -> Element {
        let mut e = Element::new("rect", x, y);
        e.id = id.into();
        (e.x, e.y, e.w, e.h) = (x, y, 100.0, 100.0);
        e.locked = locked;
        e
    }

    // An editor draft at revision 7: a selected and editable, b present but not
    // selected, locked selected but locked, all inside the region around a.
    fn editor() -> Draft {
        let mut doc = Document::default();
        doc.elements.push(boxed("a", 0.0, 0.0, false));
        doc.elements.push(boxed("b", 400.0, 0.0, false));
        doc.elements.push(boxed("locked", 100.0, 100.0, true));
        let selection = vec!["a".to_string(), "locked".to_string()];
        let mut draft = scoped_draft(
            doc,
            7,
            &selection,
            &[],
            Some([-100.0, -100.0, 300.0, 300.0]),
        );
        draft.brief = "test".into();
        draft
    }

    fn on() -> ScopedScriptSession {
        script::force_enabled(Some(true));
        force_scoped_on(Some(true));
        ScopedScriptSession::new("test-job")
    }

    fn off() {
        script::force_enabled(None);
        force_scoped_on(None);
    }

    #[test]
    fn disabled_scripting_refuses_and_changes_nothing() {
        let _guard = test_lock();
        script::force_enabled(Some(false));
        force_scoped_on(Some(false));
        let mut draft = editor();
        let before = draft.document.clone();
        let mut host = Recorder::default();
        let mut session = ScopedScriptSession::new("off-job");
        let result = session.run_code(
            &mut draft,
            "canvas.shapes({shapes:[{id:'n1',kind:'rect',at:[10,10],box:[20,20]}]})",
            &mut host,
        );
        assert!(result.error, "{}", result.value);
        assert!(
            result.value.to_string().contains("not enabled"),
            "{}",
            result.value
        );
        assert_eq!(draft.document, before);
        assert_eq!(draft.steps, 0);
        assert!(host.changes.is_empty());
        off();
    }

    #[test]
    fn a_successful_run_draws_flushes_and_remembers_within_the_job() {
        let _guard = test_lock();
        let mut draft = editor();
        let mut host = Recorder::default();
        let mut session = on();
        let result = session.run(
            &mut draft,
            &json!({
                "revision": 7,
                "library": "function step() { return {id:'n1',kind:'rect',at:[10,10],box:[20,20]} }",
                "code": "canvas.shapes({shapes:[step()]}); memory.set('colour', '#ff0000'); console.log('drew'); return memory.get('colour')",
            }),
            &mut host,
        );
        assert!(!result.error, "{}", result.value);
        assert_eq!(result.value["value"], json!("#ff0000"));
        assert_eq!(result.value["scoped"], true);
        assert!(draft.element("n1").is_some());
        assert!(!host.changes.is_empty(), "a kept run announces its strokes");
        // The next call in the same job sees the library and the memory.
        let mut host2 = Recorder::default();
        let again = session.run_code(
            &mut draft,
            "step().id + ':' + memory.get('colour')",
            &mut host2,
        );
        assert!(!again.error, "{}", again.value);
        assert_eq!(again.value["value"], json!("n1:#ff0000"));
        // A different job starts clean: no memory.
        let mut fresh = ScopedScriptSession::new("fresh-job");
        let other = fresh.run_code(
            &mut editor(),
            "memory.get('colour')",
            &mut Recorder::default(),
        );
        assert_eq!(other.value["value"], Value::Null);
        off();
    }

    #[test]
    fn a_failed_run_by_default_rolls_back_draft_and_session_and_announces_nothing() {
        let _guard = test_lock();
        let mut draft = editor();
        let before = draft.document.clone();
        let mut host = Recorder::default();
        let mut session = on();
        let result = session.run_code(
            &mut draft,
            "canvas.shapes({shapes:[{id:'n1',kind:'rect',at:[10,10],box:[20,20]}]}); memory.set('x', 1); throw new Error('boom')",
            &mut host,
        );
        assert!(result.error, "{}", result.value);
        assert_eq!(result.value["rolled_back"], true);
        assert_eq!(draft.document, before);
        assert_eq!(draft.steps, 0);
        assert!(
            host.changes.is_empty(),
            "a rolled-back run must not announce strokes"
        );
        assert!(session.memory_keys().is_empty());
        off();
    }

    #[test]
    fn on_error_keep_saves_the_checkpoint_in_memory_only() {
        let _guard = test_lock();
        let mut draft = editor();
        let mut host = Recorder::default();
        let mut session = on();
        let result = session.run(
            &mut draft,
            &json!({"on_error":"keep","code":"canvas.shapes({shapes:[{id:'n1',kind:'rect',at:[10,10],box:[20,20]}]}); memory.set('x', 1); throw new Error('late')"}),
            &mut host,
        );
        assert!(
            result.error,
            "a kept failure is still the run failure: {}",
            result.value
        );
        assert_eq!(result.value["kept"], true);
        assert!(draft.element("n1").is_some());
        assert!(!host.changes.is_empty());
        assert_eq!(session.memory_keys(), vec!["x".to_string()]);
        off();
    }

    #[test]
    fn scope_region_and_locks_still_bind_every_inner_call() {
        let _guard = test_lock();
        let mut session = on();
        // b is on the canvas but not selected: the scope refuses, and nothing changes.
        let mut draft = editor();
        let before = draft.document.clone();
        let result = session.run_code(
            &mut draft,
            "canvas.revise({move:[{ids:['b'],by:[10,0]}]})",
            &mut Recorder::default(),
        );
        assert!(result.error, "{}", result.value);
        assert_eq!(draft.document, before);
        // Outside the region: refused.
        let result = session.run_code(
            &mut draft,
            "canvas.shapes({shapes:[{id:'far',kind:'rect',at:[900,900],box:[20,20]}]})",
            &mut Recorder::default(),
        );
        assert!(result.error, "{}", result.value);
        assert_eq!(draft.document, before);
        // A locked element may not be moved even though it is selected.
        let result = session.run_code(
            &mut draft,
            "canvas.revise({move:[{ids:['locked'],by:[10,0]}]})",
            &mut Recorder::default(),
        );
        assert!(result.error, "{}", result.value);
        assert_eq!(draft.document, before);
        // The selected, unlocked element may be moved.
        let mut host = Recorder::default();
        let result = session.run_code(
            &mut draft,
            "canvas.revise({move:[{ids:['a'],by:[10,0]}]})",
            &mut host,
        );
        assert!(!result.error, "{}", result.value);
        assert_ne!(draft.document, before);
        off();
    }

    #[test]
    fn element_id_targets_still_obey_scope_and_locks_inside_a_script() {
        // `element_id` is only a spelling: the scoped draft's selection, region and
        // locks check the chart it names exactly as they check a revise id.
        use crate::scene::ChartData;
        let _guard = test_lock();
        let mut session = on();
        let chart = |id: &str, x: f32, locked: bool| {
            let mut e = boxed(id, x, 0.0, locked);
            e.kind = "chart".into();
            (e.w, e.h) = (300.0, 200.0);
            e.chart = Some(ChartData {
                text: "chart bar\ndata\nQuarter,Sales\nQ1,120\n".into(),
                reveal: None,
            });
            e
        };
        let doc = Document {
            elements: vec![
                chart("picked", 0.0, false),
                chart("locked", 400.0, true),
                chart("other", 800.0, false),
            ],
            ..Document::default()
        };
        let selection = vec!["picked".to_string(), "locked".to_string()];
        let mut draft = scoped_draft(
            doc,
            7,
            &selection,
            &[],
            Some([-100.0, -100.0, 1300.0, 400.0]),
        );
        let before = draft.document.clone();

        // Not selected: refused, and nothing changes.
        let refused = session.run_code(
            &mut draft,
            "canvas.chart_edit({element_id:'other', ops:[{op:'set_type', type:'line'}]})",
            &mut Recorder::default(),
        );
        assert!(refused.error, "{}", refused.value);
        assert!(
            refused
                .value
                .to_string()
                .contains("outside what this request may change"),
            "{}",
            refused.value
        );
        assert_eq!(draft.document, before);

        // Selected but locked: refused the same way.
        let refused = session.run_code(
            &mut draft,
            "canvas.chart_edit({element_id:'locked', ops:[{op:'set_type', type:'line'}]})",
            &mut Recorder::default(),
        );
        assert!(refused.error, "{}", refused.value);
        assert!(
            refused.value.to_string().contains("is locked"),
            "{}",
            refused.value
        );
        assert_eq!(draft.document, before);

        // Selected and unlocked: the same spelling edits it.
        let edited = session.run_code(
            &mut draft,
            "canvas.chart_edit({element_id:'picked', ops:[{op:'set_type', type:'line'}]})",
            &mut Recorder::default(),
        );
        assert!(!edited.error, "{}", edited.value);
        assert!(
            draft
                .element("picked")
                .unwrap()
                .chart
                .as_ref()
                .unwrap()
                .text
                .starts_with("chart line")
        );
        off();
    }

    #[test]
    fn stale_revision_headless_and_finished_drafts_are_refused_before_anything_runs() {
        let _guard = test_lock();
        let mut session = on();
        let mut draft = editor();
        let before = draft.document.clone();
        let stale = session.run(
            &mut draft,
            &json!({"revision": 99, "code": "canvas.shapes({shapes:[{id:'n1',kind:'rect',at:[10,10],box:[20,20]}]})"}),
            &mut Recorder::default(),
        );
        assert!(
            stale.error && stale.value.to_string().contains("revision 7"),
            "{stale:?}"
        );
        assert_eq!(draft.document, before);
        let mut headless = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        let refused = session.run_code(&mut headless, "1", &mut Recorder::default());
        assert!(
            refused.error && refused.value.to_string().contains("headless"),
            "{refused:?}"
        );
        let mut finished = editor();
        finished.finished = Some("done".into());
        let refused = session.run_code(&mut finished, "1", &mut Recorder::default());
        assert!(refused.error, "{refused:?}");
        off();
    }

    #[test]
    fn a_script_cannot_recurse_generate_or_read_files() {
        let _guard = test_lock();
        let mut session = on();
        // canvas.finish is no longer refused: it is the editor and live run's terminal step (see
        // the_editor_agent_finishes_and_generates_in_its_own_script).
        for code in [
            "canvas.script({code: '1'})",
            "canvas.generate_image({prompt: 'a cat'})",
            "canvas.export({format: 'png'})",
            "canvas.canvas_open({title: 'x'})",
        ] {
            let mut draft = editor();
            let before = draft.document.clone();
            let mut host = Recorder::default();
            let result = session.run_code(&mut draft, code, &mut host);
            assert!(result.error, "{code} should fail: {}", result.value);
            assert_eq!(draft.document, before, "{code}");
            assert!(host.changes.is_empty(), "{code}");
        }
        // Even a tool a program may call cannot read a file by path through the wrapper.
        let mut draft = editor();
        let before = draft.document.clone();
        let result = session.run_code(
            &mut draft,
            "canvas.place({image: '/tmp/secret.png', at: [10, 10]})",
            &mut Recorder::default(),
        );
        assert!(result.error, "{}", result.value);
        assert!(
            result.value.to_string().contains("cannot be read"),
            "{}",
            result.value
        );
        // The wrapper itself refuses paths and generation even on a permissive host.
        let mut recorder = Recorder::default();
        let mut wrapper = ScopedHost {
            inner: &mut recorder,
            changes: Vec::new(),
            looks: Vec::new(),
            generation: false,
        };
        let path_error = wrapper
            .read_image(&ImageSource::Path(std::path::PathBuf::from(
                "/tmp/secret.png",
            )))
            .unwrap_err();
        assert!(
            path_error.contains("Files cannot be read inside a scoped script"),
            "{path_error}"
        );
        assert!(
            wrapper
                .generate_image(&super::super::GenerateImageRequest {
                    prompt: "x".into(),
                    model: None,
                    images: Vec::new(),
                    aspect: None,
                    resolution: None
                })
                .is_err()
        );
        assert_eq!(draft.document, before);
        off();
    }

    #[test]
    fn placeholder_optional_fields_are_absent_and_the_run_proceeds() {
        let _guard = test_lock();
        let mut session = on();
        let mut draft = editor();
        let result = session.run(
            &mut draft,
            &json!({
                "code": "canvas.shapes({shapes:[{id:'p1',kind:'rect',at:[10,10],box:[20,20]}]}); return canvas.ids()",
                "id": "",
                "revision": 0,
                "library": "",
                "clear": [],
                "on_error": "",
                "reset": false,
                "timeout_ms": null
            }),
            &mut Recorder::default(),
        );
        assert!(!result.error, "{}", result.value);
        assert!(
            result.value["value"]
                .as_array()
                .is_some_and(|ids| ids.contains(&json!("p1"))),
            "{}",
            result.value
        );
    }

    #[test]
    fn bad_arguments_and_oversized_state_change_nothing() {
        let _guard = test_lock();
        let mut session = on();
        let mut draft = editor();
        let before = draft.document.clone();
        for args in [
            json!({}),
            json!({"code": 5}),
            json!({"code": "1", "on_error": "sometimes"}),
            json!({"code": "1", "id": "nope"}),
            json!({"code": "x".repeat(script::MAX_SOURCE + 1)}),
            json!({"code": "1", "library": "x".repeat(script::MAX_LIBRARY + 1)}),
            json!({"code": "1", "revision": "soon"}),
        ] {
            let result = session.run(&mut draft, &args, &mut Recorder::default());
            assert!(result.error, "{args} should be refused: {}", result.value);
        }
        assert_eq!(draft.document, before);
        assert_eq!(draft.steps, 0);
        // Memory already over the bound cannot be carried into a saved session state.
        let mut bloated = ScopedScriptSession::new("bloated");
        bloated
            .context
            .memory
            .insert("big".into(), json!("x".repeat(script::MAX_MEMORY_BYTES)));
        let result = bloated.run_code(
            &mut draft,
            "canvas.shapes({shapes:[{id:'n1',kind:'rect',at:[10,10],box:[20,20]}]})",
            &mut Recorder::default(),
        );
        assert!(result.error, "{}", result.value);
        assert_eq!(draft.document, before);
        assert!(oversized(&bloated.context.memory, None).is_some());
        off();
    }

    #[test]
    fn the_console_helper_reports_logs_and_selection_scopes_the_draft() {
        let _guard = test_lock();
        let mut session = on();
        let mut draft = editor();
        let mut lines: Vec<String> = Vec::new();
        let mut host = Recorder::default();
        let run = session.run_console(
            &mut draft,
            "console.log('one'); console.log('two'); canvas.state()",
            &mut host,
            &mut |line| lines.push(line.to_owned()),
        );
        assert!(run.ok, "{}", run.result.value);
        assert_eq!(lines, vec!["one".to_string(), "two".to_string()]);
        assert_eq!(run.logs.len(), 2);
        assert_eq!(
            scoped_draft(Document::default(), 3, &["a".into()], &[], None).selection,
            vec!["a".to_string()]
        );
        session.forget();
        assert!(session.library().is_empty() && session.memory_keys().is_empty());
        off();
    }

    #[test]
    fn granular_clears_apply_to_the_job_checkpoint_only() {
        let _guard = test_lock();
        let mut session = on();
        let mut draft = editor();
        let seeded = session.run(
            &mut draft,
            &json!({"code": "memory.set('a', 1); return helper()", "library": "function helper() { return 7 }"}),
            &mut Recorder::default(),
        );
        assert!(!seeded.error, "{}", seeded.value);
        assert_eq!(seeded.value["value"], json!(7));
        // Clearing memory alone leaves the library working in this job.
        let cleared = session.run(
            &mut draft,
            &json!({"code": "return [memory.get('a'), helper()]", "clear": ["memory"]}),
            &mut Recorder::default(),
        );
        assert!(!cleared.error, "{}", cleared.value);
        assert_eq!(cleared.value["value"], json!([null, 7]));
        assert_eq!(cleared.value["clear"], json!(["memory"]));
        assert_eq!(cleared.value["clear_persisted"], true);
        // A rolled-back run clears nothing: the library survives in the job. (Scoped
        // runs default to rollback, and the cleared library is gone within that run,
        // so helper() itself is what fails it.)
        let failed = session.run(
            &mut draft,
            &json!({"code": "return helper()", "clear": ["library"]}),
            &mut Recorder::default(),
        );
        assert!(failed.error, "{}", failed.value);
        assert_eq!(failed.value["clear_persisted"], false);
        let still = session.run_code(&mut draft, "return helper()", &mut Recorder::default());
        assert!(!still.error, "{}", still.value);
        assert_eq!(still.value["value"], json!(7));
        // A clear-only call (no code) drops the library for the job.
        let gone = session.run(
            &mut draft,
            &json!({"clear": ["library"]}),
            &mut Recorder::default(),
        );
        assert!(!gone.error, "{}", gone.value);
        assert_eq!(gone.value["clear_persisted"], true);
        let broken = session.run_code(&mut draft, "return helper()", &mut Recorder::default());
        assert!(broken.error, "{}", broken.value);
        // Bad clears, a library/clear conflict and a preview flag are all refused
        // before anything runs: previews stay headless-only, never bypassed here.
        for arguments in [
            json!({"code": "return 1", "clear": ["bogus"]}),
            json!({"code": "return 1", "clear": "memory"}),
            json!({"code": "return 1", "clear": [1]}),
            json!({"code": "return 1", "library": "function g() {}", "clear": ["library"]}),
            json!({"code": "return 1", "preview": true}),
        ] {
            let refused = session.run(&mut draft, &arguments, &mut Recorder::default());
            assert!(refused.error, "{arguments}: {}", refused.value);
        }
        off();
    }

    #[test]
    fn auto_layout_preview_inside_a_scoped_script_plans_without_touching_the_draft() {
        // Native auto_layout preview semantics hold inside scripts too: preview:true
        // returns positions and changes nothing, preview:false applies the layout.
        let _guard = test_lock();
        let mut session = on();
        let mut doc = Document::default();
        doc.elements.push(boxed("a", 600.0, 600.0, false));
        doc.elements.push(boxed("b", 0.0, 700.0, false));
        let mut draft = scoped_draft(doc, 7, &[], &[], None);
        let before = draft.document.clone();
        let planned = session.run_code(
            &mut draft,
            "const p = canvas.auto_layout({kind:'flow', direction:'tb', ids:['a','b'], preview:true}); return p",
            &mut Recorder::default(),
        );
        assert!(!planned.error, "{}", planned.value);
        assert_eq!(
            planned.value["value"]["preview"],
            json!(true),
            "{}",
            planned.value
        );
        assert!(
            planned.value["value"]["positions"]["a"].is_array(),
            "{}",
            planned.value
        );
        let planned_a = planned.value["value"]["positions"]["a"].clone();
        let planned_b = planned.value["value"]["positions"]["b"].clone();
        assert_eq!(draft.document, before, "preview changed the draft");
        assert_eq!(draft.revision, 7, "preview spent a revision");
        let applied = session.run_code(
            &mut draft,
            "const p = canvas.auto_layout({kind:'flow', direction:'tb', ids:['a','b'], preview:false}); return p.preview",
            &mut Recorder::default(),
        );
        assert!(!applied.error, "{}", applied.value);
        assert_eq!(applied.value["value"], json!(false), "{}", applied.value);
        let a = draft.element("a").unwrap();
        let b = draft.element("b").unwrap();
        assert_eq!(
            (a.x as f64, a.y as f64),
            (
                planned_a[0].as_f64().unwrap(),
                planned_a[1].as_f64().unwrap()
            ),
            "preview:false did not apply the planned layout"
        );
        assert_eq!(
            (b.x as f64, b.y as f64),
            (
                planned_b[0].as_f64().unwrap(),
                planned_b[1].as_f64().unwrap()
            ),
            "preview:false did not apply the planned layout"
        );
        assert_ne!((a.x, a.y), (600.0, 600.0), "preview:false did not move a");
        off();
    }

    /// A whole-drawing editor draft (no selection, no region), keeping the
    /// base allocation so a test can tell whether anything rebased it.
    fn whole_editor() -> Draft {
        let mut doc = Document::default();
        doc.elements.push(boxed("a", 0.0, 0.0, false));
        doc.elements.push(boxed("b", 400.0, 0.0, false));
        scoped_draft(doc, 7, &[], &[], None)
    }

    #[test]
    fn a_scoped_script_library_only_change_keeps_the_base_and_commits_as_one_step() {
        // The scoped engine runs inner calls without rebasing the draft
        // (Progress::tool rebases headless drafts only), so a library-only
        // program still diffs against the original base: its token reaches
        // the final patch instead of becoming the new base and vanishing.
        let _guard = test_lock();
        let mut session = on();
        let mut draft = whole_editor();
        let base_doc = (*draft.base).clone();
        let base_arc = draft.base.clone();
        let result = session.run_code(
            &mut draft,
            "canvas.components({op:'define_token',name:'Brand',value:'#112233'}); return 1",
            &mut Recorder::default(),
        );
        assert!(!result.error, "{}", result.value);
        assert!(
            std::sync::Arc::ptr_eq(&draft.base, &base_arc),
            "the scoped run preserved the original base"
        );
        assert!(draft.base.tokens.is_empty());
        let patch = draft
            .patch("scoped")
            .expect("a library-only script change is a patch, not a no-op");
        assert!(patch.upsert_elements.is_empty() && patch.delete_ids.is_empty());
        assert_eq!(patch.tokens.as_ref().unwrap().len(), 1);
        assert_eq!(patch.tokens.as_ref().unwrap()[0].name, "Brand");

        let mut store = crate::scene::Store::new(base_doc.clone()).unwrap();
        assert!(
            draft
                .scope
                .commit_rebased(&mut store, &base_doc, &patch)
                .unwrap()
        );
        assert_eq!(store.document.tokens.len(), 1);
        assert!(store.undo());
        assert_eq!(store.document, base_doc, "one undo step for the script");
        off();
    }

    #[test]
    fn an_agent_session_scripts_by_default_and_a_plain_one_still_needs_the_opt_in() {
        let _guard = test_lock();
        // No forces and no CRTALO_SCRIPT in the test process's environment: the
        // agent gate is on by default, the plain (Automation panel) gate is off.
        script::force_enabled(None);
        force_scoped_on(None);
        let mut draft = editor();
        let mut agent = ScopedScriptSession::new("agent-job").for_agent();
        let drawn = agent.run_code(
            &mut draft,
            "canvas.shapes({shapes:[{id:'n1',kind:'rect',at:[10,10],box:[20,20]}]})",
            &mut Recorder::default(),
        );
        assert!(!drawn.error, "{}", drawn.value);
        assert!(draft.element("n1").is_some());

        // The plain gate is CRTALO_SCRIPT, which only an off value turns off (scripting is on by
        // default for agents, and the plain gate follows script::enabled).
        script::force_enabled(Some(false));
        let mut plain = ScopedScriptSession::new("plain-job");
        let refused = plain.run_code(
            &mut draft,
            "canvas.shapes({shapes:[{id:'n2',kind:'rect',at:[10,10],box:[20,20]}]})",
            &mut Recorder::default(),
        );
        script::force_enabled(None);
        assert!(refused.error, "{}", refused.value);
        assert!(
            refused.value.to_string().contains("not enabled"),
            "{}",
            refused.value
        );
        assert!(draft.element("n2").is_none());

        // An explicit off (force_scoped_on stands in for CRTALO_SCRIPT=0) turns
        // agent sessions off too, with its own refusal wording.
        force_scoped_on(Some(false));
        let mut agent = ScopedScriptSession::new("agent-off").for_agent();
        let refused = agent.run_code(
            &mut draft,
            "canvas.shapes({shapes:[{id:'n3',kind:'rect',at:[10,10],box:[20,20]}]})",
            &mut Recorder::default(),
        );
        assert!(refused.error, "{}", refused.value);
        assert!(
            refused.value.to_string().contains("turned off for agents"),
            "{}",
            refused.value
        );
        assert!(draft.element("n3").is_none());
        off();
    }

    #[test]
    fn the_editor_agent_finishes_and_generates_in_its_own_script() {
        // The editor agent's run may generate an image from a script, exactly where its direct
        // generate_image tool was allowed (Profile::Editor, any mode), and its finish is the terminal
        // step. A live chat's run and a plain session may not generate.
        let _guard = test_lock();
        let mut agent = on_agent();
        let mut draft = editor();
        let generated = agent.run_code(
            &mut draft,
            "return canvas.generate_image({prompt: 'a cat'}).warnings",
            &mut Recorder::default(),
        );
        assert!(!generated.error, "{}", generated.value);
        let finished = agent.run_code(
            &mut draft,
            "canvas.shapes({shapes:[{id:'f1',kind:'rect',at:[10,10],box:[20,20]}]}); return canvas.finish({summary:'one box'})",
            &mut Recorder::default(),
        );
        assert!(!finished.error, "{}", finished.value);
        assert!(draft.element("f1").is_some());

        let mut live = Draft::new((*editor().document).clone(), 7, Profile::Live, Mode::Draw);
        let refused = agent.run_code(
            &mut live,
            "canvas.generate_image({prompt: 'a cat'})",
            &mut Recorder::default(),
        );
        assert!(refused.error, "{}", refused.value);
        assert!(
            refused
                .value
                .to_string()
                .contains("not available inside a scoped script"),
            "{}",
            refused.value
        );
        let mut plain = ScopedScriptSession::new("plain-job");
        let refused = plain.run_code(
            &mut draft,
            "canvas.generate_image({prompt: 'a cat'})",
            &mut Recorder::default(),
        );
        assert!(refused.error, "{}", refused.value);
        off();
    }

    fn on_agent() -> ScopedScriptSession {
        script::force_enabled(Some(true));
        force_scoped_on(Some(true));
        ScopedScriptSession::new("agent-job").for_agent()
    }

    #[test]
    fn a_scoped_script_mixed_element_and_library_change_commits_as_one_step() {
        // Master creation (library) plus an instance insert and a parameter
        // set (elements, naming the target by element_id, the spelling a
        // script can send) land together in the final editor patch.
        let _guard = test_lock();
        let mut session = on();
        let mut doc = Document::default();
        let mut bg = boxed("bg", 100.0, 100.0, false);
        (bg.w, bg.h) = (160.0, 48.0);
        let mut cap = Element::new("text", 110.0, 106.0);
        cap.id = "cap".into();
        (cap.x, cap.y, cap.w, cap.h) = (110.0, 106.0, 160.0, 36.0);
        cap.label = Some("Save".into());
        doc.elements.push(bg);
        doc.elements.push(cap);
        let mut draft = scoped_draft(doc, 7, &[], &[], None);
        let base_doc = (*draft.base).clone();
        let result = session.run_code(
            &mut draft,
            "canvas.components({op:'create',name:'Button',ids:['bg','cap'],parameters:[{name:'label',default:'Save'}]}); \
             var ins = canvas.components({op:'insert',master:'Button',at:[400,300],params:{label:'Go'}}); \
             canvas.components({op:'set_param',element_id:ins.root_id,name:'label',value:'Stop'}); \
             return ins.root_id",
            &mut Recorder::default(),
        );
        assert!(!result.error, "{}", result.value);
        assert!(draft.base.components.is_empty(), "the base was not rebased");
        let patch = draft.patch("scoped").expect("the mixed change is a patch");
        assert!(patch.components.is_some(), "the new master rides along");
        assert!(
            !patch.upsert_elements.is_empty(),
            "the instance rides along"
        );
        assert!(
            result.value["value"].as_str().is_some(),
            "the script read the instance root back: {}",
            result.value
        );

        let mut store = crate::scene::Store::new(base_doc.clone()).unwrap();
        assert!(
            draft
                .scope
                .commit_rebased(&mut store, &base_doc, &patch)
                .unwrap()
        );
        assert_eq!(store.document.components.len(), 1);
        assert_eq!(store.document.elements.len(), base_doc.elements.len() + 2);
        let labels: Vec<Option<String>> = store
            .document
            .elements
            .iter()
            .filter(|e| e.component.is_some())
            .map(|e| e.label.clone())
            .collect();
        assert!(
            labels.iter().any(|l| l.as_deref() == Some("Stop")),
            "the script's set_param landed: {labels:?}"
        );
        assert!(store.undo());
        assert_eq!(
            store.document, base_doc,
            "one undo step for the whole script"
        );
        assert!(!store.undo(), "exactly one step for the run");
        off();
    }

    #[test]
    fn inspect_stamps_and_components_run_inside_a_scoped_script() {
        // Parity: the script-first editor loses nothing — the read/inspect tools a
        // direct caller had are canvas.* calls inside a program.
        let _guard = test_lock();
        let mut session = on();
        let mut draft = editor();
        let before = draft.document.clone();
        let result = session.run_code(
            &mut draft,
            "const i = canvas.inspect({limit: 60}); const s = canvas.stamps({}); \
             const c = canvas.components({op: 'list'}); \
             return {inspect: typeof i, stamps: s.stamps.length, masters: c.masters.length}",
            &mut Recorder::default(),
        );
        assert!(!result.error, "{}", result.value);
        assert_eq!(result.value["value"]["inspect"], json!("object"));
        assert_eq!(result.value["value"]["stamps"], json!(0));
        assert_eq!(result.value["value"]["masters"], json!(0));
        assert_eq!(draft.document, before, "read-only tools changed the draft");
        off();
    }

    #[test]
    fn a_scoped_run_reads_a_style_and_is_refused_compile() {
        // docs/next/styles.md section 4: crtalo.style and crtalo.styles.list read in an editor run, as crtalo.skill does;
        // compiling writes a style's folder, so the run refuses it.
        let _guard = test_lock();
        let _styles = crate::styles::test_folder("scoped-style");
        let mut session = on();
        let mut draft = editor();
        let read = session.run_code(
            &mut draft,
            "return {slug: crtalo.style('default').slug, count: crtalo.styles.list().styles.length}",
            &mut Recorder::default(),
        );
        assert!(!read.error, "{}", read.value);
        assert_eq!(read.value["value"]["slug"], json!("default"));
        assert_eq!(read.value["value"]["count"], json!(1));
        let compile = session.run_code(
            &mut draft,
            "return crtalo.styles.compile({slug: 'default'})",
            &mut Recorder::default(),
        );
        assert!(compile.error, "compile must be refused: {}", compile.value);
        off();
    }

    /// An editor or live run may shorten its time limit, never lengthen it: the window holds its turn
    /// while a run goes, so a longer one would tie it up (script_limits.rs explains the cap).
    #[test]
    fn an_editor_run_may_shorten_its_limit_but_not_lengthen_it() {
        let _guard = test_lock();
        let mut session = on();
        let mut draft = editor();
        let longer = session.run(
            &mut draft,
            &json!({"code": "return 1", "timeout_ms": 30000}),
            &mut Recorder::default(),
        );
        assert!(longer.error, "{:?}", longer.value);
        assert!(
            longer.value.to_string().contains("from 1 to 20000"),
            "{}",
            longer.value
        );
        let shorter = session.run(
            &mut draft,
            &json!({"code": "return 1", "timeout_ms": 5000}),
            &mut Recorder::default(),
        );
        assert!(!shorter.error, "{:?}", shorter.value);
        assert_eq!(shorter.value["value"], json!(1), "{}", shorter.value);
        off();
    }
}

/// The validation toolkit inside a scoped run: savepoints must rewind what the host was told, fixes
/// must respect the claim, and the functions must work where the agent's drafts are (docs/next/
/// script-workspaces.md section 5, "editor and live").
#[cfg(test)]
mod checks_tests {
    use super::*;
    use crate::canvas_api::testing::Recorder;
    use crate::scene::{Document, Element};

    fn boxed(id: &str, x: f32, y: f32) -> Element {
        let mut e = Element::new("rect", x, y);
        e.id = id.into();
        (e.x, e.y, e.w, e.h) = (x, y, 100.0, 100.0);
        e
    }

    /// Editor draft: `a` selected (so editable), `b` present but not selected.
    fn editor() -> Draft {
        let mut doc = Document::default();
        doc.elements.push(boxed("a", 0.0, 0.0));
        doc.elements.push(boxed("b", 400.0, 0.0));
        let selection = vec!["a".to_string()];
        let mut draft = scoped_draft(
            doc,
            7,
            &selection,
            &[],
            Some([-100.0, -100.0, 700.0, 300.0]),
        );
        draft.brief = "test".into();
        draft
    }

    fn on() -> ScopedScriptSession {
        script::force_enabled(Some(true));
        force_scoped_on(Some(true));
        ScopedScriptSession::new("checks-job")
    }

    fn off() {
        script::force_enabled(None);
        force_scoped_on(None);
    }

    fn value_of(result: &ToolResult) -> Value {
        assert!(!result.error, "{}", result.value);
        result.value["value"].clone()
    }

    #[test]
    fn a_restore_in_a_scoped_run_rewinds_the_draft_and_what_the_host_was_told() {
        let _guard = test_lock();
        let mut draft = editor();
        let mut host = Recorder::default();
        let mut session = on();
        let result = session.run_code(
            &mut draft,
            "const sp = canvas.savepoint();
             canvas.shapes({shapes:[{id:'tryit', kind:'rect', at:[20,20], box:[60,40]}]});
             canvas.restore(sp);
             return canvas.ids();",
            &mut host,
        );
        assert_eq!(value_of(&result), json!(["a", "b"]), "{}", result.value);
        assert!(draft.element("tryit").is_none(), "the undone shape is gone");
        assert!(
            host.changes.is_empty(),
            "an announcement for an undone change must not reach the canvas: {:?}",
            host.changes.len()
        );
        // The same run without the restore does announce its change, so the test is not vacuous.
        let mut kept_host = Recorder::default();
        let mut kept = editor();
        let kept_result = on().run_code(
            &mut kept,
            "canvas.shapes({shapes:[{id:'tryit', kind:'rect', at:[20,20], box:[60,40]}]}); return 1;",
            &mut kept_host,
        );
        assert!(!kept_result.error, "{}", kept_result.value);
        assert!(!kept_host.changes.is_empty(), "a kept change is announced");
        off();
    }

    #[test]
    fn apply_fixes_in_a_scoped_run_skips_what_the_claim_excludes() {
        let _guard = test_lock();
        let mut draft = editor();
        let mut host = Recorder::default();
        let result = on().run_code(
            &mut draft,
            "return canvas.applyFixes([
               { code: 'overlap', ids: ['b'], fix: { tool: 'revise', move: [{ ids: ['b'], by: [5, 5] }] } }
             ], {});",
            &mut host,
        );
        let out = value_of(&result);
        assert_eq!(out["applied"], 0, "{out}");
        assert!(
            out["skipped"][0]["reason"]
                .as_str()
                .unwrap()
                .contains("outside this run's claim"),
            "{out}"
        );
        let b = draft.element("b").unwrap();
        assert_eq!(
            (b.x, b.y),
            (400.0, 0.0),
            "the element outside the claim did not move"
        );
        off();
    }

    #[test]
    fn help_validate_and_the_checklist_work_in_a_scoped_run_and_a_dry_run_changes_nothing() {
        let _guard = test_lock();
        let mut draft = editor();
        let before = draft.document.clone();
        let mut host = Recorder::default();
        let result = on().run_code(
            &mut draft,
            "const help = canvas.help('shapes');
             const check = canvas.validate('shapes', { shapes: [{ id: 'x', kind: 'rect', at: [0, 0], box: [9, 9] }] });
             canvas.spec.set({ checks: [{ check: 'ids_exist', ids: ['a'] }] });
             return [help.kind, check.ok, canvas.spec.check().passed];",
            &mut host,
        );
        assert_eq!(
            value_of(&result),
            json!(["tool", true, true]),
            "{}",
            result.value
        );
        assert_eq!(draft.document, before, "validate changed nothing");
        assert!(
            draft.spec.is_some(),
            "the checklist rides on the scoped draft"
        );
        off();
    }
}
