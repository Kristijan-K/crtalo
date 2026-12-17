//! Templates: user-designed template boards.
//!
//! A person's templates live in `<data dir>/templates/<slug>/` (right beside
//! `<data dir>/styles/<slug>/`), with:
//! - `board.rune-canvas.json` (an ordinary drawing with `embed_assets: true`)
//! - `meta.json` (`{ "name": "...", "summary": "..." }`)
//! - `export/` (created on demand for headless MCP exports)
//!
//! Legacy flat `<data dir>/templates/<slug>.rune-canvas.json` files (plus optional `<slug>.assets/`)
//! are still read for backward compatibility. `CRTALO_TEMPLATE_DIR` overrides the folder.

use crate::assets::{Assets, referenced};
use crate::persistence::{atomic_write, document_bytes, read_document, read_regular_bounded};
use crate::scene::Document;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Serialize;
use serde_json::{Value, json};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::sync::{Mutex, MutexGuard, PoisonError};

const BOARD_FILE: &str = "board.rune-canvas.json";
const EXPORT_DIR: &str = "export";
const META_FILE: &str = "meta.json";
const LEGACY_SUFFIX: &str = ".rune-canvas.json";
const MAX_BOARD_BYTES: u64 = 16 * 1024 * 1024;
const MAX_META_BYTES: u64 = 64 * 1024;
const MAX_NAME_CHARS: usize = 60;
const MAX_SLUG_CHARS: usize = 48;

/// One template as listed by the app and MCP (`crtalo.templates.list`).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TemplateInfo {
    pub slug: String,
    pub name: String,
    pub summary: String,
    pub elements: usize,
}

#[cfg(test)]
static TEST_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

/// The templates folder: `CRTALO_TEMPLATE_DIR` when set, else `<data dir>/templates`.
pub fn templates_dir() -> PathBuf {
    #[cfg(test)]
    if let Some(folder) = TEST_DIR
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
    {
        return folder;
    }
    dir_from_env(std::env::var_os("CRTALO_TEMPLATE_DIR"))
}

fn dir_from_env(value: Option<OsString>) -> PathBuf {
    match value.filter(|v| !v.is_empty()) {
        Some(folder) => PathBuf::from(folder),
        None => crate::paths::data_dir().join("templates"),
    }
}

/// A name as a slug: lower-case letters and digits, runs of anything else become one hyphen,
/// at most 48 characters. Empty when the name has no letter or digit.
pub fn slugify(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let cut: String = out
        .trim_end_matches('-')
        .chars()
        .take(MAX_SLUG_CHARS)
        .collect();
    cut.trim_end_matches('-').to_owned()
}

/// Whether a slug is `[a-z0-9-]{1,48}`.
pub fn valid_slug(slug: &str) -> bool {
    (1..=MAX_SLUG_CHARS).contains(&slug.len())
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Lists templates in `templates_dir()`.
pub fn list() -> Vec<TemplateInfo> {
    list_in(&templates_dir())
}

/// Lists templates in `root`, sorted by name then slug.
pub fn list_in(root: &Path) -> Vec<TemplateInfo> {
    if !is_plain_dir(root) {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut seen_slugs = std::collections::HashSet::new();
    let mut people: Vec<TemplateInfo> = Vec::new();
    let raw: Vec<_> = entries.flatten().collect();

    // Folder-based templates (`<root>/<slug>/board.rune-canvas.json`).
    for entry in &raw {
        let Some(slug) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let Some(folder) = plain_folder(root, &slug) else {
            continue;
        };
        if let Some(info) = user_folder_info(&folder, &slug) {
            seen_slugs.insert(slug);
            people.push(info);
        }
    }

    // Legacy flat templates (`<root>/<slug>.rune-canvas.json`), if not superseded by a folder.
    for entry in &raw {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let Some(slug) = name.strip_suffix(LEGACY_SUFFIX) else {
            continue;
        };
        if seen_slugs.contains(slug) || !valid_slug(slug) {
            continue;
        }
        let path = root.join(&name);
        if let Some(info) = legacy_file_info(&path, slug) {
            seen_slugs.insert(slug.to_owned());
            people.push(info);
        }
    }

    people.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.slug.cmp(&b.slug))
    });
    people
}

/// The display name of a template.
pub fn name_of(slug: &str) -> Result<String, String> {
    name_of_in(&templates_dir(), slug)
}

pub fn name_of_in(root: &Path, slug: &str) -> Result<String, String> {
    if let Some(folder) = plain_folder(root, slug)
        && let Some(meta) = read_meta(&folder)
    {
        return Ok(meta.name);
    }
    if let Some(info) = legacy_file_path(root, slug).and_then(|p| legacy_file_info(&p, slug)) {
        return Ok(info.name);
    }
    Err(unknown_template_in(root, slug))
}

/// Loads a template's document, display name, and optional legacy `.assets` folder.
pub fn load_document(slug: &str) -> Result<(Document, String, Option<PathBuf>), String> {
    load_document_in(&templates_dir(), slug)
}

pub fn load_document_in(
    root: &Path,
    slug: &str,
) -> Result<(Document, String, Option<PathBuf>), String> {
    if let Some(folder) = plain_folder(root, slug)
        && let Some(meta) = read_meta(&folder)
    {
        let bytes = read_board(&folder.join(BOARD_FILE))?;
        let doc = read_document(&bytes)
            .map_err(|e| format!("Template '{slug}' has a board that is not a drawing: {e}"))?;
        doc.validate()?;
        return Ok((doc, meta.name, None));
    }
    if let Some(path) = legacy_file_path(root, slug) {
        let bytes = read_board(&path)?;
        let doc = read_document(&bytes)
            .map_err(|e| format!("Template '{slug}' is not a readable drawing: {e}"))?;
        doc.validate()?;
        let name = if doc.meta.title.trim().is_empty() {
            slug.to_owned()
        } else {
            doc.meta.title.trim().to_owned()
        };
        let legacy_assets = root.join(format!("{slug}.assets"));
        let assets_dir = is_plain_dir(&legacy_assets).then_some(legacy_assets);
        return Ok((doc, name, assets_dir));
    }
    Err(unknown_template_in(root, slug))
}

/// Creates a new template folder `<slug>/` with `board.rune-canvas.json` and `meta.json`.
/// When `from` is `None`, creates a blank board; when `Some(slug)`, copies that template.
pub fn create(
    name: &str,
    from: Option<&str>,
    summary: Option<&str>,
) -> Result<(String, PathBuf), String> {
    create_in(&templates_dir(), name, from, summary)
}

pub fn create_in(
    root: &Path,
    name: &str,
    from: Option<&str>,
    summary: Option<&str>,
) -> Result<(String, PathBuf), String> {
    let mut doc = match from {
        None => {
            let mut d = Document::default();
            d.embed_assets = true;
            d
        }
        Some(source_slug) => {
            let (mut d, _, legacy_assets) = load_document_in(root, source_slug)?;
            if let Some(assets_dir) = legacy_assets {
                let collected = Assets::untitled();
                materialise_document_assets(&d, Some(&assets_dir), &collected)?;
                d = crate::persistence::embedded(&d, &collected.folders())?;
            } else {
                d = crate::persistence::embedded(&d, &[])?;
            }
            d.embed_assets = true;
            d
        }
    };
    doc.meta.stamp = None;
    doc.meta.lineage = None;
    create_from_document_in(root, name, doc, summary)
}

/// Saves `doc` as a new template folder `<slug>/` under `root`. Returns `(slug, board_path)`.
pub fn create_from_document(
    name: &str,
    doc: Document,
    summary: Option<&str>,
) -> Result<(String, PathBuf), String> {
    create_from_document_in(&templates_dir(), name, doc, summary)
}

pub fn create_from_document_in(
    root: &Path,
    name: &str,
    mut doc: Document,
    summary: Option<&str>,
) -> Result<(String, PathBuf), String> {
    crate::migrate::write_allowed()?;
    let name = name.trim();
    if name.is_empty() {
        return Err("A template needs a name".into());
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(format!(
            "A template name is at most {MAX_NAME_CHARS} characters"
        ));
    }
    let base = slugify(name);
    if base.is_empty() {
        return Err("A template name needs a letter or a digit".into());
    }
    doc.meta.title = name.to_owned();
    doc.meta.stamp = None;
    doc.meta.lineage = None;
    doc.embed_assets = true;
    doc.validate()?;
    let bytes = document_bytes(&doc)?;
    let root = ensure_root_at(root)?;
    let (slug, folder) = claim_folder(&root, &base)?;
    let board = folder.join(BOARD_FILE);
    let mut meta = json!({"name": name});
    if let Some(s) = summary.map(str::trim).filter(|s| !s.is_empty()) {
        meta["summary"] = json!(s);
    }
    let written = atomic_write(&board, &bytes).and_then(|()| write_meta(&folder, meta));
    if let Err(error) = written {
        let _ = fs::remove_dir_all(&folder);
        return Err(error);
    }
    Ok((slug, board))
}

/// The path of a user template's board file, checked to exist as a plain file.
pub fn board_path(slug: &str) -> Result<PathBuf, String> {
    board_path_in(&templates_dir(), slug)
}

pub fn board_path_in(root: &Path, slug: &str) -> Result<PathBuf, String> {
    if let Some(folder) = plain_folder(root, slug) {
        let board = folder.join(BOARD_FILE);
        if is_plain_file(&board) {
            return Ok(board);
        }
        return Err(format!("Template '{slug}' has no board file"));
    }
    if let Some(legacy) = legacy_file_path(root, slug) {
        return Ok(legacy);
    }
    Err(unknown_template_in(root, slug))
}

/// The folder of a user template: `<templates dir>/<slug>`.
pub fn folder_of(slug: &str) -> PathBuf {
    templates_dir().join(slug)
}

/// The board file of a user template: `<templates dir>/<slug>/board.rune-canvas.json`
/// (or legacy `<templates dir>/<slug>.rune-canvas.json` if that exists and the folder does not).
pub fn board_file(slug: &str) -> PathBuf {
    let dir_board = folder_of(slug).join(BOARD_FILE);
    if dir_board.exists() {
        return dir_board;
    }
    let legacy = templates_dir().join(format!("{slug}{LEGACY_SUFFIX}"));
    if legacy.exists() {
        return legacy;
    }
    dir_board
}

/// The export folder of a template: `<templates dir>/<slug>/export`.
pub fn exports_of(slug: &str) -> PathBuf {
    folder_of(slug).join(EXPORT_DIR)
}

/// Creates `<templates dir>/<slug>/export` if missing and verifies it is a plain directory.
pub fn make_exports(slug: &str) -> Result<PathBuf, String> {
    let root = templates_dir();
    let folder = plain_folder(&root, slug).ok_or_else(|| unknown_template_in(&root, slug))?;
    let exports = folder.join(EXPORT_DIR);
    match fs::create_dir(&exports) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(format!("Cannot create {}: {e}", exports.display())),
    }
    if !is_plain_dir(&exports) {
        return Err(format!(
            "{} is not a plain folder; nothing was written",
            exports.display()
        ));
    }
    Ok(exports)
}

/// The slug of a template board if `path` is `<templates dir>/<slug>/board.rune-canvas.json`
/// or legacy `<templates dir>/<slug>.rune-canvas.json`.
pub fn slug_of_board(path: &Path) -> Option<String> {
    slug_of_board_in(&templates_dir(), path)
}

pub fn slug_of_board_in(root: &Path, path: &Path) -> Option<String> {
    let canonical_root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let file_name = path.file_name()?.to_str()?;
    if file_name == BOARD_FILE {
        let folder = path.parent()?;
        let parent = folder.parent()?;
        let canonical_parent = fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
        if canonical_parent != canonical_root {
            return None;
        }
        let slug = folder.file_name()?.to_str()?;
        return valid_slug(slug).then(|| slug.to_owned());
    }
    if let Some(slug) = file_name.strip_suffix(LEGACY_SUFFIX) {
        let parent = path.parent()?;
        let canonical_parent = fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
        if canonical_parent != canonical_root {
            return None;
        }
        return valid_slug(slug).then(|| slug.to_owned());
    }
    None
}

/// Updates `meta.json`'s `name` field for a folder-based template.
pub fn update_meta_name(slug: &str, name: &str) -> Result<(), String> {
    update_meta_in(&templates_dir(), slug, name)
}

/// Updates `meta.json`'s `name` field for a folder-based template in `root`.
pub fn update_meta_in(root: &Path, slug: &str, name: &str) -> Result<(), String> {
    let Some(folder) = plain_folder(root, slug) else {
        return Ok(());
    };
    let name = name.trim();
    if name.is_empty() {
        return Ok(());
    }
    let mut meta = read_raw_meta(&folder).unwrap_or_else(|| json!({}));
    meta["name"] = json!(name);
    write_meta(&folder, meta)
}

/// Deletes a template (folder or legacy flat file + `.assets`).
pub fn delete(slug: &str) -> Result<(), String> {
    delete_in(&templates_dir(), slug)
}

pub fn delete_in(root: &Path, slug: &str) -> Result<(), String> {
    crate::migrate::write_allowed()?;
    if let Some(folder) = plain_folder(root, slug) {
        fs::remove_dir_all(&folder)
            .map_err(|e| format!("Cannot delete {}: {e}", folder.display()))?;
        return Ok(());
    }
    if let Some(legacy) = legacy_file_path(root, slug) {
        fs::remove_file(&legacy)
            .map_err(|e| format!("Cannot delete {}: {e}", legacy.display()))?;
        let assets = root.join(format!("{slug}.assets"));
        if is_plain_dir(&assets) {
            let _ = fs::remove_dir_all(&assets);
        }
        return Ok(());
    }
    Err(unknown_template_in(root, slug))
}

/// Copies the pictures `document` refers to into `into`, from `assets_dir` or from
/// pictures embedded in `document`.
pub fn materialise_document_assets(
    document: &Document,
    assets_dir: Option<&Path>,
    into: &Assets,
) -> Result<(), String> {
    let folder = assets_dir.filter(|p| is_plain_dir(p)).map(|p| Assets::at(p.to_path_buf()));
    for name in referenced(document) {
        if let Some(text) = document.embedded_assets.get(name) {
            let bytes = STANDARD
                .decode(text)
                .map_err(|e| format!("The picture {name} in this template cannot be used: {e}"))?;
            if bytes.len() as u64 > crate::assets::MAX_BYTES
                || !crate::assets::matches_name(name, &bytes)
            {
                return Err(format!(
                    "The picture {name} in this template cannot be used"
                ));
            }
            let added = into.add_bytes(&bytes)?;
            if added.name != name {
                return Err(format!(
                    "The picture {name} in this template cannot be used"
                ));
            }
            continue;
        }
        let Some(folder) = &folder else {
            return Err(format!(
                "A picture in this template ({name}) is missing; the template was not inserted"
            ));
        };
        let bytes = folder
            .load(name)
            .map_err(|e| format!("A picture in this template ({name}) cannot be used: {e}"))?;
        let added = into.add_bytes(&bytes)?;
        if added.name != name {
            return Err(format!(
                "The picture {name} in this template cannot be used"
            ));
        }
    }
    Ok(())
}

struct Meta {
    name: String,
    summary: String,
}

fn user_folder_info(folder: &Path, slug: &str) -> Option<TemplateInfo> {
    let meta = read_meta(folder)?;
    let bytes = read_regular_bounded(&folder.join(BOARD_FILE), MAX_BOARD_BYTES)
        .ok()
        .flatten()?;
    let doc = read_document(&bytes).ok()?;
    Some(TemplateInfo {
        slug: slug.to_owned(),
        name: meta.name,
        summary: meta.summary,
        elements: doc.elements.len(),
    })
}

fn legacy_file_info(path: &Path, slug: &str) -> Option<TemplateInfo> {
    let bytes = read_regular_bounded(path, MAX_BOARD_BYTES).ok().flatten()?;
    let doc = read_document(&bytes).ok()?;
    let name = if doc.meta.title.trim().is_empty() {
        slug.to_owned()
    } else {
        doc.meta.title.trim().to_owned()
    };
    Some(TemplateInfo {
        slug: slug.to_owned(),
        name,
        summary: String::new(),
        elements: doc.elements.len(),
    })
}

fn legacy_file_path(root: &Path, slug: &str) -> Option<PathBuf> {
    if !valid_slug(slug) || !is_plain_dir(root) {
        return None;
    }
    let path = root.join(format!("{slug}{LEGACY_SUFFIX}"));
    is_plain_file(&path).then_some(path)
}

fn unknown_template_in(root: &Path, slug: &str) -> String {
    let names: Vec<String> = list_in(root).into_iter().map(|t| t.slug).collect();
    if names.is_empty() {
        format!(
            "No template '{slug}'. No templates saved yet; create one with crtalo.templates.create({{name: '...'}})."
        )
    } else {
        format!("No template '{slug}'. Templates: {}", names.join(", "))
    }
}

fn plain_folder(root: &Path, slug: &str) -> Option<PathBuf> {
    if !valid_slug(slug) || !is_plain_dir(root) {
        return None;
    }
    let folder = root.join(slug);
    is_plain_dir(&folder).then_some(folder)
}

fn is_plain_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_dir())
}

fn is_plain_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_file())
}

fn ensure_root_at(root: &Path) -> Result<PathBuf, String> {
    if let Some(parent) = root.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Cannot create {}: {e}", parent.display()))?;
    }
    match fs::create_dir(root) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(format!("Cannot create {}: {e}", root.display())),
    }
    if !is_plain_dir(root) {
        return Err(format!(
            "{} is not a plain folder; no template was written",
            root.display()
        ));
    }
    Ok(root.to_path_buf())
}

fn claim_folder(root: &Path, base: &str) -> Result<(String, PathBuf), String> {
    for n in 1..=999 {
        let slug = if n == 1 {
            base.to_owned()
        } else {
            let suffix = format!("-{n}");
            let keep: String = base.chars().take(MAX_SLUG_CHARS - suffix.len()).collect();
            format!("{}{suffix}", keep.trim_end_matches('-'))
        };
        if legacy_file_path(root, &slug).is_some() {
            continue;
        }
        let folder = root.join(&slug);
        match fs::create_dir(&folder) {
            Ok(()) => return Ok((slug, folder)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("Cannot create {}: {e}", folder.display())),
        }
    }
    Err(format!(
        "Too many templates are called '{base}'; choose another name"
    ))
}

fn read_board(path: &Path) -> Result<Vec<u8>, String> {
    read_regular_bounded(path, MAX_BOARD_BYTES)?
        .ok_or_else(|| format!("{} is missing", path.display()))
}

fn read_meta(folder: &Path) -> Option<Meta> {
    let value = read_raw_meta(folder)?;
    let name = value.get("name")?.as_str()?.trim().to_owned();
    if name.is_empty() {
        return None;
    }
    let summary = value
        .get("summary")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_owned();
    Some(Meta { name, summary })
}

fn read_raw_meta(folder: &Path) -> Option<Value> {
    let bytes = read_regular_bounded(&folder.join(META_FILE), MAX_META_BYTES)
        .ok()
        .flatten()?;
    serde_json::from_slice(&bytes).ok()
}

fn write_meta(folder: &Path, value: Value) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(&value).map_err(|e| e.to_string())?;
    atomic_write(&folder.join(META_FILE), &bytes)
}

/// Test folders: each test holds the lock until dropped.
#[cfg(test)]
static TEST_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
pub(crate) struct TestFolder {
    _lock: MutexGuard<'static, ()>,
    pub(crate) dir: PathBuf,
}

#[cfg(test)]
pub(crate) fn test_folder(name: &str) -> TestFolder {
    let lock = TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    // A visible base (see test_folders): the queue's temporary folder is hidden, and the service refuses those.
    let dir = crate::test_folders::visible_base().join(format!(
        "crtalo-templates-{name}-{}",
        uuid::Uuid::new_v4().simple()
    ));
    fs::create_dir_all(&dir).unwrap();
    *TEST_DIR.lock().unwrap_or_else(PoisonError::into_inner) = Some(dir.join("templates"));
    TestFolder { _lock: lock, dir }
}

#[cfg(test)]
impl Drop for TestFolder {
    fn drop(&mut self) {
        *TEST_DIR.lock().unwrap_or_else(PoisonError::into_inner) = None;
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[cfg(test)]
#[path = "templates_tests.rs"]
mod tests;
