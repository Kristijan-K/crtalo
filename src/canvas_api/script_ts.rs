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
use std::collections::HashMap;
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// The engine's name in the outcome and the answer.
pub(super) const ENGINE: &str = "ts";

/// The bundle, built by `bun run build` in script-engine/.
const BUNDLE: &str = include_str!("../../script-engine/dist/engine.mjs");

/// How long a freshly started engine may take to say it is ready.
const READY_WAIT: Duration = Duration::from_secs(10);

/// The most bytes one line from an engine may carry before the host treats the engine as broken.
/// A valid line (a done message with a 64 MiB session as base64) fits well under this.
pub(super) const MAX_LINE_BYTES: usize = 96 << 20;

/// The default worker pool size: independent drawings run in parallel on separate engine
/// processes, at most this many. `CRTALO_SCRIPT_WORKERS` (1–8) overrides it.
const DEFAULT_WORKERS: usize = 4;

/// The default host RSS cap for one worker process, in megabytes. The psychoscript heap budget
/// cannot bound a Bun worker (its JavaScriptCore has no heap-cap flag), so this watchdog is
/// the hard bound there; Node additionally gets the V8 flag. `CRTALO_SCRIPT_MAX_RSS_MB`
/// (64–4096) overrides it.
const DEFAULT_RSS_MB: u64 = 512;

/// The V8 heap flag value, in megabytes, from `CRTALO_SCRIPT_HEAP_MB` (16–1024).
fn heap_mb() -> u64 {
    env_clamped("CRTALO_SCRIPT_HEAP_MB", 128, 16, 1024)
}

/// The RSS cap applied by the watchdog, in bytes.
pub(super) fn max_rss_bytes() -> u64 {
    env_clamped("CRTALO_SCRIPT_MAX_RSS_MB", DEFAULT_RSS_MB, 64, 4096) << 20
}

/// The worker pool's size bound.
pub(crate) fn pool_max() -> usize {
    #[cfg(test)]
    if let Some(size) = POOL_FORCED.with(|f| f.get()) {
        return size;
    }
    env_clamped_usize("CRTALO_SCRIPT_WORKERS", DEFAULT_WORKERS, 1, 8)
}

fn env_clamped(name: &str, default: u64, min: u64, max: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map_or(default, |v| v.clamp(min, max))
}

fn env_clamped_usize(name: &str, default: usize, min: usize, max: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .map_or(default, |v| v.clamp(min, max))
}

#[cfg(test)]
thread_local! {
    /// Tests: the pool size this thread asks for.
    static POOL_FORCED: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// Tests: force the pool bound for this thread; None restores the environment.
#[cfg(test)]
pub(crate) fn force_pool_max(size: Option<usize>) {
    POOL_FORCED.with(|f| f.set(size));
}

/// How long an engine may stay silent past its run's own time limit before it is stopped.
const GRACE: Duration = Duration::from_secs(5);

/// The error a cancelled run's next canvas call answers with (the program sees it as a thrown Error).
const CANCELLED: &str = "the run was cancelled";

/// The limits sent with each run, and how long the engine may stay silent past its own time limit.
pub(super) struct Timing {
    pub(super) timeout_ms: u64,
    pub(super) grace: Duration,
    pub(super) max_output_bytes: usize,
    pub(super) max_session_bytes: usize,
    /// The run's cancel flag (a background job's); None for an interactive run.
    pub(super) cancel: Option<Arc<AtomicBool>>,
}

impl Timing {
    /// The timing of a run under `budget`: its own time limit, and docs/next/script-ts-engine.md section 5's grace.
    pub(super) fn for_budget(budget: &script::Budget) -> Self {
        Self {
            timeout_ms: budget.timeout_ms,
            grace: GRACE,
            max_output_bytes: script::MAX_OUTPUT_BYTES,
            max_session_bytes: script::MAX_SESSION_BYTES,
            cancel: budget.cancel.clone(),
        }
    }

    /// The default budget's timing (docs/next/script-tool.md section 5).
    pub(super) fn standard() -> Self {
        Self::for_budget(&script::Budget::standard())
    }

    /// How long the host waits for a line from the engine before it calls the engine silent: the run's
    /// time limit as the host counts it, plus the grace. Computed from this run's limit, never a constant.
    pub(super) fn silence(&self) -> Duration {
        Duration::from_millis(self.timeout_ms) + self.grace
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
    /// The child's pid, for the RSS watchdog and the answer.
    pid: u32,
    /// The engine version from its ready line (its psychoscript version).
    version: String,
}

impl EngineProcess {
    /// Kills the engine and waits for it, so that it leaves no zombie behind.
    fn stop(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for EngineProcess {
    /// No worker outlives its slot: dropping a process kills and reaps it.
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The bounded pool of engine workers. Each slot holds at most one process behind its own
/// mutex; the pool state only tracks which slots are busy, so independent drawings run in
/// parallel while a slot serves one run at a time.
struct Pool {
    slots: Mutex<Vec<Arc<Mutex<Option<EngineProcess>>>>>,
    busy: Mutex<Vec<bool>>,
    free: Condvar,
}

static POOL: OnceLock<Pool> = OnceLock::new();

fn pool() -> &'static Pool {
    POOL.get_or_init(|| Pool {
        slots: Mutex::new(Vec::new()),
        busy: Mutex::new(Vec::new()),
        free: Condvar::new(),
    })
}

impl Pool {
    /// Claims a free slot, creating one while under the bound; waits while every slot is busy.
    /// The returned guard owns the slot: dropping it frees the slot and wakes the waiters,
    /// including on unwind, so a panicking host can never strand a busy slot.
    fn acquire(&'static self) -> SlotGuard {
        match self.claim(true) {
            Some(slot) => slot,
            // A waiting claim only returns once it has a slot.
            None => unreachable!("a waiting claim always takes a slot"),
        }
    }

    /// Claims a slot as `acquire` does, but without waiting when `wait` is false: None when every
    /// slot is busy and the pool is at its bound.
    fn claim(&'static self, wait: bool) -> Option<SlotGuard> {
        let mut busy = self.busy.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            // Only the first `pool_max()` slots are the pool: a slot past the bound is never handed out.
            let bound = pool_max();
            if let Some(at) = busy.iter().take(bound).position(|b| !*b) {
                busy[at] = true;
                return Some(self.guard(at));
            }
            if busy.len() < bound {
                let at = busy.len();
                busy.push(true);
                self.slots
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(Arc::new(Mutex::new(None)));
                return Some(self.guard(at));
            }
            if !wait {
                return None;
            }
            busy = self.free.wait(busy).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// The guard for slot `at`, which the caller has just marked busy.
    fn guard(&'static self, at: usize) -> SlotGuard {
        let slot = self.slots.lock().unwrap_or_else(PoisonError::into_inner)[at].clone();
        SlotGuard {
            pool: self,
            at,
            slot,
            settled: std::cell::Cell::new(false),
        }
    }

    /// Frees a claimed slot and wakes the waiters.
    fn release(&self, at: usize) {
        let mut busy = self.busy.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(slot) = busy.get_mut(at) {
            *slot = false;
        }
        drop(busy);
        self.free.notify_all();
    }
}

/// One claimed pool slot. The run settles the guard once its outcome is complete and any
/// broken worker handled; dropping an unsettled guard (unwind, or any path that abandons
/// the run mid-talk) stops the half-used worker first, so the next run on this key starts
/// a fresh engine instead of talking to one whose protocol state is unknown.
pub(crate) struct SlotGuard {
    pool: &'static Pool,
    at: usize,
    slot: Arc<Mutex<Option<EngineProcess>>>,
    settled: std::cell::Cell<bool>,
}

impl SlotGuard {
    fn settle(&self) {
        self.settled.set(true);
    }
}

/// A worker slot claimed without waiting: None when every worker is busy and the pool is full. A
/// background job takes one at its start and runs on it, so it counts against the pool like any run.
pub(crate) fn try_slot() -> Option<SlotGuard> {
    pool().claim(false)
}

impl Drop for SlotGuard {
    fn drop(&mut self) {
        if !self.settled.get() {
            let mut held = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(process) = held.take() {
                process.stop();
            }
        }
        self.pool.release(self.at);
    }
}

/// Per-drawing-key ownership: runs for one key never overlap (its session must not race
/// itself), while different keys proceed in parallel on different workers. Entries exist
/// only while a key is held or waited on.
struct KeyLocks {
    held: Mutex<HashMap<String, bool>>,
    free: Condvar,
}

static KEY_LOCKS: OnceLock<KeyLocks> = OnceLock::new();

fn key_locks() -> &'static KeyLocks {
    KEY_LOCKS.get_or_init(|| KeyLocks {
        held: Mutex::new(HashMap::new()),
        free: Condvar::new(),
    })
}

/// One claimed key. Dropping it releases the key and wakes its waiters, including on
/// unwind, so a panicking host can never strand a drawing's key for later runs.
struct KeyGuard(String);

impl Drop for KeyGuard {
    fn drop(&mut self) {
        release_key(&self.0);
    }
}

/// Claims a key, waiting while another run holds it.
fn acquire_key(key: &str) -> KeyGuard {
    let locks = key_locks();
    let mut held = locks.held.lock().unwrap_or_else(PoisonError::into_inner);
    loop {
        if held.get(key).copied().unwrap_or(false) {
            held = locks
                .free
                .wait(held)
                .unwrap_or_else(PoisonError::into_inner);
        } else {
            held.insert(key.to_owned(), true);
            return KeyGuard(key.to_owned());
        }
    }
}

/// Releases a claimed key and wakes its waiters.
fn release_key(key: &str) {
    {
        let mut held = key_locks()
            .held
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        held.remove(key);
    }
    key_locks().free.notify_all();
}

/// The JavaScript runtime that runs the engine, or None when there is none. Found once per service, in the order
/// of docs/next/script-ts-engine.md section 5.
pub(crate) fn runtime() -> Option<PathBuf> {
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
    let mut probe = Command::new(program);
    probe
        .arg("--version")
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    crate::process::hide_console(&mut probe);
    let output = probe.output().ok()?;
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
/// The build a paused run's state is pinned to: the digest of the embedded bundle, which carries its psychoscript
/// (docs/next/script-workspaces.md section 7). A different bundle, an update, refuses the paused runs it wrote.
pub(super) fn engine_pin() -> String {
    super::script_pause::sha256_hex(BUNDLE.as_bytes())
}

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
    // Node enforces this V8 heap cap; Bun accepts the flag but ignores it, so the RSS
    // watchdog in `talk` is Bun's hard bound. Both get the flag: it is the documented
    // constraint, not a silent no-op anywhere it works.
    let mut command = Command::new(runtime);
    command
        .arg(format!("--max-old-space-size={}", heap_mb()))
        .arg(bundle)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    crate::process::hide_console(&mut command);
    let mut child = command
        .spawn()
        .map_err(|e| format!("could not start {}: {e}", runtime.display()))?;
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("the script engine has no pipes".into());
    };
    let pid = child.id();
    let (sender, lines) = mpsc::channel();
    let reader = thread::Builder::new()
        .name("crtalo-script-engine".into())
        .spawn(move || {
            // Bounded lines: an engine that streams one enormous line stops here (the
            // channel closes and the run fails as a stopped engine) instead of growing
            // this process without bound.
            let mut buffered = BufReader::new(stdout);
            let mut chunk = [0u8; 64 * 1024];
            let mut line: Vec<u8> = Vec::new();
            loop {
                match buffered.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(count) => {
                        for &byte in &chunk[..count] {
                            if byte == b'\n' {
                                let text = String::from_utf8_lossy(&line).into_owned();
                                line.clear();
                                if sender.send(text).is_err() {
                                    return;
                                }
                            } else {
                                line.push(byte);
                                if line.len() > MAX_LINE_BYTES {
                                    return;
                                }
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
            if !line.is_empty() {
                let _ = sender.send(String::from_utf8_lossy(&line).into_owned());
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
    let mut process = EngineProcess {
        child,
        writer,
        lines,
        config: (runtime.to_path_buf(), bundle.to_path_buf()),
        runs: 0,
        pid,
        version: String::new(),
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
            Ok(line) if parse(&line).is_some_and(|m| m["type"] == "ready") => {
                if let Some(m) = parse(&line) {
                    process.version = m["version"].as_str().unwrap_or("unknown").to_owned();
                }
                return Ok(process);
            }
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
    claimed: Option<SlotGuard>,
) -> ScriptOutcome {
    if let Some(refused) = script::too_long_outcome(code, ENGINE) {
        return refused;
    }
    let started = Instant::now();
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
    // Same-key runs serialize on their key lock; independent keys run in parallel on the
    // bounded pool. Queue time is both waits together.
    let key_started = Instant::now();
    let _key_guard = acquire_key(&context.key);
    let key_wait = key_started.elapsed();
    let worker_started = Instant::now();
    // A claimed slot (a background job's) is already this run's; otherwise wait for one.
    let slot_guard = claimed.unwrap_or_else(|| pool().acquire());
    let slot = &slot_guard.slot;
    let queue_ms = (key_wait + worker_started.elapsed()).as_millis() as u64;
    let mut progress = Progress::for_run(context.service, context.read_only);
    progress.busy = context.busy_job.clone();
    let (mut outcome, pid, peak_rss) = {
        let mut pid = None;
        let mut guard = slot.lock().unwrap_or_else(PoisonError::into_inner);
        let mut engine_version = String::new();
        let segment_started = Instant::now();
        let (result, logs, broken, peak) = match ensure(&mut guard, runtime, &bundle) {
            Ok(process) => {
                pid = Some(process.pid);
                engine_version = process.version.clone();
                talk(process, draft, code, context, host, timing, &mut progress)
            }
            Err(e) => (
                Err(Failure::new(
                    "Internal",
                    format!("could not start the script engine: {e}"),
                )),
                Vec::new(),
                false,
                None,
            ),
        };
        // A broken worker is stopped and reaped here; the slot starts fresh next run.
        if broken && let Some(process) = guard.take() {
            process.stop();
        }
        // A run that paused asks for its crops (or an error pause asks for a picture of the draft) now, while the
        // draft is still this run's (script_pause.rs).
        let result = match result {
            Ok(mut done) => {
                if let Some(paused) = done.pause.as_mut() {
                    paused.failed_call = progress.failed_call();
                    paused.error_pause = context.error_pause;
                    if paused.kind == "error" {
                        let before = progress.pictures.len() + progress.pictures_dropped;
                        if progress.tool(draft, host, "look", &json!({})).is_ok()
                            && progress.pictures.len() + progress.pictures_dropped > before
                            && let Some(picture) = progress.pictures.last()
                        {
                            paused.pictures.push(picture.clone());
                        }
                    } else {
                        paused.pictures = super::script_pause::render_crops(
                            &mut progress,
                            draft,
                            host,
                            &mut paused.ask,
                        );
                    }
                }
                Ok(done)
            }
            failed => failed,
        };
        let mut outcome = conclude(progress, draft, before, result, logs, ENGINE, context.keep);
        outcome.engine_version = engine_version;
        outcome.active_ms = segment_started.elapsed().as_millis() as u64;
        (outcome, pid, peak)
    };
    // The run is complete and any broken worker already stopped above: settle the
    // slot guard so its drop only frees the slot. The guards release the slot and
    // then the key at scope exit; on unwind they do so immediately (dropping a
    // half-used worker first), never stranding either.
    slot_guard.settle();
    drop(slot_guard);
    drop(_key_guard);
    outcome.worker_pid = pid;
    outcome.peak_rss_bytes = peak_rss;
    script::enrich(&mut outcome, context, started, queue_ms);
    outcome
}

/// How long a check waits for the engine's answer before it calls the engine silent.
const CHECK_WAIT: Duration = Duration::from_secs(15);

/// Parses and compiles `code` on the TypeScript engine without running it (the protocol's `check` message), so a
/// recipe is refused before it is saved when this engine would fail it. It takes a free worker and never waits
/// for one: a background job may hold every worker for minutes, and a save should say so at once. Err carries the
/// engine's message.
pub(crate) fn check(runtime: &Path, code: &str) -> Result<(), String> {
    let bundle = bundle_file()?;
    let claimed = try_slot().ok_or_else(|| {
        "all script workers are busy, and a check needs one. Try again when a run finishes"
            .to_owned()
    })?;
    let answer = {
        let mut guard = claimed.slot.lock().unwrap_or_else(PoisonError::into_inner);
        let (answer, broken) = match ensure(&mut guard, runtime, &bundle) {
            Ok(process) => ask_check(process, code),
            Err(e) => (Err(e), false),
        };
        // A worker that went silent or could not be written to is stopped; the next check starts another.
        if broken && let Some(process) = guard.take() {
            process.stop();
        }
        answer
    };
    claimed.settle();
    drop(claimed);
    answer
}

/// Sends one check and waits for its `checked` answer. The bool says the engine can no longer be used.
fn ask_check(process: &mut EngineProcess, code: &str) -> (Result<(), String>, bool) {
    process.runs += 1;
    let number = process.runs;
    let request = json!({"type": "check", "check": number, "code": code});
    if write_line(process, &request, CHECK_WAIT).is_err() {
        return (
            Err("could not send the program to the script engine".into()),
            true,
        );
    }
    let deadline = Instant::now() + CHECK_WAIT;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match process.lines.recv_timeout(left) {
            Ok(line) => {
                let Some(message) = parse(&line) else {
                    continue;
                };
                if message["type"] != "checked" || message["check"] != json!(number) {
                    continue;
                }
                if message["ok"] == true {
                    return (Ok(()), false);
                }
                let text = message["error"]["message"]
                    .as_str()
                    .unwrap_or("the program does not parse");
                return (Err(text.to_owned()), false);
            }
            Err(_) => {
                return (
                    Err("the script engine did not answer the check".into()),
                    true,
                );
            }
        }
    }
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
) -> (Result<Completed, Failure>, Vec<String>, bool, Option<u64>) {
    process.runs += 1;
    let run = process.runs;
    let request = run_message(run, code, context, timing);
    let silence = timing.silence();
    let rss_cap = max_rss_bytes();
    let mut peak_rss: Option<u64> = None;
    // When a cancel was first seen: the engine gets the grace to reach its next call before it is stopped.
    let mut cancel_seen: Option<Instant> = None;
    // The request of the `ask` or `error_pause` this run made last, kept for the `suspended` line that follows it:
    // (kind, request/error).
    let mut pending_pause: Option<(String, Value)> = None;
    if write_line(process, &request, silence).is_err() {
        let failure = Failure::new(
            "Internal",
            "could not send the program to the script engine",
        );
        return (Err(failure), Vec::new(), true, peak_rss);
    }
    let mut deadline = Instant::now() + silence;
    loop {
        // Poll in short slices so the RSS watchdog runs even while the engine is silent:
        // a memory-hungry program must be stopped by its size, not only by its silence.
        let slice = std::cmp::min(
            deadline.saturating_duration_since(Instant::now()),
            Duration::from_millis(100),
        );
        match process.lines.recv_timeout(slice) {
            Ok(line) => {
                if let Some(rss) = rss_bytes(process.pid) {
                    peak_rss = Some(peak_rss.map_or(rss, |old| old.max(rss)));
                }
                if Instant::now() >= deadline {
                    return (
                        Err(Failure::new(
                            "TimeoutExceeded",
                            "the script engine stopped sending valid messages",
                        )),
                        Vec::new(),
                        true,
                        peak_rss,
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
                    // crtalo.ask: Crtalo says whether this run may pause, and what it asked (script_pause.rs).
                    Some("ask") => {
                        let decided = if script::cancelled(&timing.cancel) {
                            Err(CANCELLED.to_owned())
                        } else {
                            super::script_pause::decide(context, &message["args"])
                        };
                        let answer = match decided {
                            Ok(request) => {
                                pending_pause = Some(("ask".into(), request));
                                Ok(json!({"pause": true}))
                            }
                            Err(error) => Err(error),
                        };
                        let reply = reply_message(run, &message["call"], answer);
                        if write_line(process, &reply, silence).is_err() {
                            let failure =
                                Failure::new("Internal", "could not answer a call of the program");
                            return (Err(failure), Vec::new(), true, peak_rss);
                        }
                        deadline = Instant::now() + silence;
                    }
                    // The hidden error hook of on_error "pause": an uncaught error asks to wait.
                    Some("error_pause") => {
                        let decided = if script::cancelled(&timing.cancel) {
                            Err(CANCELLED.to_owned())
                        } else {
                            super::script_pause::decide_error(context, &message["args"])
                        };
                        let answer = match decided {
                            Ok(error) => {
                                pending_pause = Some(("error".into(), error));
                                Ok(json!({"pause": true}))
                            }
                            Err(error) => Err(error),
                        };
                        let reply = reply_message(run, &message["call"], answer);
                        if write_line(process, &reply, silence).is_err() {
                            let failure =
                                Failure::new("Internal", "could not answer a call of the program");
                            return (Err(failure), Vec::new(), true, peak_rss);
                        }
                        deadline = Instant::now() + silence;
                    }
                    // The run stopped at its ask or error and its state is saved; the caller parks it.
                    Some("suspended") => {
                        let result = match super::script_pause::paused_from(
                            &message,
                            pending_pause.take(),
                        ) {
                            Ok(paused) => Ok(Completed {
                                value: Value::Null,
                                memory: paused.memory.clone(),
                                session: None,
                                pause: Some(paused),
                            }),
                            Err(text) => Err(Failure::new("Internal", text)),
                        };
                        return (result, Vec::new(), false, peak_rss);
                    }
                    Some("call") => {
                        // A cancelled run answers its next call with an error, so the program ends
                        // (and `on_error` keeps or rolls back what it did); no tool runs for it.
                        let answer = if script::cancelled(&timing.cancel) {
                            Err(CANCELLED.to_owned())
                        } else {
                            answer_call(progress, draft, host, &message)
                        };
                        let reply = reply_message(run, &message["call"], answer);
                        if write_line(process, &reply, silence).is_err() {
                            let failure =
                                Failure::new("Internal", "could not answer a call of the program");
                            return (Err(failure), Vec::new(), true, peak_rss);
                        }
                        deadline = Instant::now() + silence;
                    }
                    Some("done") => {
                        let mut result = finished(&message, timing);
                        if script::cancelled(&timing.cancel)
                            && let Err(failure) = &mut result
                        {
                            failure.kind = "Cancelled".to_owned();
                        }
                        return (result, strings(&message["logs"]), false, peak_rss);
                    }
                    _ => {}
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                if let Some(rss) = rss_bytes(process.pid) {
                    peak_rss = Some(peak_rss.map_or(rss, |old| old.max(rss)));
                    if rss > rss_cap {
                        let failure = Failure::new(
                            "MemoryExceeded",
                            format!(
                                "the script engine worker used {rss} bytes of memory (peak {} bytes), over the {rss_cap} byte cap, so it was stopped; the next program starts a fresh worker",
                                peak_rss.unwrap_or(rss)
                            ),
                        );
                        return (Err(failure), Vec::new(), true, peak_rss);
                    }
                }
                if script::cancelled(&timing.cancel) {
                    let seen = *cancel_seen.get_or_insert_with(Instant::now);
                    if seen.elapsed() >= timing.grace {
                        // A program that makes no canvas call cannot reach its next one: stop the engine.
                        // Its state died with it, so the run is rolled back, whatever `on_error` says.
                        let failure = Failure::new(
                            "Cancelled",
                            "the run was cancelled and made no canvas call within the grace, so the script engine was stopped",
                        );
                        return (Err(failure), Vec::new(), true, peak_rss);
                    }
                }
                if Instant::now() >= deadline {
                    let failure = Failure::new(
                        "TimeoutExceeded",
                        format!(
                            "the script engine sent nothing for {} seconds, so it was stopped",
                            silence.as_secs()
                        ),
                    );
                    return (Err(failure), Vec::new(), true, peak_rss);
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                let failure = Failure::new("Internal", "the script engine stopped unexpectedly");
                return (Err(failure), Vec::new(), true, peak_rss);
            }
        }
    }
}

/// The worker's resident set, in bytes, from /proc on Linux; None where that is unavailable
/// (the heap flag and the protocol budgets still apply there).
#[cfg(target_os = "linux")]
fn rss_bytes(pid: u32) -> Option<u64> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let kib: u64 = rest.trim().trim_end_matches("kB").trim().parse().ok()?;
            return Some(kib << 10);
        }
    }
    None
}

#[cfg(not(target_os = "linux"))]
fn rss_bytes(_pid: u32) -> Option<u64> {
    None
}

fn run_message(run: u64, code: &str, context: &Context, timing: &Timing) -> Value {
    // Clearing declarations or the library both start a fresh session; a cleared library
    // sends no library text. A cleared memory sends an empty object. The clears themselves
    // are saved only with the run's checkpoint (see script.rs Context).
    let reset = context.reset
        || context.library_given
        || context.clear_declarations
        || context.clear_library;
    let fresh = reset || context.session.is_none();
    let library_text = if context.clear_library {
        ""
    } else {
        context.library.as_str()
    };
    let library = (fresh && !library_text.is_empty()).then_some(library_text);
    let session = if reset {
        None
    } else {
        context.session.as_ref().map(|bytes| STANDARD.encode(bytes))
    };
    let memory = if context.clear_memory {
        Value::Object(Map::new())
    } else {
        Value::Object(context.memory.clone())
    };
    let mut message = json!({
        "type": "run",
        "run": run,
        "key": context.key,
        "code": code,
        "library": library,
        "reset": reset,
        "keep": context.keep,
        "session": session,
        "memory": memory,
        "timeout_ms": timing.timeout_ms,
        "max_output_bytes": timing.max_output_bytes,
        "max_session_bytes": timing.max_session_bytes,
        "max_snapshot_bytes": super::script_pause::MAX_SNAPSHOT_BYTES,
        "script_api": script::SCRIPT_API_VERSION,
        "tools": super::registry::engine_tool_names(),
        "services": super::registry::service_names(),
        "scope": if context.service { "service" } else { "drawing" },
    });
    // A paused run continues from its saved state: no code, library or session of its own (the state has them).
    if let Some(resume) = &context.resume {
        message["library"] = Value::Null;
        message["reset"] = json!(false);
        message["session"] = Value::Null;
        message["resume"] = super::script_pause::resume_message(resume);
    }
    message
}

/// Answers one call from the engine the way the Rust engine answers a tool call: the same Progress.
fn answer_call(
    progress: &mut Progress,
    draft: &mut Draft,
    host: &mut dyn Host,
    message: &Value,
) -> Result<Value, String> {
    let tool = message["tool"].as_str().unwrap_or_default();
    let args = message.get("args").cloned().unwrap_or_else(|| json!({}));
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
        // Arguments go through untouched: `Progress::work` normalizes them (top-level
        // `id`/`revision` off, conflicting `element_id` refused) on the calling thread,
        // the same path the Rust engine's calls take.
        // crtalo.<name>(args): the service function's name and its arguments, as the program wrote them.
        "service" => Work::Service {
            name: args["name"].as_str().unwrap_or_default().to_owned(),
            args: args.get("args").cloned().unwrap_or_else(|| json!({})),
        },
        name if super::registry::script_callable(name) => Work::Tool {
            name: name.to_owned(),
            args,
        },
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
fn finished(message: &Value, timing: &Timing) -> Result<Completed, Failure> {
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
        // An oversized session is not a checkpoint: the failure stands without one.
        let partial = message["session"]
            .as_str()
            .and_then(|text| STANDARD.decode(text).ok())
            .filter(|session| session.len() <= timing.max_session_bytes)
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
    if session.len() > timing.max_session_bytes {
        return Err(Failure::new(
            "SessionTooLarge",
            format!(
                "the script engine sent a session of {} bytes, over the {} byte limit",
                session.len(),
                timing.max_session_bytes
            ),
        ));
    }
    Ok(Completed {
        value: message.get("value").cloned().unwrap_or(Value::Null),
        memory,
        session: Some(session),
        pause: None,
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

/// Tests: stops every pooled engine, so the next run starts a fresh process, as after a restart of the service.
/// A slot's lock is held by any run that uses it, so this waits for runs in flight and never stops one.
#[cfg(test)]
pub(crate) fn stop_engines_for_test() {
    if let Some(pool) = POOL.get() {
        let slots = pool
            .slots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        for slot in slots {
            let process = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
            if let Some(process) = process {
                process.stop();
            }
        }
    }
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

    /// The TS host answers a call through the same Progress as the Rust engine, so the
    /// script argument normalization (drawing `id`/`revision` off, `element_id` standing)
    /// happens once, there: a drawing id beside `element_id` is stripped, and a
    /// clean `element_id` reaches an editor-profile chart edit.
    #[test]
    fn ts_calls_normalize_element_id_through_the_shared_progress_path() {
        use crate::scene::{ChartData, Document, Element};
        let mut chart = Element::new("chart", 0.0, 0.0);
        chart.id = "c1".into();
        (chart.w, chart.h) = (640.0, 420.0);
        chart.chart = Some(ChartData {
            text: "chart bar\ntitle Sales\ndata\nQuarter,Sales\nQ1,120\n".into(),
            reveal: None,
        });
        let mut doc = Document::default();
        doc.elements.push(chart);
        let mut draft = Draft::new(doc, 0, Profile::Editor, Mode::Diagram);
        draft.scope = crate::canvas_api::Scope::everything();
        let mut progress = Progress::default();
        let mut host = Recorder::default();

        // A drawing id beside the element name is stripped, not a conflict: the
        // run supplies the drawing, and `element_id` names the element. The
        // revision the run supplies is not the caller's to spend either.
        let answered = answer_call(
            &mut progress,
            &mut draft,
            &mut host,
            &json!({"tool":"chart_edit","args":{
                "id":"drawing1","revision":99,"element_id":"c1",
                "ops":[{"op":"set_type","type":"line"}]}}),
        )
        .unwrap();
        assert_eq!(answered["chart"]["type"], "line", "{answered}");
        assert!(
            draft
                .element("c1")
                .unwrap()
                .chart
                .as_ref()
                .unwrap()
                .text
                .starts_with("chart line"),
            "the drawing id did not become a target"
        );
    }

    /// The committed engine end to end: the JS side forwards both names, the Rust host
    /// strips the drawing `id`, and a clean `element_id` lands - the same answers the Rust
    /// engine gives for the same program (script.rs tests).
    #[test]
    fn the_real_engine_normalizes_element_id_like_the_rust_engine() {
        let Some(f) = fake() else {
            eprintln!("skipped: no bun or node to run the engine");
            return;
        };
        force_runtime(Some(Some(f.runtime.clone())));
        force_bundle(Some(
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("script-engine/dist/engine.mjs"),
        ));
        script::force_engine(Some("ts"));
        use crate::scene::{ChartData, Document, Element};
        let mut chart = Element::new("chart", 0.0, 0.0);
        chart.id = "c1".into();
        (chart.w, chart.h) = (640.0, 420.0);
        chart.chart = Some(ChartData {
            text: "chart bar\ntitle Sales\ndata\nQuarter,Sales\nQ1,120\n".into(),
            reveal: None,
        });
        let mut doc = Document::default();
        doc.elements.push(chart);
        let mut draft = Draft::new(doc, 0, Profile::Editor, Mode::Diagram);
        draft.scope = crate::canvas_api::Scope::everything();
        let out = script::run_in(
            &mut draft,
            "let message = '';
             try { canvas.chart_edit({id:'drawing1', element_id:'c1', ops:[{op:'set_type', type:'line'}]}); message = 'no-throw'; }
             catch (e) { message = String(e.message ?? e); }
             const edited = canvas.chart_edit({element_id:'c1', ops:[{op:'set_type', type:'line'}]});
             [message, edited.chart.type]",
            &Context {
                key: "real-engine-element-id".into(),
                ..Context::default()
            },
            &mut Recorder::default(),
        );
        assert!(out.ok, "{:?}", out.error);
        assert_eq!(out.engine, "ts");
        assert_eq!(out.value, json!(["no-throw", "line"]), "{}", out.value);
        unpoint();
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
            max_session_bytes: script::MAX_SESSION_BYTES,
            cancel: None,
        }
    }

    /// The watchdog's silence is each run's own limit plus the grace, never a fixed figure.
    #[test]
    fn the_silence_watchdog_follows_each_runs_own_limit() {
        let short = Timing::for_budget(&script::Budget {
            timeout_ms: 300,
            cancel: None,
        });
        assert_eq!(short.silence(), Duration::from_millis(300) + GRACE);
        let long = Timing::for_budget(&script::Budget {
            timeout_ms: 300_000,
            cancel: None,
        });
        assert_eq!(long.silence(), Duration::from_secs(305));
        assert_eq!(Timing::standard().silence(), Duration::from_secs(25));
    }

    /// A pool at its bound refuses a claim that would wait, and a freed slot can be claimed again.
    #[test]
    fn a_full_pool_refuses_a_claim_without_waiting() {
        let private: &'static Pool = Box::leak(Box::new(Pool {
            slots: Mutex::new(Vec::new()),
            busy: Mutex::new(Vec::new()),
            free: Condvar::new(),
        }));
        force_pool_max(Some(1));
        let first = private
            .claim(false)
            .expect("the first claim takes the only slot");
        assert!(
            private.claim(false).is_none(),
            "a full pool gave out a second slot"
        );
        drop(first);
        assert!(
            private.claim(false).is_some(),
            "a freed slot was not claimable again"
        );
        force_pool_max(None);
    }

    /// A background run claims its worker up front: a pool with no worker refuses it at once.
    #[test]
    fn try_slot_is_none_when_the_pool_has_no_worker_to_give() {
        force_pool_max(Some(0));
        assert!(try_slot().is_none());
        force_pool_max(None);
    }

    #[test]
    fn an_unwind_releases_the_key_and_worker_slot() {
        let key = "test-unwind-releases-key-and-worker";
        // A private pool: the shared one is claimed by parallel engine tests, so a busy flag
        // there says nothing about this slot.
        let private: &'static Pool = Box::leak(Box::new(Pool {
            slots: Mutex::new(Vec::new()),
            busy: Mutex::new(Vec::new()),
            free: Condvar::new(),
        }));
        let slot_index = std::cell::Cell::new(None);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _key = acquire_key(key);
            let slot = private.acquire();
            slot_index.set(Some(slot.at));
            panic!("simulated host panic");
        }));
        assert!(result.is_err());
        assert!(
            !key_locks()
                .held
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .contains_key(key)
        );
        let at = slot_index.get().expect("the slot was acquired");
        assert!(!private.busy.lock().unwrap_or_else(PoisonError::into_inner)[at]);
        let _same_key = acquire_key(key);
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

    /// The committed bundle, run for real, offers canvas.components like the
    /// Rust engine: create a master from the program's own shapes, define a
    /// token, insert and read an instance back, and change its parameter.
    /// Regression: the TS registry once omitted components, so every such
    /// program threw a TypeError on the default (TS) engine alone.
    #[test]
    fn the_real_engine_answers_canvas_components_against_the_draft() {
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
        let out = script::run_in(
            &mut d,
            "canvas.shapes({ shapes: [
                 { id: 'bg', kind: 'rect', at: [100, 100], box: [160, 48] },
                 { id: 'cap', kind: 'text', at: [110, 108], box: [140, 32], label: 'Save' },
               ] });
             const made = canvas.components({ op: 'create', name: 'Button', ids: ['bg', 'cap'],
               parameters: [{ name: 'label', default: 'Save' }] });
             const tok = canvas.components({ op: 'define_token', name: 'brand', kind: 'color', value: '#1971c2' });
             const ins = canvas.components({ op: 'insert', master: 'Button', at: [400, 300], params: { label: 'Go' } });
             const got = canvas.components({ op: 'get', element_id: ins.root_id });
             const listed = canvas.components({ op: 'list' });
             [typeof canvas.components, made.master_id === listed.masters[0].id, tok.token.name,
              ins.ids.length, got.instance.params.label, listed.instances[0].params.label,
              listed.tokens.length]",
            &Context {
                key: "real-engine-components".into(),
                ..Context::default()
            },
            &mut Recorder::default(),
        );
        assert!(out.ok, "{:?}", out.error);
        assert_eq!(out.engine, "ts");
        assert_eq!(
            out.value,
            json!(["function", true, "brand", 2, "Go", "Go", 1]),
            "{}",
            out.value
        );
        assert_eq!(out.calls, 6);
        assert_eq!(d.document.components.len(), 1);
        assert_eq!(d.document.components[0].name, "Button");
        assert_eq!(d.document.tokens.len(), 1);
        assert_eq!(d.document.tokens[0].name, "brand");
        assert!(d.document.elements.iter().any(|e| e.component.is_some()));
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
            None,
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
            None,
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
            None,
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

    /// A fake engine that busy-waits ~400 ms per run and reports its interval and pid, so
    /// tests can see whether two runs overlapped.
    const TIMING_FAKE: &str = r#"import readline from "node:readline";
const send = (m) => process.stdout.write(JSON.stringify(m) + "\n");
const runs = new Map();
send({ type: "ready", engine: "fake", version: "test", api: 2, pid: process.pid });
readline.createInterface({ input: process.stdin }).on("line", (line) => {
  const message = JSON.parse(line);
  if (message.type === "run") {
    const started = Date.now();
    const until = started + 400;
    while (Date.now() < until) {}
    runs.set(message.run, { message, started });
    send({ type: "call", run: message.run, call: 1, tool: "shapes",
      args: { shapes: [{ id: "t" + message.run + "-" + process.pid, kind: "rect", at: [0, 0], box: [80, 50] }] } });
  } else if (message.type === "reply") {
    const held = runs.get(message.run);
    runs.delete(message.run);
    send({ type: "done", run: message.run, ok: true,
      value: { pid: process.pid, key: held.message.key, started: held.started, ended: Date.now() },
      logs: [], memory: {}, session: Buffer.from("s-" + held.message.key).toString("base64") });
  }
});
"#;

    fn timing_fake() -> Option<Fake> {
        let fake = fake()?;
        std::fs::write(&fake.bundle, TIMING_FAKE).ok()?;
        Some(fake)
    }

    fn run_timed(f: &Fake, key: &str) -> ScriptOutcome {
        force_runtime(Some(Some(f.runtime.clone())));
        force_bundle(Some(f.bundle.clone()));
        script::force_engine(Some("ts"));
        let mut d = empty();
        let out = script::run_in(
            &mut d,
            "return 1",
            &Context {
                key: key.to_owned(),
                ..Context::default()
            },
            &mut Recorder::default(),
        );
        unpoint();
        out
    }

    #[test]
    fn independent_keys_run_in_parallel_on_the_pool() {
        let Some(f) = timing_fake() else { return };
        force_pool_max(Some(4));
        let (a, b) = std::thread::scope(|scope| {
            let ha = scope.spawn(|| run_timed(&f, "draw-a"));
            let hb = scope.spawn(|| run_timed(&f, "draw-b"));
            (ha.join().unwrap(), hb.join().unwrap())
        });
        force_pool_max(None);
        assert!(a.ok && b.ok, "{:?} {:?}", a.error, b.error);
        assert_eq!(a.engine_version, "test");
        assert!(a.worker_pid.is_some() && b.worker_pid.is_some());
        let (a0, a1) = (
            a.value["started"].as_u64().unwrap(),
            a.value["ended"].as_u64().unwrap(),
        );
        let (b0, b1) = (
            b.value["started"].as_u64().unwrap(),
            b.value["ended"].as_u64().unwrap(),
        );
        assert!(
            a0 < b1 && b0 < a1,
            "runs did not overlap: {a0}-{a1} vs {b0}-{b1}"
        );
        assert!(
            a.duration_ms >= 300,
            "duration not reported: {}",
            a.duration_ms
        );
    }

    #[test]
    fn the_same_key_serializes_on_the_pool() {
        let Some(f) = timing_fake() else { return };
        force_pool_max(Some(4));
        let (a, b) = std::thread::scope(|scope| {
            let ha = scope.spawn(|| run_timed(&f, "same-key"));
            let hb = scope.spawn(|| run_timed(&f, "same-key"));
            (ha.join().unwrap(), hb.join().unwrap())
        });
        force_pool_max(None);
        assert!(a.ok && b.ok, "{:?} {:?}", a.error, b.error);
        let (a0, a1) = (
            a.value["started"].as_u64().unwrap(),
            a.value["ended"].as_u64().unwrap(),
        );
        let (b0, b1) = (
            b.value["started"].as_u64().unwrap(),
            b.value["ended"].as_u64().unwrap(),
        );
        assert!(
            a1 <= b0 || b1 <= a0,
            "same-key runs overlapped: {a0}-{a1} vs {b0}-{b1}"
        );
        // The second run waited for the key, and says so.
        assert!(a.queue_ms > 0 || b.queue_ms > 0, "no queue wait reported");
    }

    #[test]
    fn a_crashing_engine_fails_cleanly_and_the_next_run_recovers() {
        let Some(f) = fake() else { return };
        std::fs::write(
            &f.bundle,
            "process.stdout.write(JSON.stringify({type:'ready',version:'x',api:2})+'\\n'); process.stdin.on('data', () => process.exit(3)); setInterval(() => {}, 1000);",
        )
        .unwrap();
        point_at(&f);
        let mut d = empty();
        let crashed = script::run_in(
            &mut d,
            "return 1",
            &Context::default(),
            &mut Recorder::default(),
        );
        assert!(!crashed.ok);
        assert_eq!(crashed.error.as_ref().unwrap()["kind"], "Internal");
        assert!(ids_of(&d).is_empty());
        unpoint();
        let Some(good) = fake() else { return };
        point_at(&good);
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
    fn rss_reads_this_process_and_the_cap_is_sane() {
        #[cfg(target_os = "linux")]
        assert!(rss_bytes(std::process::id()).is_some_and(|rss| rss > 0));
        let cap = max_rss_bytes();
        assert!(((64 << 20)..=(4096 << 20)).contains(&cap), "{cap}");
        assert_eq!(pool_max(), 4);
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
