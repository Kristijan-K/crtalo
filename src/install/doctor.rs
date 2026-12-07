//! `opendraw doctor`: one line per check, each with a hint when something needs doing. Every check is read-only:
//! it never sends the service token, never changes a file and never starts or stops the service.

use super::exec::{Exec, ServiceCommands};
use super::manifest::{self, Channel, Manifest};
use crate::migrate;
use crate::paths::{self, Dirs};
use crate::service_manager::{self, Status as ServiceStatus};
use crate::setup_assistant;
use crate::version;
use serde_json::{Value, json};
use std::fs;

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

/// Runs `opendraw doctor [--json]`.
pub fn run(args: &[String]) -> Result<(), String> {
    let mut json_out = false;
    for arg in args {
        match arg.as_str() {
            "--json" => json_out = true,
            other => {
                return Err(format!(
                    "Unknown option {other}. Usage: opendraw doctor [--json]"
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

/// Every check, in the order the report shows them. Programs run only through `exec`.
pub fn checks(dirs: &Dirs, exec: &dyn Exec) -> Vec<Check> {
    let mut out = vec![check(
        "build",
        Level::Ok,
        format!("OpenDraw {}", version::long()),
        None,
    )];
    manifest_checks(dirs, exec, &mut out);
    out.push(data_check(dirs));
    out.push(service_check(dirs, exec));
    out.push(service_version_check(dirs));
    out.push(skill_check(dirs));
    out.push(opencode_check(dirs));
    out.extend(disk_checks(dirs));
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
                "Not installed with opendraw install, so there are no updates",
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
                Some("Run opendraw update, or bin/install again from the build you want."),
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
            Some("Nothing to do: the upgrade runs by itself when OpenDraw next starts."),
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
            Some("Start it with opendraw service start."),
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
            Some("Restart the service: opendraw service restart."),
        ),
        None => check(
            "service_version",
            Level::Ok,
            "The service has not recorded a version (it is not running)",
            None,
        ),
    }
}

fn skill_check(dirs: &Dirs) -> Check {
    let skill = dirs.opencode_config.join("skills").join("opendraw");
    if !dirs.opencode_config.is_dir() {
        return check(
            "skill",
            Level::Ok,
            "OpenCode is not set up on this machine, so no skill is needed",
            None,
        );
    }
    match fs::read_to_string(skill.join("VERSION")) {
        Ok(found) if found.trim() == version::long() => check(
            "skill",
            Level::Ok,
            format!("The OpenCode skill matches {}", version::long()),
            None,
        ),
        Ok(found) => check(
            "skill",
            Level::Warn,
            format!(
                "The OpenCode skill is {}, but this build is {}",
                found.trim(),
                version::long()
            ),
            Some("Run opendraw install (or opendraw update) to rewrite it."),
        ),
        Err(_) => check(
            "skill",
            Level::Warn,
            "The OpenCode skill is not installed",
            Some("Run opendraw install to add it."),
        ),
    }
}

/// Whether an OpenCode config names an OpenDraw MCP server, in either layout: servers listed under
/// `mcp.servers` (OpenCode 2, which the setup assistant writes) or directly under `mcp` (OpenCode 1).
fn names_opendraw(config: &serde_json::Value) -> bool {
    let has = |servers: Option<&serde_json::Map<String, serde_json::Value>>| {
        servers.is_some_and(|servers| servers.keys().any(|name| name.contains("opendraw")))
    };
    has(config["mcp"]["servers"].as_object()) || has(config["mcp"].as_object())
}

/// Whether the OpenCode config names an OpenDraw MCP server. Only the names are read; no token is read or sent.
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
            "OpenCode has no config that names OpenDraw",
            Some("Connect OpenCode from OpenDraw: Settings, OpenCode connection."),
        );
    };
    let text = fs::read_to_string(file).unwrap_or_default();
    match setup_assistant::parse_jsonc(&text) {
        Ok(parsed) => {
            let named = names_opendraw(&parsed.value);
            if named {
                check(
                    "opencode",
                    Level::Ok,
                    "OpenCode's config names the OpenDraw MCP server",
                    None,
                )
            } else {
                check(
                    "opencode",
                    Level::Warn,
                    format!("{} does not name the OpenDraw MCP server", file.display()),
                    Some("Connect OpenCode from OpenDraw: Settings, OpenCode connection."),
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
mod names_tests {
    use super::names_opendraw;
    use serde_json::json;

    #[test]
    fn finds_the_server_in_either_opencode_layout() {
        assert!(names_opendraw(
            &json!({"mcp": {"servers": {"opendraw-headless": {"type": "remote"}}}})
        ));
        assert!(names_opendraw(
            &json!({"mcp": {"opendraw-headless": {"type": "remote"}}})
        ));
        assert!(!names_opendraw(&json!({"mcp": {"servers": {"slack": {}}}})));
        assert!(!names_opendraw(&json!({"theme": "x"})));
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
        let root =
            std::env::temp_dir().join(format!("opendraw-doctor-test-{}", std::process::id()));
        let env = PathEnv {
            opendraw_home: Some(root.join("home")),
            xdg_runtime_dir: Some(root.join("run")),
            ..PathEnv::default()
        };
        let dirs = paths::resolve(&env, Platform::Linux).expect("resolve");
        let checks = checks(&dirs, &Nothing);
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
