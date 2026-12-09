//! The in-app side of updates: Help and Settings lead to the Updates dialog, which checks for a newer
//! build only when the person asks, shows the progress of an update, and offers a restart once an
//! installed update is waiting. The update itself runs as a child process of the launcher, so closing
//! this window never interrupts it. See distribution-and-updates.md, section 7 and contract 16.3.
//! Nothing here touches the network on its own. The only timer reads the manifest's modification time.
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
use std::time::{Duration, Instant, SystemTime};

/// How often an open window looks at the manifest's modification time.
pub const LOOK_EVERY: Duration = Duration::from_secs(30);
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
        self.restart_needed = self
            .manifest
            .as_ref()
            .is_some_and(|m| pending_restart(m, version::VERSION, version::COMMIT));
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

impl AppState {
    /// Opens the Updates dialog. It reads the manifest again but checks nothing on its own.
    pub fn open_updates(&mut self) {
        self.updates.reload_manifest();
        self.modal = Modal::Updates;
    }

    /// Check now: asks the installed launcher whether a newer build exists.
    pub fn check_for_updates(&mut self) {
        self.updates.start_check();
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
        let drained = self.updates.drain();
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
}
