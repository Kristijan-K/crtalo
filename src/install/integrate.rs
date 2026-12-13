//! The files Crtalo writes into the desktop: the launcher entry and icons on Linux, the Start-menu
//! shortcut on Windows, and the Crtalo skill for every coding agent on the machine. The skill is one
//! shared copy under the data folder, and each present agent's skills folder links to it (Windows
//! copies it). A file Crtalo wrote is replaced on every install. A file a person wrote is left alone.

use super::swap::{replace_dir, write_atomic, write_synced};
use crate::agents::{self, Agent, SKILL_NAME};
use crate::canvas_api::skill;
use crate::paths::Dirs;
use crate::version;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The phrase that marks a file as written by Crtalo.
pub const MANAGED_MARKER: &str = "Managed by Crtalo";

/// The line that marks a desktop entry as managed. Deleting it hands the file over to the person.
const MANAGED_KEY: &str = "X-Crtalo-Managed=true";

const ICON_SVG: &[u8] = include_bytes!("../../assets/icon/crtalo.svg");
const ICON_PNG_256: &[u8] = include_bytes!("../../assets/icon/crtalo-256.png");
/// The macOS icon, used when the bundle is assembled.
pub const ICON_ICNS: &[u8] = include_bytes!("../../assets/icon/crtalo.icns");

/// What integration wrote, skipped and noticed, for the summary.
#[derive(Debug, Default, PartialEq)]
pub struct IntegrationReport {
    pub written: Vec<PathBuf>,
    /// Desktop entries that a person wrote, which were left as they are.
    pub skipped_customised: Vec<PathBuf>,
    pub warnings: Vec<String>,
    /// Things that were not done on purpose.
    pub notes: Vec<String>,
    /// What happened to the skill in each agent's skills folder, in table order.
    pub skills: Vec<SkillLink>,
}

/// What linking the skill did in one agent's skills folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkillOutcome {
    /// A new link (or, where links are not used, a new copy) of the shared skill was made.
    Linked,
    /// The folder already links to the shared skill.
    AlreadyLinked,
    /// An older Crtalo copy of the skill was replaced by a link.
    Replaced,
    /// The person's own folder or link is in the way, so it was left alone.
    Shadowed,
    /// The agent is not set up on this machine.
    Skipped,
    /// The shared skill was copied in, because this platform does not link.
    Copied,
}

/// One agent's skills folder and what was done to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillLink {
    pub agent: Agent,
    pub path: PathBuf,
    pub outcome: SkillOutcome,
}

impl SkillLink {
    /// The one line the installer prints for this agent.
    pub fn line(&self) -> String {
        let name = self.agent.name();
        let path = self.path.display();
        match self.outcome {
            SkillOutcome::Linked => format!("Skill for {name}: linked at {path}"),
            SkillOutcome::AlreadyLinked => format!("Skill for {name}: already linked at {path}"),
            SkillOutcome::Replaced => {
                format!("Skill for {name}: replaced an older copy at {path} with a link")
            }
            SkillOutcome::Shadowed => format!(
                "Skill for {name}: left {path} alone, it is your own. Delete it to let Crtalo link the skill."
            ),
            SkillOutcome::Skipped => {
                format!("Skill for {name}: skipped, {name} is not set up on this machine")
            }
            SkillOutcome::Copied => format!("Skill for {name}: copied to {path}"),
        }
    }
}

/// Writes the launcher entry, icons and skill. `live` is false for a scratch `CRTALO_HOME`: then no
/// desktop or Windows shell is touched, no cache-refresh command runs, and the real PATH is not
/// searched for agents (an agent counts as present only when its config folder is in the scratch home).
pub fn integrate(dirs: &Dirs, live: bool) -> IntegrationReport {
    let mut report = IntegrationReport::default();
    if cfg!(target_os = "linux") {
        linux_launcher_entry(dirs, live, &mut report);
    }
    if cfg!(windows) {
        windows_shortcut(dirs, live, &mut report);
    }
    match install_skill(dirs) {
        Ok(path) => {
            report.written.push(path);
            let on_path = |agent: Agent| live && agent.on_path();
            let present = |agent: Agent| agent.is_present(dirs, on_path(agent));
            let (skills, warnings) = link_skills(dirs, &present, !cfg!(unix));
            report.skills = skills;
            report.warnings.extend(warnings);
        }
        Err(e) => report.warnings.push(e),
    }
    report
}

fn linux_launcher_entry(dirs: &Dirs, live: bool, report: &mut IntegrationReport) {
    let desktop = dirs.applications.join("crtalo.desktop");
    let write_entry = match fs::read_to_string(&desktop) {
        Ok(text) if is_managed(&text) || is_legacy_entry(&text, &dirs.launcher) => true,
        Ok(_) => {
            report.skipped_customised.push(desktop.clone());
            false
        }
        Err(e) if e.kind() == ErrorKind::NotFound => true,
        Err(e) => {
            report
                .warnings
                .push(format!("Could not read {}: {e}", desktop.display()));
            false
        }
    };
    if write_entry {
        match write_atomic(&desktop, desktop_entry(&dirs.launcher).as_bytes()) {
            Ok(()) => report.written.push(desktop.clone()),
            Err(e) => report.warnings.push(e),
        }
    }

    let icons = [
        (dirs.icons.join("scalable/apps/crtalo.svg"), ICON_SVG),
        (dirs.icons.join("256x256/apps/crtalo.png"), ICON_PNG_256),
    ];
    for (path, bytes) in icons {
        match write_atomic(&path, bytes) {
            Ok(()) => report.written.push(path),
            Err(e) => report.warnings.push(e),
        }
    }

    if live {
        let applications = dirs.applications.to_string_lossy().into_owned();
        let icons = dirs.icons.to_string_lossy().into_owned();
        // Each refresh is best effort: a missing tool only means the menu catches up at the next login.
        run_quietly("update-desktop-database", &[applications.as_str()]);
        run_quietly("gtk-update-icon-cache", &["-f", "-t", icons.as_str()]);
        run_quietly("omarchy", &["menu", "refresh"]);
    }
}

fn windows_shortcut(dirs: &Dirs, live: bool, report: &mut IntegrationReport) {
    let shortcut = dirs.applications.join("Crtalo.lnk");
    if !live {
        report
            .notes
            .push("The Start-menu shortcut was not written (CRTALO_HOME is set).".to_string());
        return;
    }
    if let Err(e) = fs::create_dir_all(&dirs.applications) {
        report.warnings.push(format!(
            "Could not create {}: {e}",
            dirs.applications.display()
        ));
        return;
    }
    let mut shortcut_cmd = Command::new("powershell");
    shortcut_cmd
        .args(["-NoProfile", "-NonInteractive", "-Command"])
        .arg(shortcut_script(&shortcut, &dirs.launcher));
    crate::process::hide_console(&mut shortcut_cmd);
    let status = shortcut_cmd.status();
    match status {
        Ok(status) if status.success() => report.written.push(shortcut),
        Ok(status) => report.warnings.push(format!(
            "PowerShell could not write the Start-menu shortcut ({status})."
        )),
        Err(e) => report
            .warnings
            .push(format!("Could not start PowerShell for the shortcut: {e}")),
    }
}

/// The PowerShell command that writes the Start-menu shortcut. Single quotes are doubled, as PowerShell requires.
pub fn shortcut_script(shortcut: &Path, launcher: &Path) -> String {
    let quote = |text: String| format!("'{}'", text.replace('\'', "''"));
    let target = launcher.to_string_lossy().into_owned();
    format!(
        "$ErrorActionPreference = 'Stop'; \
         $s = (New-Object -ComObject WScript.Shell).CreateShortcut({link}); \
         $s.TargetPath = {target}; \
         $s.IconLocation = {icon}; \
         $s.Description = 'Crtalo'; \
         $s.Save()",
        link = quote(shortcut.to_string_lossy().into_owned()),
        target = quote(target.clone()),
        icon = quote(format!("{target},0")),
    )
}

/// The Linux desktop entry for the launcher. The first line says who manages it, and the
/// `X-Crtalo-Managed` line is the switch that hands the file over to the person.
pub fn desktop_entry(launcher: &Path) -> String {
    let exec = desktop_exec(launcher);
    format!(
        "# {MANAGED_MARKER}. Delete the X-Crtalo-Managed line to keep your own edits.\n\
[Desktop Entry]\n\
Type=Application\n\
Version=1.0\n\
Name=Crtalo\n\
GenericName=Diagram Editor\n\
Comment=Local-first diagram and wireframe canvas\n\
Exec={exec} --file %F\n\
Icon=crtalo\n\
StartupWMClass=crtalo\n\
Categories=Graphics;2DGraphics;\n\
Keywords=diagram;wireframe;canvas;draw;shapes;whiteboard;\n\
Terminal=false\n\
StartupNotify=true\n\
Actions=NewWindow;\n\
{MANAGED_KEY}\n\
\n\
[Desktop Action NewWindow]\n\
Name=New Window\n\
Exec={exec}\n"
    )
}

/// The launcher path as a quoted desktop `Exec` argument. Characters the spec reserves inside quotes are escaped,
/// and `%` is doubled so the desktop does not read it as a field code.
fn desktop_exec(launcher: &Path) -> String {
    let escaped = launcher
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('`', "\\`")
        .replace('$', "\\$")
        .replace('%', "%%");
    format!("\"{escaped}\"")
}

/// Whether a desktop entry carries the managed switch.
fn is_managed(text: &str) -> bool {
    text.lines().any(|line| line.trim() == MANAGED_KEY)
}

/// Whether a desktop entry is the one the old `bin/install` script wrote: same name, icon and launcher.
fn is_legacy_entry(text: &str, launcher: &Path) -> bool {
    let exec = format!("Exec={} --file %F", launcher.display());
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    lines.contains(&exec.as_str())
        && lines.contains(&"Name=Crtalo")
        && lines.contains(&"Icon=crtalo")
}

/// Writes the one shared copy of the Crtalo skill, from the files compiled into this build, to
/// `agents::canonical_skill_dir`. It replaces only that folder, so no agent's folder is touched.
pub fn install_skill(dirs: &Dirs) -> Result<PathBuf, String> {
    let target = agents::canonical_skill_dir(dirs);
    let staging = target.with_file_name(format!("{SKILL_NAME}.new"));
    if fs::symlink_metadata(&staging).is_ok() {
        fs::remove_dir_all(&staging)
            .map_err(|e| format!("Could not clear {}: {e}", staging.display()))?;
    }
    for file in skill::FILES {
        write_synced(&staging.join(file.path), file.text.as_bytes())?;
    }
    write_synced(&staging.join("VERSION"), version::long().as_bytes())?;
    replace_dir(&staging, &target)?;
    Ok(target)
}

/// Puts the shared skill into every agent's skills folder. Each entry of `agents::skill_targets` whose
/// agent `is_present` gets a link to the shared copy (a copy of it when `copy` is set). An absent agent
/// is reported as skipped. Returns one entry per target and any errors as warnings.
pub fn link_skills(
    dirs: &Dirs,
    is_present: &dyn Fn(Agent) -> bool,
    copy: bool,
) -> (Vec<SkillLink>, Vec<String>) {
    let canonical = agents::canonical_skill_dir(dirs);
    let mut links = Vec::new();
    let mut warnings = Vec::new();
    for (agent, path) in agents::skill_targets(dirs) {
        if !is_present(agent) {
            links.push(SkillLink {
                agent,
                path,
                outcome: SkillOutcome::Skipped,
            });
            continue;
        }
        match link_one(&canonical, &path, copy) {
            Ok(outcome) => links.push(SkillLink {
                agent,
                path,
                outcome,
            }),
            Err(e) => warnings.push(e),
        }
    }
    (links, warnings)
}

/// Makes `path` reach the shared copy, following the rules for what is already there: a link to the
/// shared copy stays; a dangling link to it is recreated; an older Crtalo copy (a folder with a
/// `VERSION` file) is replaced; anything else is the person's own and is left alone.
fn link_one(canonical: &Path, path: &Path, copy: bool) -> Result<SkillOutcome, String> {
    let fresh = if copy {
        SkillOutcome::Copied
    } else {
        SkillOutcome::Linked
    };
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            place(canonical, path, copy)?;
            return Ok(fresh);
        }
        Err(e) => return Err(format!("Could not look at {}: {e}", path.display())),
    };
    if meta.file_type().is_symlink() {
        if !points_at(path, canonical) {
            return Ok(SkillOutcome::Shadowed);
        }
        if path.exists() {
            return Ok(SkillOutcome::AlreadyLinked);
        }
        fs::remove_file(path).map_err(|e| format!("Could not replace {}: {e}", path.display()))?;
        place(canonical, path, copy)?;
        return Ok(fresh);
    }
    if meta.is_dir() && path.join("VERSION").is_file() {
        fs::remove_dir_all(path)
            .map_err(|e| format!("Could not replace {}: {e}", path.display()))?;
        place(canonical, path, copy)?;
        return Ok(if copy {
            SkillOutcome::Copied
        } else {
            SkillOutcome::Replaced
        });
    }
    Ok(SkillOutcome::Shadowed)
}

/// Whether the symlink `link` points at the shared copy. A relative target is read from the link's
/// folder, and a dangling link still counts when its target is the shared copy's path.
pub(crate) fn points_at(link: &Path, canonical: &Path) -> bool {
    let Ok(target) = fs::read_link(link) else {
        return false;
    };
    let target = if target.is_relative() {
        link.parent().unwrap_or(Path::new(".")).join(&target)
    } else {
        target
    };
    if target == canonical {
        return true;
    }
    matches!(
        (fs::canonicalize(&target), fs::canonicalize(canonical)),
        (Ok(a), Ok(b)) if a == b
    )
}

/// Creates `path` as a link to the shared copy, or as a copy of it, creating its parent folder first.
fn place(canonical: &Path, path: &Path, copy: bool) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Could not create {}: {e}", parent.display()))?;
    }
    if copy {
        copy_dir(canonical, path)
    } else {
        make_link(canonical, path)
    }
}

#[cfg(unix)]
fn make_link(canonical: &Path, path: &Path) -> Result<(), String> {
    std::os::unix::fs::symlink(canonical, path).map_err(|e| {
        format!(
            "Could not link {} to {}: {e}",
            path.display(),
            canonical.display()
        )
    })
}

/// Platforms without links (Windows) get a copy of the folder instead.
#[cfg(not(unix))]
fn make_link(canonical: &Path, path: &Path) -> Result<(), String> {
    copy_dir(canonical, path)
}

/// Copies the folder `from` to `to`, recursively.
fn copy_dir(from: &Path, to: &Path) -> Result<(), String> {
    fs::create_dir_all(to).map_err(|e| format!("Could not create {}: {e}", to.display()))?;
    let entries =
        fs::read_dir(from).map_err(|e| format!("Could not read {}: {e}", from.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("Could not read {}: {e}", from.display()))?;
        let target = to.join(entry.file_name());
        let kind = entry
            .file_type()
            .map_err(|e| format!("Could not read {}: {e}", entry.path().display()))?;
        if kind.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), &target)
                .map_err(|e| format!("Could not copy to {}: {e}", target.display()))?;
        }
    }
    Ok(())
}

/// Runs a helper program with its output discarded. Returns whether it ran and succeeded.
fn run_quietly(program: &str, args: &[&str]) -> bool {
    let mut quiet = Command::new(program);
    quiet
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    crate::process::hide_console(&mut quiet);
    quiet.status().is_ok_and(|status| status.success())
}
