//! The install manifest, `<data>/install.json`: which build is installed, where it came from and which
//! earlier builds are kept for rollback. The updater and the app read it to know what is installed.

use super::swap::write_atomic;
use super::versions::PreviousBuild;
use crate::paths::Dirs;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// The manifest format this build writes. A newer manifest is refused and left untouched, so an older
/// build never rewrites a file it cannot fully read.
pub const MANIFEST_VERSION: u32 = 1;

/// Where the installed build came from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    /// The newest signed release tag.
    #[default]
    Stable,
    /// The tip of the main branch.
    Edge,
    /// Whatever a working tree held when it was installed.
    Checkout,
}

impl Channel {
    /// The name used on the command line and in the manifest.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Edge => "edge",
            Self::Checkout => "checkout",
        }
    }
}

/// Where updates are built from. Absent for a build that was installed without a checkout.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub remote: String,
    pub checkout: Option<PathBuf>,
    pub build_dir: PathBuf,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Manifest {
    pub manifest: u32,
    pub version: String,
    pub commit: String,
    pub channel: Channel,
    /// True when the checkout had uncommitted changes, so the build cannot be traced to one commit.
    pub dirty: bool,
    pub source: Option<Source>,
    /// The stable launcher path that services and launchers start.
    pub launcher: PathBuf,
    pub previous: Vec<PreviousBuild>,
    /// When this build was installed, as an RFC 3339 time in UTC.
    pub installed_at: String,
}

/// The manifest file in the data folder.
pub fn path(dirs: &Dirs) -> PathBuf {
    dirs.data.join("install.json")
}

/// Reads the manifest. Returns `None` when nothing is installed yet, and an error for a newer manifest
/// version or a file that cannot be read.
pub fn load(dirs: &Dirs) -> Result<Option<Manifest>, String> {
    let file = path(dirs);
    let text = match fs::read_to_string(&file) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Could not read {}: {e}", file.display())),
    };
    let value: serde_json::Value = serde_json::from_str(&text).map_err(|e| {
        format!(
            "{} is not a valid install manifest ({e}). Move it aside and install again.",
            file.display()
        )
    })?;
    check_version(&file, &value)?;
    serde_json::from_value(value)
        .map(Some)
        .map_err(|e| format!("{} could not be read ({e}).", file.display()))
}

/// Writes the manifest atomically. Refuses to overwrite a manifest written by a newer OpenDraw.
pub fn save(dirs: &Dirs, manifest: &Manifest) -> Result<(), String> {
    let file = path(dirs);
    if let Ok(text) = fs::read_to_string(&file)
        && let Ok(value) = serde_json::from_str::<serde_json::Value>(&text)
    {
        check_version(&file, &value)?;
    }
    let mut text = serde_json::to_string_pretty(manifest)
        .map_err(|e| format!("Could not write the install manifest: {e}"))?;
    text.push('\n');
    write_atomic(&file, text.as_bytes())
}

fn check_version(file: &Path, value: &serde_json::Value) -> Result<(), String> {
    let found = value
        .get("manifest")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    if found > u64::from(MANIFEST_VERSION) {
        return Err(format!(
            "{} was written by a newer OpenDraw (manifest version {found}). Install a newer build instead; this one leaves the file alone.",
            file.display()
        ));
    }
    Ok(())
}
