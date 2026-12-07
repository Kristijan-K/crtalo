//! The files OpenDraw writes into the desktop: the launcher entry and icons on Linux, the Start-menu
//! shortcut on Windows, and the OpenCode skill on every system. A file OpenDraw wrote is replaced on
//! every install. A file a person wrote is left alone.

use super::swap::{replace_dir, write_atomic};
use crate::canvas_api::skill;
use crate::paths::Dirs;
use crate::version;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The phrase that marks a file as written by OpenDraw.
pub const MANAGED_MARKER: &str = "Managed by OpenDraw";

/// The line that marks a desktop entry as managed. Deleting it hands the file over to the person.
const MANAGED_KEY: &str = "X-OpenDraw-Managed=true";

const ICON_SVG: &[u8] = include_bytes!("../../assets/icon/opendraw.svg");
const ICON_PNG_256: &[u8] = include_bytes!("../../assets/icon/opendraw-256.png");
/// The macOS icon, used when the bundle is assembled.
pub const ICON_ICNS: &[u8] = include_bytes!("../../assets/icon/opendraw.icns");

/// What integration wrote, skipped and noticed, for the summary.
#[derive(Debug, Default, PartialEq)]
pub struct IntegrationReport {
    pub written: Vec<PathBuf>,
    /// Desktop entries that a person wrote, which were left as they are.
    pub skipped_customised: Vec<PathBuf>,
    pub warnings: Vec<String>,
    /// Things that were not done on purpose, such as the skill when OpenCode is not installed.
    pub notes: Vec<String>,
}

/// Writes the launcher entry, icons and skill. `live` is false for a scratch `OPENDRAW_HOME`: then no
/// desktop or Windows shell is touched and no cache-refresh command runs.
pub fn integrate(dirs: &Dirs, live: bool) -> IntegrationReport {
    let mut report = IntegrationReport::default();
    if cfg!(target_os = "linux") {
        linux_launcher_entry(dirs, live, &mut report);
    }
    if cfg!(windows) {
        windows_shortcut(dirs, live, &mut report);
    }
    if dirs.opencode_config.is_dir() {
        match install_skill(dirs) {
            Ok(path) => report.written.push(path),
            Err(e) => report.warnings.push(e),
        }
    } else {
        report.notes.push(format!(
            "OpenCode is not installed ({} is missing), so the OpenCode skill was not installed.",
            dirs.opencode_config.display()
        ));
    }
    report
}

fn linux_launcher_entry(dirs: &Dirs, live: bool, report: &mut IntegrationReport) {
    let desktop = dirs.applications.join("opendraw.desktop");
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
        (dirs.icons.join("scalable/apps/opendraw.svg"), ICON_SVG),
        (dirs.icons.join("256x256/apps/opendraw.png"), ICON_PNG_256),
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
    let shortcut = dirs.applications.join("OpenDraw.lnk");
    if !live {
        report
            .notes
            .push("The Start-menu shortcut was not written (OPENDRAW_HOME is set).".to_string());
        return;
    }
    if let Err(e) = fs::create_dir_all(&dirs.applications) {
        report.warnings.push(format!(
            "Could not create {}: {e}",
            dirs.applications.display()
        ));
        return;
    }
    let status = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command"])
        .arg(shortcut_script(&shortcut, &dirs.launcher))
        .status();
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
         $s.Description = 'OpenDraw'; \
         $s.Save()",
        link = quote(shortcut.to_string_lossy().into_owned()),
        target = quote(target.clone()),
        icon = quote(format!("{target},0")),
    )
}

/// The Linux desktop entry for the launcher. The first line says who manages it, and the
/// `X-OpenDraw-Managed` line is the switch that hands the file over to the person.
pub fn desktop_entry(launcher: &Path) -> String {
    let exec = desktop_exec(launcher);
    format!(
        "# {MANAGED_MARKER}. Delete the X-OpenDraw-Managed line to keep your own edits.\n\
[Desktop Entry]\n\
Type=Application\n\
Version=1.0\n\
Name=OpenDraw\n\
GenericName=Diagram Editor\n\
Comment=Local-first diagram and wireframe canvas\n\
Exec={exec} --file %F\n\
Icon=opendraw\n\
StartupWMClass=opendraw\n\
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
        && lines.contains(&"Name=OpenDraw")
        && lines.contains(&"Icon=opendraw")
}

/// Writes the OpenCode skill from the files compiled into this build. It replaces only its own folder,
/// so the other skills and `opencode.json` are never touched.
pub fn install_skill(dirs: &Dirs) -> Result<PathBuf, String> {
    let skills = dirs.opencode_config.join("skills");
    let target = skills.join("opendraw");
    let staging = skills.join("opendraw.new");
    if fs::symlink_metadata(&staging).is_ok() {
        fs::remove_dir_all(&staging)
            .map_err(|e| format!("Could not clear {}: {e}", staging.display()))?;
    }
    for file in skill::FILES {
        super::swap::write_synced(&staging.join(file.path), file.text.as_bytes())?;
    }
    super::swap::write_synced(&staging.join("VERSION"), version::long().as_bytes())?;
    replace_dir(&staging, &target)?;
    Ok(target)
}

/// Runs a helper program with its output discarded. Returns whether it ran and succeeded.
fn run_quietly(program: &str, args: &[&str]) -> bool {
    Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}
