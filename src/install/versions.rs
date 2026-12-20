//! The builds kept for rollback: `<data>/versions/<version>-<commit>/`, the newest two. Each folder holds
//! the program and a `build.json` that records what it is and when it was set aside.

use super::swap::{copy_executable, replace_file, staging_path, write_synced};
use crate::paths::Dirs;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// How many replaced builds stay on disk.
pub const KEPT: usize = 2;

/// The file beside each kept program that records its version and commit.
const SIDECAR: &str = "build.json";

/// A build kept for rollback.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PreviousBuild {
    pub version: String,
    pub commit: String,
    /// The program itself. Not stored in `build.json`: it is worked out from the folder on read.
    #[serde(default)]
    pub path: PathBuf,
    /// When the build was set aside, as an RFC 3339 time with nanoseconds, so that newer builds sort later.
    pub installed_at: String,
}

/// The version and commit of the program at `launcher`, for a launcher that has no manifest.
///
/// It asks the program with `--version` and gives up after five seconds. When that fails, the version is
/// "unknown" and the commit is the file's modification date as YYYYMMDD, so the folder name still
/// tells builds apart.
///
/// A launcher without a manifest may be a Linux build from before `--version` existed, and such a build
/// ignores the flag and opens its window. So the probe runs with no display and a throwaway home: an old
/// build then fails to open a window and exits, and it cannot touch the person's files. Windows and macOS
/// builds have always had `--version`, so they are probed too; the Windows probe runs with no console window.
pub fn describe(launcher: &Path) -> (String, String) {
    if let Some(found) = probe(launcher) {
        return found;
    }
    let date = fs::metadata(launcher)
        .and_then(|m| m.modified())
        .map(|t| {
            chrono::DateTime::<chrono::Local>::from(t)
                .format("%Y%m%d")
                .to_string()
        })
        .unwrap_or_else(|_| "unknown".to_string());
    ("unknown".to_string(), date)
}

/// Runs the probe in a new scratch folder, which is removed afterwards.
fn probe(launcher: &Path) -> Option<(String, String)> {
    let scratch =
        std::env::temp_dir().join(format!("crtalo-probe-{}", uuid::Uuid::new_v4().simple()));
    fs::create_dir_all(&scratch).ok()?;
    let found = probe_in(launcher, &scratch);
    let _ = fs::remove_dir_all(&scratch);
    found
}

/// Runs `launcher --version` with its home in `scratch`, and reads the line it prints.
fn probe_in(launcher: &Path, scratch: &Path) -> Option<(String, String)> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::time::Duration;
    use wait_timeout::ChildExt;
    let mut command = Command::new(launcher);
    command
        .arg("--version")
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env("HOME", scratch)
        .env("CRTALO_HOME", scratch)
        .env("XDG_CONFIG_HOME", scratch.join("config"))
        .env("XDG_DATA_HOME", scratch.join("data"))
        .env("XDG_STATE_HOME", scratch.join("state"))
        .env("XDG_CACHE_HOME", scratch.join("cache"))
        .env("XDG_RUNTIME_DIR", scratch.join("runtime"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: the probe must not flash a console window while the Updates check reads the build.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn().ok()?;
    let status = match child.wait_timeout(Duration::from_secs(5)) {
        Ok(Some(status)) => status,
        _ => {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
    };
    if !status.success() {
        return None;
    }
    let mut text = String::new();
    child.stdout.take()?.read_to_string(&mut text).ok()?;
    parse_version_line(&text)
}

/// Reads `crtalo 0.1.0 (a1b2c3d, linux-x86_64)` into its version and commit.
pub fn parse_version_line(text: &str) -> Option<(String, String)> {
    let rest = text.trim().strip_prefix("crtalo ")?;
    let (version, details) = rest.split_once(" (")?;
    let commit = details.trim_end_matches(')').split(',').next()?.trim();
    let version = version.trim();
    (!version.is_empty() && !commit.is_empty()).then(|| (version.to_string(), commit.to_string()))
}

/// Keeps a copy of `binary` as the build `version`/`commit`, then prunes to the newest `KEPT` builds.
pub fn keep_previous(
    dirs: &Dirs,
    binary: &Path,
    version: &str,
    commit: &str,
) -> Result<PreviousBuild, String> {
    let name = binary
        .file_name()
        .ok_or_else(|| format!("{} has no file name.", binary.display()))?
        .to_owned();
    let folder = versions_dir(dirs).join(folder_name(version, commit));
    fs::create_dir_all(&folder)
        .map_err(|e| format!("Could not create {}: {e}", folder.display()))?;
    let target = folder.join(&name);
    let staging = staging_path(&target);
    copy_executable(binary, &staging)?;
    if let Err(e) = replace_file(&staging, &target) {
        let _ = fs::remove_file(&staging);
        return Err(e);
    }
    // The viewer that belongs to this build rides beside the kept program, so a rollback
    // (which runs this build's own installer) reinstalls the matching viewer instead of
    // serving the newer build's. It is looked for where this build installed it (the data
    // folder on a default Linux layout, the bundle's Resources on macOS), and beside the
    // program for older layouts. Best effort: a kept build without its viewer still rolls
    // back, it just leaves the currently installed viewer in place.
    let viewer = match super::bundle_root(binary) {
        Some(bundle) => Some(bundle.join("Contents/Resources/web")),
        None => super::viewer_install_dir(dirs),
    }
    .filter(|dir| super::is_viewer_build_dir(dir))
    .or_else(|| super::find_viewer_assets(binary));
    if let Some(viewer) = viewer {
        let _ = super::copy_viewer_dir(&viewer, &folder.join("web"));
    }
    let build = PreviousBuild {
        version: version.to_string(),
        commit: commit.to_string(),
        path: target,
        installed_at: now_stamp(),
    };
    let text = serde_json::to_string_pretty(&build)
        .map_err(|e| format!("Could not record the kept build: {e}"))?;
    write_synced(&folder.join(SIDECAR), text.as_bytes())?;
    prune(dirs);
    Ok(build)
}

/// The kept builds, newest first. Folders without a readable `build.json` are not listed.
pub fn list(dirs: &Dirs) -> Vec<PreviousBuild> {
    let Some(name) = dirs.launcher.file_name() else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(versions_dir(dirs)) else {
        return Vec::new();
    };
    let mut builds: Vec<PreviousBuild> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|folder| folder.is_dir())
        .filter_map(|folder| {
            let text = fs::read_to_string(folder.join(SIDECAR)).ok()?;
            let mut build: PreviousBuild = serde_json::from_str(&text).ok()?;
            build.path = folder.join(name);
            Some(build)
        })
        .collect();
    builds.sort_by(|a, b| b.installed_at.cmp(&a.installed_at));
    builds
}

/// Deletes every build folder beyond the newest `KEPT`. Folders without a record count as oldest.
/// A folder that cannot be deleted is left for the next install.
fn prune(dirs: &Dirs) {
    let Ok(entries) = fs::read_dir(versions_dir(dirs)) else {
        return;
    };
    let mut folders: Vec<(String, PathBuf)> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|folder| folder.is_dir())
        .map(|folder| {
            let stamp = fs::read_to_string(folder.join(SIDECAR))
                .ok()
                .and_then(|text| serde_json::from_str::<PreviousBuild>(&text).ok())
                .map(|build| build.installed_at)
                .unwrap_or_default();
            (stamp, folder)
        })
        .collect();
    folders.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, folder) in folders.into_iter().skip(KEPT) {
        let _ = fs::remove_dir_all(folder);
    }
}

fn versions_dir(dirs: &Dirs) -> PathBuf {
    dirs.data.join("versions")
}

/// A folder name from a version and commit. Anything outside letters, digits, dots, dashes and
/// underscores becomes an underscore, so the name is always one plain path component.
fn folder_name(version: &str, commit: &str) -> String {
    format!("{version}-{commit}")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// The current time as an RFC 3339 string with nanoseconds. The fixed width makes text order match time order.
fn now_stamp() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Nanos, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_line_gives_the_version_and_commit() {
        assert_eq!(
            parse_version_line("crtalo 0.12.0 (e094d0c, windows-x86_64)\n"),
            Some(("0.12.0".into(), "e094d0c".into()))
        );
        assert_eq!(parse_version_line("error: unknown flag"), None);
    }

    #[test]
    fn a_missing_launcher_is_described_as_unknown_with_no_date_to_read() {
        let (version, commit) = describe(Path::new("/nonexistent/crtalo-no-such-build"));
        assert_eq!(version, "unknown");
        assert_eq!(commit, "unknown");
    }

    #[cfg(unix)]
    #[test]
    fn the_probe_reads_the_version_a_program_prints() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("crtalo-versions-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let launcher = dir.join("crtalo");
        fs::write(
            &launcher,
            "#!/bin/sh\necho 'crtalo 0.3.0 (abc1234, linux-x86_64)'\n",
        )
        .unwrap();
        fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755)).unwrap();
        let found = describe(&launcher);
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(found, ("0.3.0".into(), "abc1234".into()));
    }
}
