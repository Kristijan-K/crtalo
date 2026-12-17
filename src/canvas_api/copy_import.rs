//! Import a COPY of a drawing file that the operator has allowed this service to read.
//!
//! The headless MCP tool `import_copy` makes a new drawing from a `.rune-canvas.json` file. The
//! original is only ever read: nothing is written beside it, moved, renamed or replaced, and the
//! copy keeps no path to it, so later edits touch only the copy. Its lineage records the file as the fork
//! it was copied from (its drawing id and content as the base), so the copy can merge back three-way. Images the drawing uses are copied
//! into the copy's own folder, each checked against its content hash.
//!
//! Refusals, in the order they are made:
//! 1. The service must be started with `--import-root <folder>`. Without it, nothing is read.
//! 2. The path is absolute, has no NUL, `..` part or link below the import folder, ends in
//!    `.rune-canvas.json`, and lies inside that folder. The folder itself is checked again on
//!    each call, so one swapped for a link since startup cannot redirect a read.
//! 3. The file is opened without following a link and must be a regular file of at most
//!    `MAX_BYTES`.
//! 4. The file parses and validates as a drawing. Embedded images must be exactly the ones the
//!    drawing uses, each named by its hash. Linked images must be in `<stem>.assets` beside the
//!    file, be read without following links, and match their names. Nothing else is copied.
use crate::assets;
use crate::persistence;
use crate::scene::{Document, valid_asset};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

/// The largest drawing file that may be imported, in bytes.
pub const MAX_BYTES: u64 = 64 * 1024 * 1024;
/// The most image bytes one copy may carry, in all.
pub const MAX_IMAGE_TOTAL: u64 = 256 * 1024 * 1024;
const SUFFIX: &str = ".rune-canvas.json";
const MAX_PATH: usize = 4096;

/// A checked drawing, ready to be made into a copy.
#[derive(Debug)]
pub struct Plan {
    /// The drawing, with its embedded images moved out to `images`.
    pub document: Document,
    /// The images the copy stores in its own folder, by asset name.
    pub images: Vec<(String, Vec<u8>)>,
}

/// The import folder the operator named. It must be an absolute folder and not a link.
pub fn import_root(argument: &str) -> Result<PathBuf, String> {
    let path = Path::new(argument);
    if !path.is_absolute() {
        return Err("--import-root must be an absolute folder".into());
    }
    let meta = fs::symlink_metadata(path).map_err(|e| format!("--import-root: {e}"))?;
    if !meta.file_type().is_dir() {
        return Err("--import-root must be a folder, not a link or a file".into());
    }
    fs::canonicalize(path).map_err(|e| format!("--import-root: {e}"))
}

/// The file the path names, provided it lies inside `root` and no part of it below `root` is a
/// link. Only drawing files (`.rune-canvas.json`) are accepted. Nothing is read here.
pub fn locate(root: &Path, requested: &str) -> Result<PathBuf, String> {
    if requested.is_empty() || requested.len() > MAX_PATH || requested.contains('\0') {
        return Err("path must be an absolute file path of up to 4096 characters".into());
    }
    let path = Path::new(requested);
    if !path.is_absolute() {
        return Err("path must be absolute".into());
    }
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if !name.ends_with(SUFFIX) || name.len() == SUFFIX.len() {
        return Err("path must name a .rune-canvas.json file".into());
    }
    locate_within(root, requested)
}

/// The shared path policy (docs/next/smart-import.md section 10): the file the path names, provided
/// it is absolute, lies inside `root`, and no part of it below `root` is a link or a special file.
/// Any regular file is accepted here; each caller applies its own name rule. Nothing is read.
pub fn locate_within(root: &Path, requested: &str) -> Result<PathBuf, String> {
    if requested.is_empty() || requested.len() > MAX_PATH || requested.contains('\0') {
        return Err("path must be an absolute file path of up to 4096 characters".into());
    }
    let path = Path::new(requested);
    if !path.is_absolute() {
        return Err("path must be absolute".into());
    }
    // The folder was checked at startup; check it again so a folder swapped for a link since
    // then cannot redirect a read outside it.
    let root_meta =
        fs::symlink_metadata(root).map_err(|_| "The import folder cannot be found".to_string())?;
    if !root_meta.file_type().is_dir() {
        return Err("The import folder is not a folder".into());
    }
    let Ok(inside) = path.strip_prefix(root) else {
        return Err("That file is outside the folder this service may import from".into());
    };
    let parts: Vec<Component> = inside.components().collect();
    let mut current = root.to_path_buf();
    for (index, part) in parts.iter().enumerate() {
        let Component::Normal(part) = part else {
            return Err("path must not contain . or .. parts".into());
        };
        current.push(part);
        let last = index + 1 == parts.len();
        let meta = fs::symlink_metadata(&current)
            .map_err(|_| "That drawing cannot be found".to_string())?;
        if meta.file_type().is_symlink() {
            return Err("Links are not imported".into());
        }
        if (last && !meta.is_file()) || (!last && !meta.is_dir()) {
            return Err("That path is not a drawing file in the import folder".into());
        }
    }
    Ok(current)
}

/// The bytes of the drawing file, read without following a link and no larger than `MAX_BYTES`.
pub fn read_file(path: &Path) -> Result<Vec<u8>, String> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // O_NOFOLLOW: a link swapped in after `locate` is not followed. O_NONBLOCK: a pipe or
        // other special file swapped in cannot hold this call open; `is_file` refuses it below.
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options
        .open(path)
        .map_err(|_| "Cannot read that drawing".to_string())?;
    let meta = file
        .metadata()
        .map_err(|_| "Cannot read that drawing".to_string())?;
    if !meta.is_file() {
        return Err("That path is not a regular file".into());
    }
    if meta.len() > MAX_BYTES {
        return Err(format!(
            "The drawing is larger than {} MiB",
            MAX_BYTES / (1024 * 1024)
        ));
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Cannot read that drawing".to_string())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("The drawing is too large".into());
    }
    Ok(bytes)
}

/// The base64 text of `n` bytes.
const fn base64_len(n: u64) -> u64 {
    (n.saturating_add(2) / 3).saturating_mul(4)
}

/// Checks a drawing read from `bytes`, whose linked images are in `folder`, and returns what a copy
/// of it needs. Every refusal is an error; nothing is written.
pub fn plan(bytes: &[u8], folder: &Path) -> Result<Plan, String> {
    let mut document = persistence::read_document(bytes)
        .map_err(|_| "This file is not a Crtalo drawing".to_string())?;
    document.validate()?;
    let mut names: Vec<String> = assets::referenced(&document)
        .into_iter()
        .map(str::to_owned)
        .collect();
    names.sort_unstable();
    if let Some(bad) = names.iter().find(|name| !valid_asset(name)) {
        return Err(format!("The image name {bad} is not a valid asset name"));
    }
    let mut images = Vec::new();
    let mut total = 0u64;
    let mut take = |name: &str, data: Vec<u8>| -> Result<(), String> {
        if data.len() as u64 > assets::MAX_BYTES {
            return Err(format!(
                "The image {name} is larger than {} MiB",
                assets::MAX_BYTES / (1024 * 1024)
            ));
        }
        if !assets::matches_name(name, &data) {
            return Err(format!("The image {name} does not match its name"));
        }
        total += data.len() as u64;
        if total > MAX_IMAGE_TOTAL {
            return Err("The images are larger than 256 MiB in total".into());
        }
        images.push((name.to_owned(), data));
        Ok(())
    };
    if document.embed_assets {
        let embedded = std::mem::take(&mut document.embedded_assets);
        let exact =
            names.len() == embedded.len() && names.iter().all(|name| embedded.contains_key(name));
        if !exact {
            return Err(
                "An image in this drawing is not embedded, or an embedded image is not used".into(),
            );
        }
        for (name, text) in &embedded {
            if text.len() as u64 > base64_len(assets::MAX_BYTES) {
                return Err(format!("The image {name} is too large"));
            }
            let data = STANDARD
                .decode(text)
                .map_err(|_| format!("The embedded image {name} is not base64"))?;
            take(name, data)?;
        }
    } else if !document.embedded_assets.is_empty() {
        return Err("Images are embedded only in a drawing that embeds them".into());
    } else {
        for name in &names {
            let data = assets::load_from(&[folder.to_path_buf()], name)
                .map_err(|e| format!("An image in this drawing cannot be copied: {e}"))?;
            take(name, data)?;
        }
    }
    document.embedded_assets.clear();
    Ok(Plan { document, images })
}

#[cfg(test)]
#[path = "copy_import_tests.rs"]
mod tests;
