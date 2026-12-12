//! The TypeScript script engine (docs/next/script-ts-engine.md): a child process, Bun or Node, that runs psychoscript
//! sessions and sends each canvas call back here as a JSON line. Crtalo keeps the draft, the transaction and the
//! tool calls (script.rs answers them with the same Progress as the Rust engine); this module moves the messages,
//! starts and stops the child, and stops one that goes silent.

use super::script::{
    self, Completed, Context, Failure, Partial, Progress, ScriptOutcome, Work, conclude,
};
use super::{Draft, Host};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// The engine's name in the outcome and the answer.
pub(super) const ENGINE: &str = "ts";

/// The bundle, built by `bun run build` in script-engine/.
const BUNDLE: &str = include_str!("../../script-engine/dist/engine.mjs");

/// How long a freshly started engine may take to say it is ready.
const READY_WAIT: Duration = Duration::from_secs(10);

/// The limits sent with each run, and how long the engine may stay silent past its own time limit.
pub(super) struct Timing {
    pub(super) timeout_ms: u64,
    pub(super) grace: Duration,
    pub(super) max_output_bytes: usize,
}

impl Timing {
    /// docs/next/script-tool.md section 5, and the five seconds of grace of docs/next/script-ts-engine.md section 5.
    pub(super) fn standard() -> Self {
        Self {
            timeout_ms: 20_000,
            grace: Duration::from_secs(5),
            max_output_bytes: 64 * 1024,
        }
    }
}

/// A running engine: its child, the pipe to write runs to, and the lines it sends back, which a thread reads.
struct EngineProcess {
    child: Child,
    writer: Sender<(Vec<u8>, Sender<std::io::Result<()>>)>,
    lines: Receiver<String>,
    /// The runtime and bundle it was started with; another pair starts a new engine.
    config: (PathBuf, PathBuf),
    /// Runs sent so far; the number of the next run is one more.
    runs: u64,
}

impl EngineProcess {
    /// Kills the engine and waits for it, so that it leaves no zombie behind.
    fn stop(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The one engine of this service, started on first use. Held for the whole of a run, so runs never overlap.
static ENGINE_PROCESS: OnceLock<Mutex<Option<EngineProcess>>> = OnceLock::new();

fn slot() -> MutexGuard<'static, Option<EngineProcess>> {
    ENGINE_PROCESS
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// The JavaScript runtime that runs the engine, or None when there is none. Found once per service, in the order
/// of docs/next/script-ts-engine.md section 5.
pub(super) fn runtime() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(forced) = RUNTIME_FORCED.with(|f| f.borrow().clone()) {
        return forced;
    }
    static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOUND.get_or_init(discover).clone()
}

fn discover() -> Option<PathBuf> {
    let home = crate::paths::current().home;
    // A configured runtime is trusted when it runs at all: the operator named it.
    if let Some(configured) = std::env::var_os("CRTALO_SCRIPT_RUNTIME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        && version_of(&configured).is_some()
    {
        return Some(configured);
    }
    let bun = |p: &Path| version_of(p).is_some_and(|v| bun_ok(&v));
    let node = |p: &Path| version_of(p).is_some_and(|v| node_ok(&v));
    if bun(Path::new("bun")) {
        return Some("bun".into());
    }
    if let Some(home) = &home
        && bun(&home.join(".bun/bin/bun"))
    {
        return Some(home.join(".bun/bin/bun"));
    }
    if node(Path::new("node")) {
        return Some("node".into());
    }
    if let Some(home) = &home
        && node(&home.join(".local/bin/node"))
    {
        return Some(home.join(".local/bin/node"));
    }
    None
}

/// The first line of `<program> --version`, when it runs and succeeds.
fn version_of(program: &Path) -> Option<String> {
    let output = Command::new(program)
        .arg("--version")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    text.lines()
        .next()
        .map(|line| line.trim().to_owned())
        .filter(|line| !line.is_empty())
}

/// Bun 1.4 or later, from its version such as "1.4.2".
fn bun_ok(version: &str) -> bool {
    let mut parts = version.trim().split('.').map(|p| p.parse::<u32>().ok());
    match (parts.next().flatten(), parts.next().flatten()) {
        (Some(major), Some(minor)) => (major, minor) >= (1, 4),
        _ => false,
    }
}

/// Node 24 or later, from its version such as "v26.8.2".
fn node_ok(version: &str) -> bool {
    node_major(version).is_some_and(|major| major >= 24)
}

fn node_major(version: &str) -> Option<u32> {
    version
        .trim()
        .strip_prefix('v')?
        .split('.')
        .next()?
        .parse()
        .ok()
}

/// The bundle as a file in the data folder: script-engine/engine-<12 hex digits of its sha256>.mjs, written once.
fn bundle_file() -> Result<PathBuf, String> {
    #[cfg(test)]
    if let Some(forced) = BUNDLE_FORCED.with(|f| f.borrow().clone()) {
        return Ok(forced);
    }
    let digest = format!("{:x}", Sha256::digest(BUNDLE.as_bytes()));
    let path = crate::paths::data_dir()
        .join("script-engine")
        .join(format!("engine-{}.mjs", &digest[..12]));
    materialize_bundle(&path)?;
    Ok(path)
}

fn materialize_bundle(path: &Path) -> Result<(), String> {
    std::fs::create_dir_all(path.parent().ok_or("engine path has no parent")?)
        .map_err(|e| e.to_string())?;
    // Never execute a stale or modified on-disk bundle merely because its name matches.
    // Non-regular files (including symlinks) are refused rather than followed.
    let existing = crate::persistence::read_regular_bounded(path, BUNDLE.len() as u64)?;
    if existing.as_deref() != Some(BUNDLE.as_bytes()) {
        crate::persistence::atomic_write(path, BUNDLE.as_bytes())?;
    }
    Ok(())
}

/// Starts the engine and waits for its ready line. A reader thread sends each line it prints down a channel.
fn start(runtime: &Path, bundle: &Path) -> Result<EngineProcess, String> {
    let mut child = Command::new(runtime)
        .arg(bundle)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| format!("could not start {}: {e}", runtime.display()))?;
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("the script engine has no pipes".into());
    };
    let (sender, lines) = mpsc::channel();
    let reader = thread::Builder::new()
        .name("crtalo-script-engine".into())
        .spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
    if let Err(e) = reader {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!("could not read the script engine: {e}"));
    }
    // A pipe write can block forever if the child stops reading. Write on its own
    // thread so the same watchdog can kill the child even mid-line.
    let (writer, writes) = mpsc::channel::<(Vec<u8>, Sender<std::io::Result<()>>)>();
    let writer_thread = thread::Builder::new()
        .name("crtalo-script-writer".into())
        .spawn(move || {
            let mut stdin = stdin;
            for (line, reply) in writes {
                let result = stdin.write_all(&line).and_then(|()| stdin.flush());
                let failed = result.is_err();
                let _ = reply.send(result);
                if failed {
                    break;
                }
            }
        });
    if let Err(e) = writer_thread {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!("could not write to the script engine: {e}"));
    }
    let process = EngineProcess {
        child,
        writer,
        lines,
        config: (runtime.to_path_buf(), bundle.to_path_buf()),
        runs: 0,
    };
    let deadline = Instant::now() + READY_WAIT;
    loop {
        if Instant::now() >= deadline {
            process.stop();
            return Err("the script engine did not say it was ready within 10 seconds".into());
        }
        match process
            .lines
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            Ok(line) if parse(&line).is_some_and(|m| m["type"] == "ready") => return Ok(process),
            Ok(_) => {}
            Err(RecvTimeoutError::Timeout) => {
                process.stop();
                return Err("the script engine did not say it was ready within 10 seconds".into());
            }
            Err(RecvTimeoutError::Disconnected) => {
                process.stop();
                return Err("the script engine stopped before it was ready".into());
            }
        }
    }
}

/// Makes sure the slot holds a live engine with this runtime and bundle, starting one when it holds none, the
/// one it holds has exited, or it was started with another pair.
fn ensure<'a>(
    slot: &'a mut Option<EngineProcess>,
    runtime: &Path,
    bundle: &Path,
) -> Result<&'a mut EngineProcess, String> {
    let reusable = slot.as_mut().is_some_and(|p| {
        p.config.0.as_path() == runtime
            && p.config.1.as_path() == bundle
            && matches!(p.child.try_wait(), Ok(None))
    });
    if !reusable {
        if let Some(old) = slot.take() {
            old.stop();
        }
        *slot = Some(start(runtime, bundle)?);
    }
    slot.as_mut()
        .ok_or_else(|| "the script engine is not running".to_owned())
}

/// Runs one program in the drawing's session (docs/next/script-ts-engine.md). Failure keeps a
/// complete checkpoint when requested; an engine that went silent is stopped and rolled back.
pub(super) fn run(
    runtime: &Path,
    draft: &mut Draft,
    code: &str,
    context: &Context,
    host: &mut dyn Host,
    timing: &Timing,
) -> ScriptOutcome {
    if let Some(refused) = script::too_long_outcome(code, ENGINE) {
        return refused;
    }
    let before = draft.clone();
    let bundle = match bundle_file() {
        Ok(bundle) => bundle,
        Err(e) => {
            let failure = Failure::new(
                "Internal",
                format!("could not write the script engine: {e}"),
            );
            return conclude(
                Progress::default(),
                draft,
                before,
                Err(failure),
                Vec::new(),
                ENGINE,
                context.keep,
            );
        }
    };
    let mut progress = Progress::default();
    let mut guard = slot();
    let (result, logs, broken) = match ensure(&mut guard, runtime, &bundle) {
        Ok(process) => talk(process, draft, code, context, host, timing, &mut progress),
        Err(e) => (
            Err(Failure::new(
                "Internal",
                format!("could not start the script engine: {e}"),
            )),
            Vec::new(),
            false,
        ),
    };
    if broken && let Some(process) = guard.take() {
        process.stop();
    }
    drop(guard);
    conclude(progress, draft, before, result, logs, ENGINE, context.keep)
}

/// Sends the run, answers its calls until its done line, and returns the result, the logs, and whether the engine
/// can no longer be used (it went silent, stopped or could not be written to), so the caller stops it.
#[allow(clippy::too_many_arguments)]
fn talk(
    process: &mut EngineProcess,
    draft: &mut Draft,
    code: &str,
    context: &Context,
    host: &mut dyn Host,
    timing: &Timing,
    progress: &mut Progress,
) -> (Result<Completed, Failure>, Vec<String>, bool) {
    process.runs += 1;
    let run = process.runs;
    let request = run_message(run, code, context, timing);
    let silence = Duration::from_millis(timing.timeout_ms) + timing.grace;
    if write_line(process, &request, silence).is_err() {
        let failure = Failure::new(
            "Internal",
            "could not send the program to the script engine",
        );
        return (Err(failure), Vec::new(), true);
    }
    let mut deadline = Instant::now() + silence;
    loop {
        match process
            .lines
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            Ok(line) => {
                if Instant::now() >= deadline {
                    return (
                        Err(Failure::new(
                            "TimeoutExceeded",
                            "the script engine stopped sending valid messages",
                        )),
                        Vec::new(),
                        true,
                    );
                }
                // A malformed line is ignored, as the engine ignores ours.
                let Some(message) = parse(&line) else {
                    continue;
                };
                if message["run"].as_u64() != Some(run) {
                    continue;
                }
                match message["type"].as_str() {
                    Some("call") => {
                        let answer = answer_call(progress, draft, host, &message);
                        let reply = reply_message(run, &message["call"], answer);
                        if write_line(process, &reply, silence).is_err() {
                            let failure =
                                Failure::new("Internal", "could not answer a call of the program");
                            return (Err(failure), Vec::new(), true);
                        }
                        deadline = Instant::now() + silence;
                    }
                    Some("done") => return (finished(&message), strings(&message["logs"]), false),
                    _ => {}
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                let failure = Failure::new(
                    "TimeoutExceeded",
                    format!(
                        "the script engine sent nothing for {} seconds, so it was stopped",
                        silence.as_secs()
                    ),
                );
                return (Err(failure), Vec::new(), true);
            }
            Err(RecvTimeoutError::Disconnected) => {
                let failure = Failure::new("Internal", "the script engine stopped unexpectedly");
                return (Err(failure), Vec::new(), true);
            }
        }
    }
}

/// The run line of docs/next/script-ts-engine.md section 3. The engine starts a new session whenever a run has a
/// library, so the library goes only with a library the call gave, a reset, or a lost session (none saved) that a
/// saved library can rebuild. Any other run sends the saved session back with no library, so its declarations stay.
fn run_message(run: u64, code: &str, context: &Context, timing: &Timing) -> Value {
    let reset = context.reset || context.library_given;
    let fresh = reset || context.session.is_none();
    let library = (fresh && !context.library.is_empty()).then_some(context.library.as_str());
    let session = if reset {
        None
    } else {
        context.session.as_ref().map(|bytes| STANDARD.encode(bytes))
    };
    json!({
        "type": "run",
        "run": run,
        "key": context.key,
        "code": code,
        "library": library,
        "reset": reset,
        "keep": context.keep,
        "session": session,
        "memory": context.memory,
        "timeout_ms": timing.timeout_ms,
        "max_output_bytes": timing.max_output_bytes,
    })
}

/// Answers one call from the engine the way the Rust engine answers a tool call: the same Progress.
fn answer_call(
    progress: &mut Progress,
    draft: &mut Draft,
    host: &mut dyn Host,
    message: &Value,
) -> Result<Value, String> {
    let tool = message["tool"].as_str().unwrap_or_default();
    let mut args = message.get("args").cloned().unwrap_or_else(|| json!({}));
    let work = match tool {
        "element" => match args["id"].as_str() {
            Some(id) => Work::Element { id: id.to_owned() },
            None => return Err("element: give an element id as a string".into()),
        },
        "ids" => Work::Ids,
        "query" => Work::Query { args },
        "layout" => {
            let Some(name) = args["name"].as_str() else {
                return Err("layout: give a layout helper name".into());
            };
            Work::Layout {
                name: name.to_owned(),
                args: args.get("args").cloned().unwrap_or_else(|| json!([])),
            }
        }
        name if script::TOOLS.contains(&name) => {
            if let Some(map) = args.as_object_mut() {
                map.remove("id");
                map.remove("revision");
            }
            Work::Tool {
                name: name.to_owned(),
                args,
            }
        }
        other => return Err(format!("{other}: not a drawing tool a program may call")),
    };
    progress.work(draft, host, work)
}

/// The reply line for call N of run R.
fn reply_message(run: u64, call: &Value, answer: Result<Value, String>) -> Value {
    match answer {
        Ok(value) => json!({"type": "reply", "run": run, "call": call, "ok": true, "value": value}),
        Err(error) => {
            json!({"type": "reply", "run": run, "call": call, "ok": false, "error": error})
        }
    }
}

/// The result of a done line: the program's value, memory and session, or its failure.
fn finished(message: &Value) -> Result<Completed, Failure> {
    if message["ok"] != true {
        let error = &message["error"];
        let location = match (
            error["location"]["line"].as_u64(),
            error["location"]["column"].as_u64(),
        ) {
            (Some(line), Some(column)) => Some((line as u32, column as u32)),
            _ => None,
        };
        // A run that kept what it did (on_error "keep") sends its memory and session with the failure.
        let partial = message["session"]
            .as_str()
            .and_then(|text| STANDARD.decode(text).ok())
            .map(|session| Partial {
                memory: message["memory"].as_object().cloned().unwrap_or_default(),
                session: Some(session),
            });
        return Err(Failure {
            partial,
            kind: error["kind"].as_str().unwrap_or("Internal").to_owned(),
            message: error["message"]
                .as_str()
                .unwrap_or("the script failed")
                .to_owned(),
            location,
            in_library: error["in"] == "library",
        });
    }
    let memory = match &message["memory"] {
        Value::Object(map) => map.clone(),
        Value::Null => Map::new(),
        _ => {
            let failure = Failure::new(
                "Internal",
                "the script engine sent a memory that is not an object",
            );
            return Err(failure);
        }
    };
    let Some(session) = message["session"]
        .as_str()
        .and_then(|text| STANDARD.decode(text).ok())
    else {
        return Err(Failure::new(
            "Internal",
            "the script engine sent no valid session",
        ));
    };
    Ok(Completed {
        value: message.get("value").cloned().unwrap_or(Value::Null),
        memory,
        session: Some(session),
    })
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn parse(line: &str) -> Option<Value> {
    serde_json::from_str(line).ok()
}

fn write_line(
    process: &mut EngineProcess,
    message: &Value,
    timeout: Duration,
) -> std::io::Result<()> {
    let mut line = message.to_string();
    line.push('\n');
    let (send, receive) = mpsc::channel();
    process
        .writer
        .send((line.into_bytes(), send))
        .map_err(|_| {
            std::io::Error::new(std::io::ErrorKind::BrokenPipe, "script writer stopped")
        })?;
    receive.recv_timeout(timeout).map_err(|e| match e {
        RecvTimeoutError::Timeout => std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "script engine stopped reading",
        ),
        RecvTimeoutError::Disconnected => {
            std::io::Error::new(std::io::ErrorKind::BrokenPipe, "script writer stopped")
        }
    })?
}

#[cfg(test)]
thread_local! {
    /// Tests: the runtime this thread uses; Some(None) pretends there is none.
    static RUNTIME_FORCED: std::cell::RefCell<Option<Option<PathBuf>>> = const { std::cell::RefCell::new(None) };
    /// Tests: the bundle file this thread runs.
    static BUNDLE_FORCED: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// Tests: the runtime for this thread; None restores the real search.
#[cfg(test)]
pub(crate) fn force_runtime(runtime: Option<Option<PathBuf>>) {
    RUNTIME_FORCED.with(|f| *f.borrow_mut() = runtime);
}

/// Tests: the bundle file for this thread; None restores the bundle in the data folder.
#[cfg(test)]
pub(crate) fn force_bundle(bundle: Option<PathBuf>) {
    BUNDLE_FORCED.with(|f| *f.borrow_mut() = bundle);
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use uuid::Uuid;

    /// A stand-in engine in plain JavaScript that speaks the protocol. Each run asks for one rect, from-fake-N,
    /// and answers with the session "bytes-of-run-N-<pid>" and what it was sent. A program "fail" ends with done ok:false
    /// after its call; "hang" is never answered.
    const FAKE: &str = r#"import readline from "node:readline";

const send = (message) => process.stdout.write(JSON.stringify(message) + "\n");
const runs = new Map();

send({ type: "ready", engine: "fake", version: "0", pid: process.pid });

readline.createInterface({ input: process.stdin }).on("line", (line) => {
  const message = JSON.parse(line);
  if (message.type === "run") {
    if (message.code === "hang") return;
    runs.set(message.run, message);
    send({
      type: "call", run: message.run, call: 1, tool: "shapes",
      args: { shapes: [{ id: "from-fake-" + message.run, kind: "rect", at: [0, 0], box: [80, 50] }] },
    });
  } else if (message.type === "reply") {
    const run = runs.get(message.run);
    runs.delete(message.run);
    if (run.code === "fail") {
      send({ type: "done", run: run.run, ok: false,
        error: { kind: "ExecutionFailure", message: "Error: boom", location: { line: 1, column: 1 } },
        logs: ["before"] });
      return;
    }
    send({
      type: "done", run: run.run, ok: true,
      value: {
        pid: process.pid, reply_ok: message.ok, library_in: run.library, reset_in: run.reset,
        session_in: run.session, memory_in: run.memory,
      },
      logs: ["hi"],
      memory: { made: true },
      session: Buffer.from("bytes-of-run-" + run.run + "-" + process.pid).toString("base64"),
    });
  }
});
"#;

    /// The fake engine's files, removed when it is dropped.
    pub(crate) struct Fake {
        dir: PathBuf,
        pub(crate) runtime: PathBuf,
        pub(crate) bundle: PathBuf,
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// The fake engine, or None when no runtime runs here (the test then says so and passes).
    pub(crate) fn fake() -> Option<Fake> {
        let runtime = find_runtime()?;
        let dir = std::env::temp_dir().join(format!("crtalo-ts-fake-{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).ok()?;
        let bundle = dir.join("engine.mjs");
        std::fs::write(&bundle, FAKE).ok()?;
        Some(Fake {
            dir,
            runtime,
            bundle,
        })
    }

    fn find_runtime() -> Option<PathBuf> {
        let home = crate::paths::current().home.unwrap_or_default();
        [
            PathBuf::from("bun"),
            home.join(".bun/bin/bun"),
            PathBuf::from("node"),
            home.join(".local/bin/node"),
        ]
        .into_iter()
        .find(|p| version_of(p).is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{Fake, fake};
    use super::*;
    use crate::canvas_api::testing::Recorder;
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

    /// Makes this thread use the fake engine and the ts engine.
    fn point_at(f: &Fake) {
        force_runtime(Some(Some(f.runtime.clone())));
        force_bundle(Some(f.bundle.clone()));
        script::force_engine(Some("ts"));
    }

    fn unpoint() {
        force_runtime(None);
        force_bundle(None);
        script::force_engine(None);
    }

    fn quick() -> Timing {
        Timing {
            timeout_ms: 200,
            grace: Duration::from_millis(300),
            max_output_bytes: 64 * 1024,
        }
    }

    /// The committed engine bundle, run for real: both sides must agree on the protocol.
    #[test]
    fn the_real_engine_keeps_declarations_reverts_a_failure_and_resets() {
        let Some(f) = fake() else {
            eprintln!("skipped: no bun or node to run the engine");
            return;
        };
        force_runtime(Some(Some(f.runtime.clone())));
        force_bundle(Some(
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("script-engine/dist/engine.mjs"),
        ));
        script::force_engine(Some("ts"));
        let mut d = empty();
        let mut host = Recorder::default();
        let mut context = Context {
            key: "real-engine".into(),
            ..Context::default()
        };
        let first = script::run_in(
            &mut d,
            "function box(id, x) { return { id, kind: 'rect', at: [x, 0], box: [40, 30] } }\nlet n = 1\ncanvas.shapes({ shapes: [box('a', 0)] })\nreturn n",
            &context,
            &mut host,
        );
        assert!(first.ok, "{:?}", first.error);
        assert_eq!(first.engine, "ts");
        assert_eq!(first.value, serde_json::json!(1));
        assert_eq!(ids_of(&d), ["a"]);
        context.session = first.session.clone();
        let second = script::run_in(
            &mut d,
            "n += 1; canvas.shapes({ shapes: [box('b', 60)] }); return [n, canvas.ids()]",
            &context,
            &mut host,
        );
        assert!(second.ok, "{:?}", second.error);
        assert_eq!(second.value, serde_json::json!([2, ["a", "b"]]));
        context.session = second.session.clone();
        let failed = script::run_in(
            &mut d,
            "n = 99; throw new Error('boom')",
            &context,
            &mut host,
        );
        assert!(!failed.ok);
        let after = script::run_in(&mut d, "return n", &context, &mut host);
        assert_eq!(after.value, serde_json::json!(2), "{:?}", after.error);
        context.reset = true;
        let reset = script::run_in(&mut d, "return typeof box", &context, &mut host);
        assert_eq!(
            reset.value,
            serde_json::json!("undefined"),
            "{:?}",
            reset.error
        );
        // With keep, a failure keeps the shape and the declarations made before it.
        context.reset = false;
        context.keep = true;
        context.session = reset.session.clone();
        let half = script::run_in(
            &mut d,
            "function wall() { return 'wall' }\ncanvas.shapes({ shapes: [{ id: 'w', kind: 'rect', at: [0, 200], box: [40, 30] }] })\nthrow new Error('half way')",
            &context,
            &mut host,
        );
        assert!(!half.ok && half.kept, "{:?}", half.error);
        assert!(ids_of(&d).contains(&"w".to_owned()));
        context.session = half.session.clone();
        let next = script::run_in(&mut d, "return wall()", &context, &mut host);
        assert_eq!(next.value, serde_json::json!("wall"), "{:?}", next.error);
        // Exercise the shipped bundle, not just the TypeScript source harness.
        context.session = next.session.clone();
        context.keep = false;
        let globals = script::run_in(
            &mut d,
            "return [typeof process, typeof fetch, typeof setTimeout]",
            &context,
            &mut host,
        );
        assert_eq!(
            globals.value,
            json!(["undefined", "undefined", "undefined"]),
            "{:?}",
            globals.error
        );
        for code in [
            "return require('node:fs')",
            "return ({}).constructor.constructor('return process')()",
            "return canvas.shapes.constructor('return process')()",
        ] {
            let denied = script::run_in(&mut d, code, &context, &mut host);
            assert!(!denied.ok, "sandbox accepted {code}");
        }
        unpoint();
    }

    #[test]
    fn the_real_engine_answers_canvas_query_against_the_draft() {
        let Some(f) = fake() else {
            eprintln!("skipped: no bun or node to run the engine");
            return;
        };
        force_runtime(Some(Some(f.runtime.clone())));
        force_bundle(Some(
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("script-engine/dist/engine.mjs"),
        ));
        script::force_engine(Some("ts"));
        let mut doc = crate::scene::Document::default();
        for i in 0..25 {
            let mut e = crate::scene::Element::new("rect", i as f32 * 20.0, 0.0);
            e.id = format!("p{i}");
            e.label = Some(format!("Pending {i}"));
            doc.elements.push(e);
        }
        let mut d = Draft::new(doc, 0, Profile::Headless, Mode::Draw);
        let out = script::run_in(
            &mut d,
            "const pending = canvas.query({ kind: 'rect', label_prefix: 'Pending', projection: 'ids' });
             for (let i = 0; i < pending.length; i += 100) {
               canvas.revise({ style: [{ ids: pending.slice(i, i + 100), fill: '#112233' }] });
             }
             const after = canvas.query({ kind: 'rect', style: { fill: '#112233' }, projection: 'ids' });
             const page = canvas.query({ kind: 'rect', limit: 2, projection: 'ids' });
             [pending.length, after.length, page.total, page.has_more, canvas.element('p7').kind]",
            &Context {
                key: "real-engine-query".into(),
                ..Context::default()
            },
            &mut Recorder::default(),
        );
        assert!(out.ok, "{:?}", out.error);
        assert_eq!(out.engine, "ts");
        assert_eq!(
            out.value,
            json!([25, 25, 25, true, "rect"]),
            "{}",
            out.value
        );
        assert!(
            d.document
                .elements
                .iter()
                .all(|e| e.style.fill == "#112233")
        );
        unpoint();
    }

    #[test]
    fn a_ts_run_makes_the_shape_saves_a_session_and_names_its_engine() {
        let Some(f) = fake() else {
            eprintln!("skipped: no bun or node to run the fake engine");
            return;
        };
        point_at(&f);
        let mut d = empty();
        let context = Context {
            key: "drawing-1".into(),
            ..Context::default()
        };
        let out = script::run_in(&mut d, "return 1", &context, &mut Recorder::default());
        assert!(out.ok, "{:?}", out.error);
        assert_eq!(out.engine, "ts");
        assert_eq!(out.note, None);
        assert_eq!(ids_of(&d).len(), 1);
        assert!(ids_of(&d)[0].starts_with("from-fake-"), "{:?}", ids_of(&d));
        assert!(
            out.session
                .as_deref()
                .unwrap()
                .starts_with(&b"bytes-of-run-"[..])
        );
        assert_eq!(out.memory["made"], true);
        assert_eq!(out.logs, ["hi"]);
        assert_eq!(out.calls, 1);
        assert_eq!(out.value["reply_ok"], true);
        unpoint();
    }

    #[test]
    fn a_failed_ts_run_rolls_the_draft_back_and_keeps_no_session() {
        let Some(f) = fake() else {
            eprintln!("skipped: no bun or node to run the fake engine");
            return;
        };
        point_at(&f);
        let mut d = empty();
        let out = script::run_in(
            &mut d,
            "fail",
            &Context::default(),
            &mut Recorder::default(),
        );
        assert!(!out.ok);
        assert_eq!(out.engine, "ts");
        assert!(out.session.is_none());
        assert!(ids_of(&d).is_empty(), "{:?}", ids_of(&d));
        assert_eq!(out.error.as_ref().unwrap()["kind"], "ExecutionFailure");
        assert_eq!(out.calls, 1);
        unpoint();
    }

    #[test]
    fn a_failure_without_a_session_rolls_back_even_when_keep_was_requested() {
        let Some(f) = fake() else { return };
        point_at(&f);
        let mut d = empty();
        let context = Context {
            keep: true,
            memory: serde_json::from_value(json!({"old": 42})).unwrap(),
            ..Context::default()
        };
        let out = script::run_in(&mut d, "fail", &context, &mut Recorder::default());
        assert!(!out.ok && !out.kept, "{out:?}");
        assert!(ids_of(&d).is_empty());
        assert_eq!(tool_result_for_test(&out)["rolled_back"], true);
        unpoint();
    }

    fn tool_result_for_test(out: &ScriptOutcome) -> Value {
        script::tool_result(out, 0).value
    }

    #[test]
    fn a_child_that_never_reads_cannot_block_a_large_write() {
        let Some(f) = fake() else { return };
        std::fs::write(&f.bundle, "process.stdout.write(JSON.stringify({type:'ready'})+'\\n'); setInterval(() => {}, 1000);").unwrap();
        point_at(&f);
        let start = Instant::now();
        let out = run(
            &f.runtime,
            &mut empty(),
            &"x".repeat(190_000),
            &Context::default(),
            &mut Recorder::default(),
            &quick(),
        );
        assert!(!out.ok);
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "write watchdog failed"
        );
        let Some(next) = fake() else { return };
        point_at(&next);
        let again = script::run_in(
            &mut empty(),
            "return 1",
            &Context::default(),
            &mut Recorder::default(),
        );
        assert!(again.ok, "{:?}", again.error);
        unpoint();
    }

    #[test]
    fn invalid_stdout_does_not_keep_a_stuck_engine_alive() {
        let Some(f) = fake() else { return };
        std::fs::write(&f.bundle, "process.stdout.write(JSON.stringify({type:'ready'})+'\\n'); setInterval(() => process.stdout.write('noise\\n'), 5);").unwrap();
        point_at(&f);
        let start = Instant::now();
        let out = run(
            &f.runtime,
            &mut empty(),
            "return 1",
            &Context::default(),
            &mut Recorder::default(),
            &quick(),
        );
        assert_eq!(out.error.as_ref().unwrap()["kind"], "TimeoutExceeded");
        assert!(start.elapsed() < Duration::from_secs(5));
        unpoint();
    }

    #[test]
    fn embedded_bundle_replaces_tampered_bytes_and_refuses_symlinks() {
        let Some(f) = fake() else { return };
        let path = f.bundle.parent().unwrap().join("materialized.mjs");
        std::fs::write(&path, b"tampered").unwrap();
        materialize_bundle(&path).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), BUNDLE.as_bytes());
        #[cfg(unix)]
        {
            let link = f.bundle.parent().unwrap().join("link.mjs");
            std::os::unix::fs::symlink(&path, &link).unwrap();
            assert!(materialize_bundle(&link).is_err());
        }
    }

    #[test]
    fn a_silent_engine_is_stopped_and_the_next_run_starts_another() {
        let Some(f) = fake() else {
            eprintln!("skipped: no bun or node to run the fake engine");
            return;
        };
        point_at(&f);
        let mut d = empty();
        let first = script::run_in(
            &mut d,
            "return 1",
            &Context::default(),
            &mut Recorder::default(),
        );
        assert!(first.ok, "{:?}", first.error);
        let kept = ids_of(&d);
        let stuck = run(
            &f.runtime,
            &mut d,
            "hang",
            &Context::default(),
            &mut Recorder::default(),
            &quick(),
        );
        assert!(!stuck.ok);
        assert_eq!(stuck.error.as_ref().unwrap()["kind"], "TimeoutExceeded");
        assert_eq!(ids_of(&d), kept, "the stuck run changed the draft");
        let again = script::run_in(
            &mut d,
            "return 2",
            &Context::default(),
            &mut Recorder::default(),
        );
        assert!(again.ok, "{:?}", again.error);
        assert_ne!(
            first.value["pid"], again.value["pid"],
            "the engine was not restarted"
        );
        unpoint();
    }

    #[test]
    fn the_session_and_library_follow_the_protocol_rules() {
        let Some(f) = fake() else {
            eprintln!("skipped: no bun or node to run the fake engine");
            return;
        };
        point_at(&f);
        let mut d = empty();
        let library = "function twice(x) { return 2 * x }".to_owned();
        let fresh = Context {
            key: "k".into(),
            library: library.clone(),
            ..Context::default()
        };
        let a = script::run_in(&mut d, "return 1", &fresh, &mut Recorder::default());
        assert!(a.ok, "{:?}", a.error);
        assert_eq!(a.value["library_in"], library);
        assert!(a.value["session_in"].is_null());

        // A kept session is sent back, and the library and reset are not.
        let kept = Context {
            key: "k".into(),
            library: library.clone(),
            session: a.session.clone(),
            memory: a.memory.clone(),
            ..Context::default()
        };
        let b = script::run_in(&mut d, "return 2", &kept, &mut Recorder::default());
        assert!(b.ok, "{:?}", b.error);
        assert_eq!(
            b.value["session_in"],
            STANDARD.encode(a.session.as_ref().unwrap())
        );
        assert!(b.value["library_in"].is_null());
        assert_eq!(b.value["memory_in"]["made"], true);

        // A reset drops the session, and the library runs again.
        let reset = Context {
            reset: true,
            session: b.session.clone(),
            library: library.clone(),
            key: "k".into(),
            ..Context::default()
        };
        let c = script::run_in(&mut d, "return 3", &reset, &mut Recorder::default());
        assert!(c.ok, "{:?}", c.error);
        assert_eq!(c.value["reset_in"], true);
        assert!(c.value["session_in"].is_null());
        assert_eq!(c.value["library_in"], library);
        unpoint();
    }

    #[test]
    fn the_rust_engine_runs_when_it_is_asked_for() {
        let Some(f) = fake() else {
            eprintln!("skipped: no bun or node to run the fake engine");
            return;
        };
        point_at(&f);
        script::force_engine(Some("rust"));
        let mut d = empty();
        let out = script::run_in(
            &mut d,
            "return 1",
            &Context::default(),
            &mut Recorder::default(),
        );
        assert!(out.ok, "{:?}", out.error);
        assert_eq!(out.engine, "rust");
        assert!(out.session.is_none());
        assert_eq!(out.note, None);
        unpoint();
    }

    #[test]
    fn with_no_runtime_the_rust_engine_runs_and_says_why() {
        force_runtime(Some(None));
        script::force_engine(Some("ts"));
        let mut d = empty();
        let out = script::run_in(
            &mut d,
            "return 1",
            &Context::default(),
            &mut Recorder::default(),
        );
        assert!(out.ok, "{:?}", out.error);
        assert_eq!(out.engine, "rust");
        assert!(
            out.note
                .as_deref()
                .unwrap()
                .contains("no JavaScript runtime found")
        );
        unpoint();
    }

    #[test]
    fn the_library_goes_only_with_a_new_library_a_reset_or_a_lost_session() {
        let Some(f) = fake() else {
            eprintln!("skipped: no bun or node to run the fake engine");
            return;
        };
        point_at(&f);
        let mut d = empty();
        let library = "const base = 10".to_owned();
        let kept = b"kept-session".to_vec();
        let memory = Map::new();

        // (a) a library the call gave: it goes, and the run starts a new session.
        let given = Context {
            key: "g".into(),
            library: library.clone(),
            library_given: true,
            session: Some(kept.clone()),
            memory: memory.clone(),
            ..Context::default()
        };
        let a = script::run_in(&mut d, "return 1", &given, &mut Recorder::default());
        assert!(a.ok, "{:?}", a.error);
        assert_eq!(a.value["library_in"], library);
        assert_eq!(a.value["reset_in"], true);
        assert!(a.value["session_in"].is_null());

        // (b) no session saved, but a saved library: the library rebuilds it.
        let lost = Context {
            key: "l".into(),
            library: library.clone(),
            session: None,
            memory: memory.clone(),
            ..Context::default()
        };
        let b = script::run_in(&mut d, "return 2", &lost, &mut Recorder::default());
        assert!(b.ok, "{:?}", b.error);
        assert_eq!(b.value["library_in"], library);
        assert!(b.value["session_in"].is_null());

        // Neither: the saved session goes back, with no library and no reset.
        let neither = Context {
            key: "n".into(),
            library: library.clone(),
            session: Some(kept.clone()),
            memory,
            ..Context::default()
        };
        let c = script::run_in(&mut d, "return 3", &neither, &mut Recorder::default());
        assert!(c.ok, "{:?}", c.error);
        assert!(c.value["library_in"].is_null(), "{}", c.value);
        assert_eq!(c.value["reset_in"], false);
        assert_eq!(c.value["session_in"], STANDARD.encode(&kept));
        unpoint();
    }

    #[test]
    fn node_and_bun_versions_are_read_and_checked() {
        assert_eq!(node_major("v26.8.2"), Some(26));
        assert!(node_ok("v24.0.0"));
        assert!(!node_ok("v22.11.0"));
        assert!(!node_ok("26.8.2"));
        assert!(bun_ok("1.4.2"));
        assert!(bun_ok("2.0.0"));
        assert!(!bun_ok("1.3.9"));
    }
}
