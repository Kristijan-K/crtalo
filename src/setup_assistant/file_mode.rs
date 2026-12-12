//! Platform file-mode facts for the setup assistant: what kind of file a path is and
//! whether its mode bits keep it private. Unix reads real mode bits; elsewhere there are
//! none, and the per-user profile is the protection (see WINDOWS_PROFILE_NOTE).
//! Moved mechanically from setup_assistant.rs.

use std::fs::{self, Metadata};
use std::path::Path;

use super::ConfigFileKind;

pub(super) fn file_kind(path: &Path) -> (ConfigFileKind, Option<Metadata>) {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => (ConfigFileKind::Symlink, Some(meta)),
        Ok(meta) if meta.is_file() => (ConfigFileKind::Regular, Some(meta)),
        Ok(meta) => (ConfigFileKind::Other, Some(meta)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            (ConfigFileKind::Missing, None)
        }
        Err(_) => (ConfigFileKind::Unreadable, None),
    }
}

#[cfg(unix)]
pub(super) fn mode_of(meta: &Metadata) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    Some(meta.permissions().mode() & 0o7777)
}

#[cfg(not(unix))]
pub(super) fn mode_of(_meta: &Metadata) -> Option<u32> {
    None
}

/// The note that stands in for a Unix mode in the token checks. Windows has no mode bits here, so the user
/// profile's permissions protect the token folder and file instead.
pub const WINDOWS_PROFILE_NOTE: &str = "Windows: protected by your user profile's permissions";

/// Whether a token file or folder is private enough: no bit in `forbidden` may be set. Without a mode (Windows)
/// the check passes, because the per-user profile is what keeps the file private there.
pub(super) fn mode_is_private(mode: Option<u32>, forbidden: u32) -> bool {
    mode.is_none_or(|mode| mode & forbidden == 0)
}

/// How a privacy check is described to the person: the checked mode on Unix, or the Windows profile note.
pub(super) fn privacy_label(mode: Option<u32>) -> &'static str {
    match mode {
        Some(_) => "owner-only",
        None => WINDOWS_PROFILE_NOTE,
    }
}
