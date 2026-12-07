//! `opendraw rollback`: puts back the build the updater kept. It restores a settings snapshot only when the data
//! is newer than the older build understands, asks that build to rewrite the skill and launcher entry, and
//! restarts the service. Drawings are never migrated in bulk, so they need no restore.

use super::exec::{self, Exec, ServiceCommands};
use super::manifest::{self, Manifest};
use super::report::{Reporter, ask_yes_no};
use super::swap;
use super::update::acquire_lock;
use crate::migrate;
use crate::paths::{self, Dirs};
use crate::service_manager::{self, Restart};
use serde_json::json;
use std::path::{Path, PathBuf};

const NOTHING_KEPT: &str = "There is nothing to roll back to: no earlier build is kept. OpenDraw keeps the build from before each install.";

/// What a rollback put back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rolled {
    pub version: String,
    /// The settings snapshot that was restored, when the data had to go back.
    pub snapshot: Option<PathBuf>,
    /// True when the old build could not run `install`, so only the program was put back.
    pub fallback: bool,
}

/// Runs `opendraw rollback [--yes] [--json]`.
pub fn run(args: &[String]) -> Result<(), String> {
    let (yes, json) = parse_args(args)?;
    let dirs = paths::current();
    let _lock = acquire_lock(&dirs)?;
    let manifest = manifest::load(&dirs)?.ok_or_else(|| {
        "OpenDraw was not installed with `opendraw install`, so there is nothing to roll back."
            .to_string()
    })?;
    let previous = manifest
        .previous
        .first()
        .cloned()
        .ok_or_else(|| NOTHING_KEPT.to_string())?;
    let terminal = std::io::IsTerminal::is_terminal(&std::io::stdin())
        && std::io::IsTerminal::is_terminal(&std::io::stdout());
    if !yes {
        if json || !terminal {
            return Err("This needs --yes: there is no terminal to ask in.".to_string());
        }
        if !ask_yes_no(&format!("Roll back to OpenDraw {}?", previous.version)) {
            return Err("Cancelled. Nothing was changed.".to_string());
        }
    }
    let mut out = std::io::stdout();
    let mut reporter =
        Reporter::new(json, &mut out, Some(dirs.state.join("update.log"))).streaming();
    let ctx = migrate::Ctx {
        config: dirs.config.clone(),
        data: dirs.data.clone(),
    };
    let exec = exec::SystemExec;
    match roll_back(&dirs, &exec, &ctx, &manifest, &mut reporter) {
        Ok(rolled) => {
            let text = format!(
                "Rolled back to OpenDraw {}.\nOpenCode chats: run /reload.",
                rolled.version
            );
            reporter.result(
                &json!({"phase": "done", "installed": rolled.version, "reload_chats": true, "restart_windows": true}),
                &text,
            );
            Ok(())
        }
        Err(message) => {
            if json {
                reporter.result(
                    &json!({"phase": "error", "message": message, "rolled_back": false}),
                    &message,
                );
            }
            Err(message)
        }
    }
}

/// Reads `--yes` and `--json`. Any other argument is an error.
fn parse_args(args: &[String]) -> Result<(bool, bool), String> {
    let mut yes = false;
    let mut json = false;
    for arg in args {
        match arg.as_str() {
            "--yes" => yes = true,
            "--json" => json = true,
            other => {
                return Err(format!(
                    "Unknown option {other}. Usage: opendraw rollback [--yes] [--json]"
                ));
            }
        }
    }
    Ok((yes, json))
}

/// Puts the kept build back. The caller holds the update lock. Fails before changing anything when no kept
/// build is on disk.
pub fn roll_back(
    dirs: &Dirs,
    exec: &dyn Exec,
    ctx: &migrate::Ctx,
    manifest: &Manifest,
    reporter: &mut Reporter,
) -> Result<Rolled, String> {
    let previous = manifest
        .previous
        .first()
        .ok_or_else(|| NOTHING_KEPT.to_string())?;
    if !previous.path.is_file() {
        return Err(format!(
            "There is nothing to roll back to: the kept build {} is missing from {}.",
            previous.version,
            previous.path.display()
        ));
    }
    let known = known_data_version(exec, &previous.path);
    let found = data_version(ctx);
    let mut snapshot = None;
    if found > known {
        let chosen = pick_snapshot(&migrate::snapshots(&ctx.data), known).ok_or_else(|| {
            format!(
                "Your settings are at data version {found}, which OpenDraw {} does not understand, and no snapshot from before that upgrade was found. Nothing was rolled back.",
                previous.version
            )
        })?;
        migrate::restore(&chosen, ctx)?;
        reporter.phase(
            "migrate",
            &format!("Restored the settings snapshot {}.", chosen.display()),
        );
        snapshot = Some(chosen);
    }

    reporter.phase(
        "switch",
        &format!("Putting back OpenDraw {}...", previous.version),
    );
    let installer = installer_program(&previous.path);
    let mut args = vec![
        "install".to_string(),
        "--channel".to_string(),
        manifest.channel.as_str().to_string(),
    ];
    if let Some(source) = &manifest.source {
        let checkout = source
            .checkout
            .clone()
            .unwrap_or_else(|| source.build_dir.clone());
        args.push("--from-checkout".to_string());
        args.push(checkout.to_string_lossy().into_owned());
    }
    let install = exec.run(&installer.to_string_lossy(), &args, None, &[], &mut |_| {})?;
    let mut fallback = false;
    if !install.success {
        reporter.warn(&format!(
            "The old build could not run \"install\" ({}), so only the program was put back. The OpenCode skill and the launcher entry were not rewritten.",
            exec::failure_text(&install)
        ));
        put_back_program(dirs, &previous.path)?;
        let mut record = manifest.clone();
        record.version = previous.version.clone();
        record.commit = previous.commit.clone();
        record.previous = super::versions::list(dirs);
        manifest::save(dirs, &record)?;
        fallback = true;
    }

    reporter.phase("service", "Restarting the service...");
    match service_manager::restart_if_installed_using(dirs, &ServiceCommands(exec)) {
        Ok(Restart::Restarted) | Ok(Restart::NotInstalled) => {}
        Ok(Restart::Skipped(reason)) => {
            reporter.warn(&format!("The service was not restarted: {reason}"))
        }
        Err(error) => reporter.warn(&format!(
            "The service could not be restarted: {error}. Run opendraw service restart."
        )),
    }
    Ok(Rolled {
        version: previous.version.clone(),
        snapshot,
        fallback,
    })
}

/// The newest snapshot whose name says it was taken before an upgrade from `known`, such as `...-d1-to-d2`.
/// `snapshots` is newest first, so the first match is the newest.
pub fn pick_snapshot(snapshots: &[PathBuf], known: u32) -> Option<PathBuf> {
    let marker = format!("-d{known}-to-d");
    snapshots
        .iter()
        .find(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().contains(&marker))
        })
        .cloned()
}

/// The data version the files on disk are at, read the same way the migrations read it.
fn data_version(ctx: &migrate::Ctx) -> u32 {
    match migrate::state(ctx) {
        migrate::State::Current => migrate::DATA_VERSION,
        migrate::State::Behind { from, .. } => from,
        migrate::State::Ahead { found, .. } => found,
    }
}

/// The data version an older build understands, asked from that build. Assumes 1 when it cannot say.
pub fn known_data_version(exec: &dyn Exec, build: &Path) -> u32 {
    let args = [
        "migrate".to_string(),
        "--status".to_string(),
        "--json".to_string(),
    ];
    exec.run(&build.to_string_lossy(), &args, None, &[], &mut |_| {})
        .ok()
        .filter(|out| out.success)
        .and_then(|out| serde_json::from_str::<serde_json::Value>(out.stdout.trim()).ok())
        .and_then(|value| value["known"].as_u64())
        .and_then(|known| u32::try_from(known).ok())
        .unwrap_or(1)
}

/// The program that runs `install` for a kept build. On Windows the console command beside it is preferred when present.
fn installer_program(build: &Path) -> PathBuf {
    if cfg!(windows) {
        let cli = build.with_file_name("opendraw-cli.exe");
        if cli.is_file() {
            return cli;
        }
    }
    build.to_path_buf()
}

/// Swaps the launcher for a kept build by a rename, without the old build's help.
fn put_back_program(dirs: &Dirs, build: &Path) -> Result<(), String> {
    let staging = swap::staging_path(&dirs.launcher);
    swap::copy_executable(build, &staging)?;
    swap::replace_file(&staging, &dirs.launcher).inspect_err(|_| {
        let _ = std::fs::remove_file(&staging);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pick_snapshot_takes_the_newest_one_taken_before_an_upgrade_from_the_known_version() {
        let snapshots = vec![
            PathBuf::from("/d/backups/20261207-120000-d2-to-d3"),
            PathBuf::from("/d/backups/20261206-120000-d1-to-d2"),
            PathBuf::from("/d/backups/20261205-120000-d1-to-d2-2"),
        ];
        assert_eq!(
            pick_snapshot(&snapshots, 1),
            Some(PathBuf::from("/d/backups/20261206-120000-d1-to-d2"))
        );
        assert_eq!(
            pick_snapshot(&snapshots, 2),
            Some(PathBuf::from("/d/backups/20261207-120000-d2-to-d3"))
        );
    }

    #[test]
    fn pick_snapshot_does_not_confuse_version_eleven_with_version_one() {
        let snapshots = vec![PathBuf::from("/d/backups/20261207-120000-d11-to-d12")];
        assert_eq!(pick_snapshot(&snapshots, 1), None);
        assert!(pick_snapshot(&snapshots, 11).is_some());
    }

    #[test]
    fn pick_snapshot_is_none_when_nothing_matches() {
        assert_eq!(pick_snapshot(&[], 1), None);
    }

    #[test]
    fn parse_args_accepts_only_the_two_flags() {
        assert_eq!(
            parse_args(&["--yes".to_string(), "--json".to_string()]),
            Ok((true, true))
        );
        assert!(parse_args(&["--force".to_string()]).is_err());
    }
}
