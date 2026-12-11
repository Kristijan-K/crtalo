//! Autostart for the headless MCP service, so the service comes back after a login and an update
//! can restart it. `crtalo service install|uninstall|restart|start|stop|status` drives it.
//!
//! The definitions are pure functions, so every kind is tested on every operating system. The
//! commands go through `Runner`, so tests record what would run instead of running it. Every
//! generated file carries `MANAGED_MARKER`. Once a person deletes the marker the file is theirs:
//! Crtalo never overwrites it, though install and restart still act on the service.
//!
//! With `CRTALO_HOME` set (a scratch install), only the definition files are written. No command
//! runs, so a scratch run never touches the real service manager.

use crate::install::integrate::MANAGED_MARKER;
use crate::paths::Dirs;
use crate::setup_assistant::{
    self, DEFAULT_EXTERNAL_PORT, Environment, SetupPaths, TOKEN_FILE_NAME, UserConsent,
};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// What follows the marker in a systemd unit or a plist comment, so a person knows what deleting it means.
const MARKER_TAIL: &str =
    "Delete this line to keep your own changes; updates will then leave this file alone.";
/// The same explanation for the XML files, whose marker is a comment.
const XML_MARKER_TAIL: &str =
    "Delete this comment to keep your own changes; updates will then leave this file alone.";
const SYSTEMD_UNIT: &str = "crtalo-headless.service";
const LAUNCHD_LABEL: &str = "app.crtalo.headless";
const LAUNCHD_FILE: &str = "app.crtalo.headless.plist";
const TASK_NAME: &str = "Crtalo Headless";
const TASK_FILE: &str = "crtalo-headless.xml";
/// The file in the state folder that launchd writes the service's output to.
const LOG_FILE: &str = "service.log";
/// Commands that register or start a service are given this long before they are abandoned.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(30);
const SCRATCH_NOTE: &str = "scratch home: not registered with the system";
const NO_TOKEN: &str = "No service token yet. Create one in Crtalo: Settings > Agent connections, or run `crtalo service install --create-token`.";
const NOT_INSTALLED: &str = "The service is not installed. Run `crtalo service install` first.";
const USAGE: &str = "Usage: crtalo service install [--port N] [--create-token] | uninstall | restart | start | stop | status";

/// The service manager on this operating system.
#[allow(dead_code)] // Outside the tests only the current platform's kind is ever constructed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A systemd user unit on Linux.
    Systemd,
    /// A LaunchAgent on macOS.
    Launchd,
    /// A logon task in Windows Task Scheduler.
    ScheduledTask,
}

impl Kind {
    /// The service manager this build uses.
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::Launchd
        } else if cfg!(windows) {
            Self::ScheduledTask
        } else {
            Self::Systemd
        }
    }
}

/// What the service should run. The launcher is the stable installed binary, never the build folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServiceSpec {
    pub launcher: PathBuf,
    pub port: u16,
    pub token_file: PathBuf,
    /// Where launchd writes the service's standard output and error.
    pub log_file: PathBuf,
    /// The account that a Windows logon task runs for. None leaves the logon trigger unrestricted.
    pub user: Option<String>,
}

/// Whether the service is registered, and whether a person has customised its definition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    NotInstalled,
    Installed {
        running: bool,
        customised: bool,
        path: PathBuf,
    },
}

/// The outcome of a restart that only happens when the service is installed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Restart {
    NotInstalled,
    Restarted,
    /// The restart did not happen, and the reason is for the person to read.
    Skipped(String),
}

/// The text of the definition for one kind. It is pure, so tests check it on every operating system.
pub fn definition_text(kind: Kind, spec: &ServiceSpec) -> String {
    match kind {
        Kind::Systemd => systemd_text(spec),
        Kind::Launchd => launchd_text(spec),
        Kind::ScheduledTask => task_text(spec),
    }
}

/// The result of one command run by the service manager.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommandOutput {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

/// Runs one service-manager command. Tests pass a recorder, so no service manager is touched.
pub trait Runner {
    fn run(&self, program: &str, args: &[String]) -> Result<CommandOutput, String>;
}

/// Runs the command for real, with a timeout so a stuck service manager cannot hang the CLI.
pub struct SystemRunner;

impl Runner for SystemRunner {
    fn run(&self, program: &str, args: &[String]) -> Result<CommandOutput, String> {
        let mut command = std::process::Command::new(program);
        command.args(args);
        let output = crate::ai::output_with_timeout(&mut command, COMMAND_TIMEOUT)
            .map_err(|error| format!("cannot run {program}: {error}"))?;
        Ok(CommandOutput {
            success: output.status.success(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }
}

/// The port the installed service listens on, read from its definition. None when nothing is
/// installed or the definition names no port. `crtalo mcp` uses it to find the service.
pub fn installed_port(dirs: &Dirs) -> Option<u16> {
    let text = read_definition(&definition_path(Kind::current(), dirs))
        .ok()
        .flatten()?;
    port_argument(&text)
}

/// The number that follows `--port` in a definition. Tags and quotes count as spaces, so a
/// LaunchAgent's `<string>--port</string><string>7332</string>` reads like a systemd ExecStart.
fn port_argument(text: &str) -> Option<u16> {
    let spaced = text.replace(['<', '>', '"'], " ");
    let mut words = spaced.split_whitespace();
    while let Some(word) = words.next() {
        if word == "--port" {
            return words.take(3).find_map(|w| w.parse().ok());
        }
    }
    None
}

/// The service's current state, read from its definition and from the service manager.
pub fn status(dirs: &Dirs) -> Status {
    status_with(&Ctx::current(dirs, &SystemRunner))
}

/// The same as `status`, but the commands go through `runner`. The updater and the doctor use this so
/// their tests never reach a real service manager.
pub fn status_using(dirs: &Dirs, runner: &dyn Runner) -> Status {
    status_with(&Ctx::current(dirs, runner))
}

/// Writes the definition and registers the service so it starts at login and is running now.
/// A customised definition is left alone, but the service is still registered and started.
pub fn install(dirs: &Dirs, spec: &ServiceSpec) -> Result<String, String> {
    install_with(&Ctx::current(dirs, &SystemRunner), spec)
}

/// Stops the service, unregisters it and removes the definition when Crtalo owns it.
pub fn uninstall(dirs: &Dirs) -> Result<String, String> {
    uninstall_with(&Ctx::current(dirs, &SystemRunner))
}

/// Restarts the service when it is installed. The updater calls this after it replaces the binary.
pub fn restart_if_installed(dirs: &Dirs) -> Result<Restart, String> {
    restart_with(&Ctx::current(dirs, &SystemRunner))
}

/// The same as `restart_if_installed`, with the commands going through `runner`.
pub fn restart_if_installed_using(dirs: &Dirs, runner: &dyn Runner) -> Result<Restart, String> {
    restart_with(&Ctx::current(dirs, runner))
}

/// The same as `uninstall`, with the commands going through `runner`.
pub fn uninstall_using(dirs: &Dirs, runner: &dyn Runner) -> Result<String, String> {
    uninstall_with(&Ctx::current(dirs, runner))
}

/// Starts an installed service that is not running.
pub fn start(dirs: &Dirs) -> Result<String, String> {
    start_with(&Ctx::current(dirs, &SystemRunner))
}

/// Stops an installed service. Stopping a service that is not running is not an error.
pub fn stop(dirs: &Dirs) -> Result<String, String> {
    stop_with(&Ctx::current(dirs, &SystemRunner))
}

/// The plain-English lines that `crtalo service status` prints, one fact per line.
pub fn report(dirs: &Dirs) -> Vec<String> {
    let kind = Kind::current();
    let scratch = scratch_home();
    let mut lines = Vec::new();
    match status(dirs) {
        Status::NotInstalled => {
            lines.push("The service is not installed.".into());
            lines.push(format!(
                "Install it with `crtalo service install`; its definition would be {}.",
                definition_path(kind, dirs).display()
            ));
        }
        Status::Installed {
            running,
            customised,
            path,
        } => {
            lines.push("The service is installed.".into());
            lines.push(format!("Definition: {}", path.display()));
            lines.push(if customised {
                "The definition is customised, so Crtalo will not overwrite it.".into()
            } else {
                "The definition is managed by Crtalo.".into()
            });
            lines.push(if running {
                "The service is running.".into()
            } else {
                "The service is not running.".into()
            });
        }
    }
    if scratch {
        lines.push(format!("{SCRATCH_NOTE}."));
    }
    if let Some(record) = crate::service::recorded_process(&dirs.state) {
        let text = |key: &str| {
            record
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_string()
        };
        let pid = record
            .get("pid")
            .and_then(Value::as_u64)
            .map_or_else(|| "unknown".to_string(), |pid| pid.to_string());
        lines.push(format!(
            "Last recorded process: pid {pid}, version {}, started {}. The record may be stale after a crash.",
            text("version"),
            text("started_at")
        ));
    }
    lines
}

/// Handles `crtalo service ...`. It returns None for any other command line, so the caller
/// carries on with the normal startup.
pub fn run_cli(args: &[String]) -> Option<Result<(), String>> {
    if args.first().map(String::as_str) != Some("service") {
        return None;
    }
    Some(parse(&args[1..]).and_then(execute))
}

// ---------------------------------------------------------------------------
// Command line
// ---------------------------------------------------------------------------

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Install { port: u16, create_token: bool },
    Uninstall,
    Restart,
    Start,
    Stop,
    Status,
}

fn parse(args: &[String]) -> Result<Command, String> {
    let Some((verb, options)) = args.split_first() else {
        return Err(USAGE.into());
    };
    let mut port = None;
    let mut create_token = false;
    let mut rest = options.iter();
    while let Some(option) = rest.next() {
        match option.as_str() {
            "--port" => {
                let value = rest.next().ok_or("--port needs a port number.")?;
                let parsed = value
                    .parse::<u16>()
                    .ok()
                    .filter(|port| *port != 0)
                    .ok_or_else(|| {
                        format!("Invalid --port {value}: use a number from 1 to 65535.")
                    })?;
                port = Some(parsed);
            }
            "--create-token" => create_token = true,
            other => return Err(format!("Unknown option {other}. {USAGE}")),
        }
    }
    if verb != "install" && (port.is_some() || create_token) {
        return Err(format!(
            "--port and --create-token apply to `crtalo service install` only. {USAGE}"
        ));
    }
    match verb.as_str() {
        "install" => Ok(Command::Install {
            port: port.unwrap_or(DEFAULT_EXTERNAL_PORT),
            create_token,
        }),
        "uninstall" => Ok(Command::Uninstall),
        "restart" => Ok(Command::Restart),
        "start" => Ok(Command::Start),
        "stop" => Ok(Command::Stop),
        "status" => Ok(Command::Status),
        other => Err(format!("Unknown service command {other}. {USAGE}")),
    }
}

fn execute(command: Command) -> Result<(), String> {
    let dirs = crate::paths::current();
    match command {
        Command::Install { port, create_token } => {
            if create_token {
                create_service_token()?;
            }
            let spec = ServiceSpec {
                launcher: dirs.launcher.clone(),
                port,
                token_file: dirs.config.join(TOKEN_FILE_NAME),
                log_file: dirs.state.join(LOG_FILE),
                user: current_user(),
            };
            println!("{}", install(&dirs, &spec)?);
        }
        Command::Uninstall => println!("{}", uninstall(&dirs)?),
        Command::Restart => match restart_if_installed(&dirs)? {
            Restart::NotInstalled => {
                println!("The service is not installed, so there is nothing to restart.")
            }
            Restart::Restarted => println!("Restarted the service."),
            Restart::Skipped(reason) => println!("{reason}"),
        },
        Command::Start => println!("{}", start(&dirs)?),
        Command::Stop => println!("{}", stop(&dirs)?),
        Command::Status => {
            for line in report(&dirs) {
                println!("{line}");
            }
        }
    }
    Ok(())
}

/// Creates the service token when it is missing. Passing `--create-token` is the person's approval.
/// Only the path and whether it was created are printed, never the token.
fn create_service_token() -> Result<(), String> {
    let paths = SetupPaths::resolve(&Environment::current())?;
    let outcome = setup_assistant::create_token(&paths, UserConsent::after_explicit_approval())
        .map_err(|error| error.to_string())?;
    println!(
        "Service token {} at {}.",
        if outcome.created {
            "created"
        } else {
            "already exists"
        },
        outcome.path.display()
    );
    Ok(())
}

/// The account a Windows logon task runs for, as DOMAIN\user. Other systems have no such setting.
fn current_user() -> Option<String> {
    if !cfg!(windows) {
        return None;
    }
    let name = std::env::var("USERNAME")
        .ok()
        .filter(|name| !name.is_empty())?;
    match std::env::var("USERDOMAIN")
        .ok()
        .filter(|domain| !domain.is_empty())
    {
        Some(domain) => Some(format!("{domain}\\{name}")),
        None => Some(name),
    }
}

// ---------------------------------------------------------------------------
// Definitions (pure)
// ---------------------------------------------------------------------------

fn path_text(path: &Path) -> String {
    path.display().to_string()
}

/// The arguments that follow the launcher. They are the same for every service manager.
fn arguments(spec: &ServiceSpec) -> Vec<String> {
    vec![
        "--serve".into(),
        "--port".into(),
        spec.port.to_string(),
        "--token-file".into(),
        path_text(&spec.token_file),
    ]
}

/// Quotes one ExecStart word the way systemd reads it. Only a word with whitespace (or an empty
/// word) gets double quotes. Backslashes and quotes are escaped, and `$` and `%` are doubled so
/// systemd does not expand them.
fn systemd_word(word: &str) -> String {
    let escaped = word
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('$', "$$")
        .replace('%', "%%");
    if word.is_empty() || word.contains(char::is_whitespace) {
        format!("\"{escaped}\"")
    } else {
        escaped
    }
}

/// Quotes one Windows command-line word. Only a word with whitespace (or an empty word) gets
/// double quotes, and an embedded quote is escaped with a backslash.
fn windows_word(word: &str) -> String {
    if word.is_empty() || word.contains(char::is_whitespace) {
        format!("\"{}\"", word.replace('"', "\\\""))
    } else {
        word.to_string()
    }
}

fn exec_start(spec: &ServiceSpec) -> String {
    std::iter::once(path_text(&spec.launcher))
        .chain(arguments(spec))
        .map(|word| systemd_word(&word))
        .collect::<Vec<_>>()
        .join(" ")
}

fn systemd_text(spec: &ServiceSpec) -> String {
    format!(
        "# {MANAGED_MARKER}. {MARKER_TAIL}\n\
         [Unit]\n\
         Description=Crtalo headless drawing API and MCP\n\
         \n\
         [Service]\n\
         Type=simple\n\
         ExecStart={}\n\
         Restart=on-failure\n\
         RestartSec=2s\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n",
        exec_start(spec)
    )
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn launchd_text(spec: &ServiceSpec) -> String {
    let program: String = std::iter::once(path_text(&spec.launcher))
        .chain(arguments(spec))
        .map(|word| format!("    <string>{}</string>\n", xml_escape(&word)))
        .collect();
    let log = xml_escape(&path_text(&spec.log_file));
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<!-- {MANAGED_MARKER}. {XML_MARKER_TAIL} -->
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{LAUNCHD_LABEL}</string>
  <key>ProgramArguments</key>
  <array>
{program}  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <dict>
    <key>SuccessfulExit</key>
    <false/>
  </dict>
  <key>StandardOutPath</key>
  <string>{log}</string>
  <key>StandardErrorPath</key>
  <string>{log}</string>
</dict>
</plist>
"#
    )
}

fn task_text(spec: &ServiceSpec) -> String {
    let user = spec
        .user
        .as_deref()
        .map(|user| format!("<UserId>{}</UserId>", xml_escape(user)))
        .unwrap_or_default();
    let command = xml_escape(&path_text(&spec.launcher));
    let arguments = xml_escape(
        &arguments(spec)
            .iter()
            .map(|word| windows_word(word))
            .collect::<Vec<_>>()
            .join(" "),
    );
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<!-- {MANAGED_MARKER}. {XML_MARKER_TAIL} -->
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>Crtalo headless drawing API and MCP. Starts when you log on and restarts after a failure.</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      {user}
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      {user}
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>LeastPrivilege</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>false</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <WakeToRun>false</WakeToRun>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>7</Priority>
    <RestartOnFailure>
      <Interval>PT1M</Interval>
      <Count>3</Count>
    </RestartOnFailure>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{command}</Command>
      <Arguments>{arguments}</Arguments>
    </Exec>
  </Actions>
</Task>
"#
    )
}

/// Task Scheduler reads `schtasks /XML` files as UTF-16 LE with a byte-order mark.
fn encode_utf16le(text: &str) -> Vec<u8> {
    let mut bytes = vec![0xFF, 0xFE];
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

/// Decodes a definition file: UTF-16 LE with a byte-order mark, UTF-8 with or without one.
fn decode_text(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    let utf8 = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    String::from_utf8_lossy(utf8).into_owned()
}

fn file_bytes(kind: Kind, spec: &ServiceSpec) -> Vec<u8> {
    let text = definition_text(kind, spec);
    match kind {
        Kind::ScheduledTask => encode_utf16le(&text),
        Kind::Systemd | Kind::Launchd => text.into_bytes(),
    }
}

/// The text of the `ExecStart=` line in the `[Service]` section, with whitespace normalised.
fn exec_start_value(text: &str) -> Option<String> {
    let mut in_service = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_service = line == "[Service]";
            continue;
        }
        if let Some((key, value)) = line.split_once('=')
            && in_service
            && key.trim() == "ExecStart"
        {
            return Some(normalise(value));
        }
    }
    None
}

fn normalise(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The port a unit already uses, read from its `--port` argument.
fn systemd_port(text: &str) -> Option<u16> {
    let value = exec_start_value(text)?;
    let mut words = value.split(' ');
    while let Some(word) = words.next() {
        if word == "--port" {
            return words.next()?.parse().ok();
        }
    }
    None
}

/// Whether a hand-written systemd unit has the ExecStart Crtalo would write, so Crtalo can
/// adopt it. The comparison ignores whitespace only, so any other change keeps the file customised.
fn adoptable(text: &str, spec: &ServiceSpec) -> bool {
    exec_start_value(text).is_some_and(|value| value == normalise(&exec_start(spec)))
}

/// Whether Crtalo may rewrite a definition: it carries the marker, or it is a systemd unit that
/// Crtalo would have written for this spec.
fn owned(kind: Kind, text: &str, spec: &ServiceSpec) -> bool {
    text.contains(MANAGED_MARKER) || (kind == Kind::Systemd && adoptable(text, spec))
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

/// One command to run, kept as data so tests can compare the exact sequence.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Call {
    program: String,
    args: Vec<String>,
}

fn call(program: &str, args: &[&str]) -> Call {
    Call {
        program: program.to_string(),
        args: args.iter().map(|arg| (*arg).to_string()).collect(),
    }
}

fn systemctl(args: &[&str]) -> Call {
    let mut all = vec!["--user"];
    all.extend_from_slice(args);
    call("systemctl", &all)
}

fn launchd_domain(uid: u32) -> String {
    format!("gui/{uid}")
}

fn launchd_target(uid: u32) -> String {
    format!("gui/{uid}/{LAUNCHD_LABEL}")
}

fn schtasks(args: &[&str]) -> Call {
    call("schtasks", args)
}

/// The state of one operation, and the environment it runs in.
struct Ctx<'a> {
    kind: Kind,
    dirs: &'a Dirs,
    uid: u32,
    /// True for a scratch home: definitions are written but no command runs.
    scratch: bool,
    runner: &'a dyn Runner,
}

impl<'a> Ctx<'a> {
    fn current(dirs: &'a Dirs, runner: &'a dyn Runner) -> Self {
        Self {
            kind: Kind::current(),
            dirs,
            uid: current_uid(),
            scratch: scratch_home(),
            runner,
        }
    }

    fn run(&self, call: &Call) -> Result<CommandOutput, String> {
        self.runner.run(&call.program, &call.args)
    }

    /// Runs a command that must succeed. Its error names the command and what the manager printed.
    fn checked(&self, call: &Call) -> Result<CommandOutput, String> {
        let output = self.run(call)?;
        if output.success {
            return Ok(output);
        }
        let said = [output.stderr.trim(), output.stdout.trim()]
            .into_iter()
            .find(|text| !text.is_empty())
            .unwrap_or("it exited with an error");
        Err(format!("`{}` failed: {said}", command_line(call)))
    }

    /// Runs a command whose failure is expected or harmless, such as unloading a service that is
    /// not loaded.
    fn best_effort(&self, call: &Call) {
        let _ = self.run(call);
    }
}

/// The command as a person would type it, quoting arguments that contain spaces.
fn command_line(call: &Call) -> String {
    std::iter::once(call.program.clone())
        .chain(call.args.iter().map(|arg| {
            if arg.is_empty() || arg.contains(char::is_whitespace) {
                format!("\"{arg}\"")
            } else {
                arg.clone()
            }
        }))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(unix)]
fn current_uid() -> u32 {
    // SAFETY: getuid takes no arguments and cannot fail.
    unsafe { libc::getuid() }
}

#[cfg(not(unix))]
fn current_uid() -> u32 {
    0
}

/// Whether this run is a scratch install. Any value counts, even a relative one, so a broken
/// setting never lets a command reach the real service manager.
fn scratch_home() -> bool {
    std::env::var_os("CRTALO_HOME").is_some_and(|value| !value.is_empty())
}

fn definition_path(kind: Kind, dirs: &Dirs) -> PathBuf {
    let file = match kind {
        Kind::Systemd => SYSTEMD_UNIT,
        Kind::Launchd => LAUNCHD_FILE,
        Kind::ScheduledTask => TASK_FILE,
    };
    dirs.services.join(file)
}

fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// Reads a definition, or None when there is no file. A file that cannot be read is an error.
fn read_definition(path: &Path) -> Result<Option<String>, String> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(decode_text(&bytes))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("cannot read {}: {error}", path.display())),
    }
}

/// Writes through a temporary file, so a crash never leaves half a definition behind.
fn write_definition(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let folder = path
        .parent()
        .ok_or_else(|| format!("{} has no folder", path.display()))?;
    fs::create_dir_all(folder)
        .map_err(|error| format!("cannot create {}: {error}", folder.display()))?;
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let temp = path.with_file_name(format!("{name}.tmp"));
    fs::write(&temp, bytes).map_err(|error| format!("cannot write {}: {error}", temp.display()))?;
    fs::rename(&temp, path).map_err(|error| format!("cannot replace {}: {error}", path.display()))
}

/// The spec a status or uninstall check compares against. It uses the port the unit already has, so
/// a unit installed on another port is still recognised as Crtalo's.
fn status_spec(ctx: &Ctx, text: &str) -> ServiceSpec {
    ServiceSpec {
        launcher: ctx.dirs.launcher.clone(),
        port: systemd_port(text).unwrap_or(DEFAULT_EXTERNAL_PORT),
        token_file: ctx.dirs.config.join(TOKEN_FILE_NAME),
        log_file: ctx.dirs.state.join(LOG_FILE),
        user: None,
    }
}

/// Asks the service manager whether the service is registered and running. It returns
/// (registered, running). A scratch run asks nothing.
fn query(ctx: &Ctx, present: bool) -> (bool, bool) {
    if ctx.scratch {
        return (false, false);
    }
    match ctx.kind {
        Kind::Systemd => {
            let running = present
                && ctx
                    .run(&systemctl(&["is-active", SYSTEMD_UNIT]))
                    .is_ok_and(|output| output.stdout.trim() == "active");
            (false, running)
        }
        Kind::Launchd => match ctx.run(&call(
            "launchctl",
            &["print", launchd_target(ctx.uid).as_str()],
        )) {
            Ok(output) => (
                output.success,
                output.success && output.stdout.contains("state = running"),
            ),
            Err(_) => (false, false),
        },
        Kind::ScheduledTask => match ctx.run(&schtasks(&[
            "/Query", "/TN", TASK_NAME, "/FO", "LIST", "/V",
        ])) {
            Ok(output) => {
                let running = output.stdout.lines().any(|line| {
                    line.split_once(':').is_some_and(|(key, value)| {
                        key.trim() == "Status" && value.trim() == "Running"
                    })
                });
                (output.success, output.success && running)
            }
            Err(_) => (false, false),
        },
    }
}

fn status_with(ctx: &Ctx) -> Status {
    let path = definition_path(ctx.kind, ctx.dirs);
    let present = exists(&path);
    // A file that cannot be read is reported as customised, because Crtalo cannot prove it owns it.
    let text = read_definition(&path).ok().flatten();
    let customised = present
        && text
            .as_deref()
            .is_none_or(|text| !owned(ctx.kind, text, &status_spec(ctx, text)));
    let (registered, running) = query(ctx, present);
    if !present && !registered {
        return Status::NotInstalled;
    }
    Status::Installed {
        running,
        customised,
        path,
    }
}

/// Registers the service with the service manager. The definition must already be written.
fn register(ctx: &Ctx, path: &Path) -> Result<(), String> {
    match ctx.kind {
        Kind::Systemd => {
            ctx.checked(&systemctl(&["daemon-reload"]))?;
            ctx.checked(&systemctl(&["enable", "--now", SYSTEMD_UNIT]))?;
        }
        Kind::Launchd => {
            let domain = launchd_domain(ctx.uid);
            let target = launchd_target(ctx.uid);
            let plist = path_text(path);
            ctx.best_effort(&call("launchctl", &["bootout", target.as_str()]));
            ctx.checked(&call(
                "launchctl",
                &["bootstrap", domain.as_str(), plist.as_str()],
            ))?;
        }
        Kind::ScheduledTask => {
            let xml = path_text(path);
            ctx.checked(&schtasks(&[
                "/Create",
                "/TN",
                TASK_NAME,
                "/XML",
                xml.as_str(),
                "/F",
            ]))?;
            ctx.checked(&schtasks(&["/Run", "/TN", TASK_NAME]))?;
        }
    }
    Ok(())
}

fn install_with(ctx: &Ctx, spec: &ServiceSpec) -> Result<String, String> {
    // Refuse before touching anything: a service without a token could not authenticate.
    if !fs::metadata(&spec.token_file).is_ok_and(|meta| meta.is_file()) {
        return Err(NO_TOKEN.into());
    }
    let path = definition_path(ctx.kind, ctx.dirs);
    let existing = read_definition(&path)?;
    let customised = existing
        .as_deref()
        .is_some_and(|text| !owned(ctx.kind, text, spec));
    let note = if customised {
        format!(
            "Left {} alone: it is customised, so Crtalo will not overwrite it.",
            path.display()
        )
    } else {
        write_definition(&path, &file_bytes(ctx.kind, spec))?;
        format!("Wrote {}.", path.display())
    };
    if ctx.scratch {
        return Ok(format!("{note} {SCRATCH_NOTE}."));
    }
    register(ctx, &path)?;
    Ok(format!("{note} The service is registered and running."))
}

fn uninstall_with(ctx: &Ctx) -> Result<String, String> {
    let path = definition_path(ctx.kind, ctx.dirs);
    if !exists(&path) {
        return Ok(format!(
            "The service is not installed; there is no {} to remove.",
            path.display()
        ));
    }
    let text = read_definition(&path)?;
    let owned_file = text
        .as_deref()
        .is_some_and(|text| owned(ctx.kind, text, &status_spec(ctx, text)));
    if !ctx.scratch {
        match ctx.kind {
            Kind::Systemd => {
                ctx.checked(&systemctl(&["disable", "--now", SYSTEMD_UNIT]))?;
            }
            Kind::Launchd => {
                ctx.best_effort(&call(
                    "launchctl",
                    &["bootout", launchd_target(ctx.uid).as_str()],
                ));
            }
            Kind::ScheduledTask => {
                ctx.best_effort(&schtasks(&["/End", "/TN", TASK_NAME]));
                ctx.checked(&schtasks(&["/Delete", "/TN", TASK_NAME, "/F"]))?;
            }
        }
    }
    let note = if owned_file {
        fs::remove_file(&path)
            .map_err(|error| format!("cannot remove {}: {error}", path.display()))?;
        format!("Removed {}.", path.display())
    } else {
        format!(
            "Left {} alone: it is customised, so Crtalo did not remove it.",
            path.display()
        )
    };
    if !ctx.scratch && ctx.kind == Kind::Systemd {
        ctx.checked(&systemctl(&["daemon-reload"]))?;
    }
    let scratch = if ctx.scratch {
        format!(" {SCRATCH_NOTE}.")
    } else {
        String::new()
    };
    Ok(format!("The service is unregistered. {note}{scratch}"))
}

fn restart_with(ctx: &Ctx) -> Result<Restart, String> {
    match status_with(ctx) {
        Status::NotInstalled => Ok(Restart::NotInstalled),
        Status::Installed { .. } if ctx.scratch => Ok(Restart::Skipped(format!("{SCRATCH_NOTE}."))),
        Status::Installed { .. } => {
            match ctx.kind {
                Kind::Systemd => {
                    ctx.checked(&systemctl(&["restart", SYSTEMD_UNIT]))?;
                }
                Kind::Launchd => {
                    ctx.checked(&call(
                        "launchctl",
                        &["kickstart", "-k", launchd_target(ctx.uid).as_str()],
                    ))?;
                }
                Kind::ScheduledTask => {
                    ctx.best_effort(&schtasks(&["/End", "/TN", TASK_NAME]));
                    ctx.checked(&schtasks(&["/Run", "/TN", TASK_NAME]))?;
                }
            }
            Ok(Restart::Restarted)
        }
    }
}

fn start_with(ctx: &Ctx) -> Result<String, String> {
    if status_with(ctx) == Status::NotInstalled {
        return Err(NOT_INSTALLED.into());
    }
    if ctx.scratch {
        return Ok(format!("{SCRATCH_NOTE}."));
    }
    match ctx.kind {
        Kind::Systemd => {
            ctx.checked(&systemctl(&["start", SYSTEMD_UNIT]))?;
        }
        Kind::Launchd => {
            let domain = launchd_domain(ctx.uid);
            let target = launchd_target(ctx.uid);
            let plist = path_text(&definition_path(ctx.kind, ctx.dirs));
            ctx.best_effort(&call("launchctl", &["bootout", target.as_str()]));
            ctx.checked(&call(
                "launchctl",
                &["bootstrap", domain.as_str(), plist.as_str()],
            ))?;
        }
        Kind::ScheduledTask => {
            ctx.checked(&schtasks(&["/Run", "/TN", TASK_NAME]))?;
        }
    }
    Ok("Started the service.".into())
}

fn stop_with(ctx: &Ctx) -> Result<String, String> {
    if status_with(ctx) == Status::NotInstalled {
        return Err(NOT_INSTALLED.into());
    }
    if ctx.scratch {
        return Ok(format!("{SCRATCH_NOTE}."));
    }
    match ctx.kind {
        Kind::Systemd => {
            ctx.checked(&systemctl(&["stop", SYSTEMD_UNIT]))?;
        }
        // Unloading also stops the process. KeepAlive would restart a process that is only signalled,
        // so the agent is unloaded until `start` or the next login.
        Kind::Launchd => ctx.best_effort(&call(
            "launchctl",
            &["bootout", launchd_target(ctx.uid).as_str()],
        )),
        Kind::ScheduledTask => ctx.best_effort(&schtasks(&["/End", "/TN", TASK_NAME])),
    }
    Ok("Stopped the service.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// A folder under the system temporary folder that is removed when the test ends.
    struct TempRoot(PathBuf);

    impl TempRoot {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir()
                .join(format!("crtalo-service-{name}-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&root).expect("create the temporary folder");
            Self(root)
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn dirs_under(root: &Path) -> Dirs {
        Dirs {
            config: root.join("config"),
            data: root.join("data"),
            state: root.join("state"),
            cache: root.join("cache"),
            runtime: root.join("runtime"),
            launcher: root.join("bin").join("crtalo"),
            bin_link: None,
            applications: root.join("applications"),
            icons: root.join("icons"),
            opencode_config: root.join("opencode"),
            agent_home: root.join("agents"),
            services: root.join("services"),
            home: None,
        }
    }

    fn spec_for(dirs: &Dirs) -> ServiceSpec {
        ServiceSpec {
            launcher: dirs.launcher.clone(),
            port: 7332,
            token_file: dirs.config.join(TOKEN_FILE_NAME),
            log_file: dirs.state.join(LOG_FILE),
            user: None,
        }
    }

    fn add_token(dirs: &Dirs) {
        fs::create_dir_all(&dirs.config).expect("create the config folder");
        fs::write(dirs.config.join(TOKEN_FILE_NAME), "t".repeat(64)).expect("write the token");
    }

    /// Records every command it is asked to run and answers from a table of replies.
    #[derive(Default)]
    struct Recorder {
        calls: RefCell<Vec<String>>,
        replies: Vec<(&'static str, CommandOutput)>,
    }

    impl Recorder {
        fn replying(mut self, prefix: &'static str, output: CommandOutput) -> Self {
            self.replies.push((prefix, output));
            self
        }

        fn lines(&self) -> Vec<String> {
            self.calls.borrow().clone()
        }
    }

    impl Runner for Recorder {
        fn run(&self, program: &str, args: &[String]) -> Result<CommandOutput, String> {
            let line = command_line(&Call {
                program: program.to_string(),
                args: args.to_vec(),
            });
            self.calls.borrow_mut().push(line.clone());
            let reply = self
                .replies
                .iter()
                .find(|(prefix, _)| line.starts_with(prefix))
                .map(|(_, output)| output.clone())
                .unwrap_or(CommandOutput {
                    success: true,
                    ..Default::default()
                });
            Ok(reply)
        }
    }

    fn ctx<'a>(kind: Kind, dirs: &'a Dirs, runner: &'a dyn Runner, scratch: bool) -> Ctx<'a> {
        Ctx {
            kind,
            dirs,
            uid: 501,
            scratch,
            runner,
        }
    }

    fn output(success: bool, stdout: &str) -> CommandOutput {
        CommandOutput {
            success,
            stdout: stdout.into(),
            stderr: String::new(),
        }
    }

    #[test]
    fn systemd_definition_matches_the_golden_text() {
        let spec = ServiceSpec {
            launcher: PathBuf::from("/home/kkosu/.local/bin/crtalo"),
            port: 7332,
            token_file: PathBuf::from("/home/kkosu/.config/crtalo/service-token"),
            log_file: PathBuf::from("/home/kkosu/.local/state/crtalo/service.log"),
            user: None,
        };
        let expected = "# Managed by Crtalo. Delete this line to keep your own changes; updates will then leave this file alone.\n\
[Unit]\n\
Description=Crtalo headless drawing API and MCP\n\
\n\
[Service]\n\
Type=simple\n\
ExecStart=/home/kkosu/.local/bin/crtalo --serve --port 7332 --token-file /home/kkosu/.config/crtalo/service-token\n\
Restart=on-failure\n\
RestartSec=2s\n\
\n\
[Install]\n\
WantedBy=default.target\n";
        assert_eq!(definition_text(Kind::Systemd, &spec), expected);
    }

    #[test]
    fn launchd_definition_has_the_label_arguments_keepalive_and_logs() {
        let spec = ServiceSpec {
            launcher: PathBuf::from("/Users/me/.local/bin/crtalo"),
            port: 7340,
            token_file: PathBuf::from("/Users/me/Library/Application Support/crtalo/service-token"),
            log_file: PathBuf::from("/Users/me/Library/Application Support/crtalo/service.log"),
            user: None,
        };
        let text = definition_text(Kind::Launchd, &spec);
        assert!(text.contains("<!-- Managed by Crtalo. Delete this comment"));
        assert!(text.contains("<string>app.crtalo.headless</string>"));
        assert!(text.contains(
            "<string>/Users/me/.local/bin/crtalo</string>\n    <string>--serve</string>"
        ));
        assert!(text.contains("<string>7340</string>"));
        assert!(text.contains(
            "<string>/Users/me/Library/Application Support/crtalo/service-token</string>"
        ));
        assert!(text.contains("<key>RunAtLoad</key>\n  <true/>"));
        assert!(text.contains("<key>SuccessfulExit</key>\n    <false/>"));
        assert!(text.contains("<key>StandardOutPath</key>\n  <string>/Users/me/Library/Application Support/crtalo/service.log</string>"));
        assert!(text.contains("<key>StandardErrorPath</key>"));
    }

    #[test]
    fn xml_escapes_ampersands_and_brackets_in_paths() {
        let spec = ServiceSpec {
            launcher: PathBuf::from("C:\\Tools & Co\\crtalo.exe"),
            port: 7332,
            token_file: PathBuf::from("C:\\Users\\me\\service-token"),
            log_file: PathBuf::from("C:\\state\\service.log"),
            user: Some("DESKTOP\\me".into()),
        };
        let text = definition_text(Kind::ScheduledTask, &spec);
        assert!(text.contains("<Command>C:\\Tools &amp; Co\\crtalo.exe</Command>"));
        assert!(text.contains("<UserId>DESKTOP\\me</UserId>"));
    }

    #[test]
    fn task_definition_has_the_logon_trigger_and_restart_policy() {
        let spec = ServiceSpec {
            launcher: PathBuf::from("C:\\Users\\me\\AppData\\Local\\Crtalo\\bin\\crtalo.exe"),
            port: 7332,
            token_file: PathBuf::from("C:\\Users\\me\\AppData\\Roaming\\Crtalo\\service-token"),
            log_file: PathBuf::from("C:\\state\\service.log"),
            user: Some("DESKTOP\\me".into()),
        };
        let text = definition_text(Kind::ScheduledTask, &spec);
        assert!(text.starts_with("<?xml version=\"1.0\" encoding=\"UTF-16\"?>"));
        assert!(text.contains("<!-- Managed by Crtalo. Delete this comment"));
        assert!(text.contains("<LogonTrigger>"));
        assert!(text.contains("<MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>"));
        assert!(text.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
        assert!(text.contains("<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>"));
        assert!(text.contains("<StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>"));
        assert!(text.contains("<Interval>PT1M</Interval>"));
        assert!(text.contains("<Count>3</Count>"));
        assert!(text.contains("<Arguments>--serve --port 7332 --token-file C:\\Users\\me\\AppData\\Roaming\\Crtalo\\service-token</Arguments>"));
    }

    #[test]
    fn task_file_is_utf16_with_a_byte_order_mark_and_round_trips() {
        let spec = ServiceSpec {
            launcher: PathBuf::from("C:\\crtalo.exe"),
            port: 7332,
            token_file: PathBuf::from("C:\\token"),
            log_file: PathBuf::from("C:\\log"),
            user: None,
        };
        let bytes = file_bytes(Kind::ScheduledTask, &spec);
        assert_eq!(&bytes[..2], &[0xFF, 0xFE]);
        assert_eq!(
            decode_text(&bytes),
            definition_text(Kind::ScheduledTask, &spec)
        );
    }

    #[test]
    fn arguments_with_spaces_are_quoted_for_each_platform() {
        let spec = ServiceSpec {
            launcher: PathBuf::from("/home/me/My Apps/crtalo"),
            port: 7332,
            token_file: PathBuf::from("/home/me/Open Draw/service-token"),
            log_file: PathBuf::from("/home/me/state/service.log"),
            user: None,
        };
        assert_eq!(
            exec_start(&spec),
            "\"/home/me/My Apps/crtalo\" --serve --port 7332 --token-file \"/home/me/Open Draw/service-token\""
        );
        assert_eq!(systemd_word("a\"b c"), "\"a\\\"b c\"");
        assert_eq!(systemd_word("cost$5%"), "cost$$5%%");
        assert_eq!(systemd_word(""), "\"\"");
        assert_eq!(
            windows_word("C:\\Program Files\\crtalo.exe"),
            "\"C:\\Program Files\\crtalo.exe\""
        );
        assert_eq!(windows_word("7332"), "7332");
    }

    #[test]
    fn a_hand_written_unit_with_the_same_exec_start_is_adopted() {
        let spec = ServiceSpec {
            launcher: PathBuf::from("/home/kkosu/.local/bin/crtalo"),
            port: 7332,
            token_file: PathBuf::from("/home/kkosu/.config/crtalo/service-token"),
            log_file: PathBuf::from("/unused.log"),
            user: None,
        };
        // The hand-written unit the person already had: no marker, extra spaces and tabs.
        let hand = "[Unit]\nDescription=my service\n\n[Service]\nExecStart=/home/kkosu/.local/bin/crtalo   --serve\t--port 7332 --token-file /home/kkosu/.config/crtalo/service-token\nRestart=always\n\n[Install]\nWantedBy=default.target\n";
        assert!(adoptable(hand, &spec));
        assert!(owned(Kind::Systemd, hand, &spec));
        // The same text on another port is the person's own choice, so it stays customised.
        let other_port = hand.replace("--port 7332", "--port 7340");
        assert!(!adoptable(&other_port, &spec));
        assert!(!owned(Kind::Systemd, &other_port, &spec));
        // A unit with a different token path is customised too.
        let other_token = hand.replace("service-token", "other-token");
        assert!(!owned(Kind::Systemd, &other_token, &spec));
        // A marker makes any unit managed, whatever it says.
        let marked = format!("# {MANAGED_MARKER}.\n{other_token}");
        assert!(owned(Kind::Systemd, &marked, &spec));
        // ExecStart in a different section does not count.
        let wrong_section = "[Install]\nExecStart=/home/kkosu/.local/bin/crtalo --serve --port 7332 --token-file /home/kkosu/.config/crtalo/service-token\n";
        assert!(!adoptable(wrong_section, &spec));
        assert_eq!(systemd_port(hand), Some(7332));
    }

    #[test]
    fn systemd_install_writes_the_unit_then_enables_it() {
        let root = TempRoot::new("systemd-install");
        let dirs = dirs_under(&root.0);
        add_token(&dirs);
        let recorder = Recorder::default();
        let context = ctx(Kind::Systemd, &dirs, &recorder, false);
        let message = install_with(&context, &spec_for(&dirs)).expect("install");
        let unit = dirs.services.join(SYSTEMD_UNIT);
        assert!(
            fs::read_to_string(&unit)
                .expect("unit")
                .contains(MANAGED_MARKER)
        );
        assert_eq!(
            recorder.lines(),
            vec![
                "systemctl --user daemon-reload".to_string(),
                "systemctl --user enable --now crtalo-headless.service".to_string(),
            ]
        );
        assert!(message.contains("registered and running"));
    }

    #[test]
    fn systemd_customised_unit_is_left_alone_but_still_restarted() {
        let root = TempRoot::new("systemd-customised");
        let dirs = dirs_under(&root.0);
        add_token(&dirs);
        fs::create_dir_all(&dirs.services).expect("services folder");
        let unit = dirs.services.join(SYSTEMD_UNIT);
        let own = "[Service]\nExecStart=/usr/bin/other --serve\n";
        fs::write(&unit, own).expect("write the customised unit");

        let before = Recorder::default();
        let before_ctx = ctx(Kind::Systemd, &dirs, &before, false);
        let status = status_with(&before_ctx);
        assert_eq!(
            status,
            Status::Installed {
                running: false,
                customised: true,
                path: unit.clone(),
            }
        );

        let recorder = Recorder::default();
        let context = ctx(Kind::Systemd, &dirs, &recorder, false);
        let message = install_with(&context, &spec_for(&dirs)).expect("install");
        assert_eq!(fs::read_to_string(&unit).expect("unit"), own);
        assert!(message.contains("will not overwrite"));
        assert_eq!(recorder.lines().len(), 2);

        let restart =
            Recorder::default().replying("systemctl --user is-active", output(true, "active\n"));
        let restart_ctx = ctx(Kind::Systemd, &dirs, &restart, false);
        assert_eq!(
            restart_with(&restart_ctx).expect("restart"),
            Restart::Restarted
        );
        assert_eq!(
            restart.lines(),
            vec![
                "systemctl --user is-active crtalo-headless.service".to_string(),
                "systemctl --user restart crtalo-headless.service".to_string(),
            ]
        );
    }

    #[test]
    fn systemd_hand_written_unit_is_adopted_and_rewritten_with_the_marker() {
        let root = TempRoot::new("systemd-adopt");
        let dirs = dirs_under(&root.0);
        add_token(&dirs);
        fs::create_dir_all(&dirs.services).expect("services folder");
        let unit = dirs.services.join(SYSTEMD_UNIT);
        let hand = format!(
            "[Service]\nExecStart={}   --serve --port 7332 --token-file {}\n",
            dirs.launcher.display(),
            dirs.config.join(TOKEN_FILE_NAME).display()
        );
        fs::write(&unit, &hand).expect("write the hand-written unit");
        let recorder = Recorder::default();
        let context = ctx(Kind::Systemd, &dirs, &recorder, false);
        install_with(&context, &spec_for(&dirs)).expect("install");
        let text = fs::read_to_string(&unit).expect("unit");
        assert!(text.starts_with("# Managed by Crtalo."));
        assert_eq!(
            status_with(&context),
            Status::Installed {
                running: false,
                customised: false,
                path: unit,
            }
        );
    }

    #[test]
    fn systemd_uninstall_removes_only_a_managed_unit() {
        let root = TempRoot::new("systemd-uninstall");
        let dirs = dirs_under(&root.0);
        fs::create_dir_all(&dirs.services).expect("services folder");
        let unit = dirs.services.join(SYSTEMD_UNIT);
        fs::write(&unit, "[Service]\nExecStart=/usr/bin/other\n").expect("write");
        let recorder = Recorder::default();
        let context = ctx(Kind::Systemd, &dirs, &recorder, false);
        let message = uninstall_with(&context).expect("uninstall");
        assert!(unit.exists(), "a customised unit must stay");
        assert!(message.contains("did not remove"));
        assert_eq!(
            recorder.lines(),
            vec![
                "systemctl --user disable --now crtalo-headless.service".to_string(),
                "systemctl --user daemon-reload".to_string(),
            ]
        );

        fs::write(&unit, format!("# {MANAGED_MARKER}.\n[Service]\n")).expect("write managed");
        let managed = Recorder::default();
        uninstall_with(&ctx(Kind::Systemd, &dirs, &managed, false)).expect("uninstall");
        assert!(!unit.exists());
    }

    #[test]
    fn launchd_install_boots_out_then_bootstraps_the_plist() {
        let root = TempRoot::new("launchd-install");
        let dirs = dirs_under(&root.0);
        add_token(&dirs);
        let recorder = Recorder::default();
        let context = ctx(Kind::Launchd, &dirs, &recorder, false);
        install_with(&context, &spec_for(&dirs)).expect("install");
        let plist = dirs.services.join(LAUNCHD_FILE);
        assert!(
            fs::read_to_string(&plist)
                .expect("plist")
                .contains(MANAGED_MARKER)
        );
        assert_eq!(
            recorder.lines(),
            vec![
                "launchctl bootout gui/501/app.crtalo.headless".to_string(),
                format!("launchctl bootstrap gui/501 {}", plist.display()),
            ]
        );
    }

    #[test]
    fn launchd_status_reads_running_from_print_output() {
        let root = TempRoot::new("launchd-status");
        let dirs = dirs_under(&root.0);
        fs::create_dir_all(&dirs.services).expect("services folder");
        fs::write(
            dirs.services.join(LAUNCHD_FILE),
            format!("<!-- {MANAGED_MARKER}. -->"),
        )
        .expect("plist");
        let running = Recorder::default().replying(
            "launchctl print",
            output(
                true,
                "gui/501/app.crtalo.headless = {\n\tstate = running\n}\n",
            ),
        );
        assert_eq!(
            status_with(&ctx(Kind::Launchd, &dirs, &running, false)),
            Status::Installed {
                running: true,
                customised: false,
                path: dirs.services.join(LAUNCHD_FILE),
            }
        );
        assert_eq!(
            running.lines(),
            vec!["launchctl print gui/501/app.crtalo.headless".to_string()]
        );
        // With no file and no registration, the service is not installed.
        let absent = Recorder::default().replying("launchctl print", output(false, ""));
        let other = dirs_under(&root.0.join("other"));
        assert_eq!(
            status_with(&ctx(Kind::Launchd, &other, &absent, false)),
            Status::NotInstalled
        );
    }

    #[test]
    fn launchd_restart_kickstarts_and_uninstall_boots_out() {
        let root = TempRoot::new("launchd-restart");
        let dirs = dirs_under(&root.0);
        fs::create_dir_all(&dirs.services).expect("services folder");
        let plist = dirs.services.join(LAUNCHD_FILE);
        fs::write(&plist, format!("<!-- {MANAGED_MARKER}. -->")).expect("plist");
        let recorder = Recorder::default();
        assert_eq!(
            restart_with(&ctx(Kind::Launchd, &dirs, &recorder, false)).expect("restart"),
            Restart::Restarted
        );
        assert_eq!(
            recorder.lines(),
            vec![
                "launchctl print gui/501/app.crtalo.headless".to_string(),
                "launchctl kickstart -k gui/501/app.crtalo.headless".to_string(),
            ]
        );

        let removing = Recorder::default();
        uninstall_with(&ctx(Kind::Launchd, &dirs, &removing, false)).expect("uninstall");
        assert_eq!(
            removing.lines(),
            vec!["launchctl bootout gui/501/app.crtalo.headless".to_string()]
        );
        assert!(!plist.exists());
    }

    #[test]
    fn task_install_creates_from_the_xml_then_runs_it() {
        let root = TempRoot::new("task-install");
        let dirs = dirs_under(&root.0);
        add_token(&dirs);
        let recorder = Recorder::default();
        install_with(
            &ctx(Kind::ScheduledTask, &dirs, &recorder, false),
            &spec_for(&dirs),
        )
        .expect("install");
        let xml = dirs.services.join(TASK_FILE);
        let bytes = fs::read(&xml).expect("xml");
        assert_eq!(&bytes[..2], &[0xFF, 0xFE]);
        assert_eq!(
            recorder.lines(),
            vec![
                format!(
                    "schtasks /Create /TN \"Crtalo Headless\" /XML {} /F",
                    xml.display()
                ),
                "schtasks /Run /TN \"Crtalo Headless\"".to_string(),
            ]
        );
    }

    #[test]
    fn task_status_reads_running_from_the_list_output() {
        let root = TempRoot::new("task-status");
        let dirs = dirs_under(&root.0);
        fs::create_dir_all(&dirs.services).expect("services folder");
        let running = Recorder::default().replying(
            "schtasks /Query",
            output(
                true,
                "Folder: \\\nHostName: PC\nTaskName: \\Crtalo Headless\nStatus: Running\n",
            ),
        );
        assert_eq!(
            status_with(&ctx(Kind::ScheduledTask, &dirs, &running, false)),
            Status::Installed {
                running: true,
                customised: false,
                path: dirs.services.join(TASK_FILE),
            }
        );
        let stopped =
            Recorder::default().replying("schtasks /Query", output(true, "Status: Ready\n"));
        assert!(matches!(
            status_with(&ctx(Kind::ScheduledTask, &dirs, &stopped, false)),
            Status::Installed { running: false, .. }
        ));
    }

    #[test]
    fn task_restart_ends_then_runs_and_uninstall_deletes() {
        let root = TempRoot::new("task-restart");
        let dirs = dirs_under(&root.0);
        fs::create_dir_all(&dirs.services).expect("services folder");
        let xml = dirs.services.join(TASK_FILE);
        fs::write(&xml, format!("<!-- {MANAGED_MARKER}. -->")).expect("xml");
        let recorder = Recorder::default();
        assert_eq!(
            restart_with(&ctx(Kind::ScheduledTask, &dirs, &recorder, false)).expect("restart"),
            Restart::Restarted
        );
        assert_eq!(
            recorder.lines(),
            vec![
                "schtasks /Query /TN \"Crtalo Headless\" /FO LIST /V".to_string(),
                "schtasks /End /TN \"Crtalo Headless\"".to_string(),
                "schtasks /Run /TN \"Crtalo Headless\"".to_string(),
            ]
        );
        let removing = Recorder::default();
        uninstall_with(&ctx(Kind::ScheduledTask, &dirs, &removing, false)).expect("uninstall");
        assert_eq!(
            removing.lines(),
            vec![
                "schtasks /End /TN \"Crtalo Headless\"".to_string(),
                "schtasks /Delete /TN \"Crtalo Headless\" /F".to_string(),
            ]
        );
        assert!(!xml.exists());
    }

    #[test]
    fn a_missing_token_refuses_before_anything_is_written_or_run() {
        let root = TempRoot::new("no-token");
        let dirs = dirs_under(&root.0);
        let recorder = Recorder::default();
        let error = install_with(
            &ctx(Kind::Systemd, &dirs, &recorder, false),
            &spec_for(&dirs),
        )
        .expect_err("install without a token");
        assert_eq!(error, NO_TOKEN);
        assert!(error.contains("--create-token"));
        assert!(recorder.lines().is_empty());
        assert!(!dirs.services.join(SYSTEMD_UNIT).exists());
    }

    #[test]
    fn a_scratch_home_writes_definitions_and_runs_no_command() {
        for kind in [Kind::Systemd, Kind::Launchd, Kind::ScheduledTask] {
            let root = TempRoot::new("scratch");
            let dirs = dirs_under(&root.0);
            add_token(&dirs);
            let recorder = Recorder::default();
            let context = ctx(kind, &dirs, &recorder, true);
            let message = install_with(&context, &spec_for(&dirs)).expect("scratch install");
            assert!(message.contains(SCRATCH_NOTE));
            assert!(
                definition_path(kind, &dirs).is_file(),
                "{kind:?} definition written"
            );
            assert!(matches!(
                status_with(&context),
                Status::Installed { running: false, .. }
            ));
            assert_eq!(
                restart_with(&context).expect("restart"),
                Restart::Skipped(format!("{SCRATCH_NOTE}."))
            );
            uninstall_with(&context).expect("scratch uninstall");
            assert!(
                !definition_path(kind, &dirs).exists(),
                "{kind:?} definition removed"
            );
            assert!(
                recorder.lines().is_empty(),
                "{kind:?} ran {:?}",
                recorder.lines()
            );
        }
    }

    #[test]
    fn restart_reports_not_installed_without_a_definition() {
        let root = TempRoot::new("restart-none");
        let dirs = dirs_under(&root.0);
        let recorder = Recorder::default();
        assert_eq!(
            restart_with(&ctx(Kind::Systemd, &dirs, &recorder, false)).expect("restart"),
            Restart::NotInstalled
        );
        assert!(recorder.lines().is_empty());
    }

    #[test]
    fn parse_reads_the_install_options_and_rejects_bad_input() {
        let args = |items: &[&str]| {
            items
                .iter()
                .map(|item| item.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            parse(&args(&["install"])),
            Ok(Command::Install {
                port: DEFAULT_EXTERNAL_PORT,
                create_token: false
            })
        );
        assert_eq!(
            parse(&args(&["install", "--port", "7340", "--create-token"])),
            Ok(Command::Install {
                port: 7340,
                create_token: true
            })
        );
        assert_eq!(parse(&args(&["status"])), Ok(Command::Status));
        assert!(
            parse(&args(&["install", "--port", "0"]))
                .unwrap_err()
                .contains("Invalid --port")
        );
        assert!(parse(&args(&["install", "--port"])).is_err());
        assert!(
            parse(&args(&["status", "--port", "7340"]))
                .unwrap_err()
                .contains("install")
        );
        assert!(parse(&args(&["restart", "--create-token"])).is_err());
        assert!(
            parse(&args(&["frobnicate"]))
                .unwrap_err()
                .contains("Unknown service command")
        );
        assert!(parse(&args(&[])).unwrap_err().starts_with("Usage"));
        assert!(
            parse(&args(&["install", "--verbose"]))
                .unwrap_err()
                .contains("Unknown option")
        );
    }

    #[test]
    fn run_cli_ignores_other_command_lines() {
        assert!(run_cli(&["--serve".to_string()]).is_none());
        assert!(run_cli(&[]).is_none());
    }

    #[test]
    fn command_line_quotes_arguments_with_spaces() {
        let call = call("schtasks", &["/TN", "Crtalo Headless", "/F"]);
        assert_eq!(command_line(&call), "schtasks /TN \"Crtalo Headless\" /F");
    }

    #[test]
    fn the_installed_port_is_read_from_each_kind_of_definition() {
        let spec = ServiceSpec {
            launcher: PathBuf::from("/home/t/.local/bin/crtalo"),
            port: 7444,
            token_file: PathBuf::from("/home/t/.config/crtalo/service-token"),
            log_file: PathBuf::from("/home/t/.local/state/crtalo/service.log"),
            user: None,
        };
        assert_eq!(port_argument(&exec_start(&spec)), Some(7444));
        assert_eq!(
            port_argument(&definition_text(Kind::Systemd, &spec)),
            Some(7444)
        );
        assert_eq!(
            port_argument(&definition_text(Kind::Launchd, &spec)),
            Some(7444)
        );
        assert_eq!(
            port_argument(&definition_text(Kind::ScheduledTask, &spec)),
            Some(7444)
        );
        assert_eq!(port_argument("ExecStart=/bin/crtalo --serve"), None);
    }
}
