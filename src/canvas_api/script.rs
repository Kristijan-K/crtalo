//! The `script` tool: one MCP call runs a confined JavaScript program (psychoscript) against a draft.
//! See docs/next/script-tool.md. Experimental, behind `CRTALO_SCRIPT=1`.
//!
//! The program runs on a scoped worker thread, because psychoscript's host functions must be `Send + Sync` while
//! the draft and the host are borrowed. Each `canvas.<tool>` call sends a request over a channel; the calling
//! thread owns the draft and runs the tool with `super::call`, then answers. A failure keeps a
//! consistent checkpoint by default, or restores the draft when rollback is requested.

use super::script_ts;
use super::{Draft, Host, Picture, ToolResult};
use psychoscript::{Call, HostError, HostFunction, HostResult, HostValue, Limits, Runtime};
use serde_json::{Map, Value, json};
use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread;

/// The drawing tools a program may call as `canvas.<name>(args)`.
pub const TOOLS: &[&str] = &[
    "draw",
    "fill",
    "letter",
    "shapes",
    "revise",
    "place",
    "pins",
    "scenes",
    "callouts",
    "layout_align",
    "tidy",
    "auto_layout",
    "diagram",
    "picture",
    "edit_content",
    "timeline_edit",
    "chart_edit",
    "get_state",
    "look",
    // Not a tool of its own: deletes by id, group or rectangle through revise (Progress::erase).
    "erase",
];

/// The longest program accepted, in characters.
pub const MAX_SOURCE: usize = 200_000;
/// Tool calls one run may make.
pub const MAX_CALLS: usize = 2_000;
/// Pictures one result carries: the latest `canvas.look` ones.
pub const MAX_PICTURES: usize = 6;

/// Stack for the worker thread that runs the interpreter.
const WORKER_STACK: usize = 16 << 20;

/// Whether `CRTALO_SCRIPT` turns the tool on (`1`, `true` or `on`).
pub fn enabled() -> bool {
    #[cfg(test)]
    if let Some(on) = FORCED.with(std::cell::Cell::get) {
        return on;
    }
    std::env::var("CRTALO_SCRIPT")
        .is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on"))
}

#[cfg(test)]
thread_local! {
    static FORCED: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Tests: turn the tool on or off for this thread only, whatever the environment says.
#[cfg(test)]
pub fn force_enabled(on: Option<bool>) {
    FORCED.with(|f| f.set(on));
}

#[cfg(test)]
thread_local! {
    /// The engine a test asks for ("ts" or "rust") on this thread; unset, the Rust engine.
    static FORCED_ENGINE: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Tests: the engine this thread uses, "ts" or "rust", or None for the default.
#[cfg(test)]
pub(crate) fn force_engine(name: Option<&str>) {
    FORCED_ENGINE.with(|f| *f.borrow_mut() = name.map(str::to_owned));
}

/// The longest helper library kept with a drawing, in characters.
pub const MAX_LIBRARY: usize = 100_000;
/// The most bytes "memory" may hold, as JSON.
pub const MAX_MEMORY_BYTES: usize = 256 * 1024;

/// What a drawing keeps between runs: helper code run before every program, and a JSON memory.
#[derive(Debug, Default, Clone)]
pub struct Context {
    /// Source run before the program, so its functions and constants are there in every run.
    pub library: String,
    /// What the last successful run left in "memory".
    pub memory: Map<String, Value>,
    /// The TypeScript engine's saved session for this drawing (docs/next/script-ts-engine.md); None when there is none.
    pub session: Option<Vec<u8>>,
    /// Start a fresh session: the top-level declarations kept from earlier runs are dropped.
    pub reset: bool,
    /// Whether this call gave a library. A library given starts a new session with it, as the engine does.
    pub library_given: bool,
    /// The drawing's id: the engine keeps one session per key.
    pub key: String,
    /// On an uncaught error keep what ran before it (drawing, memory and session) instead of rolling back.
    pub keep: bool,
}

/// What one run did.
#[derive(Debug, Default)]
pub struct ScriptOutcome {
    pub ok: bool,
    /// What the program returned (JSON), `Value::Null` when nothing or on failure.
    pub value: Value,
    /// `{kind, message, location?}` on failure.
    pub error: Option<Value>,
    pub logs: Vec<String>,
    /// Tool calls made.
    pub calls: usize,
    /// `{call, tool}` of the tool call whose error ended the run uncaught, if that is how it ended.
    pub failed_call: Option<Value>,
    /// `{call, tool, warning}` for each warning a tool result carried.
    pub warnings: Vec<Value>,
    /// PNGs from `canvas.look`, oldest first.
    pub pictures: Vec<Picture>,
    /// "memory" as the run left it; saved after success or a kept checkpoint.
    pub memory: Map<String, Value>,
    /// The TypeScript engine's saved session after success or a kept checkpoint.
    pub session: Option<Vec<u8>>,
    /// Which engine ran: "ts" or "rust".
    pub engine: &'static str,
    /// Why the default engine did not run, for the answer.
    pub note: Option<String>,
    /// A failed run whose edits before the error were kept (on_error "keep").
    pub kept: bool,
}

/// The limits of a run, docs/next/script-tool.md section 5.
fn limits() -> Limits {
    Limits {
        timeout_ms: Some(20_000),
        max_heap_bytes: Some(128 << 20),
        max_output_bytes: Some(64 * 1024),
        // The program is checked in characters first; this bounds its bytes, at most four per character.
        max_source_bytes: Some(MAX_SOURCE * 4),
        ..Limits::default()
    }
}

/// Runs `code` with the drawing's library and memory, keeping or rolling back on failure as requested.
pub fn run_in(
    draft: &mut Draft,
    code: &str,
    context: &Context,
    host: &mut dyn Host,
) -> ScriptOutcome {
    match choose_engine() {
        Engine::Ts(runtime) => script_ts::run(
            &runtime,
            draft,
            code,
            context,
            host,
            &script_ts::Timing::standard(),
        ),
        Engine::Rust(note) => {
            let mut outcome = run_with(draft, code, context, host, limits());
            outcome.note = note;
            outcome
        }
    }
}

/// The engine a run uses: the TypeScript one with its runtime, or the Rust one with the reason.
enum Engine {
    Ts(PathBuf),
    Rust(Option<String>),
}

/// Why the Rust engine ran when the TypeScript one could not.
const NO_RUNTIME: &str =
    "no JavaScript runtime found; ran the Rust engine, so top-level declarations do not persist";

/// The default is the TypeScript engine (docs/next/script-ts-engine.md section 5); the Rust one when
/// CRTALO_SCRIPT_ENGINE is "rust" or no JavaScript runtime is found.
fn choose_engine() -> Engine {
    if engine_setting() == "rust" {
        return Engine::Rust(None);
    }
    match script_ts::runtime() {
        Some(runtime) => Engine::Ts(runtime),
        None => Engine::Rust(Some(NO_RUNTIME.into())),
    }
}

/// CRTALO_SCRIPT_ENGINE, trimmed and lower case; empty when unset.
#[cfg(not(test))]
pub(crate) fn engine_setting() -> String {
    std::env::var("CRTALO_SCRIPT_ENGINE")
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

/// Tests use the Rust engine unless a test asks otherwise, so the machine's runtimes do not change them.
#[cfg(test)]
pub(crate) fn engine_setting() -> String {
    FORCED_ENGINE
        .with(|f| f.borrow().clone())
        .unwrap_or_else(|| "rust".into())
}

/// `run_in` with the given limits, so a test can make a timeout short.
fn run_with(
    draft: &mut Draft,
    code: &str,
    context: &Context,
    host: &mut dyn Host,
    limits: Limits,
) -> ScriptOutcome {
    if let Some(refused) = too_long_outcome(code, "rust") {
        return refused;
    }
    let before = draft.clone();
    // The library runs first, as part of the same program, so what it declares is in scope.
    let offset = if context.library.is_empty() {
        0
    } else {
        context.library.matches('\n').count() as u32 + 1
    };
    let source = if context.library.is_empty() {
        code.to_owned()
    } else {
        format!("{}\n{code}", context.library)
    };
    let memory = Arc::new(Mutex::new(context.memory.clone()));
    let (requests, inbox) = mpsc::channel::<Request>();
    let mut progress = Progress::default();
    let kept = memory.clone();
    let finished = thread::scope(|scope| {
        let worker = thread::Builder::new()
            .stack_size(WORKER_STACK)
            .spawn_scoped(scope, move || execute(requests, &source, kept, limits));
        match worker {
            Ok(worker) => {
                // The loop ends when the worker drops its senders, which happens when the runtime is gone.
                for request in inbox {
                    progress.serve(draft, host, request);
                }
                worker.join().unwrap_or_else(|_| {
                    Finished::failed("Panic", "the script stopped unexpectedly")
                })
            }
            Err(e) => Finished::failed(
                "Internal",
                format!("could not start the script thread: {e}"),
            ),
        }
    });
    let logs = finished.logs;
    let result = match finished.result {
        Ok(value) => Ok(Completed {
            value,
            memory: memory.lock().map(|m| m.clone()).unwrap_or_default(),
            session: None,
        }),
        Err(mut failure) => {
            failure.relocate(offset);
            failure.partial = Some(Partial {
                memory: memory.lock().map(|m| m.clone()).unwrap_or_default(),
                session: None,
            });
            Err(failure)
        }
    };
    conclude(progress, draft, before, result, logs, "rust", context.keep)
}

/// The outcome of a program longer than MAX_SOURCE, refused before anything runs.
pub(super) fn too_long_outcome(code: &str, engine: &'static str) -> Option<ScriptOutcome> {
    if code.chars().count() <= MAX_SOURCE {
        return None;
    }
    Some(ScriptOutcome {
        ok: false,
        error: Some(json!({
            "kind": "SourceTooLong",
            "message": format!("the program is longer than {MAX_SOURCE} characters"),
        })),
        engine,
        ..ScriptOutcome::default()
    })
}

/// What a run that ended well left: the program's value, its memory and the engine's saved session.
pub(super) struct Completed {
    pub(super) value: Value,
    pub(super) memory: Map<String, Value>,
    pub(super) session: Option<Vec<u8>>,
}

/// The outcome of a run from how it ended, its logs and its tool calls. A failure is kept only
/// with a complete checkpoint; otherwise the draft goes back to `before`.
pub(super) fn conclude(
    progress: Progress,
    draft: &mut Draft,
    before: Draft,
    result: Result<Completed, Failure>,
    logs: Vec<String>,
    engine: &'static str,
    keep: bool,
) -> ScriptOutcome {
    let calls = progress.calls;
    match result {
        Ok(done) => ScriptOutcome {
            ok: true,
            value: done.value,
            logs,
            calls,
            warnings: collapse(progress.warnings, progress.last_look),
            pictures: progress.pictures,
            memory: done.memory,
            session: done.session,
            engine,
            ..ScriptOutcome::default()
        },
        Err(failure) => {
            // Keep what ran before the error, unless the run asked to be all or nothing or nothing ran.
            // A lost engine cannot give us its memory or session. Keeping only the drawing
            // would silently pair it with stale state (or even erase the old memory).
            let kept = keep && !failure.in_library && failure.partial.is_some();
            if !kept {
                *draft = before;
            }
            let (memory, session) = match (kept, &failure.partial) {
                (true, Some(partial)) => (partial.memory.clone(), partial.session.clone()),
                _ => (Map::new(), None),
            };
            // The uncaught error is the failed tool call's when it carries that call's message.
            let failed_call = progress
                .last_error
                .as_ref()
                .filter(|(_, _, text, _)| failure.message.contains(text.as_str()))
                .map(|(call, tool, _, problems)| {
                    let mut failed = json!({"call": call, "tool": tool});
                    if let Some(problems) = problems {
                        failed["problems"] = problems.clone();
                    }
                    failed
                });
            ScriptOutcome {
                ok: false,
                logs,
                calls,
                failed_call,
                pictures: progress.pictures,
                error: Some(failure.to_json()),
                engine,
                kept,
                memory,
                session,
                ..ScriptOutcome::default()
            }
        }
    }
}

/// The MCP answer for an outcome: the JSON of docs/next/script-tool.md section 3, the last two pictures, isError on failure.
pub fn tool_result(outcome: &ScriptOutcome, revision: u64) -> ToolResult {
    let body = if outcome.ok {
        json!({
            "ok": true,
            "value": outcome.value,
            "logs": outcome.logs,
            "calls": outcome.calls,
            "warnings": outcome.warnings,
            "revision": revision,
        })
    } else {
        let mut body = json!({
            "ok": false,
            "rolled_back": !outcome.kept,
            "error": outcome.error.clone().unwrap_or(Value::Null),
            "logs": outcome.logs,
            "calls": outcome.calls,
            "revision": revision,
        });
        if let Some(failed) = &outcome.failed_call {
            body["failed_call"] = failed.clone();
        }
        if outcome.kept {
            body["kept"] = json!(true);
            let state = if outcome.engine == "ts" {
                "the drawing, memory and the session's declarations"
            } else {
                "the drawing and memory (Rust has no persistent session)"
            };
            body["say"] = json!(format!(
                "What ran before the error is kept and saved: {state}. Fix the failing line and run only the rest with the latest revision; erase or revise anything wrong rather than starting over."
            ));
        }
        body
    };
    let start = outcome.pictures.len().saturating_sub(MAX_PICTURES);
    ToolResult {
        value: body,
        pictures: outcome.pictures[start..].to_vec(),
        error: !outcome.ok,
    }
}

/// What the worker thread sends back: the program's value or its failure, and its logs.
struct Finished {
    result: Result<Value, Failure>,
    logs: Vec<String>,
}

impl Finished {
    fn failed(kind: &str, message: impl Into<String>) -> Self {
        Self {
            result: Err(Failure {
                kind: kind.to_owned(),
                message: message.into(),
                location: None,
                in_library: false,
                partial: None,
            }),
            logs: Vec::new(),
        }
    }
}

/// A failed run's diagnostic, in plain Rust types so it can cross the thread boundary.
pub(super) struct Failure {
    pub(super) kind: String,
    pub(super) message: String,
    pub(super) location: Option<(u32, u32)>,
    /// Whether it happened in the library rather than the program.
    pub(super) in_library: bool,
    /// What the run left before it failed, for on_error "keep": its memory and the engine's session.
    pub(super) partial: Option<Partial>,
}

/// What a failed run had made of memory and its session when it stopped.
pub(super) struct Partial {
    pub(super) memory: Map<String, Value>,
    pub(super) session: Option<Vec<u8>>,
}

impl Failure {
    /// A failure with no location, such as an engine that could not run.
    pub(super) fn new(kind: &str, message: impl Into<String>) -> Self {
        Self {
            kind: kind.to_owned(),
            message: message.into(),
            location: None,
            in_library: false,
            partial: None,
        }
    }
}

impl Failure {
    /// Moves lines past a library of `offset` lines back to the program's own numbering, and marks
    /// a failure inside the library as such, in the location and in the message's stack.
    fn relocate(&mut self, offset: u32) {
        if offset == 0 {
            return;
        }
        if let Some((line, column)) = self.location {
            if line > offset {
                self.location = Some((line - offset, column));
            } else {
                self.in_library = true;
            }
        }
        let mut out = String::with_capacity(self.message.len());
        let mut rest = self.message.as_str();
        while let Some(at) = rest.find("<program>:") {
            out.push_str(&rest[..at]);
            let after = &rest[at + "<program>:".len()..];
            let digits = after.chars().take_while(char::is_ascii_digit).count();
            match after[..digits].parse::<u32>() {
                Ok(line) if line > offset => {
                    out.push_str(&format!("<program>:{}", line - offset));
                }
                Ok(line) => out.push_str(&format!("<library>:{line}")),
                Err(_) => out.push_str("<program>:"),
            }
            rest = &after[digits..];
        }
        out.push_str(rest);
        self.message = out;
    }

    /// `{kind, message, location?}`, as docs/next/script-tool.md section 3 gives it.
    fn to_json(&self) -> Value {
        let mut value = json!({"kind": self.kind, "message": self.message});
        if let Some((line, column)) = self.location {
            value["location"] = json!({"line": line, "column": column});
        }
        if self.in_library {
            value["in"] = json!("library");
        }
        value
    }
}

/// What a program asked for, answered on the calling thread by `Progress::work`.
pub(super) enum Work {
    /// A drawing tool, or `get_state` behind a shorthand.
    Tool { name: String, args: Value },
    /// `canvas.element(id)`: that element, or null when there is none.
    Element { id: String },
    /// One forwarded `layout` helper (script_layout::compute): the helper name and its
    /// JSON arguments. Pure: it draws nothing and spends no tool call, as in the Rust engine.
    Layout { name: String, args: Value },
    /// `canvas.query(filters)`: every element matching the filters, against the draft itself.
    Query { args: Value },
    /// `canvas.ids()`: every element id.
    Ids,
}

/// A request from a host function on the worker thread, answered on the calling thread.
struct Request {
    work: Work,
    reply: Sender<Reply>,
}

/// A tool's value, or the message the program throws.
type Reply = Result<Value, String>;

/// Tool calls, errors and output that the calling thread keeps across one run.
#[derive(Default)]
pub(super) struct Progress {
    calls: usize,
    /// The last tool error, as (call, tool, message the program throws, the tool's problem list);
    /// cleared by a later success.
    last_error: Option<(usize, String, String, Option<Value>)>,
    warnings: Vec<Value>,
    pictures: Vec<Picture>,
    /// The call number of the latest successful look.
    last_look: Option<usize>,
}

impl Progress {
    /// Counts one call, or refuses it past the limit.
    fn start(&mut self) -> Result<usize, String> {
        if self.calls >= MAX_CALLS {
            return Err(format!("script: more than {MAX_CALLS} tool calls"));
        }
        self.calls += 1;
        Ok(self.calls)
    }

    /// Answers one request from the worker, on the calling thread, which owns the draft and host.
    fn serve(&mut self, draft: &mut Draft, host: &mut dyn Host, request: Request) {
        let answer = self.work(draft, host, request.work);
        let _ = request.reply.send(answer);
    }

    /// Does one piece of work a program asked for, and says what the program gets back.
    pub(super) fn work(&mut self, draft: &mut Draft, host: &mut dyn Host, work: Work) -> Reply {
        match work {
            Work::Tool { name, args } if name == "erase" => self.erase(draft, host, &args),
            Work::Tool { name, args } => self.tool(draft, host, &name, &args),
            Work::Element { id } => self.start().map(|_| {
                self.last_error = None;
                // Straight to the element: the old path ran a whole get_state (summary, bounds
                // and a serialization of every element up to the byte cap) to fetch one. A
                // missing element is still simply null, and still counted as a call.
                match draft.document.elements.iter().find(|e| e.id == id) {
                    Some(e) => super::query::full_element(draft, e, true, None),
                    None => Value::Null,
                }
            }),
            Work::Query { args } => {
                let call = self.start()?;
                match super::query::script_query(draft, &args) {
                    Ok(value) => {
                        self.last_error = None;
                        Ok(value)
                    }
                    Err(problems) => {
                        let text = format!("query: {problems}");
                        let list = problems.to_json()["problems"].clone();
                        self.last_error =
                            Some((call, "query".to_owned(), text.clone(), Some(list)));
                        Err(text)
                    }
                }
            }
            Work::Layout { name, args } => {
                // Pure helpers, answered by the shared Rust implementation and, as the worker-local
                // row/column/grid/center are, not counted as tool calls.
                let list = args.as_array().cloned().unwrap_or_default();
                super::script_layout::compute(&name, &list)
                    .map_err(|message| format!("layout.{name}: {message}"))
            }
            Work::Ids => self.start().map(|_| {
                let ids: Vec<&str> = draft
                    .document
                    .elements
                    .iter()
                    .map(|e| e.id.as_str())
                    .collect();
                self.last_error = None;
                json!(ids)
            }),
        }
    }

    /// `canvas.erase({ids})` or `canvas.erase({in: [x, y, w, h], kinds?})`: deletes those elements (ids or group
    /// names), or every element lying wholly inside the rectangle, through revise. One call; answers the ids.
    fn erase(&mut self, draft: &mut Draft, host: &mut dyn Host, args: &Value) -> Reply {
        let mut ids: Vec<String> = Vec::new();
        if let Some(names) = args.get("ids") {
            match names {
                Value::String(one) => ids.push(one.clone()),
                Value::Array(list) => {
                    for item in list {
                        ids.push(
                            item.as_str()
                                .ok_or("erase: ids must be strings")?
                                .to_owned(),
                        );
                    }
                }
                _ => {
                    return Err(
                        "erase: ids must be a string or a list of ids and group names".into(),
                    );
                }
            }
        }
        if let Some(area) = args.get("in") {
            let rect: Vec<f32> = area
                .as_array()
                .and_then(|a| {
                    a.iter()
                        .map(|v| {
                            v.as_f64()
                                .filter(|n| n.is_finite() && n.abs() <= f32::MAX as f64)
                                .map(|n| n as f32)
                        })
                        .collect()
                })
                .unwrap_or_default();
            let [x, y, w, h] = rect.as_slice() else {
                return Err("erase: in must be [x, y, w, h]".into());
            };
            if *w < 0.0 || *h < 0.0 {
                return Err("erase: width and height must not be negative".into());
            }
            let kinds: Vec<&str> = match args.get("kinds") {
                None => Vec::new(),
                Some(Value::Array(k)) => k
                    .iter()
                    .map(|v| v.as_str().ok_or("erase: kinds must be strings"))
                    .collect::<Result<_, _>>()?,
                Some(_) => return Err("erase: kinds must be a list of strings".into()),
            };
            let area = [*x, *y, *w, *h];
            ids.extend(
                draft
                    .document
                    .elements
                    .iter()
                    .filter(|e| e.kind != "scene" && !e.locked)
                    .filter(|e| kinds.is_empty() || kinds.contains(&e.kind.as_str()))
                    .filter(|e| {
                        let b = super::geometry::element_bounds(&draft.document, e);
                        super::geometry::inside(b, area, 0.5)
                    })
                    .map(|e| e.id.clone()),
            );
        }
        if args.get("ids").is_none() && args.get("in").is_none() {
            return Err("erase: give ids (ids or group names) or in: [x, y, w, h]".into());
        }
        ids.sort();
        ids.dedup();
        if ids.is_empty() {
            return self.start().map(|_| json!({"deleted": [], "warnings": []}));
        }
        let before: Vec<String> = draft
            .document
            .elements
            .iter()
            .map(|e| e.id.clone())
            .collect();
        let mut value = self.tool(draft, host, "revise", &json!({"delete": ids}))?;
        let deleted: Vec<&String> = before
            .iter()
            .filter(|id| draft.element(id).is_none())
            .collect();
        value["deleted"] = json!(deleted);
        Ok(value)
    }

    /// Runs one tool call and records its warnings, pictures or error.
    fn tool(&mut self, draft: &mut Draft, host: &mut dyn Host, name: &str, args: &Value) -> Reply {
        let call = self.start()?;
        let result = super::call(draft, name, args, host);
        if result.error {
            let mut message = match result.value.get("error").and_then(Value::as_str) {
                Some(text) => text.to_owned(),
                None => result.value.to_string(),
            };
            // A refused call names each wrong argument; the program and the agent need them as
            // much as a direct call does, so they go into the message and into failed_call.
            let problems = result
                .value
                .get("problems")
                .filter(|list| list.as_array().is_some_and(|l| !l.is_empty()))
                .cloned();
            if let Some(list) = problems.as_ref().and_then(Value::as_array) {
                let named: Vec<String> = list
                    .iter()
                    .map(|p| {
                        let path = p["path"].as_str().unwrap_or("");
                        let problem = p["problem"].as_str().unwrap_or("");
                        if path.is_empty() {
                            problem.to_owned()
                        } else {
                            format!("{path}: {problem}")
                        }
                    })
                    .collect();
                message = format!("{message} {}", named.join("; "));
            }
            let text = format!("{name}: {message}");
            self.last_error = Some((call, name.to_owned(), text.clone(), problems));
            return Err(text);
        }
        self.last_error = None;
        self.warnings.extend(warnings_of(call, name, &result.value));
        self.pictures.extend(result.pictures);
        // A program reads every answer the same way: warnings is always a list, empty when none.
        let mut value = result.value;
        if let Some(map) = value.as_object_mut() {
            map.entry("warnings").or_insert_with(|| json!([]));
        }
        if name == "look" {
            self.last_look = Some(call);
        }
        // Each call starts from the drawing as the last one left it, as separate tool calls do: an
        // id deleted earlier in the program is free again. The run still saves or rolls back whole.
        if draft.profile == super::Profile::Headless && draft.document != draft.base {
            draft.base = draft.document.clone();
        }
        Ok(value)
    }
}

/// Keeps the latest of each kind of warning, with how many calls repeated it, and drops a
/// "look now" warning that a later look in the same program answered.
fn collapse(warnings: Vec<Value>, last_look: Option<usize>) -> Vec<Value> {
    let kind = |w: &Value| -> String {
        let inner = &w["warning"];
        match inner.get("code").and_then(Value::as_str) {
            Some(code) => format!("{}:{code}", w["tool"].as_str().unwrap_or("")),
            None => inner.to_string(),
        }
    };
    let mut kept: Vec<Value> = Vec::new();
    for w in warnings {
        let call = w["call"].as_u64().unwrap_or(0) as usize;
        if w["warning"]["code"] == "no_look" && last_look.is_some_and(|l| l > call) {
            continue;
        }
        let k = kind(&w);
        if let Some(i) = kept.iter().position(|old| kind(old) == k) {
            let seen = kept[i]["repeated"].as_u64().unwrap_or(1) + 1;
            kept.remove(i);
            let mut w = w;
            w["repeated"] = json!(seen);
            kept.push(w);
        } else {
            kept.push(w);
        }
    }
    kept
}

/// The `warnings` (a list) or `warning` a successful tool result carried, each with its call.
fn warnings_of(call: usize, tool: &str, value: &Value) -> Vec<Value> {
    let mut found: Vec<&Value> = Vec::new();
    match value.get("warnings") {
        Some(Value::Array(list)) => found.extend(list),
        Some(Value::Null) | None => {}
        Some(other) => found.push(other),
    }
    found.extend(value.get("warning").filter(|w| !w.is_null()));
    found
        .into_iter()
        .map(|w| json!({"call": call, "tool": tool, "warning": w}))
        .collect()
}

/// The worker thread: builds the runtime with its globals, runs the program and reports the outcome in plain types.
/// Dropping the runtime at the end drops the senders, which ends the calling thread's loop.
fn execute(
    requests: Sender<Request>,
    code: &str,
    memory: Arc<Mutex<Map<String, Value>>>,
    limits: Limits,
) -> Finished {
    let runtime = Runtime::make()
        .globals(move |_run| {
            let mut all = globals(&requests);
            all.push(("memory", memory_object(memory.clone())));
            all
        })
        .limits(limits);
    let outcome = runtime.execute(code);
    let logs = outcome.log_lines();
    let result = outcome.json().map_err(|d| Failure {
        kind: d.kind.name().to_owned(),
        message: d.message_lossy(),
        location: d.location,
        in_library: false,
        partial: None,
    });
    Finished { result, logs }
}

/// The globals every run gets: `canvas`, `layout` (`console` is built in).
fn globals(tx: &Sender<Request>) -> Vec<(&'static str, HostValue)> {
    let mut canvas: Vec<(&str, HostValue)> = TOOLS
        .iter()
        .map(|&name| (name, HostValue::from(tool_function(tx.clone(), name))))
        .collect();
    canvas.push((
        "state",
        HostValue::from(tool_function(tx.clone(), "get_state")),
    ));
    canvas.push(("element", HostValue::from(element_function(tx.clone()))));
    canvas.push(("query", HostValue::from(query_function(tx.clone()))));
    canvas.push(("ids", HostValue::from(ids_function(tx.clone()))));
    let mut layout_entries: Vec<(&str, HostValue)> = vec![
        ("row", HostValue::from(layout_function("row", row))),
        ("column", HostValue::from(layout_function("column", column))),
        ("grid", HostValue::from(layout_function("grid", grid))),
        ("center", HostValue::from(layout_function("center", center))),
    ];
    // The remaining helpers share one Rust implementation (script_layout::compute) with
    // the TypeScript engine, which forwards its calls here instead of reimplementing them.
    for &name in super::script_layout::NAMES {
        layout_entries.push((name, HostValue::from(layout_compute_function(name))));
    }
    let layout = HostValue::object(layout_entries);
    vec![("canvas", HostValue::object(canvas)), ("layout", layout)]
}

/// "memory": get, set, delete and all over a JSON object the drawing keeps between runs. It needs
/// no drawing, so it works on the worker thread directly.
fn memory_object(memory: Arc<Mutex<Map<String, Value>>>) -> HostValue {
    let key = |args: &[HostValue]| -> Result<String, HostValue> {
        args.first()
            .and_then(HostValue::as_str)
            .map(str::to_owned)
            .ok_or_else(|| HostError::located("TypeError", "memory: give a key as a string"))
    };
    let get = {
        let memory = memory.clone();
        HostFunction::new(move |args: Vec<HostValue>, _: &Call| -> HostResult {
            let key = key(&args)?;
            let map = memory
                .lock()
                .map_err(|_| HostError::located("Error", "memory is unavailable"))?;
            Ok(map.get(&key).map_or(HostValue::Null, HostValue::from_json))
        })
    };
    let set = {
        let memory = memory.clone();
        HostFunction::new(move |args: Vec<HostValue>, _: &Call| -> HostResult {
            let key = key(&args)?;
            let value = args
                .get(1)
                .and_then(HostValue::to_json)
                .ok_or_else(|| HostError::located("TypeError", "memory.set: give a JSON value"))?;
            let mut map = memory
                .lock()
                .map_err(|_| HostError::located("Error", "memory is unavailable"))?;
            let old = map.insert(key.clone(), value.clone());
            let size = serde_json::to_vec(&*map).map_or(usize::MAX, |b| b.len());
            if size > MAX_MEMORY_BYTES {
                match old {
                    Some(old) => map.insert(key, old),
                    None => map.remove(&key),
                };
                return Err(HostError::located(
                    "RangeError",
                    format!("memory may hold at most {MAX_MEMORY_BYTES} bytes of JSON"),
                ));
            }
            Ok(HostValue::from_json(&value))
        })
    };
    let delete = {
        let memory = memory.clone();
        HostFunction::new(move |args: Vec<HostValue>, _: &Call| -> HostResult {
            let key = key(&args)?;
            let mut map = memory
                .lock()
                .map_err(|_| HostError::located("Error", "memory is unavailable"))?;
            Ok(HostValue::from(map.remove(&key).is_some()))
        })
    };
    let all = HostFunction::new(move |_: Vec<HostValue>, _: &Call| -> HostResult {
        let map = memory
            .lock()
            .map_err(|_| HostError::located("Error", "memory is unavailable"))?;
        Ok(HostValue::from_json(&Value::Object(map.clone())))
    });
    HostValue::object([
        ("get", HostValue::from(get)),
        ("set", HostValue::from(set)),
        ("delete", HostValue::from(delete)),
        ("all", HostValue::from(all)),
    ])
}

/// Sends a request and waits for its answer. A thrown error is the `Error` the program catches.
fn ask(
    tx: &Sender<Request>,
    request: impl FnOnce(Sender<Reply>) -> Request,
) -> Result<Value, HostValue> {
    let gone = || HostError::located("Error", "script: the drawing is not reachable from here");
    let (reply, answer) = mpsc::channel();
    tx.send(request(reply)).map_err(|_| gone())?;
    match answer.recv() {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(message)) => Err(HostError::located("Error", message)),
        Err(_) => Err(gone()),
    }
}

/// The arguments as JSON. Undefined is `{}`; anything that is not plain data is `None`.
fn plain(arg: Option<&HostValue>) -> Option<Value> {
    match arg {
        None | Some(HostValue::Undefined) => Some(json!({})),
        Some(value) => value.to_json(),
    }
}

/// `canvas.<tool>(args)`: the tool without `id` and `revision`, which the run supplies.
fn tool_function(tx: Sender<Request>, name: &'static str) -> HostFunction {
    HostFunction::new(move |args: Vec<HostValue>, _call: &Call| -> HostResult {
        let mut arguments = plain(args.first()).ok_or_else(|| {
            HostError::located(
                "TypeError",
                format!("canvas.{name}: the arguments must be an object of plain data"),
            )
        })?;
        if let Some(map) = arguments.as_object_mut() {
            map.remove("id");
            map.remove("revision");
        }
        let value = ask(&tx, |reply| Request {
            work: Work::Tool {
                name: name.to_owned(),
                args: arguments,
            },
            reply,
        })?;
        Ok(HostValue::from_json(&value))
    })
}

/// `canvas.element(id)`.
fn element_function(tx: Sender<Request>) -> HostFunction {
    HostFunction::new(move |args: Vec<HostValue>, _call: &Call| -> HostResult {
        let Some(id) = args.first().and_then(HostValue::as_str) else {
            return Err(HostError::located(
                "TypeError",
                "canvas.element(id) needs an element id as a string",
            ));
        };
        let id = id.to_owned();
        let value = ask(&tx, |reply| Request {
            work: Work::Element { id },
            reply,
        })?;
        Ok(HostValue::from_json(&value))
    })
}

/// `canvas.ids()`.
fn ids_function(tx: Sender<Request>) -> HostFunction {
    HostFunction::new(move |_args: Vec<HostValue>, _call: &Call| -> HostResult {
        let value = ask(&tx, |reply| Request {
            work: Work::Ids,
            reply,
        })?;
        Ok(HostValue::from_json(&value))
    })
}

/// `canvas.query(filters)`: undefined is {}, as for the other shorthands.
fn query_function(tx: Sender<Request>) -> HostFunction {
    HostFunction::new(move |args: Vec<HostValue>, _call: &Call| -> HostResult {
        let arguments = plain(args.first()).ok_or_else(|| {
            HostError::located(
                "TypeError",
                "canvas.query: the filters must be an object of plain data",
            )
        })?;
        let value = ask(&tx, |reply| Request {
            work: Work::Query { args: arguments },
            reply,
        })?;
        Ok(HostValue::from_json(&value))
    })
}

/// A `layout` function: plain arithmetic on its argument object, drawing nothing.
fn layout_function(name: &'static str, f: fn(&Value) -> Result<Value, String>) -> HostFunction {
    HostFunction::new(move |args: Vec<HostValue>, _call: &Call| -> HostResult {
        let input = plain(args.first()).ok_or_else(|| {
            HostError::located(
                "TypeError",
                format!("layout.{name}: the argument must be an object of plain data"),
            )
        })?;
        match f(&input) {
            Ok(value) => Ok(HostValue::from_json(&value)),
            Err(message) => Err(HostError::located(
                "TypeError",
                format!("layout.{name}: {message}"),
            )),
        }
    })
}

/// A forwarded `layout` helper: every argument as plain JSON (undefined is null, as a
/// missing positional slot), computed by script_layout::compute on this worker thread.
fn layout_compute_function(name: &'static str) -> HostFunction {
    HostFunction::new(move |args: Vec<HostValue>, _call: &Call| -> HostResult {
        let mut json_args = Vec::with_capacity(args.len());
        for arg in &args {
            if matches!(arg, HostValue::Undefined) {
                json_args.push(Value::Null);
                continue;
            }
            match arg.to_json() {
                Some(value) => json_args.push(value),
                None => {
                    return Err(HostError::located(
                        "TypeError",
                        format!("layout.{name}: the arguments must be plain data"),
                    ));
                }
            }
        }
        match super::script_layout::compute(name, &json_args) {
            Ok(value) => Ok(HostValue::from_json(&value)),
            Err(message) => Err(HostError::located(
                "TypeError",
                format!("layout.{name}: {message}"),
            )),
        }
    })
}

/// A finite number, or the reason it is not.
fn number(value: &Value, what: &str) -> Result<f64, String> {
    value
        .as_f64()
        .filter(|n| n.is_finite())
        .ok_or_else(|| format!("{what} must be a number"))
}

/// A pair of numbers, `[a, b]`; `default` when absent, an error when absent and there is none.
fn pair(input: &Value, key: &str, default: Option<[f64; 2]>) -> Result<[f64; 2], String> {
    match input.get(key) {
        None | Some(Value::Null) => default.ok_or_else(|| format!("{key} is required")),
        Some(Value::Array(items)) if items.len() == 2 => {
            Ok([number(&items[0], key)?, number(&items[1], key)?])
        }
        Some(_) => Err(format!("{key} must be [a, b]")),
    }
}

/// The size, `[w, h]`, which is required and not negative.
fn size(input: &Value) -> Result<[f64; 2], String> {
    let [w, h] = pair(input, "size", None)?;
    if w < 0.0 || h < 0.0 {
        return Err("size must not be negative".into());
    }
    Ok([w, h])
}

/// The gap: a number for both directions, or `[gx, gy]`. Missing is 0.
fn gap(input: &Value) -> Result<[f64; 2], String> {
    match input.get("gap") {
        None | Some(Value::Null) => Ok([0.0, 0.0]),
        Some(Value::Array(_)) => pair(input, "gap", None),
        Some(single) => {
            let g = number(single, "gap")?;
            Ok([g, g])
        }
    }
}

/// The count, a whole number from 1 to 1000.
fn count(input: &Value) -> Result<usize, String> {
    let n = number(input.get("count").unwrap_or(&Value::Null), "count")?;
    if n.fract() != 0.0 || !(1.0..=1000.0).contains(&n) {
        return Err("count must be a whole number from 1 to 1000".into());
    }
    Ok(n as usize)
}

/// One slot as the program sees it.
fn slot(x: f64, y: f64, w: f64, h: f64) -> Value {
    json!({"at": [x, y], "box": [w, h]})
}

/// The origin of a layout, `at`, which defaults to [0, 0].
fn origin(input: &Value) -> Result<[f64; 2], String> {
    pair(input, "at", Some([0.0, 0.0]))
}

/// `layout.row`: left to right, the gap between them horizontal.
fn row(input: &Value) -> Result<Value, String> {
    let (n, [x, y], [w, h], [gx, _]) = (count(input)?, origin(input)?, size(input)?, gap(input)?);
    Ok(Value::Array(
        (0..n)
            .map(|i| slot(x + i as f64 * (w + gx), y, w, h))
            .collect(),
    ))
}

/// `layout.column`: top to bottom, the gap between them vertical.
fn column(input: &Value) -> Result<Value, String> {
    let (n, [x, y], [w, h], [_, gy]) = (count(input)?, origin(input)?, size(input)?, gap(input)?);
    Ok(Value::Array(
        (0..n)
            .map(|i| slot(x, y + i as f64 * (h + gy), w, h))
            .collect(),
    ))
}

/// `layout.grid`: row by row, `cols` to a row.
fn grid(input: &Value) -> Result<Value, String> {
    let n = count(input)?;
    let cols = number(input.get("cols").unwrap_or(&Value::Null), "cols")?;
    if cols.fract() != 0.0 || !(1.0..=1000.0).contains(&cols) {
        return Err("cols must be a whole number from 1 to 1000".into());
    }
    let cols = cols as usize;
    let ([x, y], [w, h], [gx, gy]) = (origin(input)?, size(input)?, gap(input)?);
    Ok(Value::Array(
        (0..n)
            .map(|i| {
                let (r, c) = (i / cols, i % cols);
                slot(x + c as f64 * (w + gx), y + r as f64 * (h + gy), w, h)
            })
            .collect(),
    ))
}

/// `layout.center`: one slot, `box` centred in `in` = [x, y, w, h].
fn center(input: &Value) -> Result<Value, String> {
    let [w, h] = pair(input, "box", None)?;
    let [x, y, rw, rh] = match input.get("in") {
        Some(Value::Array(items)) if items.len() == 4 => [
            number(&items[0], "in")?,
            number(&items[1], "in")?,
            number(&items[2], "in")?,
            number(&items[3], "in")?,
        ],
        _ => return Err("in must be [x, y, w, h]".into()),
    };
    Ok(slot(x + (rw - w) / 2.0, y + (rh - h) / 2.0, w, h))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas_api::testing::{Recorder, run};
    use crate::canvas_api::{Mode, Profile};

    fn empty() -> Draft {
        Draft::new(
            crate::scene::Document::default(),
            0,
            Profile::Headless,
            Mode::Draw,
        )
    }

    fn ids_of(draft: &Draft) -> Vec<String> {
        draft
            .document
            .elements
            .iter()
            .map(|e| e.id.clone())
            .collect()
    }

    /// The default limits, with a short timeout so a runaway program ends quickly.
    fn quick() -> Limits {
        Limits {
            timeout_ms: Some(300),
            ..limits()
        }
    }

    fn go(draft: &mut Draft, code: &str) -> ScriptOutcome {
        run_with(
            draft,
            code,
            &Context::default(),
            &mut Recorder::default(),
            limits(),
        )
    }

    #[test]
    fn a_loop_of_shape_calls_is_one_run_with_one_call_each() {
        let mut d = empty();
        let out = go(
            &mut d,
            "for (let i = 0; i < 5; i++) {
               canvas.shapes({ shapes: [{ id: 'r' + i, kind: 'rect', at: [i * 200, 0], box: [100, 60] }] });
             }
             'made'",
        );
        assert!(out.ok, "{:?}", out.error);
        assert_eq!(out.value, json!("made"));
        assert_eq!(out.calls, 5);
        assert_eq!(ids_of(&d), ["r0", "r1", "r2", "r3", "r4"]);
    }

    #[test]
    fn reads_see_the_programs_own_edits() {
        let mut d = empty();
        let out = go(
            &mut d,
            "canvas.shapes({ shapes: [{ id: 'a', kind: 'rect', at: [0, 0], box: [100, 60] }] });
             [canvas.state().canvas.total, canvas.element('a').kind, canvas.element('zz'), canvas.ids()]",
        );
        assert!(out.ok, "{:?}", out.error);
        assert_eq!(out.value, json!([1, "rect", null, ["a"]]));
        assert_eq!(out.calls, 5);
    }

    #[test]
    fn query_finds_all_600_pending_rects_and_a_bulk_edit_reaches_them_all() {
        use crate::scene::{Document, Element};
        let mut doc = Document::default();
        for i in 0..600 {
            let mut e = Element::new("rect", i as f32 * 10.0, 0.0);
            e.id = format!("p{i}");
            e.label = Some(format!("Pending {i}"));
            doc.elements.push(e);
        }
        let mut done = Element::new("ellipse", 0.0, 500.0);
        done.id = "done".into();
        done.label = Some("Done".into());
        doc.elements.push(done);
        let mut d = Draft::new(doc, 0, Profile::Headless, Mode::Draw);
        // The full set is larger than the old 120 KB full-view cap, which dropped whatever did
        // not fit. A query returns all of it, because it pages internally against the draft.
        let full = super::super::query::script_query(
            &d,
            &json!({"kind": "rect", "label_prefix": "Pending", "projection": "full"}),
        )
        .unwrap();
        assert_eq!(full.as_array().unwrap().len(), 600);
        assert!(serde_json::to_string(&full).unwrap().len() > 120_000);
        let out = go(
            &mut d,
            "const pending = canvas.query({ kind: 'rect', label_prefix: 'Pending', projection: 'ids' });
             const before = pending.length;
             for (let i = 0; i < pending.length; i += 100) {
               canvas.revise({ style: [{ ids: pending.slice(i, i + 100), fill: '#112233' }] });
             }
             const after = canvas.query({ kind: 'rect', style: { fill: '#112233' }, projection: 'ids' });
             const still = canvas.query({ kind: 'rect', style: { fill: '#eeebff' }, projection: 'ids' });
             const other = canvas.query({ kind: 'ellipse', projection: 'ids' });
             [before, after.length, still.length, other]",
        );
        assert!(out.ok, "{:?}", out.error);
        assert_eq!(out.value, json!([600, 600, 0, ["done"]]), "{}", out.value);
        assert_eq!(out.calls, 10, "one query, six chunked edits, three checks");
        let rects: Vec<&Element> = d
            .document
            .elements
            .iter()
            .filter(|e| e.kind == "rect")
            .collect();
        assert_eq!(rects.len(), 600);
        assert!(rects.iter().all(|e| e.style.fill == "#112233"));
        assert_eq!(d.element("done").unwrap().style.fill, "#eeebff");
    }

    #[test]
    fn query_pages_by_hand_and_bad_filters_throw_a_named_error() {
        let mut d = empty();
        run(
            &mut d,
            "shapes",
            json!({"shapes": [
                {"id": "r0", "kind": "rect", "at": [0, 0], "box": [10, 10]},
                {"id": "r1", "kind": "rect", "at": [20, 0], "box": [10, 10]},
                {"id": "r2", "kind": "rect", "at": [40, 0], "box": [10, 10]},
                {"id": "r3", "kind": "rect", "at": [60, 0], "box": [10, 10]},
                {"id": "r4", "kind": "rect", "at": [80, 0], "box": [10, 10]},
            ]}),
        );
        let out = go(
            &mut d,
            "const p1 = canvas.query({ kind: 'rect', projection: 'ids', limit: 2 });
             const p2 = canvas.query({ kind: 'rect', projection: 'ids', limit: 2, offset: p1.next_offset });
             let message = '';
             try { canvas.query({ kind: 'round' }); } catch (e) { message = String(e.message ?? e); }
             [p1.total, p1.returned, p1.has_more, p2.elements, message.includes('query.kind')]",
        );
        assert!(out.ok, "{:?}", out.error);
        assert_eq!(
            out.value,
            json!([5, 2, true, ["r2", "r3"], true]),
            "{}",
            out.value
        );
    }

    #[test]
    fn query_marks_an_oversized_element_instead_of_dropping_it() {
        use crate::scene::{Document, Element, MarkdownData};
        let mut doc = Document::default();
        let mut big = Element::new("markdown", 0.0, 0.0);
        big.id = "big".into();
        big.markdown = Some(MarkdownData {
            text: "x".repeat(150_000),
            plain: false,
        });
        doc.elements.push(big);
        let mut d = Draft::new(doc, 0, Profile::Headless, Mode::Draw);
        let out = go(
            &mut d,
            "const all = canvas.query({ kind: 'markdown', projection: 'full' });
             const one = canvas.element('big');
             [all.length, all[0].oversized, all[0].omitted.includes('markdown'), one.markdown.text.length, one.oversized]",
        );
        assert!(out.ok, "{:?}", out.error);
        // The query answer is trimmed and marked; fetching the element itself still gives it
        // whole, unmarked, as one explicit request for one element.
        assert_eq!(
            out.value,
            json!([1, true, true, 150_000, null]),
            "{}",
            out.value
        );
    }

    #[test]
    fn an_uncaught_tool_error_rolls_everything_back() {
        let mut d = empty();
        run(
            &mut d,
            "shapes",
            json!({"shapes": [{"id": "keep", "kind": "rect", "at": [0, 0], "box": [10, 10]}]}),
        );
        let before = ids_of(&d);
        let out = go(
            &mut d,
            "canvas.shapes({ shapes: [{ id: 'new', kind: 'rect', at: [50, 0], box: [10, 10] }] });
             canvas.revise({ delete: ['zz'] });",
        );
        assert!(!out.ok);
        assert_eq!(ids_of(&d), before);
        assert_eq!(
            out.failed_call,
            Some(json!({"call": 2, "tool": "revise",
                "problems": [{"path": "delete[0]", "problem": "no element or group named \"zz\""}]}))
        );
        assert!(
            out.error.as_ref().unwrap()["message"]
                .as_str()
                .unwrap()
                .contains("revise:")
        );
    }

    #[test]
    fn a_caught_tool_error_lets_the_program_carry_on() {
        let mut d = empty();
        let out = go(
            &mut d,
            "canvas.shapes({ shapes: [{ id: 'a', kind: 'rect', at: [0, 0], box: [10, 10] }] });
             let message = '';
             try { canvas.revise({ delete: ['zz'] }); } catch (e) { message = String(e.message ?? e); }
             canvas.shapes({ shapes: [{ id: 'b', kind: 'rect', at: [50, 0], box: [10, 10] }] });
             message",
        );
        assert!(out.ok, "{:?}", out.error);
        assert!(
            out.value.as_str().unwrap().contains("revise:"),
            "{}",
            out.value
        );
        assert_eq!(ids_of(&d), ["a", "b"]);
        assert_eq!(out.failed_call, None);
    }

    #[test]
    fn a_refused_call_names_each_wrong_argument() {
        let mut d = empty();
        let out = go(
            &mut d,
            "canvas.scenes({ set: [{ at: [0, 0], box: [100, 100], label: 'A', order: 0 }] });",
        );
        assert!(!out.ok);
        let message = out.error.as_ref().unwrap()["message"].as_str().unwrap();
        assert!(message.contains("set[0].order"), "{message}");
        let failed = out.failed_call.unwrap();
        assert_eq!(failed["tool"], "scenes");
        assert_eq!(failed["problems"][0]["path"], "set[0].order", "{failed}");
    }

    #[test]
    fn an_id_deleted_earlier_in_the_program_is_free_again() {
        let mut d = empty();
        let out = go(
            &mut d,
            "canvas.draw({ group: 'arm', strokes: [{ id: 'bucket', points: [[0, 0], [40, 40]] }] });
             canvas.revise({ delete: ['arm'] });
             canvas.draw({ strokes: [{ id: 'bucket', points: [[0, 0], [60, 20]] }] });
             canvas.ids()",
        );
        assert!(out.ok, "{:?}", out.error);
        assert_eq!(ids_of(&d), ["bucket"]);
    }

    #[test]
    fn repeated_warnings_collapse_and_a_later_look_answers_no_look() {
        let warning = |call: usize, code: &str| json!({"call": call, "tool": "draw", "warning": {"code": code, "say": "x"}});
        let kept = collapse(
            vec![
                warning(1, "no_look"),
                warning(2, "overlap"),
                warning(3, "overlap"),
                warning(4, "overlap"),
                warning(6, "no_look"),
            ],
            Some(5),
        );
        assert_eq!(kept.len(), 2, "{kept:?}");
        assert_eq!(kept[0]["call"], 4);
        assert_eq!(kept[0]["repeated"], 3);
        assert_eq!(kept[1]["warning"]["code"], "no_look");
        assert_eq!(kept[1]["call"], 6);
    }

    #[test]
    fn a_library_runs_first_and_errors_keep_the_programs_own_lines() {
        let mut d = empty();
        let context = Context {
            library: "function double(x) {
  return x * 2
}"
            .into(),
            memory: Map::new(),
            ..Context::default()
        };
        let mut host = super::super::testing::Recorder::default();
        let out = run_in(
            &mut d,
            "memory.set('n', double(21));
return memory.get('n')",
            &context,
            &mut host,
        );
        assert!(out.ok, "{:?}", out.error);
        assert_eq!(out.value, json!(42));
        assert_eq!(out.memory["n"], json!(42));
        // An error on the program's second line is reported on line 2, not after the library.
        let out = run_in(
            &mut d,
            "const a = 1;
nope();",
            &context,
            &mut host,
        );
        let error = out.error.unwrap();
        assert_eq!(error["location"]["line"], 2, "{error}");
        assert!(
            error["message"].as_str().unwrap().contains("<program>:2"),
            "{error}"
        );
        // An error inside the library says so.
        let broken = Context {
            library: "const x = 1;
missing();"
                .into(),
            memory: Map::new(),
            ..Context::default()
        };
        let out = run_in(&mut d, "return 1", &broken, &mut host);
        let error = out.error.unwrap();
        assert_eq!(error["in"], "library", "{error}");
    }

    #[test]
    fn every_answer_has_a_warnings_list() {
        let mut d = empty();
        let out = go(
            &mut d,
            "const r = canvas.shapes({ shapes: [{ id: 'a', kind: 'rect', at: [0, 0], box: [80, 40] }] }); r.warnings.length",
        );
        assert!(out.ok, "{:?}", out.error);
        assert!(out.value.is_number(), "{}", out.value);
    }

    #[test]
    fn with_keep_a_failure_keeps_what_ran_before_it() {
        let mut d = empty();
        let context = Context {
            keep: true,
            ..Context::default()
        };
        let out = run_with(
            &mut d,
            "canvas.shapes({ shapes: [{ id: 'a', kind: 'rect', at: [0, 0], box: [10, 10] }] });\nmemory.set('made', 'a');\nthrow new Error('half way')",
            &context,
            &mut Recorder::default(),
            limits(),
        );
        assert!(!out.ok);
        assert!(out.kept);
        assert_eq!(ids_of(&d), ["a"]);
        assert_eq!(out.memory["made"], "a");
        let answer = tool_result(&out, 3);
        assert_eq!(answer.value["rolled_back"], false);
        assert_eq!(answer.value["kept"], true);
        assert!(answer.error);
    }

    #[test]
    fn erase_deletes_by_id_group_and_rectangle() {
        let mut d = empty();
        let out = go(
            &mut d,
            "canvas.shapes({ shapes: [
               { id: 'a', kind: 'rect', at: [0, 0], box: [10, 10] },
               { id: 'b', kind: 'rect', at: [100, 0], box: [10, 10] },
               { id: 'c', kind: 'rect', at: [100, 100], box: [10, 10] },
               { id: 'd', kind: 'rect', at: [300, 300], box: [10, 10] }] });
             const one = canvas.erase({ ids: 'a' }).deleted;
             const area = canvas.erase({ in: [90, -10, 40, 200] }).deleted;
             const none = canvas.erase({ in: [1000, 1000, 5, 5] }).deleted;
             return [one, area, none, canvas.ids()]",
        );
        assert!(out.ok, "{:?}", out.error);
        assert_eq!(out.value, json!([["a"], ["b", "c"], [], ["d"]]));
        let bad = go(&mut d, "canvas.erase({})");
        assert!(
            bad.error.unwrap()["message"]
                .as_str()
                .unwrap()
                .contains("erase: give ids")
        );
    }

    #[test]
    fn erase_rejects_malformed_filters_instead_of_deleting_more_than_requested() {
        let mut d = empty();
        assert!(
            go(
                &mut d,
                "canvas.shapes({shapes:[{id:'a',kind:'rect',at:[0,0],box:[10,10]}]})"
            )
            .ok
        );
        for source in [
            "canvas.erase({in:[0,0,100,100], kinds:'rect'})",
            "canvas.erase({in:[0,0,100,100], kinds:[123]})",
            "canvas.erase({in:[0,0,100,100,'oops']})",
            "canvas.erase({in:[0,0,-100,100]})",
            "canvas.erase({ids:['a', 123]})",
        ] {
            let out = go(&mut d, source);
            assert!(!out.ok, "{source}");
            assert_eq!(ids_of(&d), ["a"], "{source}");
        }
    }

    #[test]
    fn a_thrown_error_rolls_back() {
        let mut d = empty();
        let out = go(
            &mut d,
            "canvas.shapes({ shapes: [{ id: 'a', kind: 'rect', at: [0, 0], box: [10, 10] }] });
             throw new Error('x');",
        );
        assert!(!out.ok);
        assert!(ids_of(&d).is_empty());
        assert_eq!(out.failed_call, None);
    }

    #[test]
    fn a_runaway_program_times_out_and_rolls_back() {
        let mut d = empty();
        let out = run_with(
            &mut d,
            "canvas.shapes({ shapes: [{ id: 'a', kind: 'rect', at: [0, 0], box: [10, 10] }] });
             while (true) {}",
            &Context::default(),
            &mut Recorder::default(),
            quick(),
        );
        assert!(!out.ok);
        assert!(ids_of(&d).is_empty());
        let kind = out.error.as_ref().unwrap()["kind"].as_str().unwrap();
        assert_eq!(kind, "TimeoutExceeded");
    }

    #[test]
    fn console_log_lines_are_logs() {
        let mut d = empty();
        let out = go(&mut d, "console.log('one', 2); console.log('three'); 1");
        assert!(out.ok, "{:?}", out.error);
        assert_eq!(out.logs, ["one 2", "three"]);
    }

    #[test]
    fn grid_and_center_compute_slots() {
        let mut d = empty();
        let out = go(
            &mut d,
            "[layout.grid({ count: 5, cols: 2, at: [10, 20], size: [100, 50], gap: [10, 5] }),
              layout.center({ box: [40, 20], in: [0, 0, 200, 100] })]",
        );
        assert!(out.ok, "{:?}", out.error);
        let grid = out.value[0].as_array().unwrap();
        let slots: Vec<(Value, Value)> = grid
            .iter()
            .map(|s| (s["at"].clone(), s["box"].clone()))
            .collect();
        assert_eq!(slots.len(), 5);
        assert_eq!(slots[0], (json!([10, 20]), json!([100, 50])));
        assert_eq!(slots[1].0, json!([120, 20]));
        assert_eq!(slots[2].0, json!([10, 75]));
        assert_eq!(slots[4].0, json!([10, 130]));
        assert_eq!(out.value[1], json!({"at": [80, 40], "box": [40, 20]}));
    }

    #[test]
    fn row_and_column_use_the_gap_on_their_axis() {
        let mut d = empty();
        let out = go(
            &mut d,
            "[layout.row({ count: 2, size: [10, 4], gap: 3 }), layout.column({ count: 2, at: [1, 1], size: [10, 4], gap: 3 })]",
        );
        assert!(out.ok, "{:?}", out.error);
        assert_eq!(out.value[0][1]["at"], json!([13, 0]));
        assert_eq!(out.value[1][1]["at"], json!([1, 8]));
    }

    #[test]
    fn bad_layout_input_throws_a_type_error() {
        let mut d = empty();
        let out = go(
            &mut d,
            "let text = 'none'; try { layout.row({ count: 0, size: [1, 1] }); } catch (e) { text = e.name + ': ' + e.message; } text",
        );
        assert!(out.ok, "{:?}", out.error);
        let text = out.value.as_str().unwrap();
        assert!(
            text.starts_with("TypeError") && text.contains("count"),
            "{text}"
        );
    }

    #[test]
    fn look_puts_pictures_in_the_outcome_and_at_most_six_in_the_result() {
        let mut d = empty();
        let out = go(
            &mut d,
            "for (let i = 0; i < 8; i++) canvas.look({}); 'seen'",
        );
        assert!(out.ok, "{:?}", out.error);
        assert_eq!(out.pictures.len(), 8);
        let result = tool_result(&out, 4);
        assert_eq!(result.pictures.len(), MAX_PICTURES);
        assert!(!result.error);
    }

    #[test]
    fn an_over_long_program_is_refused_and_the_draft_is_untouched() {
        let mut d = empty();
        let before = d.document.clone();
        let out = go(&mut d, &" ".repeat(MAX_SOURCE + 1));
        assert!(!out.ok);
        assert_eq!(out.error.as_ref().unwrap()["kind"], "SourceTooLong");
        assert_eq!(d.document, before);
    }

    #[test]
    fn tool_result_has_the_success_shape() {
        let outcome = ScriptOutcome {
            ok: true,
            value: json!(7),
            logs: vec!["hi".into()],
            calls: 3,
            warnings: vec![json!({"call": 2, "tool": "shapes", "warning": "w"})],
            ..ScriptOutcome::default()
        };
        let result = tool_result(&outcome, 19);
        assert!(!result.error);
        assert_eq!(
            result.value,
            json!({"ok": true, "value": 7, "logs": ["hi"], "calls": 3,
                   "warnings": [{"call": 2, "tool": "shapes", "warning": "w"}], "revision": 19})
        );
    }

    #[test]
    fn tool_result_has_the_failure_shape() {
        let outcome = ScriptOutcome {
            ok: false,
            error: Some(
                json!({"kind": "ExecutionFailure", "message": "Error: revise: No element zz", "location": {"line": 4, "column": 3}}),
            ),
            calls: 4,
            failed_call: Some(json!({"call": 4, "tool": "revise"})),
            ..ScriptOutcome::default()
        };
        let result = tool_result(&outcome, 7);
        assert!(result.error);
        assert_eq!(
            result.value,
            json!({"ok": false, "rolled_back": true,
                   "error": {"kind": "ExecutionFailure", "message": "Error: revise: No element zz", "location": {"line": 4, "column": 3}},
                   "logs": [], "calls": 4, "failed_call": {"call": 4, "tool": "revise"}, "revision": 7})
        );
    }
}
