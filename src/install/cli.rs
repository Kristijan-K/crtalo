//! The `crtalo install` command line: argument parsing, the two guards (debug builds and the installed
//! copy itself) and the summary the command prints.

use super::manifest::Channel;
use super::{InstallOptions, Outcome, install};
use crate::paths::{self, Dirs, PathEnv, Platform};
use crate::version;
use std::fs;
use std::path::{Path, PathBuf};

const USAGE: &str = "Usage: crtalo install [--from-checkout DIR] [--channel stable|edge|checkout] [--launcher PATH] [--skip-integration]";

/// Runs `crtalo install ...`. Returns `None` for any other command line, so `main` carries on.
pub fn run_cli(args: &[String]) -> Option<Result<(), String>> {
    match args.first().map(String::as_str) {
        Some("install") => Some(run_install(&args[1..])),
        Some("update") => Some(super::update::run(&args[1..])),
        Some("rollback") => Some(super::rollback::run(&args[1..])),
        Some("uninstall") => Some(super::uninstall::run(&args[1..])),
        Some("doctor") => Some(super::doctor::run(&args[1..])),
        _ => None,
    }
}

/// The options of `crtalo install`, as typed.
#[derive(Debug, Default, PartialEq)]
pub struct InstallArgs {
    pub from_checkout: Option<PathBuf>,
    pub channel: Option<Channel>,
    pub launcher: Option<PathBuf>,
    pub skip_integration: bool,
}

/// Reads the options after `install`. Accepts `--flag value` and `--flag=value`.
pub fn parse_install_args(args: &[String]) -> Result<InstallArgs, String> {
    let mut parsed = InstallArgs::default();
    let mut i = 0;
    while i < args.len() {
        let (flag, inline) = match args[i].split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => {
                (flag.to_string(), Some(value.to_string()))
            }
            _ => (args[i].clone(), None),
        };
        match flag.as_str() {
            "--from-checkout" => {
                let value = take_value(args, &mut i, inline, &flag)?;
                parsed.from_checkout = Some(PathBuf::from(value));
            }
            "--channel" => {
                let value = take_value(args, &mut i, inline, &flag)?;
                parsed.channel = Some(parse_channel(&value)?);
            }
            "--launcher" => {
                let value = take_value(args, &mut i, inline, &flag)?;
                parsed.launcher = Some(PathBuf::from(value));
            }
            "--skip-integration" => {
                if inline.is_some() {
                    return Err(format!("{flag} takes no value. {USAGE}"));
                }
                parsed.skip_integration = true;
            }
            _ => return Err(format!("Unknown option {flag}. {USAGE}")),
        }
        i += 1;
    }
    Ok(parsed)
}

/// The value of a flag: either the text after `=`, or the next argument. Moves `i` onto that argument.
pub fn take_value(
    args: &[String],
    i: &mut usize,
    inline: Option<String>,
    flag: &str,
) -> Result<String, String> {
    if let Some(value) = inline {
        return Ok(value);
    }
    *i += 1;
    args.get(*i)
        .cloned()
        .ok_or_else(|| format!("{flag} needs a value. {USAGE}"))
}

/// Reads a channel name: `stable`, `edge` or `checkout`.
pub fn parse_channel(text: &str) -> Result<Channel, String> {
    match text {
        "stable" => Ok(Channel::Stable),
        "edge" => Ok(Channel::Edge),
        "checkout" => Ok(Channel::Checkout),
        other => Err(format!(
            "Unknown channel {other}. Use stable, edge or checkout."
        )),
    }
}

/// Refuses a debug build unless a scratch `CRTALO_HOME` is set. A debug build is slow and not what
/// users should run, and installing it would replace the release build.
pub fn check_build_allowed(debug_build: bool, scratch_home: bool) -> Result<(), String> {
    if debug_build && !scratch_home {
        return Err("This is a debug build. Install a release build with bin/install.".to_string());
    }
    Ok(())
}

/// Whether the running program is the installed launcher itself. Installing over itself would fail on
/// Windows and does nothing useful anywhere else.
pub fn is_installed_copy(current: &Path, launcher: &Path) -> bool {
    if !launcher.exists() {
        return false;
    }
    let current = fs::canonicalize(current).unwrap_or_else(|_| current.to_path_buf());
    let launcher = fs::canonicalize(launcher).unwrap_or_else(|_| launcher.to_path_buf());
    if cfg!(windows) {
        current
            .to_string_lossy()
            .eq_ignore_ascii_case(&launcher.to_string_lossy())
    } else {
        current == launcher
    }
}

/// Whether a Windows `PATH` value lists `dir`. Entries are compared without case and without a trailing slash.
pub fn path_contains(path_var: &str, dir: &Path) -> bool {
    let wanted = normalise(&dir.to_string_lossy());
    path_var.split(';').any(|entry| normalise(entry) == wanted)
}

fn normalise(text: &str) -> String {
    text.trim()
        .trim_end_matches(['\\', '/'])
        .to_ascii_lowercase()
}

fn run_install(args: &[String]) -> Result<(), String> {
    let parsed = parse_install_args(args)?;
    let env = PathEnv::current();
    let scratch = env.crtalo_home.is_some();
    check_build_allowed(cfg!(debug_assertions), scratch)?;

    let mut dirs = paths::resolve(&env, Platform::current())?;
    if let Some(launcher) = parsed.launcher {
        dirs.launcher = std::path::absolute(&launcher)
            .map_err(|e| format!("Could not resolve {}: {e}", launcher.display()))?;
    }
    let current =
        std::env::current_exe().map_err(|e| format!("Could not find the running program: {e}"))?;
    if is_installed_copy(&current, &dirs.launcher) {
        return Err(
            "This is already the installed copy. Run `crtalo update`, or run bin/install in a checkout."
                .to_string(),
        );
    }

    let from_checkout = match parsed.from_checkout {
        Some(dir) => Some(
            std::path::absolute(&dir)
                .map_err(|e| format!("Could not open the checkout {}: {e}", dir.display()))?,
        ),
        None => None,
    };
    // On Windows the console shim is beside the program (crtalo-cli.exe in target/, crtalo.com in zips).
    let shim = if cfg!(windows) {
        current.parent().map(|dir| {
            let cli = dir.join("crtalo-cli.exe");
            if cli.is_file() {
                cli
            } else {
                dir.join("crtalo.com")
            }
        })
    } else {
        None
    };
    let opts = InstallOptions {
        source: current,
        shim,
        from_checkout,
        channel: parsed.channel,
        integration: !parsed.skip_integration,
        live: !scratch,
    };
    let outcome = install(&dirs, &opts)?;
    print_summary(&dirs, &outcome);
    Ok(())
}

/// Prints what the install did, in plain sentences, and the reminders about services and chats.
fn print_summary(dirs: &Dirs, outcome: &Outcome) {
    println!(
        "Installed Crtalo {} at {}.",
        version::long(),
        outcome.launcher.display()
    );
    match &outcome.kept {
        Some(build) => println!(
            "Kept the previous build {} ({}) at {} for rollback.",
            build.version,
            build.commit,
            build.path.display()
        ),
        None => println!("This is the first install, so there was no previous build to keep."),
    }
    println!(
        "Recorded channel: {}{}.",
        outcome.channel.as_str(),
        if outcome.dirty {
            " (the checkout had uncommitted changes)"
        } else {
            ""
        }
    );
    match &outcome.integration {
        Some(report) => {
            for path in &report.written {
                println!("Wrote {}", path.display());
            }
            for path in &report.skipped_customised {
                println!(
                    "Left {} alone: it is your own file, not managed by Crtalo. Delete it to let Crtalo manage it.",
                    path.display()
                );
            }
            for link in &report.skills {
                println!("{}", link.line());
            }
            for note in &report.notes {
                println!("{note}");
            }
            for warning in &report.warnings {
                println!("Warning: {warning}");
            }
        }
        None => println!("Skipped the launcher entry, icons and skill (--skip-integration)."),
    }
    if let Some(shim) = &outcome.shim {
        println!("Installed the terminal command as {}.", shim.display());
    }
    if let Some(web_assets) = &outcome.web_assets {
        println!("Installed the browser viewer at {}.", web_assets.display());
    }
    for warning in &outcome.warnings {
        println!("Warning: {warning}");
    }
    if let Some(bytes) = outcome.stale_previous_bytes {
        println!(
            "The folder {} ({} bytes) is left over from the old install script. Crtalo no longer uses it and you can delete it. Crtalo never deletes it for you.",
            dirs.data.join("previous").display(),
            bytes
        );
    }
    path_note(dirs);
    println!("If you use the background service, restart it: crtalo service restart");
    println!("OpenCode chats: run /reload if Crtalo's tools changed.");
}

/// On Windows, tells the person how to put the launcher folder on PATH when it is not there. PATH is not changed here.
fn path_note(dirs: &Dirs) {
    if !cfg!(windows) {
        return;
    }
    let Some(folder) = dirs.launcher.parent() else {
        return;
    };
    let path_var = std::env::var("PATH").unwrap_or_default();
    if !path_contains(&path_var, folder) {
        println!(
            "To type `crtalo` in a terminal, add {} to your user PATH (Settings, System, About, Advanced system settings, Environment Variables), then open a new terminal. Crtalo does not change PATH itself.",
            folder.display()
        );
    }
}
