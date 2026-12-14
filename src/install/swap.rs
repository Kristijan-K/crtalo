//! Replacing files and folders that may be in use. Each platform has its own rule, and callers never
//! write into an existing binary: a rewritten signed binary on macOS gets the process killed by the
//! kernel, and a running Windows executable cannot be overwritten at all.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Puts `new` in place of `target`. `new` must be in the same folder so that the rename is atomic on Unix.
pub fn replace_file(new: &Path, target: &Path) -> Result<(), String> {
    replace_file_in_place(new, target)
}

#[cfg(not(windows))]
fn replace_file_in_place(new: &Path, target: &Path) -> Result<(), String> {
    // A rename swaps in a new inode. Running processes keep the old one, which is what we want.
    fs::rename(new, target).map_err(|e| format!("Could not put {} in place: {e}", target.display()))
}

#[cfg(windows)]
fn replace_file_in_place(new: &Path, target: &Path) -> Result<(), String> {
    // A running executable can be renamed but not overwritten, so the old one is moved aside first.
    let aside = if target.exists() {
        let spare = aside_path(target)?;
        retry(|| fs::rename(target, &spare)).map_err(|e| {
            format!(
                "Could not move the running {} aside ({e}). Close Crtalo windows and try again.",
                target.display()
            )
        })?;
        Some(spare)
    } else {
        None
    };
    if let Err(e) = retry(|| fs::rename(new, target)) {
        if let Some(spare) = &aside {
            let _ = fs::rename(spare, target);
        }
        return Err(format!("Could not put {} in place: {e}", target.display()));
    }
    Ok(())
}

/// The name an old executable is moved to: `<stem>.old.<ext>`, so that `cleanup_stale` finds it.
#[cfg(windows)]
fn aside_path(target: &Path) -> Result<PathBuf, String> {
    let plain = aside_name(target, None);
    if !plain.exists() || fs::remove_file(&plain).is_ok() {
        return Ok(plain);
    }
    // The old copy is still in use, so take a numbered name that is free.
    (1..100)
        .map(|n| aside_name(target, Some(n)))
        .find(|p| !p.exists())
        .ok_or_else(|| "Too many old copies of Crtalo are still in use.".to_string())
}

#[cfg(windows)]
fn aside_name(target: &Path, number: Option<u32>) -> PathBuf {
    let stem = target
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tag = match number {
        None => "old".to_string(),
        Some(n) => format!("old-{n}"),
    };
    let name = match target.extension() {
        Some(ext) => format!("{stem}.{tag}.{}", ext.to_string_lossy()),
        None => format!("{stem}.{tag}"),
    };
    target.with_file_name(name)
}

/// Runs `op` again for about three seconds when it fails. Antivirus and the Windows indexer hold files
/// for a moment, so a short wait usually clears the sharing violation.
#[cfg(windows)]
fn retry<T>(mut op: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    let mut attempt = 0;
    loop {
        match op() {
            Ok(value) => return Ok(value),
            Err(_) if attempt < 10 => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(300));
            }
            Err(e) => return Err(e),
        }
    }
}

/// Puts the folder `new` in place of `target`. The old folder is moved aside under a random name first,
/// so nothing is removed before the new one is ready.
pub fn replace_dir(new: &Path, target: &Path) -> Result<(), String> {
    if fs::symlink_metadata(target).is_err() {
        return fs::rename(new, target)
            .map_err(|e| format!("Could not put {} in place: {e}", target.display()));
    }
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "folder".to_string());
    let old = target.with_file_name(format!("{name}.old-{}", unique_suffix()));
    fs::rename(target, &old)
        .map_err(|e| format!("Could not move {} aside: {e}", target.display()))?;
    if let Err(e) = fs::rename(new, target) {
        let _ = fs::rename(&old, target);
        return Err(format!("Could not put {} in place: {e}", target.display()));
    }
    // A leftover folder with a random name is harmless, so a failed delete is not an error.
    let _ = fs::remove_dir_all(&old);
    Ok(())
}

fn unique_suffix() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{}-{nanos}", std::process::id())
}

/// Deletes the old copies a Windows swap left beside the launcher. A copy still in use cannot be deleted,
/// so a failure is ignored and the next start tries again.
#[cfg_attr(not(windows), allow(dead_code))] // Called at GUI startup on Windows only.
pub fn cleanup_stale(launcher: &Path) {
    let (Some(dir), Some(stem)) = (
        launcher.parent(),
        launcher.file_stem().and_then(|s| s.to_str()),
    ) else {
        return;
    };
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name.to_str().is_some_and(|n| stale_name(n, stem)) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Whether a file name is an old copy of the launcher: `<stem>.old*.exe` or `<stem>.old*.com`.
#[cfg_attr(not(windows), allow(dead_code))] // Used by `cleanup_stale`, which runs on Windows only.
pub fn stale_name(name: &str, stem: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let prefix = format!("{}.old", stem.to_ascii_lowercase());
    lower.starts_with(&prefix) && (lower.ends_with(".exe") || lower.ends_with(".com"))
}

/// The hidden name a new file is written under before it is swapped in, in the same folder as `target`.
pub fn staging_path(target: &Path) -> PathBuf {
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    let staged = match (target.file_stem(), target.extension()) {
        (Some(stem), Some(ext)) => {
            format!(".{}.new.{}", stem.to_string_lossy(), ext.to_string_lossy())
        }
        _ => format!(".{name}.new"),
    };
    target.with_file_name(staged)
}

/// Writes `bytes` to `path` and flushes them to disk before returning. Creates the folder if needed.
pub fn write_synced(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Could not create {}: {e}", parent.display()))?;
    }
    let mut file =
        File::create(path).map_err(|e| format!("Could not write {}: {e}", path.display()))?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|e| format!("Could not write {}: {e}", path.display()))
}

/// Replaces the file at `path` with `bytes` in one step: the new text is written beside it and swapped in.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let staging = staging_path(path);
    write_synced(&staging, bytes)?;
    replace_file(&staging, path).inspect_err(|_| {
        let _ = fs::remove_file(&staging);
    })
}

/// Copies a program to `dest`, marks it executable on Unix and flushes it to disk.
pub fn copy_executable(source: &Path, dest: &Path) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Could not create {}: {e}", parent.display()))?;
    }
    fs::copy(source, dest).map_err(|e| {
        format!(
            "Could not copy {} to {}: {e}",
            source.display(),
            dest.display()
        )
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dest, fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("Could not make {} executable: {e}", dest.display()))?;
    }
    flush_file(dest).map_err(|e| format!("Could not flush {}: {e}", dest.display()))
}

/// Flushes the file at `path` to disk. Windows flushes through a handle with write access, so the file is
/// opened for writing: a read-only handle fails there with "Access is denied". Antivirus can hold a file
/// that was just written, so on Windows the open and flush are retried like the swaps are.
fn flush_file(path: &Path) -> std::io::Result<()> {
    let flush = || {
        OpenOptions::new()
            .write(true)
            .open(path)
            .and_then(|file| file.sync_all())
    };
    #[cfg(windows)]
    let result = retry(flush);
    #[cfg(not(windows))]
    let result = flush();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A new empty folder for one test, under the system temp folder.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("crtalo-swap-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn copy_executable_copies_the_program_and_flushes_the_copy() {
        let dir = scratch("copy");
        let source = dir.join("source.bin");
        let dest = dir.join("nested").join("copy.bin");
        fs::write(&source, b"program").unwrap();
        copy_executable(&source, &dest).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"program");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn flush_file_flushes_an_existing_file_and_reports_a_missing_one() {
        let dir = scratch("flush");
        let file = dir.join("written.bin");
        fs::write(&file, b"bytes").unwrap();
        assert!(flush_file(&file).is_ok());
        assert!(flush_file(&dir.join("missing.bin")).is_err());
        let _ = fs::remove_dir_all(&dir);
    }
}
