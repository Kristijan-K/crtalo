//! `crtalo doctor`: one line per check, each with a hint when something needs doing. Every check is read-only:
//! it never sends the service token, never changes a file and never starts or stops the service.

use super::exec::{Exec, ServiceCommands};
use super::integrate;
use super::manifest::{self, Channel, Manifest};
use crate::agents::{self, Agent, SERVER_NAME};
use crate::migrate;
use crate::paths::{self, Dirs};
use crate::service_manager::{self, Status as ServiceStatus};
use crate::setup_assistant;
use crate::version;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

/// The result of one check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Ok,
    Warn,
    Fail,
}

impl Level {
    /// The word used in `--json`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Warn => "warn",
            Self::Fail => "fail",
        }
    }

    /// The mark printed in front of the line.
    pub fn mark(self) -> &'static str {
        match self {
            Self::Ok => "✓",
            Self::Warn => "!",
            Self::Fail => "✗",
        }
    }
}

/// One line of the report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Check {
    pub id: &'static str,
    pub level: Level,
    pub summary: String,
    pub hint: Option<String>,
}

fn check(id: &'static str, level: Level, summary: impl Into<String>, hint: Option<&str>) -> Check {
    Check {
        id,
        level,
        summary: summary.into(),
        hint: hint.map(str::to_string),
    }
}

/// Runs `crtalo doctor [--json]`.
pub fn run(args: &[String]) -> Result<(), String> {
    let mut json_out = false;
    for arg in args {
        match arg.as_str() {
            "--json" => json_out = true,
            other => {
                return Err(format!(
                    "Unknown option {other}. Usage: crtalo doctor [--json]"
                ));
            }
        }
    }
    let dirs = paths::current();
    let checks = checks(&dirs, &super::exec::SystemExec);
    if json_out {
        println!("{}", to_json(&checks));
    } else {
        for line in render(&checks) {
            println!("{line}");
        }
    }
    Ok(())
}

/// Every check, in the order the report shows them. Programs run only through `exec`, and the agents
/// on this computer are asked through `SystemAgentProbe`.
pub fn checks(dirs: &Dirs, exec: &dyn Exec) -> Vec<Check> {
    checks_with(dirs, exec, &SystemAgentProbe)
}

/// `checks`, with the agent probe passed in, so tests never run an agent.
pub fn checks_with(dirs: &Dirs, exec: &dyn Exec, agents: &dyn AgentProbe) -> Vec<Check> {
    let mut out = vec![check(
        "build",
        Level::Ok,
        format!("Crtalo {}", version::long()),
        None,
    )];
    manifest_checks(dirs, exec, &mut out);
    out.push(data_check(dirs));
    out.push(canvas_check(dirs));
    out.push(service_check(dirs, exec));
    out.push(service_version_check(dirs));
    skill_checks(dirs, &|agent| agents.on_path(agent), &mut out);
    out.push(opencode_check(dirs));
    out.extend(agent_checks(agents));
    out.extend(disk_checks(dirs));
    out
}

/// What `doctor` asks about the agents on this computer. Tests pass a fake, so no agent runs.
pub trait AgentProbe {
    /// Whether the agent's program is on PATH.
    fn on_path(&self, agent: Agent) -> bool;
    /// The output of the agent's read-only MCP list command.
    fn mcp_list(&self, agent: Agent) -> Result<String, String>;
}

/// Asks the real agents. The list command is read-only and has a short timeout.
pub struct SystemAgentProbe;

impl AgentProbe for SystemAgentProbe {
    fn on_path(&self, agent: Agent) -> bool {
        let path = std::env::var_os("PATH");
        setup_assistant::find_program(path.as_deref(), agent.program()).is_some()
    }

    fn mcp_list(&self, agent: Agent) -> Result<String, String> {
        let command = agent.mcp_list_command();
        let mut process = std::process::Command::new(command[0]);
        process
            .args(&command[1..])
            .stdin(std::process::Stdio::null());
        let output = crate::ai::output_with_timeout(&mut process, AGENT_LIST_TIMEOUT)?;
        // Some agents print their server list to standard error, so both are read.
        Ok(format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

/// How long an agent's MCP list command may take before `doctor` gives up on it.
const AGENT_LIST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// The check id for one agent, so every agent's line has its own id in `--json`.
fn agent_check_id(agent: Agent) -> &'static str {
    match agent {
        Agent::OpenCode => "agent_opencode",
        Agent::Claude => "agent_claude",
        Agent::Codex => "agent_codex",
        Agent::Agy => "agent_agy",
        Agent::Gemini => "agent_gemini",
    }
}

/// One line per agent on PATH: whether it has the Crtalo bridge registered. An agent whose list
/// command fails is left out rather than reported as broken.
fn agent_checks(agents: &dyn AgentProbe) -> Vec<Check> {
    let mut out = Vec::new();
    for agent in Agent::ALL {
        if !agents.on_path(agent) {
            continue;
        }
        let Ok(listing) = agents.mcp_list(agent) else {
            continue;
        };
        let id = agent_check_id(agent);
        if listing.contains(SERVER_NAME) {
            out.push(check(
                id,
                Level::Ok,
                format!("{} has the Crtalo MCP server registered", agent.name()),
                None,
            ));
        } else {
            let hint = format!(
                "Connect it: crtalo connect --agent {}, or Settings > Agent connections.",
                agent.slug()
            );
            out.push(check(
                id,
                Level::Warn,
                format!(
                    "{} does not have the Crtalo MCP server registered",
                    agent.name()
                ),
                Some(&hint),
            ));
        }
    }
    out
}

/// The manifest and the launcher it names. Returns the manifest when it could be read.
fn manifest_checks(dirs: &Dirs, exec: &dyn Exec, out: &mut Vec<Check>) -> Option<Manifest> {
    let manifest = match manifest::load(dirs) {
        Ok(Some(manifest)) => manifest,
        Ok(None) => {
            out.push(check(
                "manifest",
                Level::Warn,
                "Not installed with crtalo install, so there are no updates",
                Some("Run bin/install in your checkout."),
            ));
            return None;
        }
        Err(error) => {
            out.push(check(
                "manifest",
                Level::Fail,
                error,
                Some("Move install.json aside and run bin/install again."),
            ));
            return None;
        }
    };
    let mut summary = format!(
        "Installed {} ({}), channel {}",
        manifest.version,
        manifest.commit,
        manifest.channel.as_str()
    );
    let mut level = Level::Ok;
    let mut hint = None;
    if manifest.dirty {
        summary.push_str("; the checkout had uncommitted changes");
        level = Level::Warn;
        hint = Some("Install from a committed checkout so the build can be traced to one commit.");
    }
    if manifest.channel != Channel::Checkout && manifest.source.is_none() {
        summary.push_str("; no source is recorded");
        level = Level::Warn;
        hint = Some("Run bin/install in your checkout again so updates know where to build from.");
    }
    out.push(check("manifest", level, summary, hint));

    if !manifest.launcher.is_file() {
        out.push(check(
            "launcher",
            Level::Fail,
            format!("The program {} is missing", manifest.launcher.display()),
            Some("Run bin/install again."),
        ));
        return Some(manifest);
    }
    let launcher = manifest.launcher.to_string_lossy().into_owned();
    let found = exec.run(
        &launcher,
        &["--version".to_string()],
        None,
        &[],
        &mut |_| {},
    );
    match found {
        Ok(output) if output.success && output.stdout.contains(&manifest.version) => {
            out.push(check(
                "launcher",
                Level::Ok,
                format!("The program reports {}", manifest.version),
                None,
            ));
        }
        Ok(output) => {
            let said = output.stdout.trim().to_string();
            out.push(check(
                "launcher",
                Level::Warn,
                format!(
                    "The program reports {said:?}, but the manifest says {}",
                    manifest.version
                ),
                Some("Run crtalo update, or bin/install again from the build you want."),
            ));
        }
        Err(error) => out.push(check(
            "launcher",
            Level::Warn,
            format!("The program could not be run: {error}"),
            None,
        )),
    }
    Some(manifest)
}

fn data_check(dirs: &Dirs) -> Check {
    let ctx = migrate::Ctx {
        config: dirs.config.clone(),
        data: dirs.data.clone(),
    };
    let snapshots = migrate::snapshots(&dirs.data).len();
    match migrate::state(&ctx) {
        migrate::State::Current => check(
            "data",
            Level::Ok,
            format!(
                "Settings are at data version {}; {snapshots} snapshot(s)",
                migrate::DATA_VERSION
            ),
            None,
        ),
        migrate::State::Behind { from, to } => check(
            "data",
            Level::Warn,
            format!("Settings are at data version {from} and upgrade to {to} at the next start"),
            Some("Nothing to do: the upgrade runs by itself when Crtalo next starts."),
        ),
        migrate::State::Ahead { found, known } => check(
            "data",
            Level::Fail,
            format!(
                "Settings were written by a newer build (data version {found}; this build knows {known})"
            ),
            Some("Install the newer build instead; this one leaves those files alone."),
        ),
    }
}

fn service_check(dirs: &Dirs, exec: &dyn Exec) -> Check {
    match service_manager::status_using(dirs, &ServiceCommands(exec)) {
        ServiceStatus::NotInstalled => check(
            "service",
            Level::Ok,
            "The background service is not installed (optional)",
            None,
        ),
        ServiceStatus::Installed { running: false, .. } => check(
            "service",
            Level::Warn,
            "The background service is installed but not running",
            Some("Start it with crtalo service start."),
        ),
        ServiceStatus::Installed {
            customised: true, ..
        } => check(
            "service",
            Level::Warn,
            "The background service runs, but its definition was customised",
            Some(
                "Updates leave a customised definition alone. Restart it after an update by hand.",
            ),
        ),
        ServiceStatus::Installed { .. } => check(
            "service",
            Level::Ok,
            "The background service is running",
            None,
        ),
    }
}

/// Compares the version the running service recorded with the installed program.
fn service_version_check(dirs: &Dirs) -> Check {
    match super::update::record_version(&dirs.state) {
        Some(found) if found == version::VERSION => check(
            "service_version",
            Level::Ok,
            format!("The running service is on {found}"),
            None,
        ),
        Some(found) => check(
            "service_version",
            Level::Warn,
            format!(
                "The running service is on {found}, but the installed build is {}",
                version::VERSION
            ),
            Some("Restart the service: crtalo service restart."),
        ),
        None => check(
            "service_version",
            Level::Ok,
            "The service has not recorded a version (it is not running)",
            None,
        ),
    }
}

/// The skill checks: one line per present agent (linked to this build, stale, missing or shadowed).
/// When no agent is present, one line says that no skill is needed. OpenCode keeps the `skill` id.
fn skill_checks(dirs: &Dirs, on_path: &dyn Fn(Agent) -> bool, out: &mut Vec<Check>) {
    let present: Vec<(Agent, PathBuf)> = agents::skill_targets(dirs)
        .into_iter()
        .filter(|(agent, _)| agent.is_present(dirs, on_path(*agent)))
        .collect();
    if present.is_empty() {
        out.push(check(
            "skill",
            Level::Ok,
            "No coding agent was found on this machine, so no skill is needed",
            None,
        ));
        return;
    }
    let canonical = agents::canonical_skill_dir(dirs);
    let built = fs::read_to_string(canonical.join("VERSION"))
        .ok()
        .map(|found| found.trim().to_string());
    for (agent, path) in present {
        out.push(skill_check_for(agent, &path, &canonical, built.as_deref()));
    }
}

/// The check id of an agent's skill line. OpenCode keeps the id it had before the skill was shared.
fn skill_check_id(agent: Agent) -> &'static str {
    match agent {
        Agent::OpenCode => "skill",
        Agent::Claude => "skill_claude",
        Agent::Codex => "skill_codex",
        Agent::Agy => "skill_agy",
        Agent::Gemini => "skill_gemini",
    }
}

/// The skill line for one agent's skills folder `path`, given the version of the shared copy (`built`).
fn skill_check_for(agent: Agent, path: &Path, canonical: &Path, built: Option<&str>) -> Check {
    let id = skill_check_id(agent);
    let name = format!("The {} skill", agent.name());
    let current = version::long();
    let Ok(meta) = fs::symlink_metadata(path) else {
        return check(
            id,
            Level::Warn,
            format!("{name} is not installed"),
            Some("Run crtalo install to add it."),
        );
    };
    if meta.file_type().is_symlink() && integrate::points_at(path, canonical) {
        return match built {
            Some(found) if found == current => check(
                id,
                Level::Ok,
                format!("{name} is linked to this build ({current})"),
                None,
            ),
            Some(found) => check(
                id,
                Level::Warn,
                format!("{name} is linked to build {found}, but this build is {current}"),
                Some("Run crtalo install (or crtalo update) to refresh the shared copy."),
            ),
            None => check(
                id,
                Level::Warn,
                format!("{name} is linked, but the shared copy is missing"),
                Some("Run crtalo install to add it."),
            ),
        };
    }
    if !meta.file_type().is_symlink() && meta.is_dir() && path.join("VERSION").is_file() {
        let found = fs::read_to_string(path.join("VERSION"))
            .map(|v| v.trim().to_string())
            .unwrap_or_default();
        // Windows has no links, so a copy of this build is the normal state there.
        if !cfg!(unix) && found == current {
            return check(
                id,
                Level::Ok,
                format!("{name} is a copy of this build ({current})"),
                None,
            );
        }
        return check(
            id,
            Level::Warn,
            format!("{name} is an older copy ({found}), not a link to the shared one"),
            Some("Run crtalo install to replace it with a link."),
        );
    }
    check(
        id,
        Level::Warn,
        format!("{name} is your own folder, so Crtalo did not link it"),
        Some("Remove it to let Crtalo link the skill, or keep it and update it yourself."),
    )
}

/// Whether an OpenCode config names a Crtalo MCP server, in either layout: servers listed under
/// `mcp.servers` (OpenCode 2, which the setup assistant writes) or directly under `mcp` (OpenCode 1).
fn names_crtalo(config: &serde_json::Value) -> bool {
    let has = |servers: Option<&serde_json::Map<String, serde_json::Value>>| {
        servers.is_some_and(|servers| servers.keys().any(|name| name.contains("crtalo")))
    };
    has(config["mcp"]["servers"].as_object()) || has(config["mcp"].as_object())
}

/// Whether the OpenCode config names a Crtalo MCP server. Only the names are read; no token is read or sent.
/// OPENCODE_CONFIG comes first when it is set, as it does for OpenCode itself.
fn opencode_check(dirs: &Dirs) -> Check {
    let explicit = std::env::var_os("OPENCODE_CONFIG")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from);
    let candidates: Vec<std::path::PathBuf> = explicit
        .into_iter()
        .chain([
            dirs.opencode_config.join("opencode.jsonc"),
            dirs.opencode_config.join("opencode.json"),
        ])
        .collect();
    let Some(file) = candidates.iter().find(|path| path.is_file()) else {
        return check(
            "opencode",
            Level::Warn,
            "OpenCode has no config that names Crtalo",
            Some("Connect OpenCode from Crtalo: Settings, Agent connections."),
        );
    };
    let text = fs::read_to_string(file).unwrap_or_default();
    match setup_assistant::parse_jsonc(&text) {
        Ok(parsed) => {
            let named = names_crtalo(&parsed.value);
            if named {
                check(
                    "opencode",
                    Level::Ok,
                    "OpenCode's config names the Crtalo MCP server",
                    None,
                )
            } else {
                check(
                    "opencode",
                    Level::Warn,
                    format!("{} does not name the Crtalo MCP server", file.display()),
                    Some("Connect OpenCode from Crtalo: Settings, Agent connections."),
                )
            }
        }
        Err(error) => check(
            "opencode",
            Level::Warn,
            format!("{} could not be read ({error})", file.display()),
            None,
        ),
    }
}

/// The default canvas size new drawings get, and where it came from.
fn canvas_check(dirs: &Dirs) -> Check {
    let (size, source) = crate::export::spec::default_canvas_for(&dirs.state);
    canvas_line(size, source)
}

/// The line for a default canvas size. A fallback is a warning, because a headless service then
/// gets 1200x800 until a window has recorded the monitor.
fn canvas_line(size: [f32; 2], source: crate::export::spec::CanvasSource) -> Check {
    use crate::export::spec::CanvasSource;
    let summary = format!(
        "Default canvas: {}x{} ({})",
        size[0] as u32,
        size[1] as u32,
        source.label()
    );
    match source {
        CanvasSource::Fallback => check(
            "default_canvas",
            Level::Warn,
            summary,
            Some(
                "Open the Crtalo window once to record your monitor, or set CRTALO_CANVAS_SIZE to WIDTHxHEIGHT.",
            ),
        ),
        _ => check("default_canvas", Level::Ok, summary, None),
    }
}

/// The disk used by the builds, the build checkout and the build cache, plus the legacy folder that is safe to delete.
fn disk_checks(dirs: &Dirs) -> Vec<Check> {
    let versions = super::dir_size(&dirs.data.join("versions"));
    let source = super::dir_size(&dirs.data.join("source"));
    let target = super::dir_size(&dirs.cache.join("target"));
    let mut out = vec![check(
        "disk",
        Level::Ok,
        format!(
            "Kept builds {}, build checkout {}, build cache {}",
            human(versions),
            human(source),
            human(target)
        ),
        None,
    )];
    let legacy = dirs.data.join("previous");
    if legacy.is_dir() {
        out.push(check(
            "legacy_previous",
            Level::Warn,
            format!(
                "The old install folder {} takes {}",
                legacy.display(),
                human(super::dir_size(&legacy))
            ),
            Some("It is no longer used and is safe to delete."),
        ));
    }
    out
}

fn human(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.1} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

/// The JSON of `doctor --json`: `{"checks":[{"id","status","summary","hint"}]}`. A missing hint is `null`.
pub fn to_json(checks: &[Check]) -> Value {
    json!({
        "checks": checks.iter().map(|c| json!({
            "id": c.id,
            "status": c.level.as_str(),
            "summary": c.summary,
            "hint": c.hint,
        })).collect::<Vec<_>>(),
    })
}

/// The text report: a mark and the summary on each line, and the hint under any line that needs one.
pub fn render(checks: &[Check]) -> Vec<String> {
    let mut lines = Vec::new();
    for c in checks {
        lines.push(format!("{} {}", c.level.mark(), c.summary));
        if let Some(hint) = &c.hint {
            lines.push(format!("    {hint}"));
        }
    }
    lines
}

#[cfg(test)]
mod canvas_tests {
    use super::{Level, canvas_line};
    use crate::export::spec::CanvasSource;

    #[test]
    fn the_default_canvas_line_names_its_size_and_source() {
        let check = canvas_line([2560.0, 1440.0], CanvasSource::RecordedDisplay);
        assert_eq!(check.id, "default_canvas");
        assert_eq!(check.level, Level::Ok);
        assert_eq!(
            check.summary,
            "Default canvas: 2560x1440 (recorded display)"
        );
        assert_eq!(check.hint, None);
    }

    #[test]
    fn a_fallback_size_warns_and_says_how_to_get_a_real_one() {
        let check = canvas_line([1200.0, 800.0], CanvasSource::Fallback);
        assert_eq!(check.level, Level::Warn);
        assert_eq!(check.summary, "Default canvas: 1200x800 (fallback)");
        assert!(check.hint.expect("a hint").contains("CRTALO_CANVAS_SIZE"));
    }
}

#[cfg(test)]
mod names_tests {
    use super::names_crtalo;
    use serde_json::json;

    #[test]
    fn finds_the_server_in_either_opencode_layout() {
        assert!(names_crtalo(
            &json!({"mcp": {"servers": {"crtalo-headless": {"type": "remote"}}}})
        ));
        assert!(names_crtalo(
            &json!({"mcp": {"crtalo-headless": {"type": "remote"}}})
        ));
        assert!(!names_crtalo(&json!({"mcp": {"servers": {"slack": {}}}})));
        assert!(!names_crtalo(&json!({"theme": "x"})));
    }
}

#[cfg(test)]
mod tests {
    use super::super::exec::{Exec, Output};
    use super::*;
    use crate::paths::{PathEnv, Platform};
    use std::path::Path;

    /// An Exec that never finds anything, so the checks see a machine with nothing installed.
    struct Nothing;

    impl Exec for Nothing {
        fn run(
            &self,
            _program: &str,
            _args: &[String],
            _cwd: Option<&Path>,
            _env: &[(String, String)],
            _on_stderr_line: &mut dyn FnMut(&str),
        ) -> Result<Output, String> {
            Ok(Output::default())
        }
    }

    #[test]
    fn the_json_report_is_one_object_with_a_checks_list_of_id_status_summary_and_hint() {
        let root = std::env::temp_dir().join(format!("crtalo-doctor-test-{}", std::process::id()));
        let env = PathEnv {
            crtalo_home: Some(root.join("home")),
            xdg_runtime_dir: Some(root.join("run")),
            ..PathEnv::default()
        };
        let dirs = paths::resolve(&env, Platform::Linux).expect("resolve");
        let checks = checks_with(&dirs, &Nothing, &NoAgents);
        let value = to_json(&checks);
        let list = value["checks"].as_array().expect("checks array");
        assert_eq!(
            value.as_object().map(|o| o.len()),
            Some(1),
            "one top-level key"
        );
        assert_eq!(list[0]["id"], json!("build"));
        for check in list {
            let object = check.as_object().expect("check object");
            let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
            keys.sort_unstable();
            assert_eq!(keys, vec!["hint", "id", "status", "summary"]);
            assert!(matches!(
                check["status"].as_str(),
                Some("ok" | "warn" | "fail")
            ));
        }
        let manifest = list
            .iter()
            .find(|c| c["id"] == json!("manifest"))
            .expect("manifest check");
        assert_eq!(
            manifest["status"],
            json!("warn"),
            "nothing is installed here"
        );
        assert!(manifest["hint"].is_string());
        let _ = std::fs::remove_dir_all(root);
    }

    /// Pretends no agent is installed, so no agent is asked anything.
    struct NoAgents;

    impl AgentProbe for NoAgents {
        fn on_path(&self, _agent: Agent) -> bool {
            false
        }
        fn mcp_list(&self, _agent: Agent) -> Result<String, String> {
            Err("not asked".into())
        }
    }

    /// Pretends some agents are on PATH, and gives each a fixed MCP list (or an error).
    struct Agents(Vec<(Agent, Result<String, String>)>);

    impl AgentProbe for Agents {
        fn on_path(&self, agent: Agent) -> bool {
            self.0.iter().any(|(a, _)| *a == agent)
        }
        fn mcp_list(&self, agent: Agent) -> Result<String, String> {
            self.0
                .iter()
                .find(|(a, _)| *a == agent)
                .map(|(_, listing)| listing.clone())
                .unwrap_or_else(|| Err("not on PATH".into()))
        }
    }

    #[test]
    fn each_agent_on_the_path_says_whether_the_bridge_is_registered() {
        let probe = Agents(vec![
            (
                Agent::Claude,
                Ok("crtalo-headless: /home/t/.local/bin/crtalo mcp - Connected".into()),
            ),
            (Agent::Codex, Ok("no servers configured".into())),
            (Agent::Gemini, Err("mcp list is not supported".into())),
        ]);
        let checks = agent_checks(&probe);
        let line = |id: &str| checks.iter().find(|c| c.id == id).cloned();

        let claude = line("agent_claude").expect("claude line");
        assert_eq!(claude.level, Level::Ok);
        assert!(claude.summary.contains("Claude Code"));

        let codex = line("agent_codex").expect("codex line");
        assert_eq!(codex.level, Level::Warn);
        assert_eq!(
            codex.hint.as_deref(),
            Some("Connect it: crtalo connect --agent codex, or Settings > Agent connections.")
        );

        // An agent whose list fails is skipped, and an agent that is not on PATH never appears.
        assert!(line("agent_gemini").is_none());
        assert!(line("agent_opencode").is_none());
        assert!(line("agent_agy").is_none());
        assert_eq!(checks.len(), 2);
    }

    #[test]
    fn no_agent_on_the_path_adds_no_agent_lines() {
        assert!(agent_checks(&NoAgents).is_empty());
    }

    /// Dirs in a scratch home, so no real agent folder or PATH entry is read.
    fn scratch_dirs(name: &str) -> (std::path::PathBuf, Dirs) {
        let root =
            std::env::temp_dir().join(format!("crtalo-doctor-skill-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let env = PathEnv {
            crtalo_home: Some(root.join("home")),
            xdg_runtime_dir: Some(root.join("run")),
            home: Some(root.join("user")),
            ..PathEnv::default()
        };
        let dirs = paths::resolve(&env, Platform::Linux).expect("resolve");
        (root, dirs)
    }

    #[test]
    fn with_no_agent_present_one_line_says_no_skill_is_needed() {
        let (root, dirs) = scratch_dirs("none");
        let checks = checks_with(&dirs, &Nothing, &NoAgents);
        let skill: Vec<&Check> = checks
            .iter()
            .filter(|c| c.id.starts_with("skill"))
            .collect();
        assert_eq!(skill.len(), 1);
        assert_eq!(skill[0].level, Level::Ok);
        assert!(skill[0].summary.contains("No coding agent"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn each_present_agent_reports_linked_stale_missing_or_shadowed() {
        let (root, dirs) = scratch_dirs("lines");
        std::fs::create_dir_all(dirs.agent_home.join(".claude")).unwrap();
        let shared = crate::install::integrate::install_skill(&dirs).unwrap();
        let claude_line = |dirs: &Dirs| {
            checks_with(dirs, &Nothing, &NoAgents)
                .into_iter()
                .find(|c| c.id == "skill_claude")
                .expect("a line for the present Claude Code")
        };
        // Codex is not present, so it gets no line at all.
        assert!(
            checks_with(&dirs, &Nothing, &NoAgents)
                .iter()
                .all(|c| c.id != "skill_codex")
        );

        let missing = claude_line(&dirs);
        assert_eq!(missing.level, Level::Warn);
        assert!(
            missing.summary.contains("not installed"),
            "{}",
            missing.summary
        );

        let (_, warnings) =
            crate::install::integrate::link_skills(&dirs, &|a| a == Agent::Claude, false);
        assert!(warnings.is_empty());
        let linked = claude_line(&dirs);
        assert_eq!(linked.level, Level::Ok);
        assert!(
            linked.summary.contains("linked to this build"),
            "{}",
            linked.summary
        );

        std::fs::write(shared.join("VERSION"), "0.0.1").unwrap();
        let stale = claude_line(&dirs);
        assert_eq!(stale.level, Level::Warn);
        assert!(stale.summary.contains("0.0.1"), "{}", stale.summary);
        std::fs::write(shared.join("VERSION"), version::long()).unwrap();

        let path = Agent::Claude.skill_path(&dirs);
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join("SKILL.md"), "mine").unwrap();
        let shadowed = claude_line(&dirs);
        assert_eq!(shadowed.level, Level::Warn);
        assert!(
            shadowed.summary.contains("your own folder"),
            "{}",
            shadowed.summary
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_text_report_puts_a_mark_on_each_line_and_the_hint_under_it() {
        let checks = vec![
            Check {
                id: "a",
                level: Level::Ok,
                summary: "fine".to_string(),
                hint: None,
            },
            Check {
                id: "b",
                level: Level::Warn,
                summary: "odd".to_string(),
                hint: Some("do this".to_string()),
            },
        ];
        assert_eq!(render(&checks), vec!["✓ fine", "! odd", "    do this"]);
    }
}
