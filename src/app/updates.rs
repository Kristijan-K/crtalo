//! The in-app side of updates: Help and Settings lead to the Updates dialog, which checks for a newer
//! build when the person asks, shows the progress of an update, and offers a restart once an
//! installed update is waiting. When the window opens, it also checks once a day, and it checks again
//! every six hours while the window stays open. A newer build found that way opens the dialog if the
//! window is free, or shows a pill in the top bar if it is busy.
//! The update itself runs as a child process of the launcher, so closing this window never interrupts
//! it. See distribution-and-updates.md, section 7 and contract 16.3.
//! The only timer reads the manifest's modification time, and the re-checks ride on that same look.
//! Only the launch check and the re-check run without the person asking.
use super::{AppState, Modal};
use crate::ai::{self, SharedWake};
use crate::install::manifest::{self, Manifest};
use crate::paths::{Dirs, Platform};
use crate::version;
use rune::Tx;
use serde::Deserialize;
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How often an open window looks at the manifest's modification time.
pub const LOOK_EVERY: Duration = Duration::from_secs(30);
/// How long the launch check waits after the last check before it runs again.
pub const AUTO_CHECK_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// How long an open window waits between quiet checks. The check is started from the same look that
/// reads the manifest, so it runs no more often than `LOOK_EVERY` allows.
pub const RECHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
/// The phases the updater reports, in the order it runs them.
pub const PHASES: [&str; 8] = [
    "fetch",
    "build",
    "verify",
    "switch",
    "migrate",
    "integrate",
    "service",
    "done",
];
/// What the person sees when the updater's output ends before it reports a result.
pub const STOPPED: &str =
    "The update stopped before it finished. Run crtalo update in a terminal to see what happened.";

/// Starts a launcher with arguments and returns its standard output, read line by line. A test
/// passes a function that returns recorded text, so no process starts.
pub type Spawner =
    Arc<dyn Fn(&Path, &[&str]) -> Result<Box<dyn BufRead + Send>, String> + Send + Sync>;

/// The newer build that `update --check --json` found.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Available {
    pub version: String,
    #[serde(rename = "ref", default)]
    pub reference: String,
    #[serde(default)]
    pub commit: String,
    #[serde(default)]
    pub notes: String,
}

/// The installed build as the updater reads it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Installed {
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub commit: String,
    #[serde(default)]
    pub channel: String,
}

/// The one object that `update --check --json` prints.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct CheckReport {
    #[serde(default)]
    pub installed: Installed,
    #[serde(default)]
    pub available: Option<Available>,
    #[serde(default)]
    pub error: Option<String>,
}

/// One line that `update --yes --json` prints.
#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    /// A step in progress, with the updater's latest message about it.
    Phase { phase: String, message: String },
    /// The update finished and the new build is in place.
    Done {
        installed: String,
        reload_chats: bool,
        restart_windows: bool,
    },
    /// The update stopped. `rolled_back` says whether the old build was put back.
    Error { message: String, rolled_back: bool },
}

#[derive(Deserialize)]
struct RawLine {
    phase: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    installed: String,
    #[serde(default)]
    reload_chats: bool,
    #[serde(default)]
    restart_windows: bool,
    #[serde(default)]
    rolled_back: bool,
}

/// Reads one line of progress output. Any other text is an error, so the caller can ignore it.
pub fn parse_line(text: &str) -> Result<Line, String> {
    let raw: RawLine =
        serde_json::from_str(text.trim()).map_err(|e| format!("Not an update line ({e})."))?;
    Ok(match raw.phase.as_str() {
        "done" => Line::Done {
            installed: raw.installed,
            reload_chats: raw.reload_chats,
            restart_windows: raw.restart_windows,
        },
        "error" => Line::Error {
            message: raw.message,
            rolled_back: raw.rolled_back,
        },
        _ => Line::Phase {
            phase: raw.phase,
            message: raw.message,
        },
    })
}

/// Where the Updates dialog's check stands.
#[derive(Clone, Debug, PartialEq)]
pub enum Check {
    Idle,
    Checking,
    UpToDate,
    Available(Available),
    Failed(String),
}

/// What the launch check's result does to the window.
#[derive(Clone, Debug, PartialEq)]
pub enum AutoOutcome {
    /// The window is free, so the Updates dialog opens with the newer version.
    Open,
    /// The person is busy, so the top bar shows a pill that opens the dialog when clicked.
    Pill,
    /// Nothing is shown: the check failed, no newer version exists, or the person skipped this version.
    Quiet,
}

/// How long the launch check waits before it runs again. The check is due when it is switched on and
/// the last check is a day old or more. A last check of 0 means never. A last check in the future,
/// from a clock that was set back, also counts as due, so a wrong clock cannot stop checks for good.
pub fn auto_check_due(enabled: bool, last_check_secs: u64, now_secs: u64) -> bool {
    if !enabled {
        return false;
    }
    last_check_secs == 0
        || now_secs < last_check_secs
        || now_secs - last_check_secs >= AUTO_CHECK_EVERY.as_secs()
}

/// Whether an open window starts a quiet check again. It is never due when switched off. An automatic check
/// that started less than `RECHECK_EVERY` ago is never due, even when the last completed check lies in the
/// future, so a check that fails offline is not tried again every 30 seconds. Otherwise it is due when
/// `RECHECK_EVERY` has passed since the later of the last completed check and the last automatic check that
/// started. A time of 0 means nothing has run yet, which the launch check covers. A last check in the future,
/// from a clock that was set back, is due once no automatic check has started recently.
pub fn recheck_due(
    enabled: bool,
    last_check_secs: u64,
    last_start_secs: u64,
    now_secs: u64,
) -> bool {
    if !enabled {
        return false;
    }
    let every = RECHECK_EVERY.as_secs();
    if last_start_secs != 0 && now_secs >= last_start_secs && now_secs - last_start_secs < every {
        return false;
    }
    let last = last_check_secs.max(last_start_secs);
    last != 0 && (now_secs < last || now_secs - last >= every)
}

/// The build this program is, as "version commit". The launch check records it with the time of each
/// completed check, so a new install is checked even when an older build checked earlier that day.
pub fn running_build() -> String {
    format!("{} {}", version::VERSION, version::COMMIT)
}

/// Whether the launch check is due. It is never due when switched off. Otherwise it is due when this build
/// has not completed a check yet (`last_build` differs from `build`, which includes an empty `last_build`)
/// or when `auto_check_due` says the last check is a day old or more.
pub fn launch_check_due(
    enabled: bool,
    last_check_secs: u64,
    last_build: &str,
    build: &str,
    now_secs: u64,
) -> bool {
    enabled && (last_build != build || auto_check_due(true, last_check_secs, now_secs))
}

/// Decides what an automatic check's result does. Only a newer version that the person has not skipped is
/// shown: in the dialog when the window is free, and in the pill otherwise. Everything else is quiet. A
/// re-check passes `free = false`, so it never opens the dialog over the person's drawing.
pub fn auto_outcome(check: &Check, skipped: &str, free: bool) -> AutoOutcome {
    match check {
        Check::Available(a) if a.version != skipped => {
            if free {
                AutoOutcome::Open
            } else {
                AutoOutcome::Pill
            }
        }
        _ => AutoOutcome::Quiet,
    }
}

/// Where an update stands.
#[derive(Clone, Debug, PartialEq)]
pub enum Run {
    Idle,
    /// The child process has been started and has not reported yet.
    Starting,
    Running {
        phase: String,
        message: String,
    },
    Done {
        installed: String,
        reload_chats: bool,
        restart_windows: bool,
    },
    Failed {
        message: String,
        rolled_back: bool,
    },
}

/// Reads a check's output into what the dialog shows.
pub fn check_from(result: Result<String, String>) -> Check {
    let text = match result {
        Ok(text) => text,
        Err(e) => return Check::Failed(e),
    };
    match serde_json::from_str::<CheckReport>(&text) {
        Err(e) => Check::Failed(format!("Could not read the update check ({e}).")),
        Ok(report) => match (report.error.filter(|e| !e.is_empty()), report.available) {
            (Some(error), _) => Check::Failed(error),
            (None, Some(available)) => Check::Available(available),
            (None, None) => Check::UpToDate,
        },
    }
}

/// Whether the installed build differs from this running window, so the window should restart into it.
pub fn pending_restart(installed: &Manifest, version: &str, commit: &str) -> bool {
    installed.version != version || installed.commit != commit
}

/// Whether restarting `launcher` can actually start a different binary than the one running now.
/// When the launcher binary was replaced directly without updating `install.json`, the running
/// executable and `launcher` are the same file on disk, so restarting would loop on the same build.
pub fn restart_changes_binary(launcher: &Path) -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return true;
    };
    !same_binary(&exe, launcher)
}

fn same_binary(running: &Path, launcher: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let (Ok(a), Ok(b)) = (std::fs::metadata(running), std::fs::metadata(launcher)) else {
            return false;
        };
        a.dev() == b.dev() && a.ino() == b.ino()
    }
    #[cfg(not(unix))]
    {
        let (Ok(a), Ok(b)) = (
            std::fs::canonicalize(running),
            std::fs::canonicalize(launcher),
        ) else {
            return false;
        };
        a == b
    }
}

/// The program to start for a launcher. On Windows the `.com` shim beside the exe is preferred when
/// it exists, so a console opens for the command-line output instead of a window.
pub fn command_path(
    launcher: &Path,
    platform: Platform,
    exists: impl Fn(&Path) -> bool,
) -> PathBuf {
    if platform == Platform::Windows {
        let shim = launcher.with_extension("com");
        if exists(&shim) {
            return shim;
        }
    }
    launcher.to_path_buf()
}

/// What restarting does with the drawing. A drawing with a file is saved first, by the caller. An
/// untitled drawing with content must be saved under a name before the window can restart, so the
/// person is asked; an empty untitled one restarts as a fresh drawing.
#[derive(Clone, Debug, PartialEq)]
pub enum RestartPlan {
    AskToSave,
    Open(Vec<String>),
}

pub fn restart_plan(file: Option<&Path>, has_content: bool) -> RestartPlan {
    match (file, has_content) {
        (Some(path), _) => RestartPlan::Open(vec!["--file".into(), path.display().to_string()]),
        (None, false) => RestartPlan::Open(Vec::new()),
        (None, true) => RestartPlan::AskToSave,
    }
}

/// Runs a launcher and returns its standard output. The child is put in its own process group on
/// Unix, so closing this window never stops it, and a thread reaps it when it ends.
pub fn spawn_process(launcher: &Path, args: &[&str]) -> Result<Box<dyn BufRead + Send>, String> {
    let program = command_path(launcher, Platform::current(), |p| p.is_file());
    let mut command = Command::new(&program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    detach(&mut command);
    let mut child = command
        .spawn()
        .map_err(|e| format!("Could not run {}: {e}", program.display()))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| format!("Could not read the output of {}.", program.display()))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(Box::new(BufReader::new(stdout)))
}

/// Starts the installed launcher again with arguments, once this window has let go of its files.
/// The new window is not waited for, and a failure is only reported on stderr.
pub fn relaunch(launcher: &Path, args: &[String]) {
    let mut command = Command::new(launcher);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    detach(&mut command);
    if let Err(e) = command.spawn() {
        eprintln!("Crtalo: could not start {}: {e}", launcher.display());
    }
}

fn detach(command: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
    }
}

/// What a background thread reports back to the window.
#[derive(Debug)]
pub enum Event {
    Check(Result<String, String>),
    Line(String),
    /// The updater could not be started.
    Failed(String),
    /// The updater's output ended.
    Ended,
}

fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Runs `update --check --json` and returns all of its output.
fn check_output(spawn: &Spawner, launcher: &Path) -> Result<String, String> {
    let mut reader = spawn(launcher, &["update", "--check", "--json"])?;
    let mut text = String::new();
    reader
        .read_to_string(&mut text)
        .map_err(|e| format!("Could not read the update check ({e})."))?;
    Ok(text)
}

/// Runs `update --yes --json` and reports each line as it arrives, then the end of its output.
fn stream_update(spawn: &Spawner, launcher: &Path, send: &dyn Fn(Event)) {
    match spawn(launcher, &["update", "--yes", "--json"]) {
        Err(e) => send(Event::Failed(e)),
        Ok(reader) => {
            for line in reader.lines() {
                match line {
                    Ok(line) => send(Event::Line(line)),
                    Err(_) => break,
                }
            }
            send(Event::Ended);
        }
    }
}

/// The updates the window knows about: the installed manifest, the check and the update in progress.
pub struct UpdateState {
    /// Where the manifest is kept. None for a window that reads no install, as in tests.
    dirs: Option<Dirs>,
    pub manifest: Option<Manifest>,
    pub manifest_error: Option<String>,
    pub check: Check,
    pub run: Run,
    restart_needed: bool,
    seen_mtime: Option<SystemTime>,
    last_look: Option<Instant>,
    /// A restart waiting for this window to close: the launcher and its arguments.
    relaunch: Option<(PathBuf, Vec<String>)>,
    /// The current or last check was started by the launch check, not by the person.
    pub auto: bool,
    /// The automatic check is a re-check, started while the window was open. Its result only ever sets the
    /// pill, never the dialog. Meaningful only while `auto` is set; the launch check clears it.
    pub recheck: bool,
    /// A newer version the launch check found while the window was busy. The top-bar pill shows it
    /// until the person opens it.
    pub offer: Option<String>,
    /// The release being installed, kept so its notes can be shown once the update is done.
    pub installing: Option<Available>,
    /// Whether the launch check has been considered in this window session.
    auto_started: bool,
    /// When the last automatic check started, in seconds since the epoch, or 0 for none. The launch check
    /// and the re-check both set it. See `recheck_due`.
    last_auto_start: u64,
    events: Sender<Event>,
    inbox: Receiver<Event>,
    spawn: Spawner,
    waker: SharedWake,
}

impl UpdateState {
    /// The state for a running window: it reads the install manifest from `dirs` now and when it changes.
    pub fn new(dirs: Dirs, waker: SharedWake) -> Self {
        let mut state = Self::with_spawner(Some(dirs), waker, Arc::new(spawn_process));
        state.reload_manifest();
        state
    }

    #[cfg(test)]
    /// A state that reads no install and runs no process. Used by windows and tests that do not check.
    pub fn offline() -> Self {
        Self::with_spawner(
            None,
            Arc::new(std::sync::Mutex::new(None)),
            Arc::new(spawn_process),
        )
    }

    /// The state with a chosen spawner, so tests can feed recorded output.
    pub fn with_spawner(dirs: Option<Dirs>, waker: SharedWake, spawn: Spawner) -> Self {
        let (events, inbox) = mpsc::channel();
        Self {
            dirs,
            manifest: None,
            manifest_error: None,
            check: Check::Idle,
            run: Run::Idle,
            restart_needed: false,
            seen_mtime: None,
            last_look: None,
            relaunch: None,
            auto: false,
            recheck: false,
            offer: None,
            installing: None,
            auto_started: false,
            last_auto_start: 0,
            events,
            inbox,
            spawn,
            waker,
        }
    }

    /// The stable launcher from the manifest. None when nothing is installed by bin/install.
    pub fn launcher(&self) -> Option<PathBuf> {
        self.manifest.as_ref().map(|m| m.launcher.clone())
    }

    /// Whether an installed update is waiting for this window to restart.
    pub fn restart_needed(&self) -> bool {
        self.restart_needed
    }

    /// Whether this window watches the manifest at all.
    pub fn watches(&self) -> bool {
        self.dirs.is_some()
    }

    /// Reads the manifest again and remembers its modification time.
    pub fn reload_manifest(&mut self) {
        let Some(dirs) = self.dirs.clone() else {
            return;
        };
        self.seen_mtime = modified(&manifest::path(&dirs));
        match manifest::load(&dirs) {
            Ok(Some(found)) => {
                self.manifest = Some(found);
                self.manifest_error = None;
            }
            Ok(None) => {
                self.manifest = std::env::current_exe()
                    .ok()
                    .and_then(|exe| crate::install::implicit_manifest(&dirs, &exe));
                self.manifest_error = None;
            }
            Err(e) => {
                self.manifest = None;
                self.manifest_error = Some(e);
            }
        }
        self.restart_needed = self.manifest.as_ref().is_some_and(|m| {
            pending_restart(m, version::VERSION, version::COMMIT)
                && restart_changes_binary(&m.launcher)
        });
    }

    /// Looks at the manifest's modification time, at most every LOOK_EVERY. The manifest is read only
    /// when that time changed. Returns true when the window needs a redraw.
    pub fn tick(&mut self, now: Instant) -> bool {
        if self.dirs.is_none() {
            return false;
        }
        if self
            .last_look
            .is_some_and(|at| now.saturating_duration_since(at) < LOOK_EVERY)
        {
            return false;
        }
        self.last_look = Some(now);
        let Some(dirs) = &self.dirs else {
            return false;
        };
        if modified(&manifest::path(dirs)) == self.seen_mtime {
            return false;
        }
        self.reload_manifest();
        true
    }

    /// Applies everything the background threads have reported. Returns true when something changed.
    pub fn drain(&mut self) -> bool {
        let mut changed = false;
        while let Ok(event) = self.inbox.try_recv() {
            changed = true;
            self.apply(event);
        }
        changed
    }

    fn apply(&mut self, event: Event) {
        match event {
            Event::Check(result) => self.check = check_from(result),
            Event::Line(line) => self.apply_line(&line),
            Event::Failed(message) => {
                self.run = Run::Failed {
                    message,
                    rolled_back: false,
                };
            }
            Event::Ended => {
                if matches!(self.run, Run::Starting | Run::Running { .. }) {
                    self.run = Run::Failed {
                        message: STOPPED.into(),
                        rolled_back: false,
                    };
                }
            }
        }
    }

    /// Applies one line of progress. Text that is not a progress line is ignored.
    pub fn apply_line(&mut self, text: &str) {
        if text.trim().is_empty() {
            return;
        }
        let Ok(line) = parse_line(text) else {
            return;
        };
        let next = match line {
            Line::Phase { phase, message } => Run::Running { phase, message },
            Line::Done {
                installed,
                reload_chats,
                restart_windows,
            } => {
                self.reload_manifest();
                Run::Done {
                    installed,
                    reload_chats,
                    restart_windows,
                }
            }
            Line::Error {
                message,
                rolled_back,
            } => Run::Failed {
                message,
                rolled_back,
            },
        };
        self.run = next;
    }

    /// Runs the check on a thread. The dialog shows Checking until the result arrives.
    pub fn start_check(&mut self) {
        let Some(launcher) = self.launcher() else {
            return;
        };
        self.check = Check::Checking;
        let spawn = self.spawn.clone();
        let waker = self.waker.clone();
        let events = self.events.clone();
        std::thread::spawn(move || {
            let result = check_output(&spawn, &launcher);
            let _ = events.send(Event::Check(result));
            ai::wake(&waker);
        });
    }

    /// Starts the update as a child process and follows its output on a thread. The thread's
    /// progress is kept in this state, so closing and reopening the dialog still shows it.
    pub fn start_update(&mut self) {
        let Some(launcher) = self.launcher() else {
            return;
        };
        if let Check::Available(available) = &self.check {
            self.installing = Some(available.clone());
        }
        self.run = Run::Starting;
        let spawn = self.spawn.clone();
        let waker = self.waker.clone();
        let events = self.events.clone();
        std::thread::spawn(move || {
            stream_update(&spawn, &launcher, &|event: Event| {
                let _ = events.send(event);
                ai::wake(&waker);
            });
        });
    }

    #[cfg(test)]
    /// Sets the installed build directly, as a manifest read would. Tests use it to show a waiting
    /// update without a manifest file.
    pub(crate) fn set_installed(&mut self, installed: Option<Manifest>) {
        self.restart_needed = installed
            .as_ref()
            .is_some_and(|m| pending_restart(m, version::VERSION, version::COMMIT));
        self.manifest = installed;
        self.manifest_error = None;
    }

    /// Takes the restart the window asked for, once it has been told to close.
    pub fn take_relaunch(&mut self) -> Option<(PathBuf, Vec<String>)> {
        self.relaunch.take()
    }
}

/// Updates the settings file with a field-scoped mutation. Tests skip the write, so they never
/// change the person's settings.
#[cfg(not(test))]
fn update_settings(
    current: &ai::Settings,
    f: impl FnOnce(&mut ai::Settings),
) -> Result<ai::Settings, String> {
    let _ = current;
    ai::Settings::update(f)
}

/// Tests keep the settings in memory only. See the non-test version above.
#[cfg(test)]
fn update_settings(
    current: &ai::Settings,
    f: impl FnOnce(&mut ai::Settings),
) -> Result<ai::Settings, String> {
    let mut next = current.clone();
    f(&mut next);
    Ok(next)
}

impl AppState {
    /// Check now, from Settings or the dialog: opens the Updates dialog and checks at once. The check is the
    /// person's, so the result is shown in the dialog and never as a pill. A check already running, or an
    /// update in progress, is left to finish. A failed update is cleared, so the dialog shows the new check.
    pub fn check_now(&mut self) {
        self.updates.reload_manifest();
        self.modal = Modal::Updates;
        self.updates.auto = false;
        self.updates.recheck = false;
        self.updates.offer = None;
        if matches!(self.updates.check, Check::Checking)
            || matches!(self.updates.run, Run::Starting | Run::Running { .. })
        {
            return;
        }
        if matches!(self.updates.run, Run::Failed { .. }) {
            self.updates.run = Run::Idle;
        }
        self.updates.start_check();
    }

    /// The pill's click: opens the Updates dialog with the newer version the launch check found. The
    /// pill goes away, and the check stays as it was.
    pub fn open_offer(&mut self) {
        self.updates.offer = None;
        self.modal = Modal::Updates;
    }

    /// Skip this version: the launch check stays quiet about it from now on. Clears the pill and closes
    /// the dialog. Does nothing unless a newer version was found.
    pub fn skip_update(&mut self) {
        let Check::Available(available) = &self.updates.check else {
            return;
        };
        let version = available.version.clone();
        self.settings.skipped_update = version.clone();
        match update_settings(&self.settings, |s| s.skipped_update = version) {
            Ok(updated) => self.settings = updated,
            Err(e) => self.error = Some(format!("Settings: {e}")),
        }
        self.updates.offer = None;
        self.modal = Modal::None;
    }

    /// Turns the launch check on or off and saves the choice. The setting is kept only when it saves.
    pub fn toggle_update_check(&mut self) {
        let next = !self.settings.update_check_on_launch;
        match update_settings(&self.settings, |s| s.update_check_on_launch = next) {
            Ok(updated) => self.settings = updated,
            Err(e) => self.error = Some(format!("Settings: {e}")),
        }
    }

    /// Cancel: closes the Updates dialog. Nothing is kept, so a newer version found by the launch check
    /// is not shown in the top bar afterwards.
    pub fn dismiss_updates(&mut self) {
        self.modal = Modal::None;
    }

    /// Runs the launch check once per window session, when it is due. It does nothing for a snapshot, for a
    /// window that reads no install, or for an install with no launcher. Its result is applied by
    /// `apply_auto_check`, once the check has finished.
    fn auto_check(&mut self, now: SystemTime) {
        if self.updates.auto_started {
            return;
        }
        self.updates.auto_started = true;
        if self.snapshot_only || !self.updates.watches() || self.updates.launcher().is_none() {
            return;
        }
        let secs = now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        if !launch_check_due(
            self.settings.update_check_on_launch,
            self.settings.last_update_check,
            &self.settings.last_update_check_build,
            &running_build(),
            secs,
        ) {
            return;
        }
        // The time is recorded only when the check completes, in `check_finished`.
        self.updates.last_auto_start = secs;
        self.updates.auto = true;
        self.updates.recheck = false;
        self.updates.start_check();
    }

    /// Starts a quiet check while the window stays open, once `RECHECK_EVERY` has passed (see `recheck_due`).
    /// It starts only when no check or update is running and no dialog or slideshow is open, so the person
    /// is never interrupted. Its result is handled like the launch check's by `check_finished`.
    fn recheck(&mut self, now: SystemTime) {
        if self.snapshot_only || !self.updates.watches() || self.updates.launcher().is_none() {
            return;
        }
        let secs = now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        if !recheck_due(
            self.settings.update_check_on_launch,
            self.settings.last_update_check,
            self.updates.last_auto_start,
            secs,
        ) {
            return;
        }
        let busy = matches!(self.updates.check, Check::Checking)
            || matches!(self.updates.run, Run::Starting | Run::Running { .. });
        if busy || self.modal != Modal::None || self.slideshow.is_some() {
            return;
        }
        self.updates.last_auto_start = secs;
        self.updates.auto = true;
        self.updates.recheck = true;
        self.updates.start_check();
    }

    /// Handles a check that has just left Checking. A completed check (up to date, or a newer version) is
    /// recorded with this build, whoever asked for it. A failed check records nothing, so the next launch
    /// checks again. A launch check's result is then shown or dropped by `apply_auto_check`.
    fn check_finished(&mut self, now: SystemTime) {
        if matches!(self.updates.check, Check::UpToDate | Check::Available(_)) {
            let secs = now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
            let build = running_build();
            self.settings.last_update_check = secs;
            self.settings.last_update_check_build = build.clone();
            // A save error is not shown: the next launch simply checks again.
            if let Ok(updated) = update_settings(&self.settings, |s| {
                s.last_update_check = secs;
                s.last_update_check_build = build;
            }) {
                self.settings = updated;
            }
        }
        if self.updates.auto {
            self.apply_auto_check();
        }
    }

    /// Applies the result of an automatic check. The dialog opens only for the launch check, and only when the
    /// window is free. A re-check, or a busy window, sets the pill instead. A failed check or a skipped version
    /// is dropped without a word.
    fn apply_auto_check(&mut self) {
        let free = !self.updates.recheck && self.modal == Modal::None && self.slideshow.is_none();
        match auto_outcome(&self.updates.check, &self.settings.skipped_update, free) {
            AutoOutcome::Open => self.modal = Modal::Updates,
            AutoOutcome::Pill => {
                self.updates.offer = match &self.updates.check {
                    Check::Available(available) => Some(available.version.clone()),
                    _ => None,
                };
            }
            AutoOutcome::Quiet => self.updates.check = Check::Idle,
        }
    }

    /// Update now: starts the update, unless one is already running.
    pub fn start_update(&mut self) {
        if matches!(self.updates.run, Run::Starting | Run::Running { .. }) {
            return;
        }
        self.updates.start_update();
    }

    /// Restarts into the installed build. The drawing is saved first, and the restart is refused if
    /// that fails. An untitled drawing with content is saved under a name first.
    pub fn restart_for_update(&mut self, tx: &mut Tx) {
        let Some(launcher) = self.updates.launcher() else {
            self.error = Some(
                "This copy was not installed with bin/install, so it cannot restart into an update. Restart Crtalo yourself."
                    .into(),
            );
            return;
        };
        self.settle_text();
        let has_content = !self.store.document.elements.is_empty();
        match restart_plan(self.file.as_deref(), has_content) {
            RestartPlan::AskToSave => {
                self.modal = Modal::None;
                self.save_as(tx);
                self.status = "Save the drawing, then choose Restart to update again.".into();
            }
            RestartPlan::Open(args) => {
                if self.file.is_some()
                    && let Err(e) = self.save_current()
                {
                    self.error = Some(format!(
                        "Restart cancelled: the drawing was not saved ({e})."
                    ));
                    return;
                }
                self.modal = Modal::None;
                self.updates.relaunch = Some((launcher, args));
                tx.close_window();
            }
        }
    }

    /// Applies what the update threads reported and looks at the manifest. Returns true to redraw.
    pub fn poll_updates(&mut self, now: Instant, tx: &mut Tx) -> bool {
        self.auto_check(SystemTime::now());
        self.recheck(SystemTime::now());
        let was_checking = self.updates.check == Check::Checking;
        let drained = self.updates.drain();
        if was_checking && self.updates.check != Check::Checking {
            self.check_finished(SystemTime::now());
        }
        let looked = self.updates.tick(now);
        if self.updates.watches() && !self.snapshot_only {
            tx.wake_after(LOOK_EVERY);
        }
        drained || looked
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install::manifest::Channel;
    use crate::paths::PathEnv;
    use std::io::Cursor;
    use std::sync::Mutex;
    use std::sync::mpsc::channel;

    const UP_TO_DATE: &str = r###"{"installed":{"version":"0.4.0","commit":"a1b2c3d","channel":"stable"},"available":null,"error":null}"###;
    const AVAILABLE: &str = r###"{"installed":{"version":"0.4.0","commit":"a1b2c3d","channel":"stable"},"available":{"version":"0.5.0","ref":"v0.5.0","commit":"e4f5a6b","notes":"## 0.5.0\n- Faster exports"},"error":null}"###;
    const OFFLINE: &str = r###"{"installed":{"version":"0.4.0","commit":"a1b2c3d","channel":"stable"},"available":null,"error":"Could not reach the release remote."}"###;
    const BUILD: &str = r###"{"phase":"build","message":"cargo build --locked --release (first build: several minutes)"}"###;
    const FETCH: &str = r###"{"phase":"fetch","message":"Fetching tags"}"###;
    const DONE: &str =
        r###"{"phase":"done","installed":"0.5.0","reload_chats":true,"restart_windows":true}"###;
    const ROLLED_BACK: &str = r###"{"phase":"error","message":"migration 2 failed; the snapshot was restored","rolled_back":true}"###;

    /// A spawner that returns recorded output and starts nothing.
    fn recorded(output: &'static str) -> Spawner {
        Arc::new(move |_, _| {
            Ok(Box::new(Cursor::new(output.as_bytes().to_vec())) as Box<dyn BufRead + Send>)
        })
    }

    fn installed_at(launcher: &str) -> Manifest {
        Manifest {
            manifest: 1,
            version: "0.4.0".into(),
            commit: "a1b2c3d".into(),
            channel: Channel::Stable,
            launcher: PathBuf::from(launcher),
            ..Default::default()
        }
    }

    /// Feeds a recorded update output through the streaming reader, as the thread does, and returns
    /// the state after every line has been applied.
    fn run_recorded(output: &'static str) -> UpdateState {
        let (tx, rx) = channel();
        stream_update(&recorded(output), Path::new("/opt/od/crtalo"), &|event| {
            tx.send(event).unwrap()
        });
        let mut state = UpdateState::offline();
        state.run = Run::Starting;
        for event in rx.try_iter() {
            state.apply(event);
        }
        state
    }

    #[test]
    fn check_output_reads_up_to_date_available_and_offline() {
        assert_eq!(check_from(Ok(UP_TO_DATE.into())), Check::UpToDate);
        match check_from(Ok(AVAILABLE.into())) {
            Check::Available(a) => {
                assert_eq!(a.version, "0.5.0");
                assert_eq!(a.reference, "v0.5.0");
                assert_eq!(a.commit, "e4f5a6b");
                assert_eq!(a.notes, "## 0.5.0\n- Faster exports");
            }
            other => panic!("expected Available, got {other:?}"),
        }
        assert_eq!(
            check_from(Ok(OFFLINE.into())),
            Check::Failed("Could not reach the release remote.".into())
        );
    }

    #[test]
    fn check_output_that_is_not_json_is_a_readable_failure() {
        match check_from(Ok("error: git not found".into())) {
            Check::Failed(message) => assert!(
                message.starts_with("Could not read the update check"),
                "{message}"
            ),
            other => panic!("expected Failed, got {other:?}"),
        }
        assert_eq!(
            check_from(Err("No such file".into())),
            Check::Failed("No such file".into())
        );
    }

    #[test]
    fn progress_lines_parse_into_phases_done_and_errors() {
        assert_eq!(
            parse_line(BUILD).unwrap(),
            Line::Phase {
                phase: "build".into(),
                message: "cargo build --locked --release (first build: several minutes)".into(),
            }
        );
        assert_eq!(
            parse_line(DONE).unwrap(),
            Line::Done {
                installed: "0.5.0".into(),
                reload_chats: true,
                restart_windows: true,
            }
        );
        assert_eq!(
            parse_line(ROLLED_BACK).unwrap(),
            Line::Error {
                message: "migration 2 failed; the snapshot was restored".into(),
                rolled_back: true,
            }
        );
        assert!(parse_line("Compiling crtalo v0.5.0").is_err());
    }

    #[test]
    fn a_successful_update_moves_from_starting_through_phases_to_done() {
        let state = run_recorded(Box::leak(
            format!(
                "{FETCH}
{BUILD}

{DONE}
"
            )
            .into_boxed_str(),
        ));
        assert_eq!(
            state.run,
            Run::Done {
                installed: "0.5.0".into(),
                reload_chats: true,
                restart_windows: true,
            }
        );
    }

    #[test]
    fn a_failed_update_keeps_the_rollback_answer() {
        let state = run_recorded(Box::leak(
            format!(
                "{BUILD}
{ROLLED_BACK}
"
            )
            .into_boxed_str(),
        ));
        assert_eq!(
            state.run,
            Run::Failed {
                message: "migration 2 failed; the snapshot was restored".into(),
                rolled_back: true,
            }
        );
    }

    #[test]
    fn output_that_ends_early_is_reported_as_stopped() {
        let state = run_recorded(Box::leak(
            format!(
                "{BUILD}
"
            )
            .into_boxed_str(),
        ));
        assert_eq!(
            state.run,
            Run::Failed {
                message: STOPPED.into(),
                rolled_back: false,
            }
        );
    }

    #[test]
    fn a_launcher_that_cannot_start_is_a_failed_update() {
        let spawn: Spawner = Arc::new(|_, _| Err("Could not run /opt/od/crtalo: not found".into()));
        let (tx, rx) = channel();
        stream_update(&spawn, Path::new("/opt/od/crtalo"), &|event| {
            tx.send(event).unwrap()
        });
        let mut state = UpdateState::offline();
        state.run = Run::Starting;
        for event in rx.try_iter() {
            state.apply(event);
        }
        assert_eq!(
            state.run,
            Run::Failed {
                message: "Could not run /opt/od/crtalo: not found".into(),
                rolled_back: false,
            }
        );
    }

    #[test]
    fn the_check_moves_from_checking_to_its_answer() {
        let mut state =
            UpdateState::with_spawner(None, Arc::new(Mutex::new(None)), recorded(AVAILABLE));
        state.check = Check::Checking;
        state.apply(Event::Check(check_output(
            &state.spawn,
            Path::new("/x/crtalo"),
        )));
        assert!(matches!(state.check, Check::Available(ref a) if a.version == "0.5.0"));
        state.check = Check::Checking;
        state.apply(Event::Check(Ok(UP_TO_DATE.into())));
        assert_eq!(state.check, Check::UpToDate);
    }

    #[test]
    fn a_progress_line_that_is_not_json_leaves_the_state_alone() {
        let mut state = UpdateState::offline();
        state.run = Run::Running {
            phase: "build".into(),
            message: "working".into(),
        };
        state.apply_line("   ");
        state.apply_line("warning: unused import");
        assert_eq!(
            state.run,
            Run::Running {
                phase: "build".into(),
                message: "working".into(),
            }
        );
    }

    #[test]
    fn a_restart_is_needed_only_when_the_installed_build_differs() {
        let same = installed_at("/opt/od/crtalo");
        assert!(!pending_restart(&same, "0.4.0", "a1b2c3d"));
        assert!(pending_restart(&same, "0.3.2", "a1b2c3d"));
        assert!(pending_restart(&same, "0.4.0", "ffffff0"));
    }

    #[test]
    fn restarting_into_the_exact_same_binary_is_suppressed() {
        let dir = std::env::temp_dir().join(format!(
            "crtalo-same-binary-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let launcher = dir.join("crtalo");
        let other = dir.join("crtalo-other");
        fs::write(&launcher, b"bin").unwrap();
        fs::write(&other, b"bin").unwrap();
        assert!(same_binary(&launcher, &launcher));
        assert!(!same_binary(&launcher, &other));
        assert!(!same_binary(&dir.join("missing"), &launcher));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn restarting_keeps_the_drawing_file_and_asks_before_saving_untitled_work() {
        assert_eq!(
            restart_plan(Some(Path::new("/d/plan.rune-canvas.json")), true),
            RestartPlan::Open(vec!["--file".into(), "/d/plan.rune-canvas.json".into()])
        );
        assert_eq!(restart_plan(None, false), RestartPlan::Open(Vec::new()));
        assert_eq!(restart_plan(None, true), RestartPlan::AskToSave);
    }

    #[test]
    fn windows_prefers_the_console_shim_only_when_it_exists() {
        let exe = Path::new(r"C:\Users\me\AppData\Local\Crtalo\bin\crtalo.exe");
        assert_eq!(
            command_path(exe, Platform::Windows, |_| true),
            exe.with_extension("com")
        );
        assert_eq!(command_path(exe, Platform::Windows, |_| false), exe);
        assert_eq!(
            command_path(
                Path::new("/home/u/.local/bin/crtalo"),
                Platform::Linux,
                |_| true
            ),
            PathBuf::from("/home/u/.local/bin/crtalo")
        );
    }

    #[test]
    fn a_changed_manifest_is_read_when_looked_at_and_not_again_within_thirty_seconds() {
        let root = std::env::temp_dir().join(format!("crtalo-updates-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let env = PathEnv {
            crtalo_home: Some(root.clone()),
            xdg_runtime_dir: Some(root.join("runtime")),
            ..Default::default()
        };
        let dirs = crate::paths::resolve(&env, Platform::Linux).unwrap();
        fs::create_dir_all(&dirs.data).unwrap();
        let mut state = UpdateState::new(dirs.clone(), Arc::new(Mutex::new(None)));
        assert!(state.manifest.is_none());
        assert!(!state.restart_needed());

        manifest::save(
            &dirs,
            &installed_at(&root.join("bin/crtalo").display().to_string()),
        )
        .unwrap();
        let now = Instant::now();
        assert!(state.tick(now), "a new manifest is read at the first look");
        assert!(
            state.restart_needed(),
            "0.4.0 on disk differs from this build"
        );
        assert!(
            !state.tick(now + Duration::from_secs(5)),
            "no look within 30 s"
        );
        assert!(
            !state.tick(now + LOOK_EVERY),
            "an unchanged manifest is not read again"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_offline_state_never_reads_or_runs_anything() {
        let mut state = UpdateState::offline();
        assert!(!state.watches());
        assert!(!state.tick(Instant::now()));
        state.start_check();
        assert_eq!(state.check, Check::Idle, "no launcher, so nothing starts");
    }

    fn newer() -> Check {
        Check::Available(Available {
            version: "0.5.0".into(),
            reference: "v0.5.0".into(),
            commit: "e4f5a6b".into(),
            notes: "## 0.5.0\n- Faster exports".into(),
        })
    }

    /// A window state that reads a launcher from a recorded install, with a recorded spawner. The
    /// window is watched, so the launch check can run, but nothing is read from disk.
    fn app_with_launcher(output: &'static str) -> AppState {
        let env = PathEnv {
            crtalo_home: Some(PathBuf::from("/crtalo-update-test/home")),
            xdg_runtime_dir: Some(PathBuf::from("/crtalo-update-test/runtime")),
            ..Default::default()
        };
        let dirs = crate::paths::resolve(&env, Platform::Linux).unwrap();
        let mut state = crate::app::tests::state();
        // The test state is a snapshot, which never runs the launch check. A live window is not.
        state.snapshot_only = false;
        state.updates =
            UpdateState::with_spawner(Some(dirs), Arc::new(Mutex::new(None)), recorded(output));
        state
            .updates
            .set_installed(Some(installed_at("/opt/od/crtalo")));
        state
    }

    /// Like `app_with_launcher`, but the window reads no install. Opening the dialog then keeps the
    /// launcher it was given, because a manifest read would find none.
    fn app_reading_no_install(output: &'static str) -> AppState {
        let mut state = app_with_launcher(output);
        state.updates =
            UpdateState::with_spawner(None, Arc::new(Mutex::new(None)), recorded(output));
        state
            .updates
            .set_installed(Some(installed_at("/opt/od/crtalo")));
        state
    }

    /// Runs the launch check the way the window does, with the recorded output, and handles its result
    /// once the check has left Checking. The time is fixed, so the recorded check time is known.
    fn finish_auto_check(state: &mut AppState) {
        state.updates.auto = true;
        state.updates.check = Check::Checking;
        let output = check_output(&state.updates.spawn, Path::new("/opt/od/crtalo"));
        state.updates.apply(Event::Check(output));
        state.check_finished(UNIX_EPOCH + Duration::from_secs(1_000_000));
    }

    /// The build string of the running program, as a test writes it into the settings.
    fn this_build() -> String {
        running_build()
    }

    #[test]
    fn the_launch_check_is_due_when_enabled_and_a_day_has_passed() {
        let now = 2_000_000_000;
        assert!(!auto_check_due(false, 0, now), "switched off");
        assert!(auto_check_due(true, 0, now), "never checked");
        assert!(!auto_check_due(true, now - 23 * 3600, now), "23 hours ago");
        assert!(auto_check_due(true, now - 25 * 3600, now), "25 hours ago");
        assert!(
            auto_check_due(true, now - AUTO_CHECK_EVERY.as_secs(), now),
            "exactly a day ago"
        );
        assert!(
            auto_check_due(true, now + 3600, now),
            "a last check in the future, from a clock that was set back"
        );
    }

    #[test]
    fn the_recheck_is_due_six_hours_after_the_last_check_and_not_before() {
        let now = 2_000_000_000;
        let hour = 3600;
        assert!(!recheck_due(false, now - 7 * hour, 0, now), "switched off");
        assert!(!recheck_due(true, now - 5 * hour, 0, now), "5 hours ago");
        assert!(
            recheck_due(true, now - 6 * hour, 0, now),
            "exactly 6 hours ago"
        );
        assert!(recheck_due(true, now - 7 * hour, 0, now), "7 hours ago");
        assert!(!recheck_due(true, 0, 0, now), "nothing has run yet");
        assert!(
            !recheck_due(true, now - 7 * hour, now - hour, now),
            "an automatic check started an hour ago and failed, so it is not tried again yet"
        );
        assert!(
            recheck_due(true, now + hour, 0, now),
            "a last check in the future, from a clock that was set back"
        );
        assert!(
            !recheck_due(true, now + hour, now - hour, now),
            "a check started an hour ago is not due, even when the last check is in the future"
        );
        assert!(
            recheck_due(true, now + hour, now - 7 * hour, now),
            "the last automatic start is 7 hours old, so the check is due again"
        );
    }

    #[test]
    fn a_recent_automatic_start_is_never_due_whatever_the_last_check_says() {
        let now = 2_000_000_000;
        assert!(!recheck_due(true, now + 3600, now, now), "started now");
        assert!(!recheck_due(true, 0, now - 60, now), "started a minute ago");
        assert!(
            !recheck_due(true, now + 365 * 24 * 3600, now - 5 * 3600, now),
            "a year-ahead clock and a start five hours ago"
        );
    }

    #[test]
    fn a_failing_recheck_is_not_started_again_on_the_next_poll_after_a_clock_set_back() {
        let now = UNIX_EPOCH + Duration::from_secs(1_000_000);
        let mut state = app_with_launcher(OFFLINE);
        // The last completed check lies an hour in the future, from a clock that was set back.
        state.settings.last_update_check = 1_000_000 + 3600;
        state.settings.last_update_check_build = this_build();
        state.recheck(now);
        assert_eq!(
            state.updates.check,
            Check::Checking,
            "the first re-check starts"
        );
        assert_eq!(state.updates.last_auto_start, 1_000_000);

        // The check fails offline and the next poll is 30 seconds later.
        state.updates.check = Check::Idle;
        state.recheck(now + Duration::from_secs(30));
        assert_eq!(
            state.updates.check,
            Check::Idle,
            "a re-check started a moment ago is not due again"
        );
    }

    #[test]
    fn a_recheck_that_finds_an_update_shows_the_pill_and_never_opens_the_dialog() {
        let now = UNIX_EPOCH + Duration::from_secs(1_000_000);
        let mut state = app_with_launcher(AVAILABLE);
        state.settings.last_update_check = 1_000_000 - 7 * 3600;
        state.settings.last_update_check_build = this_build();
        state.recheck(now);
        assert!(state.updates.recheck, "this check is a re-check");

        // The check finishes with a newer version while the window is free.
        let output = check_output(&state.updates.spawn, Path::new("/opt/od/crtalo"));
        state.updates.apply(Event::Check(output));
        state.check_finished(now);
        assert_eq!(
            state.modal,
            Modal::None,
            "a re-check never opens the dialog over the drawing"
        );
        assert_eq!(state.updates.offer.as_deref(), Some("0.5.0"));
        assert!(matches!(state.updates.check, Check::Available(_)));

        // The pill opens the dialog when the person clicks it.
        state.open_offer();
        assert_eq!(state.modal, Modal::Updates);
    }

    #[test]
    fn a_recheck_that_finds_a_skipped_version_or_nothing_stays_quiet() {
        let now = UNIX_EPOCH + Duration::from_secs(1_000_000);
        let mut skipped = app_with_launcher(AVAILABLE);
        skipped.settings.last_update_check = 1_000_000 - 7 * 3600;
        skipped.settings.last_update_check_build = this_build();
        skipped.settings.skipped_update = "0.5.0".into();
        skipped.recheck(now);
        let output = check_output(&skipped.updates.spawn, Path::new("/opt/od/crtalo"));
        skipped.updates.apply(Event::Check(output));
        skipped.check_finished(now);
        assert_eq!(skipped.modal, Modal::None);
        assert_eq!(skipped.updates.offer, None);
        assert_eq!(skipped.updates.check, Check::Idle);
    }

    #[test]
    fn the_launch_check_that_finds_an_update_opens_the_dialog_when_the_window_is_free() {
        let mut state = app_with_launcher(AVAILABLE);
        finish_auto_check(&mut state);
        assert_eq!(
            state.modal,
            Modal::Updates,
            "the launch check may open the dialog"
        );
        assert_eq!(state.updates.offer, None);
    }

    #[test]
    fn the_recheck_starts_quietly_when_due_and_the_window_is_free() {
        let now = UNIX_EPOCH + Duration::from_secs(1_000_000);
        let mut state = app_with_launcher(UP_TO_DATE);
        state.settings.last_update_check = 1_000_000 - 7 * 3600;
        state.settings.last_update_check_build = this_build();
        state.recheck(now);
        assert_eq!(state.updates.check, Check::Checking);
        assert!(
            state.updates.auto,
            "its result is handled like the launch check's"
        );
        assert_eq!(state.updates.last_auto_start, 1_000_000);

        state.updates.check = Check::Idle;
        state.recheck(now + Duration::from_secs(60));
        assert_eq!(
            state.updates.check,
            Check::Idle,
            "a check that just started is not started again"
        );
    }

    #[test]
    fn the_recheck_waits_for_a_running_update_a_running_check_a_dialog_or_the_setting() {
        let now = UNIX_EPOCH + Duration::from_secs(1_000_000);
        let mut busy = app_with_launcher(UP_TO_DATE);
        busy.settings.last_update_check = 1_000_000 - 7 * 3600;
        busy.updates.run = Run::Running {
            phase: "build".into(),
            message: "working".into(),
        };
        busy.recheck(now);
        assert_eq!(busy.updates.check, Check::Idle, "an update is in progress");

        let mut checking = app_with_launcher(UP_TO_DATE);
        checking.settings.last_update_check = 1_000_000 - 7 * 3600;
        checking.updates.check = Check::Checking;
        checking.recheck(now);
        assert_eq!(
            checking.updates.last_auto_start, 0,
            "a check is already running"
        );

        let mut dialog = app_with_launcher(UP_TO_DATE);
        dialog.settings.last_update_check = 1_000_000 - 7 * 3600;
        dialog.modal = Modal::Help;
        dialog.recheck(now);
        assert_eq!(dialog.updates.check, Check::Idle, "a dialog is open");

        let mut off = app_with_launcher(UP_TO_DATE);
        off.settings.last_update_check = 1_000_000 - 7 * 3600;
        off.settings.update_check_on_launch = false;
        off.recheck(now);
        assert_eq!(
            off.updates.check,
            Check::Idle,
            "the launch check is switched off"
        );
    }

    #[test]
    fn the_launch_check_is_also_due_when_another_build_made_the_last_check() {
        let now = 2_000_000_000;
        let build = "0.5.0 e4f5a6b";
        assert!(
            !launch_check_due(false, now - 3600, build, build, now),
            "switched off"
        );
        assert!(
            launch_check_due(true, now - 3600, "0.4.0 a1b2c3d", build, now),
            "an hour ago, but by an older build"
        );
        assert!(
            launch_check_due(true, now - 3600, "", build, now),
            "an hour ago, but no build recorded (settings from before this build recorded one)"
        );
        assert!(
            !launch_check_due(true, now - 3600, build, build, now),
            "an hour ago by this build"
        );
        assert!(
            launch_check_due(true, now - 25 * 3600, build, build, now),
            "a day ago by this build"
        );
    }

    #[test]
    fn settings_from_before_the_build_record_still_load() {
        let old: ai::Settings = serde_json::from_str(
            r#"{"server":"s","last_update_check":1234,"skipped_update":"0.5.0"}"#,
        )
        .expect("old settings load");
        assert_eq!(old.last_update_check, 1234);
        assert_eq!(old.last_update_check_build, "");
        assert_eq!(old.skipped_update, "0.5.0");
        assert!(old.update_check_on_launch, "the default is kept");
    }

    #[test]
    fn a_newer_version_opens_or_waits_and_everything_else_is_quiet() {
        assert_eq!(auto_outcome(&newer(), "", true), AutoOutcome::Open);
        assert_eq!(auto_outcome(&newer(), "", false), AutoOutcome::Pill);
        assert_eq!(auto_outcome(&newer(), "0.5.0", true), AutoOutcome::Quiet);
        assert_eq!(auto_outcome(&newer(), "0.5.0", false), AutoOutcome::Quiet);
        assert_eq!(auto_outcome(&Check::UpToDate, "", true), AutoOutcome::Quiet);
        assert_eq!(
            auto_outcome(&Check::Failed("offline".into()), "", false),
            AutoOutcome::Quiet
        );
        assert_eq!(auto_outcome(&Check::Idle, "", true), AutoOutcome::Quiet);
    }

    #[test]
    fn starting_an_update_keeps_the_release_being_installed_after_it_is_done() {
        let mut state = UpdateState::with_spawner(None, Arc::new(Mutex::new(None)), recorded(""));
        state.set_installed(Some(installed_at("/opt/od/crtalo")));
        state.apply(Event::Check(Ok(AVAILABLE.into())));
        state.start_update();
        assert_eq!(
            state.installing.as_ref().map(|a| a.version.as_str()),
            Some("0.5.0")
        );
        state.apply_line(DONE);
        assert!(matches!(state.run, Run::Done { .. }));
        assert_eq!(
            state.installing.as_ref().map(|a| a.notes.as_str()),
            Some("## 0.5.0\n- Faster exports"),
            "the notes stay for the What's new view"
        );
    }

    #[test]
    fn the_launch_check_runs_once_per_session_when_due() {
        let mut state = app_with_launcher(AVAILABLE);
        let now = UNIX_EPOCH + Duration::from_secs(1_000_000);
        state.auto_check(now);
        assert!(state.updates.auto);
        assert_eq!(state.updates.check, Check::Checking);
        assert_eq!(
            state.settings.last_update_check, 0,
            "the time is recorded when the check completes, not when it starts"
        );

        state.updates.check = Check::Idle;
        state.auto_check(now + Duration::from_secs(60));
        assert_eq!(
            state.updates.check,
            Check::Idle,
            "a second look in the same session starts nothing"
        );
    }

    #[test]
    fn the_launch_check_waits_when_it_is_off_or_not_yet_due() {
        let now = UNIX_EPOCH + Duration::from_secs(1_000_000);
        let mut off = app_with_launcher(AVAILABLE);
        off.settings.update_check_on_launch = false;
        off.auto_check(now);
        assert_eq!(off.updates.check, Check::Idle);
        assert!(!off.updates.auto);

        let mut recent = app_with_launcher(AVAILABLE);
        recent.settings.last_update_check = 1_000_000 - 3600;
        recent.settings.last_update_check_build = this_build();
        recent.auto_check(now);
        assert_eq!(
            recent.updates.check,
            Check::Idle,
            "this build checked an hour ago"
        );
        assert_eq!(recent.settings.last_update_check, 1_000_000 - 3600);
    }

    #[test]
    fn a_check_by_another_build_today_does_not_stop_the_launch_check() {
        let now = UNIX_EPOCH + Duration::from_secs(1_000_000);
        let mut state = app_with_launcher(AVAILABLE);
        state.settings.last_update_check = 1_000_000 - 3600;
        state.settings.last_update_check_build = "0.4.0 a1b2c3d".into();
        state.auto_check(now);
        assert_eq!(
            state.updates.check,
            Check::Checking,
            "a new build checks at once"
        );
        assert!(state.updates.auto);
    }

    #[test]
    fn a_failed_launch_check_records_nothing_so_the_next_launch_checks_again() {
        let now = UNIX_EPOCH + Duration::from_secs(1_000_000);
        let mut offline = app_with_launcher(OFFLINE);
        // Through the window's own start, then the thread's result, as in a live window.
        offline.auto_check(now);
        let mut tries = 0;
        while offline.updates.check == Check::Checking && tries < 100_000 {
            offline.updates.drain();
            tries += 1;
        }
        assert_eq!(
            offline.settings.last_update_check, 0,
            "nothing is recorded at the start"
        );
        offline.check_finished(now);
        assert_eq!(offline.settings.last_update_check, 0);
        assert_eq!(offline.settings.last_update_check_build, "");
        assert_eq!(offline.modal, Modal::None);
        assert_eq!(offline.updates.check, Check::Idle);
    }

    #[test]
    fn a_completed_launch_check_records_the_time_and_this_build() {
        for output in [AVAILABLE, UP_TO_DATE] {
            let mut state = app_with_launcher(output);
            finish_auto_check(&mut state);
            assert_eq!(state.settings.last_update_check, 1_000_000, "{output}");
            assert_eq!(
                state.settings.last_update_check_build,
                this_build(),
                "{output}"
            );
        }
    }

    #[test]
    fn a_manual_check_that_completes_is_recorded_too() {
        let mut state = app_with_launcher(UP_TO_DATE);
        state.updates.auto = false;
        state.updates.check = Check::Checking;
        let output = check_output(&state.updates.spawn, Path::new("/opt/od/crtalo"));
        state.updates.apply(Event::Check(output));
        state.check_finished(UNIX_EPOCH + Duration::from_secs(1_000_000));
        assert_eq!(state.settings.last_update_check, 1_000_000);
        assert_eq!(state.settings.last_update_check_build, this_build());
        assert_eq!(
            state.updates.check,
            Check::UpToDate,
            "the dialog keeps the result"
        );
        assert_eq!(
            state.modal,
            Modal::None,
            "a person's own check opens nothing new"
        );
    }

    #[test]
    fn a_failed_manual_check_records_nothing() {
        let mut state = app_with_launcher(OFFLINE);
        state.updates.auto = false;
        state.updates.check = Check::Checking;
        let output = check_output(&state.updates.spawn, Path::new("/opt/od/crtalo"));
        state.updates.apply(Event::Check(output));
        state.check_finished(UNIX_EPOCH + Duration::from_secs(1_000_000));
        assert_eq!(state.settings.last_update_check, 0);
        assert!(matches!(state.updates.check, Check::Failed(_)));
    }

    #[test]
    fn an_auto_check_result_opens_the_dialog_when_the_window_is_free() {
        let mut state = app_with_launcher(AVAILABLE);
        finish_auto_check(&mut state);
        assert_eq!(state.modal, Modal::Updates);
        assert_eq!(state.updates.offer, None);
        assert!(matches!(state.updates.check, Check::Available(ref a) if a.version == "0.5.0"));
    }

    #[test]
    fn an_auto_check_result_waits_behind_the_pill_while_another_dialog_is_open() {
        let mut state = app_with_launcher(AVAILABLE);
        state.modal = Modal::Help;
        finish_auto_check(&mut state);
        assert_eq!(
            state.modal,
            Modal::Help,
            "the busy person is not interrupted"
        );
        assert_eq!(state.updates.offer.as_deref(), Some("0.5.0"));

        state.open_offer();
        assert_eq!(state.modal, Modal::Updates);
        assert_eq!(state.updates.offer, None, "the pill goes away when opened");
        assert!(matches!(state.updates.check, Check::Available(_)));
    }

    #[test]
    fn an_auto_check_stays_quiet_for_a_skipped_version_a_failure_or_no_update() {
        let mut skipped = app_with_launcher(AVAILABLE);
        skipped.settings.skipped_update = "0.5.0".into();
        finish_auto_check(&mut skipped);
        assert_eq!(skipped.modal, Modal::None);
        assert_eq!(skipped.updates.offer, None);
        assert_eq!(skipped.updates.check, Check::Idle);

        let mut up_to_date = app_with_launcher(UP_TO_DATE);
        finish_auto_check(&mut up_to_date);
        assert_eq!(up_to_date.modal, Modal::None);
        assert_eq!(up_to_date.updates.check, Check::Idle);

        let mut offline = app_with_launcher(OFFLINE);
        finish_auto_check(&mut offline);
        assert_eq!(offline.modal, Modal::None);
        assert_eq!(offline.updates.check, Check::Idle);
    }

    #[test]
    fn check_now_opens_the_dialog_and_checks_as_the_person_not_the_launch() {
        let mut state = app_reading_no_install(AVAILABLE);
        state.updates.auto = true;
        state.updates.offer = Some("0.5.0".into());
        state.check_now();
        assert_eq!(state.modal, Modal::Updates);
        assert!(!state.updates.auto);
        assert_eq!(state.updates.offer, None);
        assert_eq!(state.updates.check, Check::Checking);

        state.check_now();
        assert_eq!(
            state.updates.check,
            Check::Checking,
            "a check already running is left to finish"
        );
    }

    #[test]
    fn skipping_a_version_closes_the_dialog_and_keeps_the_choice() {
        let mut state = app_with_launcher(AVAILABLE);
        finish_auto_check(&mut state);
        assert_eq!(state.modal, Modal::Updates);
        state.skip_update();
        assert_eq!(state.settings.skipped_update, "0.5.0");
        assert_eq!(state.modal, Modal::None);
        assert_eq!(state.updates.offer, None);

        finish_auto_check(&mut state);
        assert_eq!(state.modal, Modal::None, "the skipped version stays quiet");
    }

    #[test]
    fn skipping_does_nothing_without_a_newer_version() {
        let mut state = app_with_launcher(UP_TO_DATE);
        state.updates.check = Check::UpToDate;
        state.skip_update();
        assert_eq!(state.settings.skipped_update, "");
    }

    #[test]
    fn the_launch_check_can_be_switched_off_and_on_again() {
        let mut state = app_with_launcher(AVAILABLE);
        state.toggle_update_check();
        assert!(!state.settings.update_check_on_launch);
        state.toggle_update_check();
        assert!(state.settings.update_check_on_launch);
    }

    #[test]
    fn cancel_closes_the_dialog_and_leaves_nothing_behind() {
        let mut state = app_with_launcher(AVAILABLE);
        finish_auto_check(&mut state);
        state.dismiss_updates();
        assert_eq!(state.modal, Modal::None);
        assert_eq!(state.updates.offer, None);
        assert_eq!(state.settings.skipped_update, "");
    }
}
