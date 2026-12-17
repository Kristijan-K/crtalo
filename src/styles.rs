//! Styles: reusable art direction for the AI (docs/next/styles.md). A style is a folder holding a board (an ordinary
//! drawing of examples, pins and sticky notes), style.md (what the AI reads, compiled from the board) and meta.json.
//! `default` is built into the binary and cannot be edited; a person's styles live in <data dir>/styles, and
//! CRTALO_STYLE_DIR names another folder. Nothing here enforces a style: it is guidance the agent reads on demand.
//!
//! The folders are read through symlink-refusing reads, as shared templates are: a symlinked styles folder, style
//! folder or file is never followed, and a board over 16 MiB or a style.md over 16 KiB is refused or cut.

#[path = "styles/rules.rs"]
mod rules;

pub use rules::compile_board;

use crate::persistence::{atomic_write, read_document, read_regular_bounded};
use crate::scene::Document;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::sync::{Mutex, MutexGuard, PoisonError};

/// The built-in style, and the one no folder may take.
pub const DEFAULT: &str = "default";
/// The starter board every new style is a copy of; a reserved name, like `default`.
const STARTER: &str = "starter";
const BOARD_FILE: &str = "board.rune-canvas.json";
/// The folder of a style's exports (PNG and the rest), beside its board.
const EXPORT_DIR: &str = "export";
const STYLE_FILE: &str = "style.md";
const META_FILE: &str = "meta.json";
const MAX_BOARD_BYTES: u64 = 16 * 1024 * 1024;
pub const MAX_MARKDOWN_BYTES: usize = 16 * 1024;
const MAX_META_BYTES: u64 = 64 * 1024;
const MAX_NAME_CHARS: usize = 60;
const MAX_SLUG_CHARS: usize = 48;

const DEFAULT_MARKDOWN: &str = include_str!("../styles/default/style.md");
const DEFAULT_BOARD: &str = include_str!("../styles/default/board.rune-canvas.json");
const STARTER_BOARD: &str = include_str!("../styles/starter/board.rune-canvas.json");

/// One style as the list shows it.
#[derive(Clone, Debug, Serialize)]
pub struct StyleInfo {
    pub slug: String,
    pub name: String,
    pub builtin: bool,
    pub summary: String,
    pub compiled: bool,
    pub stale: bool,
    pub by: Option<String>,
    /// An AI pass is running on this style. A mark more than an hour old (a crash) does not count.
    pub compiling: bool,
    /// The last compile's failure; a compile that succeeds clears it.
    pub error: Option<String>,
    /// The default style: the one Ask AI and agents read when no style is named (see default_slug).
    pub is_default: bool,
}

/// One style with the Markdown the AI reads.
#[derive(Clone, Debug, Serialize)]
pub struct Style {
    pub slug: String,
    pub name: String,
    pub builtin: bool,
    pub markdown: String,
}

/// What a compile wrote: the Markdown as kept (after the cap), who wrote it, and its size.
#[derive(Clone, Debug)]
pub struct Compiled {
    pub slug: String,
    pub by: String,
    pub bytes: usize,
    pub markdown: String,
}

/// The fields of a style's meta.json that the store reads.
struct Meta {
    name: String,
    board_digest: Option<String>,
    by: Option<String>,
}

#[cfg(test)]
static TEST_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

/// The styles folder: CRTALO_STYLE_DIR when it is set, else the styles folder of the app data folder.
pub fn styles_dir() -> PathBuf {
    #[cfg(test)]
    if let Some(folder) = TEST_DIR
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
    {
        return folder;
    }
    dir_from_env(std::env::var_os("CRTALO_STYLE_DIR"))
}

fn dir_from_env(value: Option<OsString>) -> PathBuf {
    match value.filter(|v| !v.is_empty()) {
        Some(folder) => PathBuf::from(folder),
        None => crate::paths::data_dir().join("styles"),
    }
}

/// The built-in default board, as JSON text.
pub fn default_board() -> &'static str {
    DEFAULT_BOARD
}

/// The starter board every new style starts from, as JSON text.
pub fn starter_board() -> &'static str {
    STARTER_BOARD
}

/// The default style and then the person's styles by name (case-insensitive). A folder that is not a readable
/// style (a bad name, a symlink, no board or no meta) is skipped.
pub fn list() -> Vec<StyleInfo> {
    let mut styles = vec![builtin_info()];
    let root = styles_dir();
    if !is_plain_dir(&root) {
        return styles;
    }
    let Ok(entries) = fs::read_dir(&root) else {
        return styles;
    };
    let mut people: Vec<StyleInfo> = entries
        .flatten()
        .filter_map(|entry| {
            let slug = entry.file_name().to_str()?.to_owned();
            let folder = plain_folder(&root, &slug)?;
            user_info(&folder, &slug)
        })
        .collect();
    people.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.slug.cmp(&b.slug))
    });
    styles.extend(people);
    let default = default_slug();
    for style in &mut styles {
        style.is_default = style.slug == default;
    }
    styles
}

/// The Markdown of one style. `default` comes from the binary; a person's style needs a compiled style.md.
/// An unknown slug errors with the list of styles.
pub fn read(slug: &str) -> Result<Style, String> {
    if slug == DEFAULT {
        return Ok(builtin());
    }
    let folder = plain_folder(&styles_dir(), slug).ok_or_else(|| unknown_style(slug))?;
    let meta = read_meta(&folder).ok_or_else(|| unknown_style(slug))?;
    let markdown = read_markdown(&folder).ok_or_else(|| {
        format!("Style '{slug}' is not compiled yet: compile it with crtalo.styles.compile({{slug: '{slug}'}}) first")
    })?;
    Ok(Style {
        slug: slug.to_owned(),
        name: meta.name,
        builtin: false,
        markdown,
    })
}

/// The name of a style that exists (compiled or not), for an answer that names it. Unknown slugs error with the list.
pub fn name_of(slug: &str) -> Result<String, String> {
    if slug == DEFAULT {
        return Ok(builtin().name);
    }
    plain_folder(&styles_dir(), slug)
        .and_then(|folder| read_meta(&folder))
        .map(|meta| meta.name)
        .ok_or_else(|| unknown_style(slug))
}

/// A name as a slug: lower-case letters and digits, runs of anything else become one hyphen, at most 48
/// characters. Empty when the name has no letter or digit.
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

/// Whether a slug is `[a-z0-9-]{1,48}`. Reserved names (`default`, `starter`) are valid slugs that no folder takes.
pub fn valid_slug(slug: &str) -> bool {
    (1..=MAX_SLUG_CHARS).contains(&slug.len())
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn is_reserved(slug: &str) -> bool {
    slug == DEFAULT || slug == STARTER
}

/// Makes a style: a folder named from the name, with its board (a copy of the starter board, or of the board of
/// `from`, where `Some("default")` is the built-in board) titled by the name, and a meta.json holding the name.
/// A taken slug gets the next free suffix. Returns the slug and the board's path.
pub fn create(name: &str, from: Option<&str>) -> Result<(String, PathBuf), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("A style needs a name".into());
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(format!(
            "A style name is at most {MAX_NAME_CHARS} characters"
        ));
    }
    let base = slugify(name);
    if base.is_empty() {
        return Err("A style name needs a letter or a digit".into());
    }
    if is_reserved(&base) {
        return Err(format!(
            "'{base}' is a built-in style name; choose another name"
        ));
    }
    let text = source_board(from)?;
    let mut document: Value = serde_json::from_str(&text)
        .map_err(|e| format!("The source board is not a drawing: {e}"))?;
    read_document(text.as_bytes())
        .map_err(|e| format!("The source board is not a drawing: {e}"))?
        .validate()?;
    let meta = document
        .get_mut("meta")
        .and_then(Value::as_object_mut)
        .ok_or("The source board has no meta")?;
    meta.insert("title".into(), json!(name));
    let bytes = serde_json::to_vec_pretty(&document).map_err(|e| e.to_string())?;
    let root = ensure_root()?;
    let (slug, folder) = claim_folder(&root, &base)?;
    let board = folder.join(BOARD_FILE);
    let written =
        atomic_write(&board, &bytes).and_then(|()| write_meta(&folder, json!({"name": name})));
    if let Err(error) = written {
        let _ = fs::remove_dir_all(&folder);
        return Err(error);
    }
    Ok((slug, board))
}

/// The path of a person's style board, when the style and its board file exist as plain files.
pub fn board_path(slug: &str) -> Result<PathBuf, String> {
    if slug == DEFAULT {
        return Err("The built-in default style has no board to edit; duplicate it to make an editable style".into());
    }
    let folder = plain_folder(&styles_dir(), slug).ok_or_else(|| unknown_style(slug))?;
    let board = folder.join(BOARD_FILE);
    if !is_plain_file(&board) {
        return Err(format!("Style '{slug}' has no board file"));
    }
    Ok(board)
}

/// The folder of a person's style, `<styles dir>/<slug>`, whether or not it exists yet. Nothing is checked here.
pub fn folder_of(slug: &str) -> PathBuf {
    styles_dir().join(slug)
}

/// The board file of a style as a path, `<styles dir>/<slug>/board.rune-canvas.json`. Nothing is checked here:
/// `board_path` checks the folders and the file.
pub fn board_file(slug: &str) -> PathBuf {
    folder_of(slug).join(BOARD_FILE)
}

/// The export folder of a style, `<styles dir>/<slug>/export`. Nothing is checked here.
pub fn exports_of(slug: &str) -> PathBuf {
    folder_of(slug).join(EXPORT_DIR)
}

/// Makes a style's export folder when it is missing, and checks that it is a plain folder. The style must exist.
pub fn make_exports(slug: &str) -> Result<PathBuf, String> {
    let folder = plain_folder(&styles_dir(), slug).ok_or_else(|| unknown_style(slug))?;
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

/// The slug of a style board: Some when path is <styles dir>/<slug>/board.rune-canvas.json.
pub fn slug_of_board(path: &Path) -> Option<String> {
    if path.file_name()?.to_str()? != BOARD_FILE {
        return None;
    }
    let folder = path.parent()?;
    if folder.parent()? != styles_dir() {
        return None;
    }
    let slug = folder.file_name()?.to_str()?;
    (valid_slug(slug) && !is_reserved(slug)).then(|| slug.to_owned())
}

/// Deletes a person's style folder. The built-in default cannot be deleted.
pub fn delete(slug: &str) -> Result<(), String> {
    if slug == DEFAULT {
        return Err("The built-in default style cannot be deleted".into());
    }
    let folder = plain_folder(&styles_dir(), slug).ok_or_else(|| unknown_style(slug))?;
    fs::remove_dir_all(&folder).map_err(|e| format!("Cannot delete {}: {e}", folder.display()))?;
    // A deleted default goes back to the built-in one, so a style made later under the same slug is not it.
    if stored_default().as_deref() == Some(slug) {
        let _ = clear_settings();
    }
    Ok(())
}

/// The file that keeps the person's default style, `<styles dir>/settings.json`: {"default": "<slug>"}.
const SETTINGS_FILE: &str = "settings.json";
const MAX_SETTINGS_BYTES: u64 = 4 * 1024;

/// The default style's slug: the one settings.json names when that style exists (the built-in `default`, or a
/// person's style), else `default`. Ask AI and agents read it when no style is named.
pub fn default_slug() -> String {
    stored_default()
        .filter(|slug| usable(slug))
        .unwrap_or_else(|| DEFAULT.to_owned())
}

/// Makes a style the default, kept in settings.json. The built-in `default` removes the override. An unknown slug
/// is refused with the list of styles, and a symlinked settings.json is refused with nothing written.
pub fn set_default(slug: &str) -> Result<(), String> {
    if slug == DEFAULT {
        return clear_settings();
    }
    let name = name_of(slug)?;
    let compiled =
        plain_folder(&styles_dir(), slug).is_some_and(|folder| read_markdown(&folder).is_some());
    if !compiled {
        return Err(format!(
            "{name} isn't compiled yet. Save & compile its board first."
        ));
    }
    let path = settings_path();
    check_settings_file(&path)?;
    let bytes = serde_json::to_vec_pretty(&json!({"default": slug})).map_err(|e| e.to_string())?;
    atomic_write(&path, &bytes)
}

fn settings_path() -> PathBuf {
    styles_dir().join(SETTINGS_FILE)
}

/// Refuses a settings.json that is present and is not a plain file (a symlink, a folder).
fn check_settings_file(path: &Path) -> Result<(), String> {
    if fs::symlink_metadata(path).is_ok() && !is_plain_file(path) {
        return Err(format!(
            "{} is not a plain file; nothing was changed",
            path.display()
        ));
    }
    Ok(())
}

/// The slug settings.json names. None when the styles folder is not plain, the file is missing, or it is unreadable.
fn stored_default() -> Option<String> {
    if !is_plain_dir(&styles_dir()) {
        return None;
    }
    let bytes = read_regular_bounded(&settings_path(), MAX_SETTINGS_BYTES)
        .ok()
        .flatten()?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    value.get("default")?.as_str().map(str::to_owned)
}

/// Whether a slug can be the default: the built-in one, or a person's style with its meta.json and a readable
/// style.md. It makes no error text, so `default_slug` can call it.
fn usable(slug: &str) -> bool {
    slug == DEFAULT
        || plain_folder(&styles_dir(), slug)
            .is_some_and(|folder| read_meta(&folder).is_some() && read_markdown(&folder).is_some())
}

/// Removes settings.json, so the default is the built-in style again.
fn clear_settings() -> Result<(), String> {
    let path = settings_path();
    if fs::symlink_metadata(&path).is_err() {
        return Ok(());
    }
    check_settings_file(&path)?;
    fs::remove_file(&path).map_err(|e| format!("Cannot remove {}: {e}", path.display()))
}

/// Compiles a person's style: the rules pass of its board, capped to 16 KiB, written as style.md with meta.json.
/// The built-in default is refused.
pub fn compile(slug: &str) -> Result<Compiled, String> {
    if slug == DEFAULT {
        return Err("The built-in default style is not compiled: it is already the style. Duplicate it to make a board you can edit".into());
    }
    let folder = plain_folder(&styles_dir(), slug).ok_or_else(|| unknown_style(slug))?;
    let bytes = read_board(&folder.join(BOARD_FILE))?;
    let document = read_document(&bytes)
        .map_err(|e| format!("Style '{slug}' has a board that is not a drawing: {e}"))?;
    let name = read_meta(&folder).map_or_else(|| slug.to_owned(), |meta| meta.name);
    let markdown = cap(compile_board(&document, &name));
    write_compiled(&folder, &markdown, "rules", &digest(&bytes))?;
    Ok(Compiled {
        slug: slug.to_owned(),
        by: "rules".into(),
        bytes: markdown.len(),
        markdown,
    })
}

/// Keeps Markdown as a style's style.md, capped as compile caps it, and records who wrote it (`rules` or `ai`)
/// against the board as it is now. For the AI pass (docs/next/styles.md 3.2).
pub fn write_markdown(slug: &str, markdown: &str, by: &str) -> Result<(), String> {
    if slug == DEFAULT {
        return Err(
            "The built-in default style is not written to: it comes from the binary".into(),
        );
    }
    if by != "rules" && by != "ai" {
        return Err(format!("by is 'rules' or 'ai', not '{by}'"));
    }
    let folder = plain_folder(&styles_dir(), slug).ok_or_else(|| unknown_style(slug))?;
    let bytes = read_board(&folder.join(BOARD_FILE))?;
    write_compiled(&folder, &cap(markdown.to_owned()), by, &digest(&bytes))
}

/// The board as the AI pass reads it: the drawing, and the digest of its bytes (checked again before the pass writes).
pub fn board_snapshot(slug: &str) -> Result<(Document, String), String> {
    let bytes = read_board(&board_path(slug)?)?;
    let document = read_document(&bytes)
        .map_err(|e| format!("Style '{slug}' has a board that is not a drawing: {e}"))?;
    Ok((document, digest(&bytes)))
}

/// The digest of a style's board as it is now.
pub fn board_digest(slug: &str) -> Result<String, String> {
    Ok(digest(&read_board(&board_path(slug)?)?))
}

/// Keeps why a compile failed in meta.json's `error`. The rest of meta.json and style.md stay as they are.
pub fn record_error(slug: &str, message: &str) -> Result<(), String> {
    update_meta(slug, |meta| meta["error"] = json!(message))
}

/// Marks a style as compiling (an AI pass is running) or clears the mark, in meta.json's `compiling_since`.
pub fn set_compiling(slug: &str, on: bool) -> Result<(), String> {
    update_meta(slug, |meta| {
        if on {
            meta["compiling_since"] =
                json!(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
        } else if let Some(fields) = meta.as_object_mut() {
            fields.remove("compiling_since");
        }
    })
}

/// Caps Markdown to 16 KiB at a line boundary; a cut ends with a line saying so.
fn cap(markdown: String) -> String {
    const LIMIT: usize = 16 * 1024;
    const NOTE: &str = "\n_(Cut here: style.md is limited to 16 KiB. Shorten the board's notes to keep the rest.)_\n";
    if markdown.len() <= LIMIT {
        return markdown;
    }
    let budget = LIMIT - NOTE.len();
    let mut end = 0;
    for line in markdown.split_inclusive('\n') {
        if end + line.len() > budget {
            break;
        }
        end += line.len();
    }
    let mut out = markdown[..end].to_owned();
    out.push_str(NOTE);
    out
}

fn builtin() -> Style {
    let (name, _) = front_matter(DEFAULT_MARKDOWN);
    Style {
        slug: DEFAULT.into(),
        name: name.unwrap_or_else(|| "Default".into()),
        builtin: true,
        markdown: DEFAULT_MARKDOWN.to_owned(),
    }
}

fn builtin_info() -> StyleInfo {
    let (name, summary) = front_matter(DEFAULT_MARKDOWN);
    StyleInfo {
        slug: DEFAULT.into(),
        name: name.unwrap_or_else(|| "Default".into()),
        builtin: true,
        summary: summary.unwrap_or_default(),
        compiled: true,
        stale: false,
        by: None,
        compiling: false,
        error: None,
        is_default: false,
    }
}

/// The listed view of one person's style, or None when the folder is not a readable style.
fn user_info(folder: &Path, slug: &str) -> Option<StyleInfo> {
    let meta = read_meta(folder)?;
    let board = read_regular_bounded(&folder.join(BOARD_FILE), MAX_BOARD_BYTES)
        .ok()
        .flatten()?;
    let markdown = read_markdown(folder);
    let (_, summary) = front_matter(markdown.as_deref().unwrap_or(""));
    let current = digest(&board);
    let raw = read_raw_meta(folder).unwrap_or(Value::Null);
    Some(StyleInfo {
        slug: slug.to_owned(),
        name: meta.name,
        builtin: false,
        summary: summary.unwrap_or_default(),
        compiled: markdown.is_some(),
        stale: markdown.is_none() || meta.board_digest.as_deref() != Some(current.as_str()),
        by: meta.by,
        compiling: raw
            .get("compiling_since")
            .and_then(Value::as_str)
            .is_some_and(is_recent),
        error: raw
            .get("error")
            .and_then(Value::as_str)
            .filter(|error| !error.is_empty())
            .map(str::to_owned),
        is_default: false,
    })
}

fn unknown_style(slug: &str) -> String {
    let names: Vec<String> = list().into_iter().map(|style| style.slug).collect();
    format!("No style '{slug}'. Styles: {}", names.join(", "))
}

/// The folder of a person's style when the styles folder and the style folder are both plain folders.
fn plain_folder(root: &Path, slug: &str) -> Option<PathBuf> {
    if !valid_slug(slug) || is_reserved(slug) || !is_plain_dir(root) {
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

fn ensure_root() -> Result<PathBuf, String> {
    let root = styles_dir();
    if let Some(parent) = root.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Cannot create {}: {e}", parent.display()))?;
    }
    match fs::create_dir(&root) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(format!("Cannot create {}: {e}", root.display())),
    }
    if !is_plain_dir(&root) {
        return Err(format!(
            "{} is not a plain folder; no style was written",
            root.display()
        ));
    }
    Ok(root)
}

/// Creates the first free folder for base (base, base-2, base-3 ...). create_dir claims it, so two creates
/// never take the same slug.
fn claim_folder(root: &Path, base: &str) -> Result<(String, PathBuf), String> {
    for n in 1..=999 {
        let slug = if n == 1 {
            base.to_owned()
        } else {
            let suffix = format!("-{n}");
            let keep: String = base.chars().take(MAX_SLUG_CHARS - suffix.len()).collect();
            format!("{}{suffix}", keep.trim_end_matches('-'))
        };
        let folder = root.join(&slug);
        match fs::create_dir(&folder) {
            Ok(()) => return Ok((slug, folder)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("Cannot create {}: {e}", folder.display())),
        }
    }
    Err(format!(
        "Too many styles are called '{base}'; choose another name"
    ))
}

fn source_board(from: Option<&str>) -> Result<String, String> {
    match from {
        None | Some(STARTER) => Ok(STARTER_BOARD.to_owned()),
        Some(DEFAULT) => Ok(DEFAULT_BOARD.to_owned()),
        Some(slug) => {
            let bytes = read_board(&board_path(slug)?)?;
            String::from_utf8(bytes).map_err(|_| "The source board is not UTF-8".into())
        }
    }
}

fn read_board(path: &Path) -> Result<Vec<u8>, String> {
    read_regular_bounded(path, MAX_BOARD_BYTES)?
        .ok_or_else(|| format!("{} is missing", path.display()))
}

fn read_markdown(folder: &Path) -> Option<String> {
    let bytes = read_regular_bounded(&folder.join(STYLE_FILE), MAX_MARKDOWN_BYTES as u64)
        .ok()
        .flatten()?;
    String::from_utf8(bytes).ok()
}

fn read_meta(folder: &Path) -> Option<Meta> {
    let bytes = read_regular_bounded(&folder.join(META_FILE), MAX_META_BYTES)
        .ok()
        .flatten()?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    let name = value.get("name")?.as_str()?.trim().to_owned();
    if name.is_empty() {
        return None;
    }
    Some(Meta {
        name,
        board_digest: value
            .get("board_digest")
            .and_then(Value::as_str)
            .map(str::to_owned),
        by: value.get("by").and_then(Value::as_str).map(str::to_owned),
    })
}

fn read_raw_meta(folder: &Path) -> Option<Value> {
    let bytes = read_regular_bounded(&folder.join(META_FILE), MAX_META_BYTES)
        .ok()
        .flatten()?;
    serde_json::from_slice(&bytes).ok()
}

/// Whether an RFC 3339 time is under an hour old.
fn is_recent(since: &str) -> bool {
    chrono::DateTime::parse_from_rfc3339(since)
        .is_ok_and(|time| chrono::Utc::now().timestamp() - time.timestamp() < 3600)
}

/// Changes a style's meta.json in place; the other fields stay.
fn update_meta(slug: &str, change: impl FnOnce(&mut Value)) -> Result<(), String> {
    let folder = plain_folder(&styles_dir(), slug).ok_or_else(|| unknown_style(slug))?;
    let mut meta =
        read_raw_meta(&folder).ok_or_else(|| format!("{} has no meta.json", folder.display()))?;
    change(&mut meta);
    write_meta(&folder, meta)
}

fn write_meta(folder: &Path, value: Value) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(&value).map_err(|e| e.to_string())?;
    atomic_write(&folder.join(META_FILE), &bytes)
}

fn write_compiled(
    folder: &Path,
    markdown: &str,
    by: &str,
    board_digest: &str,
) -> Result<(), String> {
    let name = read_meta(folder)
        .map(|meta| meta.name)
        .ok_or_else(|| format!("{} has no meta.json with a name", folder.display()))?;
    atomic_write(&folder.join(STYLE_FILE), markdown.as_bytes())?;
    let compiled_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    // A pass still running keeps its compiling mark. The error is dropped: this write is a successful compile.
    let compiling = read_raw_meta(folder)
        .and_then(|meta| meta.get("compiling_since").cloned())
        .unwrap_or(Value::Null);
    write_meta(
        folder,
        json!({"name": name, "board_digest": board_digest, "compiled_at": compiled_at, "by": by, "compiling_since": compiling}),
    )
}

/// The digest of a board's bytes: hex SHA-256.
fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// The name and summary of a style.md's front matter (the block between the first two --- lines).
fn front_matter(markdown: &str) -> (Option<String>, Option<String>) {
    let Some(body) = markdown.strip_prefix("---\n") else {
        return (None, None);
    };
    let (mut name, mut summary) = (None, None);
    for line in body.lines() {
        if line.trim() == "---" {
            break;
        }
        if let Some((key, value)) = line.split_once(':') {
            let value = value.trim().to_owned();
            match key.trim() {
                "name" => name = Some(value),
                "summary" => summary = Some(value),
                _ => {}
            }
        }
    }
    (
        name.filter(|v| !v.is_empty()),
        summary.filter(|v| !v.is_empty()),
    )
}

/// Test folders: the styles folder of a test is a folder of its own, and the tests that use it hold one lock.
#[cfg(test)]
static TEST_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
pub(crate) struct TestFolder {
    _lock: MutexGuard<'static, ()>,
    pub(crate) dir: PathBuf,
}

/// Holds the styles folder for a test at <visible base>/crtalo-styles-<name>-<id>/styles, until the guard drops.
#[cfg(test)]
pub(crate) fn test_folder(name: &str) -> TestFolder {
    let lock = TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    // A visible base (see test_folders): the queue's temporary folder is hidden, and the service refuses those.
    let dir = crate::test_folders::visible_base().join(format!(
        "crtalo-styles-{name}-{}",
        uuid::Uuid::new_v4().simple()
    ));
    fs::create_dir_all(&dir).unwrap();
    *TEST_DIR.lock().unwrap_or_else(PoisonError::into_inner) = Some(dir.join("styles"));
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
#[path = "styles_tests.rs"]
mod tests;
