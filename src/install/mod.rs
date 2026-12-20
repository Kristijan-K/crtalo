//! `crtalo install`: copies the running build to the stable launcher path, keeps the build it replaces
//! for rollback, writes the app-owned integration files and records what is installed.
//!
//! Every step takes the folders as a `Dirs` value, so the tests run the whole flow inside a scratch
//! `CRTALO_HOME` and never touch the real system. The command line lives in `cli`.

pub mod cli;
pub mod doctor;
pub mod exec;
pub mod integrate;
pub mod manifest;
pub mod report;
pub mod rollback;
pub mod swap;
pub mod uninstall;
pub mod update;
pub mod versions;

#[cfg(test)]
mod tests;

use crate::paths::Dirs;
use crate::version;
use manifest::{Channel, Manifest, Source};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use versions::PreviousBuild;

pub use cli::run_cli;

/// What an install should do. `cli` fills this in from the command line and the environment.
#[derive(Clone, Debug, PartialEq)]
pub struct InstallOptions {
    /// The program to install: the running executable.
    pub source: PathBuf,
    /// Windows only: the console shim to install beside the launcher as `crtalo.com`.
    pub shim: Option<PathBuf>,
    /// The checkout the build came from. Recorded in the manifest, along with its remote and dirty flag.
    pub from_checkout: Option<PathBuf>,
    /// The channel to record. Defaults to `checkout` for a checkout build and `stable` otherwise.
    pub channel: Option<Channel>,
    /// Whether to write the launcher entry, icons and skill.
    pub integration: bool,
    /// Whether this run touches the real desktop. False for a scratch `CRTALO_HOME`.
    pub live: bool,
}

/// What an install did, for the summary the command prints.
#[derive(Debug)]
pub struct Outcome {
    pub launcher: PathBuf,
    /// The build that was in place before this install, kept for rollback. `None` on a first install.
    pub kept: Option<PreviousBuild>,
    /// `None` when integration was skipped.
    pub integration: Option<integrate::IntegrationReport>,
    /// The terminal command installed on Windows.
    pub shim: Option<PathBuf>,
    /// Where the browser viewer assets were installed, when the build carried any.
    pub web_assets: Option<PathBuf>,
    pub warnings: Vec<String>,
    pub channel: Channel,
    pub dirty: bool,
    /// The size of the old `data/previous` folder from earlier install scripts, when it exists.
    pub stale_previous_bytes: Option<u64>,
}

/// Installs the build described by `opts` into the folders in `dirs`.
///
/// Order matters: the old launcher is kept first, the new program is put in place by a rename, and the
/// manifest is written last, so a failure part-way leaves a state that the next install can repair.
pub fn install(dirs: &Dirs, opts: &InstallOptions) -> Result<Outcome, String> {
    let existing = manifest::load(dirs)?;
    fs::create_dir_all(&dirs.data)
        .map_err(|e| format!("Could not create {}: {e}", dirs.data.display()))?;

    let kept = if dirs.launcher.is_file() {
        let (old_version, old_commit) = match &existing {
            Some(m) => (m.version.clone(), m.commit.clone()),
            None => versions::describe(&dirs.launcher),
        };
        Some(versions::keep_previous(
            dirs,
            &dirs.launcher,
            &old_version,
            &old_commit,
        )?)
    } else {
        None
    };

    let mut warnings = Vec::new();
    // The browser viewer, when this build carries one beside the program (a release archive
    // always does; a checkout build has it in target/web). A checkout build whose viewer predates
    // its sources is skipped with a warning, as the old bin/install shell copy did, rather than
    // installing the wrong viewer's files. A build with no viewer at all (an older archive)
    // leaves any viewer already installed untouched.
    let found_viewer = find_viewer_assets(&opts.source);
    // The freshness guard applies only to the checkout's own target/web: a viewer that
    // accompanies the program from elsewhere (a kept build reinstalling its own viewer on
    // rollback, say) belongs to that build and is not judged against this checkout's sources.
    let stale_viewer = match (&found_viewer, &opts.from_checkout) {
        (Some(found), Some(checkout)) => {
            same_dir(found, &checkout.join("target").join("web"))
                && is_stale_for_checkout(checkout, found)
        }
        _ => false,
    };
    if stale_viewer {
        warnings.push(format!(
            "The browser viewer in {} predates the current sources, so it was not installed. Rebuild it with scripts/web-build.sh.",
            found_viewer.as_ref().expect("stale implies found").display()
        ));
    }
    let viewer = if stale_viewer { None } else { found_viewer };
    if viewer.is_none() && !stale_viewer && opts.from_checkout.is_some() {
        warnings.push(
            "No browser viewer assets were installed. Build them with scripts/web-build.sh (bin/install does this by default), or the service will serve no page.".to_string(),
        );
    }
    let (shim, web_assets) = place_binary(
        dirs,
        &opts.source,
        opts.shim.as_deref(),
        viewer.as_deref(),
        &mut warnings,
    )?;

    let integration = opts
        .integration
        .then(|| integrate::integrate(dirs, opts.live));

    let channel = opts.channel.unwrap_or(if opts.from_checkout.is_some() {
        Channel::Checkout
    } else {
        Channel::Stable
    });
    let (dirty, source) = match &opts.from_checkout {
        Some(checkout) => {
            let dirty = git_output(checkout, &["status", "--porcelain", "--untracked-files=no"])
                .is_none_or(|status| !status.is_empty());
            let remote = git_output(checkout, &["remote", "get-url", "origin"]).unwrap_or_default();
            let source = Source {
                remote,
                checkout: Some(checkout.clone()),
                build_dir: dirs.data.join("source"),
            };
            (dirty, Some(source))
        }
        None => (false, existing.and_then(|m| m.source)),
    };

    let record = Manifest {
        manifest: manifest::MANIFEST_VERSION,
        version: version::VERSION.to_string(),
        commit: version::COMMIT.to_string(),
        channel,
        dirty,
        source,
        launcher: dirs.launcher.clone(),
        previous: versions::list(dirs),
        installed_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
    };
    manifest::save(dirs, &record)?;

    let stale = dirs.data.join("previous");
    let stale_previous_bytes = stale.is_dir().then(|| dir_size(&stale));

    Ok(Outcome {
        launcher: dirs.launcher.clone(),
        kept,
        integration,
        shim,
        web_assets,
        warnings,
        channel,
        dirty,
        stale_previous_bytes,
    })
}

/// Puts the new program in place: the launcher, or the macOS app bundle that contains it, plus the
/// command-line link, the Windows console shim and the browser viewer. Returns the shim's path
/// when it was installed and the viewer's folder when one was installed with the program.
///
/// The viewer goes where the service looks for it without configuration, preferring Crtalo's
/// own data folder when the service searches there from the launcher (`<data>/web`, the Linux
/// default), and beside the launcher otherwise (`<launcher-dir>/web`: the dedicated Windows
/// install folder, a scratch `CRTALO_HOME` bin folder); inside the app bundle it is
/// `Contents/Resources/web` on macOS (copied into the staged bundle before signing, so the
/// bundle swap stays atomic). Outside a bundle a refused or failed viewer copy is a warning
/// that leaves whatever is at the destination untouched; inside a bundle it fails the
/// install, because a bundle signed around a missing viewer cannot be repaired afterwards
/// by a copy. A destination is only ever replaced when it carries Crtalo's ownership marker
/// so an unrelated folder that happens to share the name is never overwritten or served.
fn place_binary(
    dirs: &Dirs,
    source: &Path,
    shim: Option<&Path>,
    viewer: Option<&Path>,
    warnings: &mut Vec<String>,
) -> Result<(Option<PathBuf>, Option<PathBuf>), String> {
    if !source.is_file() {
        return Err(format!(
            "The program to install is missing: {}",
            source.display()
        ));
    }
    let web_assets = match bundle_root(&dirs.launcher) {
        Some(bundle) => {
            let exe_name = dirs
                .launcher
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "crtalo".to_string());
            let sign = cfg!(target_os = "macos");
            warnings.extend(place_macos_bundle(
                &bundle,
                source,
                &exe_name,
                version::VERSION,
                sign,
                viewer,
            )?);
            viewer.map(|_| bundle.join("Contents").join("Resources").join("web"))
        }
        None => {
            place_file(source, &dirs.launcher)?;
            match (viewer, viewer_install_dir(dirs)) {
                (Some(viewer), Some(dest)) => match install_viewer_dir(viewer, &dest) {
                    Ok(()) => Some(dest),
                    Err(error) => {
                        warnings.push(format!(
                            "The browser viewer was not installed: {error} Whatever is at {} was left in place.",
                            dest.display()
                        ));
                        None
                    }
                },
                (Some(_), None) => {
                    warnings.push(
                        "The browser viewer was not installed: the launcher has no folder."
                            .to_string(),
                    );
                    None
                }
                (None, _) => None,
            }
        }
    };
    if let Some(link) = &dirs.bin_link {
        warnings.extend(ensure_bin_link(link, &dirs.launcher));
    }
    let shim = match shim {
        Some(source) if source.is_file() => {
            let target = dirs.launcher.with_extension("com");
            place_file(source, &target)?;
            Some(target)
        }
        Some(source) => {
            warnings.push(format!(
                "The terminal command was not installed: {} is missing. Run bin\\install.ps1 again.",
                source.display()
            ));
            None
        }
        None => None,
    };
    Ok((shim, web_assets))
}

/// Whether `dir` is a built browser viewer folder: its `index.html` shell plus at least one
/// top-level `.wasm`. This mirrors the check the service applies when it looks for the folder
/// to serve (`src/collab/web.rs`), so what the installer accepts is what the service will use.
/// The repo's `web/` sources (a page with no wasm) do not count.
pub(crate) fn is_viewer_build_dir(dir: &Path) -> bool {
    if !dir.join("index.html").is_file() {
        return false;
    }
    fs::read_dir(dir)
        .map(|entries| {
            entries.filter_map(|e| e.ok()).any(|entry| {
                entry
                    .path()
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("wasm"))
            })
        })
        .unwrap_or(false)
}

/// Finds the browser viewer that accompanies the program being installed, in the layouts the
/// release archives and local builds use: beside the program (`web/` in a Linux tarball or a
/// Windows zip, beside a `target/release` build as `../web`), or inside a macOS app bundle
/// (`Resources/web` beside the bundled program). The first folder that is actually a build wins;
/// `None` for an older archive that carries no viewer.
pub(crate) fn find_viewer_assets(source: &Path) -> Option<PathBuf> {
    let dir = source.parent()?;
    let candidates = [
        dir.join("web"),
        dir.join("..").join("web"),
        dir.join("Resources").join("web"),
        dir.join("..").join("Resources").join("web"),
    ];
    candidates.into_iter().find(|c| is_viewer_build_dir(c))
}

/// Whether two paths name the same folder, through `..` components and symlinks when both exist.
pub(crate) fn same_dir(a: &Path, b: &Path) -> bool {
    let canonical = |p: &Path| fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    canonical(a) == canonical(b)
}

/// The file Crtalo writes into a viewer folder it installs, marking the folder as its own.
/// Replacement and removal require it: without the marker the folder is treated as the
/// person's own (an unrelated `web` folder in a shared bin folder, say) and left alone,
/// so Crtalo neither overwrites it nor let the service serve it as the viewer.
pub(crate) const VIEWER_MARKER: &str = ".crtalo-viewer";
pub(crate) const VIEWER_MARKER_CONTENT: &str =
    "Installed by Crtalo for the browser viewer. Safe for Crtalo to replace or remove.\n";

/// Whether `dir` is a folder Crtalo installed as the browser viewer: a real folder (not a
/// symlink) carrying a regular non-symlink ownership marker file with its expected content.
pub(crate) fn is_owned_viewer_dir(dir: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(dir) else {
        return false;
    };
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return false;
    }
    let marker = dir.join(VIEWER_MARKER);
    let Ok(marker_meta) = fs::symlink_metadata(&marker) else {
        return false;
    };
    if !marker_meta.is_file() || marker_meta.file_type().is_symlink() {
        return false;
    }
    fs::read_to_string(&marker).is_ok_and(|text| text.trim() == VIEWER_MARKER_CONTENT.trim())
}

/// Where the viewer is installed outside an app bundle: Crtalo's data folder (`<data>/web`)
/// when the service already searches there from the launcher (the Linux default layout,
/// where `~/.local/bin/../share/crtalo/web` is the data folder) — a dedicated folder nobody
/// else writes to — and otherwise beside the launcher (`<launcher-dir>/web`, the service's
/// first choice). The marker check in `install_viewer_dir` protects the shared-folder case.
pub(crate) fn viewer_install_dir(dirs: &Dirs) -> Option<PathBuf> {
    let launcher_dir = dirs.launcher.parent()?;
    let data_web = dirs.data.join("web");
    let searched = [
        launcher_dir.join("web"),
        launcher_dir.join("..").join("web"),
        launcher_dir.join("..").join("share/crtalo/web"),
        launcher_dir.join("../..").join("share/crtalo/web"),
    ];
    if searched
        .iter()
        .any(|c| normalize_lexically(c) == normalize_lexically(&data_web))
    {
        Some(data_web)
    } else {
        Some(launcher_dir.join("web"))
    }
}

/// Resolves `.`/`..` components lexically (no filesystem access), so paths from different
/// layouts compare equal when they name the same folder. Mirrors the service's own helper.
fn normalize_lexically(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Installs the viewer at `source` as `dest`, refusing anything that is not already Crtalo's:
/// a refusal (a symlink, a regular file, or a folder without the ownership marker) leaves
/// `dest` exactly as it was. An owned folder is replaced by the marked copy in one swap.
fn install_viewer_dir(source: &Path, dest: &Path) -> Result<(), String> {
    match fs::symlink_metadata(dest) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(format!(
                "{} is a symlink, so it was left alone.",
                dest.display()
            ));
        }
        Ok(meta) if !meta.is_dir() => {
            return Err(format!(
                "{} is not a folder, so it was left alone.",
                dest.display()
            ));
        }
        Ok(_) if !is_owned_viewer_dir(dest) => {
            return Err(format!(
                "{} was not installed by Crtalo (no {} marker), so it was left alone. Move it aside and reinstall, serve your own build with CRTALO_WEB_DIR, or remove it so Crtalo can install its viewer there.",
                dest.display(),
                VIEWER_MARKER
            ));
        }
        _ => {}
    }
    copy_viewer_dir_marked(source, dest, true)
}

/// Whether a checkout build's viewer predates the checkout's sources: any file under `src/`,
/// `web/` or `assets/packs/`, or `Cargo.toml`/`Cargo.lock` itself, newer than the viewer's
/// `index.html`. This is the staleness guard the old `bin/install` shell copy applied before
/// installing `target/web`.
fn is_stale_for_checkout(checkout: &Path, viewer: &Path) -> bool {
    let Some(index_time) = fs::metadata(viewer.join("index.html"))
        .and_then(|m| m.modified())
        .ok()
    else {
        return false;
    };
    let sources = [
        checkout.join("src"),
        checkout.join("web"),
        checkout.join("assets").join("packs"),
        checkout.join("Cargo.toml"),
        checkout.join("Cargo.lock"),
    ];
    sources
        .iter()
        .filter_map(|p| newest_mtime(p))
        .any(|t| t > index_time)
}

/// The newest modification time at or under `path`, or `None` when nothing under it can be read.
fn newest_mtime(path: &Path) -> Option<std::time::SystemTime> {
    let metadata = fs::metadata(path).ok()?;
    let own = metadata.modified().ok();
    if !metadata.is_dir() {
        return own;
    }
    let mut newest = own;
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            if let Some(found) = newest_mtime(&entry.path())
                && newest.is_none_or(|n| found > n)
            {
                newest = Some(found);
            }
        }
    }
    newest
}

/// Installs the viewer at `source` as `dest`: copies it to a staging folder beside `dest` and
/// swaps the staging folder in, so the folder the old viewer served from is only replaced once
/// the new copy is complete. A failure before the swap leaves `dest` untouched. Callers that
/// put the viewer somewhere the person could have their own files use `install_viewer_dir`,
/// which refuses anything Crtalo did not install; this plain copy is for fresh folders
/// Crtalo just created (a kept build's folder, an update's extraction folder).
pub(crate) fn copy_viewer_dir(source: &Path, dest: &Path) -> Result<(), String> {
    copy_viewer_dir_marked(source, dest, false)
}

/// As `copy_viewer_dir`, writing the ownership marker into the staged copy when `mark`, so the
/// installed folder is recognised as Crtalo's by later installs and by uninstall.
fn copy_viewer_dir_marked(source: &Path, dest: &Path, mark: bool) -> Result<(), String> {
    let staging = swap::staging_path(dest);
    if fs::symlink_metadata(&staging).is_ok() {
        let _ = fs::remove_dir_all(&staging);
    }
    let staged = copy_tree(source, &staging).and_then(|()| {
        if mark {
            swap::write_synced(
                &staging.join(VIEWER_MARKER),
                VIEWER_MARKER_CONTENT.as_bytes(),
            )
        } else {
            Ok(())
        }
    });
    if let Err(error) = staged {
        let _ = fs::remove_dir_all(&staging);
        return Err(error);
    }
    swap::replace_dir(&staging, dest)
}

/// Copies the folder tree at `source` to `dest`, creating subfolders (the viewer's `snippets/`
/// and font or chunk folders) as needed. Anything that is neither a file nor a folder is skipped.
pub(crate) fn copy_tree(source: &Path, dest: &Path) -> Result<(), String> {
    fs::create_dir_all(dest).map_err(|e| format!("Could not create {}: {e}", dest.display()))?;
    let entries =
        fs::read_dir(source).map_err(|e| format!("Could not read {}: {e}", source.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("Could not read {}: {e}", source.display()))?;
        let from = entry.path();
        let to = dest.join(entry.file_name());
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => copy_tree(&from, &to)?,
            Ok(kind) if kind.is_file() => {
                fs::copy(&from, &to).map_err(|e| {
                    format!("Could not copy {} to {}: {e}", from.display(), to.display())
                })?;
            }
            _ => {}
        }
    }
    Ok(())
}

/// Copies `source` to `target` through a staging file and swaps it in.
fn place_file(source: &Path, target: &Path) -> Result<(), String> {
    let staging = swap::staging_path(target);
    if let Err(e) = swap::copy_executable(source, &staging) {
        let _ = fs::remove_file(&staging);
        return Err(e);
    }
    swap::replace_file(&staging, target).inspect_err(|_| {
        let _ = fs::remove_file(&staging);
    })
}

/// The `.app` folder that contains `launcher`, when the launcher sits inside an app bundle (macOS).
pub fn bundle_root(launcher: &Path) -> Option<PathBuf> {
    launcher
        .ancestors()
        .find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("app")))
        .map(Path::to_path_buf)
}

/// Synthesizes a `Manifest` for a release build running from an installed location (such as
/// `%LOCALAPPDATA%\Programs\Crtalo\crtalo.exe`, `~/.local/bin/crtalo`, or `/Applications/Crtalo.app`)
/// when no `install.json` exists yet.
pub fn implicit_manifest(dirs: &Dirs, current_exe: &Path) -> Option<Manifest> {
    implicit_manifest_for(
        dirs,
        current_exe,
        !cfg!(debug_assertions),
        cfg!(target_os = "macos"),
    )
}

pub(crate) fn implicit_manifest_for(
    dirs: &Dirs,
    current_exe: &Path,
    release_build: bool,
    is_macos: bool,
) -> Option<Manifest> {
    if !release_build {
        return None;
    }
    let matches_launcher = {
        let cur = fs::canonicalize(current_exe).unwrap_or_else(|_| current_exe.to_path_buf());
        let expected = fs::canonicalize(&dirs.launcher).unwrap_or_else(|_| dirs.launcher.clone());
        if cfg!(windows) {
            cur.to_string_lossy()
                .eq_ignore_ascii_case(&expected.to_string_lossy())
        } else {
            cur == expected
        }
    };
    let in_macos_bundle = is_macos && bundle_root(current_exe).is_some();
    if !matches_launcher && !in_macos_bundle {
        return None;
    }
    Some(Manifest {
        manifest: manifest::MANIFEST_VERSION,
        version: version::VERSION.to_string(),
        commit: version::COMMIT.to_string(),
        channel: Channel::Stable,
        dirty: false,
        source: None,
        launcher: current_exe.to_path_buf(),
        previous: vec![],
        installed_at: String::new(),
    })
}

/// Builds `<bundle>.new` with the program, `Info.plist` and icon, signs it when asked, and swaps it in for
/// the bundle. The old bundle is never written into. Returns warnings, such as a missing `codesign`.
pub fn place_macos_bundle(
    bundle: &Path,
    source: &Path,
    exe_name: &str,
    version: &str,
    sign: bool,
    viewer: Option<&Path>,
) -> Result<Vec<String>, String> {
    let mut warnings = Vec::new();
    let name = bundle
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Crtalo.app".to_string());
    let staging = bundle.with_file_name(format!("{name}.new"));
    if fs::symlink_metadata(&staging).is_ok() {
        fs::remove_dir_all(&staging)
            .map_err(|e| format!("Could not clear {}: {e}", staging.display()))?;
    }
    let contents = staging.join("Contents");
    swap::write_synced(&contents.join("Info.plist"), info_plist(version).as_bytes())?;
    swap::copy_executable(source, &contents.join("MacOS").join(exe_name))?;
    swap::write_synced(
        &contents.join("Resources").join("crtalo.icns"),
        integrate::ICON_ICNS,
    )?;
    // The browser viewer rides inside the bundle at Contents/Resources/web, one of the
    // folders the service searches. It is copied into the staged bundle so signing below
    // covers the bundle exactly as it will ship; a copy failure abandons the staged bundle
    // and leaves the old one untouched.
    if let Some(viewer) = viewer {
        let dest = contents.join("Resources").join("web");
        let staged = copy_tree(viewer, &dest).and_then(|()| {
            swap::write_synced(&dest.join(VIEWER_MARKER), VIEWER_MARKER_CONTENT.as_bytes())
        });
        if let Err(error) = staged {
            let _ = fs::remove_dir_all(&staging);
            return Err(format!(
                "The browser viewer could not be put in the app bundle: {error}"
            ));
        }
    }
    if sign {
        match Command::new("codesign")
            .args(["--force", "--deep", "--sign", "-"])
            .arg(&staging)
            .status()
        {
            Ok(status) if status.success() => {}
            Ok(status) => {
                let _ = fs::remove_dir_all(&staging);
                return Err(format!("codesign failed ({status}); the app was not installed."));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => warnings.push(
                "codesign was not found, so the app is not signed. It may not start on Apple Silicon."
                    .to_string(),
            ),
            Err(e) => {
                let _ = fs::remove_dir_all(&staging);
                return Err(format!("Could not run codesign: {e}"));
            }
        }
    }
    swap::replace_dir(&staging, bundle)?;
    Ok(warnings)
}

/// The `Info.plist` of the macOS app bundle. Its version is the one the app reports.
pub fn info_plist(version: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>app.crtalo.Crtalo</string>
  <key>CFBundleName</key><string>Crtalo</string>
  <key>CFBundleDisplayName</key><string>Crtalo</string>
  <key>CFBundleExecutable</key><string>crtalo</string>
  <key>CFBundleIconFile</key><string>crtalo</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>{version}</string>
  <key>CFBundleVersion</key><string>{version}</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
"#
    )
}

/// Points the command-line link at the launcher. A symlink is replaced, and a regular file is left alone with a warning.
#[cfg(unix)]
fn ensure_bin_link(link: &Path, launcher: &Path) -> Option<String> {
    match fs::symlink_metadata(link) {
        Ok(meta) if !meta.file_type().is_symlink() => {
            return Some(format!(
                "{} is a regular file, so it was left alone. Remove it to get the command-line link to Crtalo.",
                link.display()
            ));
        }
        Ok(_) => {
            let _ = fs::remove_file(link);
        }
        Err(_) => {}
    }
    if let Some(parent) = link.parent() {
        let _ = fs::create_dir_all(parent);
    }
    std::os::unix::fs::symlink(launcher, link).err().map(|e| {
        format!(
            "Could not link {} to {}: {e}",
            link.display(),
            launcher.display()
        )
    })
}

#[cfg(not(unix))]
fn ensure_bin_link(_link: &Path, _launcher: &Path) -> Option<String> {
    None
}

/// Runs git in `checkout` and returns its trimmed output, or `None` when git fails.
fn git_output(checkout: &Path, args: &[&str]) -> Option<String> {
    let mut git = Command::new("git");
    git.arg("-C").arg(checkout).args(args);
    crate::process::hide_console(&mut git);
    let output = git.output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// The total size of the files under `path`. Unreadable entries count as zero.
pub fn dir_size(path: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| {
            let child = entry.path();
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => dir_size(&child),
                Ok(_) => entry.metadata().map(|m| m.len()).unwrap_or(0),
                Err(_) => 0,
            }
        })
        .sum()
}
