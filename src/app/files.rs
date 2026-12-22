//! The Open and Save As dialog: recent drawings with previews, recent folders, the usual places
//! and a folder browser. The desktop's own chooser stays one click away, behind "Other folder".
//!
//! Recents live in recent.json in the app data folder. Only drawings opened or saved in the
//! editor are remembered; the headless service and snapshot runs never write the list.
use super::{AppState, DocumentAction, Modal, Popover};
use crate::assets::{self, Assets};
use crate::persistence;
use rune::{FileDialogOptions, Key, KeyEvent, TextEdit, Tx};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAX_RECENT_FILES: usize = 12;
const MAX_RECENT_FOLDERS: usize = 8;
/// Recent drawings shown as preview cards in the Open dialog.
pub const MAX_PREVIEWS: usize = 8;
/// Recent drawings the blank-canvas quick-start card offers, most recent first.
pub const QUICK_START_RECENTS: usize = 3;
/// What the quick-start previews were built for: the offered recents (existing files only,
/// in order) and the theme's darkness. Any change rebuilds the previews and cancels the
/// previous background worker, so an obsolete thumbnail is never shown for a new list.
pub type QuickStartPreviewSig = (Vec<RecentItem>, bool);
/// At most this many uncached drawings in one browsed folder get background previews and title reads.
const MAX_FOLDER_PREVIEW_JOBS: usize = 48;
/// Recent drawings listed in the File menu.
pub const MENU_RECENTS: usize = 5;
/// A folder lists at most this many folders and drawings.
const MAX_ENTRIES: usize = 2_000;
/// Larger drawings are listed without a preview.
const MAX_PREVIEW_BYTES: u64 = 4 * 1024 * 1024;
/// Preview pictures are drawn at this size, twice the card's, and kept in the thumbnails folder.
pub const THUMB_PIXELS: [u32; 2] = [300, 188];
/// Previews nobody asked for in this long are deleted when the Open dialog next opens.
const THUMB_MAX_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// The extension Save As adds when a name has none.
pub const EXTENSION: &str = ".rune-canvas.json";
/// The folder drawings saved in a general folder go in.
pub const DRAWINGS_FOLDER: &str = "Drawings";
/// The folder exports go in, beside the drawings folder.
pub const EXPORTS_FOLDER: &str = "Exports";

/// Keys of the dialog's text fields, for focus.
pub const FILTER_KEY: &str = "files-filter";
pub const NAME_KEY: &str = "files-name";
pub const PATH_KEY: &str = "files-path-input";
pub const NEW_FOLDER_KEY: &str = "files-new-folder-name";
pub const EXTERNAL_LINK_KEY: &str = "files-external-link";
pub const EXTERNAL_NAME_KEY: &str = "files-external-name";

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Recents {
    #[serde(default)]
    pub files: Vec<RecentItem>,
    #[serde(default)]
    pub folders: Vec<RecentItem>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct RecentItem {
    pub path: PathBuf,
    /// Seconds since 1970 when it was last opened or saved.
    pub at: u64,
    /// The drawing's title when it was last opened or saved, empty when it has none. Lists kept
    /// before titles were added have none until the File menu or the Open dialog reads the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

impl Recents {
    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        crate::migrate::write_allowed()?;
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        persistence::atomic_write(path, &bytes)
    }

    /// The file goes to the top of the recent drawings, with its title, and its folder to the top
    /// of the folders.
    pub fn remember(&mut self, file: &Path, title: &str, now: u64) {
        push_front(&mut self.files, file, Some(title), now, MAX_RECENT_FILES);
        if let Some(parent) = file.parent() {
            push_front(&mut self.folders, parent, None, now, MAX_RECENT_FOLDERS);
        }
    }

    pub fn forget(&mut self, path: &Path) {
        self.files.retain(|item| item.path != path);
        self.folders.retain(|item| item.path != path);
    }
}

fn push_front(list: &mut Vec<RecentItem>, path: &Path, title: Option<&str>, now: u64, max: usize) {
    list.retain(|item| item.path != path);
    list.insert(
        0,
        RecentItem {
            path: path.to_path_buf(),
            at: now,
            title: title.map(str::to_string),
        },
    );
    list.truncate(max);
}

const UNTITLED: &str = "Untitled drawing";

/// The name a recent drawing is listed under: its title when it has a real one, else its file name.
pub fn recent_name(item: &RecentItem) -> String {
    match item.title.as_deref().map(str::trim) {
        Some(title) if !title.is_empty() && title != UNTITLED => title.to_string(),
        _ => label(&item.path),
    }
}

/// Fills in the titles of recent drawings listed before titles were kept. A file too large to read
/// quickly, or one that does not parse, gets an empty title and keeps its file name. A missing
/// file is left alone: the menu and the dialog leave it out. Returns whether any title was filled.
fn fill_missing_titles(recents: &mut Recents) -> bool {
    let mut changed = false;
    for item in recents.files.iter_mut().filter(|i| i.title.is_none()) {
        if !item.path.is_file() {
            continue;
        }
        item.title = Some(file_title(&item.path).unwrap_or_default());
        changed = true;
    }
    changed
}

/// The title a drawing file records. Only its `meta` object is read; the rest is skipped.
pub(super) fn file_title(path: &Path) -> Option<String> {
    #[derive(Deserialize)]
    struct Head {
        #[serde(default)]
        meta: TitleMeta,
    }
    #[derive(Deserialize, Default)]
    struct TitleMeta {
        #[serde(default)]
        title: String,
    }
    let size = std::fs::metadata(path).ok()?.len();
    if size > MAX_PREVIEW_BYTES {
        return None;
    }
    let head: Head = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    Some(head.meta.title)
}

pub fn now_secs() -> u64 {
    secs(SystemTime::now())
}

fn secs(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilesMode {
    Open,
    Save,
}

/// One row of the folder list: a folder or a drawing.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// The name shown: a drawing without its extension.
    pub label: String,
    pub path: PathBuf,
    pub folder: bool,
    /// Seconds since 1970.
    pub modified: Option<u64>,
    /// The file and the images in its name.assets folder.
    pub bytes: u64,
    /// How many images its name.assets folder holds.
    pub images: usize,
    /// For a folder holding a Crtalo project: "Crtalo project · N drawings". None otherwise.
    pub badge: Option<String>,
    /// For a project folder (or `.crtalo` itself): its drawings folder, for a direct jump.
    pub jump: Option<PathBuf>,
}

/// A recent or folder drawing preview card in the Open dialog.
#[derive(Clone)]
pub struct Preview {
    pub path: PathBuf,
    pub label: String,
    pub at: u64,
    pub missing: bool,
    /// The cached preview picture's asset name, once it is drawn.
    pub thumb: Arc<std::sync::OnceLock<String>>,
    /// THUMB_PENDING, THUMB_READY or THUMB_NONE; a worker thread moves it on.
    pub state: Arc<AtomicU8>,
}

pub const THUMB_PENDING: u8 = 0;
pub const THUMB_READY: u8 = 1;
pub const THUMB_NONE: u8 = 2;

impl Preview {
    pub fn state(&self) -> u8 {
        self.state.load(Ordering::Acquire)
    }
}

/// Where Save As writes, beyond the folder being browsed: a project's own drawings folder,
/// the browsed folder itself, or the legacy Drawings subfolder inside it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SavePlace {
    /// `<project>/.crtalo/drawings` (a new one in the browsed folder when it is no project yet).
    ProjectDrawings,
    /// The folder being browsed, as it is.
    CurrentFolder,
    #[default]
    /// The Drawings subfolder inside the browsed folder (the old default).
    DrawingsFolder,
    // "Other folder" stays the desktop chooser in the sidebar.
}

/// Save As's starting offer in a folder: the project's drawings inside a project, else the
/// legacy Drawings subfolder.
fn default_save_place(folder: &Path) -> SavePlace {
    if super::projects::project_root_for_folder(folder).is_some() {
        SavePlace::ProjectDrawings
    } else {
        SavePlace::DrawingsFolder
    }
}

impl SavePlace {
    pub fn label(self) -> &'static str {
        match self {
            Self::ProjectDrawings => "Project drawings",
            Self::CurrentFolder => "This folder",
            Self::DrawingsFolder => "Drawings folder",
        }
    }
}

/// Which view the Open / Save dialog's main pane is showing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FilesView {
    /// All indexed Crtalo projects: search (name, path, drawing titles), ★, sort, Refresh, Reveal, Remove.
    Projects,
    /// One project's `<root>/.crtalo/drawings` view with clean project header, ★, Reveal, Browse folder.
    Project(PathBuf),
    /// Standard filesystem folder browser with breadcrumbs and Reveal.
    Folder,
    /// Live Share P2P join link (Open mode only).
    External,
}

/// Everything the dialog shows. Closing it drops this value.
pub struct FilesDialog {
    pub mode: FilesMode,
    /// Active view inside the dialog's main pane.
    pub view: FilesView,
    /// Filtered and sorted project rows shown in `FilesView::Projects`.
    pub project_rows: Vec<super::projects::ProjectRow>,
    pub project_sort: super::projects::ProjectSort,
    /// Highlighted project row in `FilesView::Projects` (for keyboard navigation).
    pub selected_project: Option<PathBuf>,
    /// Last filter string `project_rows` were built for, so poll refreshes live as you type.
    filter_seen: String,
    /// Set when the dialog chooses a drawing to merge (Some(compare)) rather than to open.
    pub merge_compare: Option<bool>,
    /// Merge drawing… with several files: the drawings chosen with Add to merge, in order.
    pub merge_picks: Vec<PathBuf>,
    pub folder: PathBuf,
    /// Folders visited before this one, for Back.
    pub back: Vec<PathBuf>,
    pub entries: Vec<Entry>,
    pub listing_error: Option<String>,
    pub previews: Vec<Preview>,
    /// Open: drawings in `folder` shown with preview cards.
    pub folder_previews: Vec<Preview>,
    /// Incremented whenever the active folder changes, so the listing scrolls back to the top.
    pub folder_seq: u64,
    /// The thumbnails folder's pictures, sharing the window's image cache and waker.
    pub thumbs: Option<Assets>,
    /// How far the previews had got when the window last drew them; see files_poll.
    pub thumbs_seen: u64,
    /// The `dark` flag the current Open dialog thumbnails were built for.
    thumbs_dark: bool,
    /// Cancels any background thumbnail worker for the previous folder.
    thumb_cancel: Option<Arc<AtomicBool>>,
    pub selected: Option<PathBuf>,
    /// Open: narrows the recents, folder list, and projects list.
    pub filter: TextEdit,
    /// Save As: the new file's name.
    pub name: TextEdit,
    /// Save As: the offered destination kind. See `SavePlace`.
    pub save_place: SavePlace,
    /// Save As: whether the person picked the destination themselves; until then the default
    /// follows the folder being browsed (navigating re-offers the new folder's default).
    pub save_place_explicit: bool,
    /// The typed path while Ctrl+L is in use.
    pub path_edit: Option<TextEdit>,
    /// The new folder's name while one is being made.
    pub new_folder: Option<TextEdit>,
    /// Save As: the size of the drawing's JSON and of the images it uses.
    pub drawing_bytes: u64,
    pub image_bytes: u64,
    pub image_count: usize,
    pub external_link: TextEdit,
    pub external_name: TextEdit,
    pub error: Option<String>,
}

impl Drop for FilesDialog {
    fn drop(&mut self) {
        if let Some(cancel) = self.thumb_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
    }
}

impl FilesDialog {
    /// The folder rows that match the filter.
    pub fn visible(&self) -> Vec<&Entry> {
        let filter = self.filter_text();
        self.entries
            .iter()
            .filter(|e| {
                filter.is_empty()
                    || e.label.to_lowercase().contains(&filter)
                    || (!e.folder
                        && self
                            .folder_previews
                            .iter()
                            .find(|p| p.path == e.path)
                            .is_some_and(|p| p.label.to_lowercase().contains(&filter)))
            })
            .collect()
    }

    /// The subfolders in `folder` that match the filter.
    pub fn visible_folders(&self) -> Vec<&Entry> {
        let filter = self.filter_text();
        self.entries
            .iter()
            .filter(|e| e.folder && (filter.is_empty() || e.label.to_lowercase().contains(&filter)))
            .collect()
    }

    /// The drawings in `folder` that match the filter.
    pub fn visible_folder_previews(&self) -> Vec<&Preview> {
        let filter = self.filter_text();
        self.folder_previews
            .iter()
            .filter(|p| Self::matches_preview(p, &filter))
            .collect()
    }

    /// The recent drawings that match the filter.
    pub fn visible_previews(&self) -> Vec<&Preview> {
        let filter = self.filter_text();
        self.previews
            .iter()
            .filter(|p| Self::matches_preview(p, &filter))
            .collect()
    }

    fn matches_preview(preview: &Preview, filter: &str) -> bool {
        filter.is_empty()
            || preview.label.to_lowercase().contains(filter)
            || label(&preview.path).to_lowercase().contains(filter)
    }

    fn filter_text(&self) -> String {
        if self.mode == FilesMode::Open {
            self.filter.text.trim().to_lowercase()
        } else {
            String::new()
        }
    }

    /// Save As: the full path the name stands for, or why it cannot be used, at the offered
    /// destination: the project's drawings folder, this folder, or its Drawings subfolder.
    pub fn target(&self) -> Result<PathBuf, String> {
        let folder = match self.save_place {
            SavePlace::ProjectDrawings => super::projects::project_drawings_folder(&self.folder),
            SavePlace::CurrentFolder => self.folder.clone(),
            SavePlace::DrawingsFolder => drawings_folder(&self.folder),
        };
        Ok(folder.join(file_name(&self.name.text)?))
    }

    /// The size the saved file will take, images included, in words. Images are embedded in the file.
    pub fn estimate(&self) -> String {
        let image_words = match self.image_count {
            0 => return format!("About {}", human_bytes(self.drawing_bytes)),
            1 => "1 image".to_string(),
            n => format!("{n} images"),
        };
        // Base64 turns 3 bytes into 4.
        let inside = self.image_bytes.div_ceil(3) * 4;
        format!(
            "About {} in one file: drawing {} + {image_words} {}",
            human_bytes(self.drawing_bytes + inside),
            human_bytes(self.drawing_bytes),
            human_bytes(inside)
        )
    }
}

/// The file name Save As writes for what was typed: the extension is added when there is none.
pub fn file_name(typed: &str) -> Result<String, String> {
    let name = typed.trim();
    if name.is_empty() {
        return Err("Type a name for the drawing.".into());
    }
    if name.contains('/') || name.contains('\\') || name == "." || name == ".." {
        return Err("A name cannot contain / or \\. Choose the folder on the left.".into());
    }
    if name.starts_with('.') {
        return Err("A name that starts with a dot would be hidden.".into());
    }
    Ok(if name.to_lowercase().ends_with(".json") {
        name.to_string()
    } else {
        format!("{name}{EXTENSION}")
    })
}

/// A drawing's name without its extension.
pub fn label(path: &Path) -> String {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    name.strip_suffix(EXTENSION)
        .or_else(|| name.strip_suffix(".json"))
        .map(str::to_string)
        .unwrap_or(name)
}

pub fn is_drawing(name: &str) -> bool {
    name.ends_with(EXTENSION)
}

/// The folders and drawings in a folder: folders first by name, then drawings newest first.
/// Hidden files and folders are left out, except `.crtalo`, which is shown (badged) when it
/// holds project drawings. The name.assets folders that belong to drawings are left out.
pub fn list(folder: &Path) -> Result<Vec<Entry>, String> {
    let read = std::fs::read_dir(folder).map_err(|e| format!("Cannot read this folder: {e}"))?;
    let mut entries = Vec::new();
    for item in read.flatten() {
        let name = item.file_name().to_string_lossy().into_owned();
        let crtalo = name == ".crtalo";
        if name.starts_with('.') && !crtalo {
            continue;
        }
        let path = item.path();
        // Follows links, so a linked folder can be opened.
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        let modified = meta.modified().ok().map(secs);
        if meta.is_dir() {
            if name.ends_with(".assets") {
                continue;
            }
            // A project folder (or `.crtalo` itself) wears its drawing count and jumps
            // straight to the drawings folder.
            let (badge, jump) = project_badge(&path, crtalo);
            entries.push(Entry {
                label: name,
                path,
                folder: true,
                modified,
                bytes: 0,
                images: 0,
                badge,
                jump,
            });
        } else if meta.is_file() && is_drawing(&name) {
            let (image_bytes, images) = folder_bytes(&assets::folder_for(&path));
            entries.push(Entry {
                label: label(&path),
                path,
                folder: false,
                modified,
                bytes: meta.len() + image_bytes,
                images,
                badge: None,
                jump: None,
            });
        }
        if entries.len() >= MAX_ENTRIES {
            break;
        }
    }
    entries.sort_by(|a, b| match (a.folder, b.folder) {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        (true, true) => a.label.to_lowercase().cmp(&b.label.to_lowercase()),
        (false, false) => b.modified.cmp(&a.modified).then(a.label.cmp(&b.label)),
    });
    Ok(entries)
}

/// A folder's project badge and drawings-folder jump: for `.crtalo` itself its `drawings`
/// folder, for any other folder its `.crtalo/drawings` when that holds drawings.
fn project_badge(path: &Path, crtalo: bool) -> (Option<String>, Option<PathBuf>) {
    let drawings = if crtalo {
        path.join("drawings")
    } else {
        let own = path.join(".crtalo");
        if !own.is_dir() {
            return (None, None);
        }
        own.join("drawings")
    };
    let count = super::projects::drawing_count(&drawings);
    if count == 0 {
        return (None, None);
    }
    (
        Some(format!(
            "Crtalo project · {count} drawing{}",
            if count == 1 { "" } else { "s" }
        )),
        Some(drawings),
    )
}

/// The bytes and number of files directly inside a folder, or nothing when it does not exist.
fn folder_bytes(folder: &Path) -> (u64, usize) {
    let Ok(read) = std::fs::read_dir(folder) else {
        return (0, 0);
    };
    read.flatten()
        .filter_map(|item| item.metadata().ok())
        .filter(|meta| meta.is_file())
        .fold((0, 0), |(bytes, count), meta| {
            (bytes + meta.len(), count + 1)
        })
}

/// The usual folders, in order: Crtalo's own, then home and the standard ones that exist.
pub fn places() -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    if let Ok(dir) = super::document::drawings_directory() {
        out.push(("Crtalo".to_string(), dir));
    }
    if let Some(dirs) = directories::UserDirs::new() {
        out.push(("Home".to_string(), dirs.home_dir().to_path_buf()));
        for (name, dir) in [
            ("Desktop", dirs.desktop_dir()),
            ("Documents", dirs.document_dir()),
            ("Downloads", dirs.download_dir()),
            ("Pictures", dirs.picture_dir()),
        ] {
            if let Some(dir) = dir.filter(|d| d.is_dir()) {
                out.push((name.to_string(), dir.to_path_buf()));
            }
        }
    }
    out
}

pub fn home() -> Option<PathBuf> {
    directories::UserDirs::new().map(|d| d.home_dir().to_path_buf())
}

/// A typed path, with ~ for the home folder.
fn expand(typed: &str) -> PathBuf {
    let typed = typed.trim();
    if (typed == "~" || typed.starts_with("~/"))
        && let Some(home) = home()
    {
        return home.join(typed.trim_start_matches('~').trim_start_matches('/'));
    }
    PathBuf::from(typed)
}

/// The path as the dialog shows it, with ~ for the home folder.
pub fn display(path: &Path) -> String {
    if let Some(home) = home()
        && let Ok(rest) = path.strip_prefix(&home)
    {
        return if rest.as_os_str().is_empty() {
            "~".into()
        } else {
            format!("~/{}", rest.display())
        };
    }
    path.display().to_string()
}

/// Whether this folder already is where drawings live: a Drawings folder, or Crtalo's own.
fn holds_drawings(folder: &Path) -> bool {
    named(folder, DRAWINGS_FOLDER)
        || super::document::drawings_directory().is_ok_and(|dir| dir == folder)
}

fn named(folder: &Path, name: &str) -> bool {
    folder
        .file_name()
        .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(name))
}

/// The folder called `name` inside `folder`, using an existing spelling of it when there is one, so
/// a `drawings` folder made by hand is not joined by a second `Drawings`.
fn subfolder(folder: &Path, name: &str) -> PathBuf {
    if let Ok(read) = std::fs::read_dir(folder) {
        for item in read.flatten() {
            if item
                .file_name()
                .to_string_lossy()
                .eq_ignore_ascii_case(name)
                && item.path().is_dir()
            {
                return item.path();
            }
        }
    }
    folder.join(name)
}

/// Where a drawing saved in `folder` really goes: a Drawings folder inside it. A folder that is
/// already a drawings folder, or Crtalo's own, is used as it is.
pub fn drawings_folder(folder: &Path) -> PathBuf {
    if holds_drawings(folder) {
        folder.to_path_buf()
    } else {
        subfolder(folder, DRAWINGS_FOLDER)
    }
}

/// Where exports of a drawing at `file` go: Exports beside the drawing's Drawings folder. An
/// unsaved drawing has no folder of its own yet, so it keeps the desktop chooser's own place.
pub fn exports_folder(file: Option<&Path>) -> Option<PathBuf> {
    let base = file.and_then(Path::parent)?.to_path_buf();
    if named(&base, EXPORTS_FOLDER) {
        return Some(base);
    }
    if named(&base, DRAWINGS_FOLDER) {
        return Some(match base.parent() {
            Some(parent) => subfolder(parent, EXPORTS_FOLDER),
            None => base.join(EXPORTS_FOLDER),
        });
    }
    Some(subfolder(&base, EXPORTS_FOLDER))
}

pub fn human_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} bytes")
    } else if b < KB * KB {
        format!("{:.0} KB", (b / KB).max(1.0))
    } else if b < KB * KB * KB {
        format!("{:.1} MB", b / KB / KB)
    } else {
        format!("{:.1} GB", b / KB / KB / KB)
    }
}

/// "just now", "5 min ago", "3 h ago", "yesterday", "4 days ago", or a date.
pub fn ago(then: u64, now: u64) -> String {
    let seconds = now.saturating_sub(then);
    match seconds {
        0..60 => "just now".into(),
        60..3_600 => format!("{} min ago", seconds / 60),
        3_600..86_400 => format!("{} h ago", seconds / 3_600),
        86_400..172_800 => "yesterday".into(),
        172_800..604_800 => format!("{} days ago", seconds / 86_400),
        _ => chrono::DateTime::from_timestamp(then as i64, 0)
            .map(|t| {
                t.with_timezone(&chrono::Local)
                    .format("%b %-d, %Y")
                    .to_string()
            })
            .unwrap_or_default(),
    }
}

/// A name in the folder no file has yet: stem, else stem-2, stem-3…
fn free_name(folder: &Path, stem: &str) -> String {
    if !folder.join(format!("{stem}{EXTENSION}")).exists() {
        return stem.to_string();
    }
    (2..1_000)
        .map(|n| format!("{stem}-{n}"))
        .find(|name| !folder.join(format!("{name}{EXTENSION}")).exists())
        .unwrap_or_else(|| stem.to_string())
}

impl AppState {
    /// Ctrl+O and File > Open: the dialog with recent drawings.
    pub fn open_file(&mut self, tx: &mut Tx) {
        self.open_files(FilesMode::Open, tx);
    }

    /// File > Merge drawing… and Compare with…: the file dialog chooses the drawing to merge in.
    pub fn merge_drawing(&mut self, tx: &mut Tx, compare: bool) {
        if self.merge.is_some() {
            self.error = Some("Finish the merge in progress first: Apply merge or Cancel".into());
            return;
        }
        self.open_files(FilesMode::Open, tx);
        if let Some(dialog) = self.files.as_mut() {
            dialog.merge_compare = Some(compare);
        }
    }

    /// Ctrl+Shift+S and File > Save as.
    pub fn save_as(&mut self, tx: &mut Tx) {
        self.open_files(FilesMode::Save, tx);
    }

    fn open_files(&mut self, mode: FilesMode, tx: &mut Tx) {
        if mode == FilesMode::Save {
            self.settle_text();
        }
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        self.reload_recents();
        self.reload_projects_index();
        self.clear_project_meta_cache();
        if mode == FilesMode::Open {
            self.fill_recent_titles();
        }
        let current_project = self
            .file
            .as_deref()
            .and_then(super::projects::project_root_for);
        let (view, folder) = match (&current_project, mode) {
            (Some(root), _) => (
                FilesView::Project(root.clone()),
                super::projects::drawings_folder(root),
            ),
            (None, FilesMode::Open)
                if self.file.is_none() && !self.projects.projects.is_empty() =>
            {
                (FilesView::Projects, self.start_folder())
            }
            _ => (FilesView::Folder, self.start_folder()),
        };
        let sort = self.projects_panel.sort;
        let project_rows = self.build_project_rows("", sort);
        let stem = self
            .file
            .as_deref()
            .map(label)
            .unwrap_or_else(|| "drawing".into());
        let mut dialog = FilesDialog {
            mode,
            view,
            project_rows,
            project_sort: sort,
            selected_project: None,
            filter_seen: String::new(),
            merge_compare: None,
            merge_picks: Vec::new(),
            folder: folder.clone(),
            back: Vec::new(),
            entries: Vec::new(),
            listing_error: None,
            previews: Vec::new(),
            folder_previews: Vec::new(),
            folder_seq: 0,
            thumbs: None,
            thumbs_seen: 0,
            thumbs_dark: self.dark.get(),
            thumb_cancel: None,
            selected: None,
            filter: TextEdit::new(""),
            save_place: default_save_place(&folder),
            save_place_explicit: false,
            name: TextEdit::new(free_name(&drawings_folder(&folder), &stem)),
            path_edit: None,
            new_folder: None,
            drawing_bytes: 0,
            image_bytes: 0,
            image_count: 0,
            external_link: TextEdit::new(""),
            external_name: TextEdit::new(self.collab_display_name()),
            error: None,
        };
        match mode {
            FilesMode::Open => {
                dialog.previews = self.previews(MAX_PREVIEWS);
                dialog.thumbs = self.thumbs_dir().map(|dir| self.assets.for_folder(dir));
            }
            FilesMode::Save => {
                dialog.drawing_bytes = serde_json::to_vec(&self.store.document)
                    .map(|b| b.len() as u64)
                    .unwrap_or(0);
                let folders = self.assets.folders();
                for name in assets::referenced(&self.store.document) {
                    if let Some(meta) = folders
                        .iter()
                        .find_map(|f| std::fs::metadata(f.join(name)).ok())
                    {
                        dialog.image_bytes += meta.len();
                        dialog.image_count += 1;
                    }
                }
            }
        }
        relist(&mut dialog);
        self.files = Some(dialog);
        self.refresh_folder_previews();
        self.popover = None;
        self.modal = Modal::Files;
        tx.focus(
            if mode == FilesMode::Open {
                FILTER_KEY
            } else {
                NAME_KEY
            },
            false,
        );
    }

    /// The current drawing's folder, else the newest recent folder that exists, else Crtalo's.
    fn start_folder(&self) -> PathBuf {
        if let Some(parent) = self.file.as_deref().and_then(Path::parent)
            && parent.is_dir()
        {
            return parent.to_path_buf();
        }
        if let Some(item) = self.recents.folders.iter().find(|i| i.path.is_dir()) {
            return item.path.clone();
        }
        super::document::drawings_directory()
            .ok()
            .or_else(home)
            .unwrap_or_else(|| PathBuf::from("/"))
    }

    /// Where preview pictures are kept: beside the recent list. None in tests and snapshots.
    pub(super) fn thumbs_dir(&self) -> Option<PathBuf> {
        self.recents_path
            .as_deref()
            .and_then(Path::parent)
            .map(|dir| dir.join("thumbnails"))
    }

    /// The first `limit` recent drawings, each with its cached preview or one drawn in the background.
    fn previews(&self, limit: usize) -> Vec<Preview> {
        self.preview_list(self.recents.files.iter().take(limit), true)
    }

    /// Previews for the given recent drawings. A drawing too large to read quickly, empty, or
    /// missing has no preview.
    fn preview_list<'a>(
        &self,
        items: impl Iterator<Item = &'a RecentItem>,
        prune: bool,
    ) -> Vec<Preview> {
        self.preview_list_with_cancel(items, Arc::new(AtomicBool::new(false)), prune)
    }

    /// As `preview_list`, with the caller's cancellation flag handed to the background
    /// worker, so superseded work stops instead of finishing into previews nobody shows.
    pub(super) fn preview_list_with_cancel<'a>(
        &self,
        items: impl Iterator<Item = &'a RecentItem>,
        cancel: Arc<AtomicBool>,
        prune: bool,
    ) -> Vec<Preview> {
        let dark = self.dark.get();
        let thumbs = self.thumbs_dir();
        let mut builder = PreviewBuilder::new(thumbs.as_deref(), dark);
        let previews = items
            .map(|item| builder.build(item.path.clone(), recent_name(item), item.at, true))
            .collect();
        builder.spawn(&self.waker, cancel, prune);
        previews
    }

    /// The recents the quick-start card offers: existing files only, most recent first,
    /// at most three. A file that has disappeared is skipped, never opened silently.
    fn quick_start_items(&self) -> Vec<RecentItem> {
        self.recents
            .files
            .iter()
            .filter(|item| item.path.is_file())
            .take(QUICK_START_RECENTS)
            .cloned()
            .collect()
    }

    fn quick_start_signature(&self) -> QuickStartPreviewSig {
        (self.quick_start_items(), self.dark.get())
    }

    /// Prepares the quick-start card's thumbnails for the current recents and theme,
    /// reusing the Open dialog's cache and background worker. Called from the poll while
    /// the card is eligible (and by tests); a no-op while the signature is unchanged, so
    /// it never draws a drawing or builds preview jobs per view frame. Loading a
    /// thumbnail only reads the drawing file; the cache lives beside the recent list.
    pub fn ensure_quick_start_previews(&mut self) {
        let sig = self.quick_start_signature();
        if self.quick_start_preview_sig.as_ref() == Some(&sig) {
            return;
        }
        if let Some(cancel) = self.quick_start_thumb_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.quick_start_thumb_cancel = Some(cancel.clone());
        self.quick_start_previews = self.preview_list_with_cancel(sig.0.iter(), cancel, false);
        self.quick_start_thumbs = self.thumbs_dir().map(|dir| self.assets.for_folder(dir));
        self.quick_start_thumbs_seen = 0;
        self.quick_start_preview_sig = Some(sig);
    }

    /// Rebuilds the preview cards for the drawings in the currently opened folder, reusing any
    /// matching recent preview and cancelling any in-flight thumbnail worker from the prior folder.
    fn refresh_folder_previews(&mut self) {
        let dark = self.dark.get();
        let thumbs = self.thumbs_dir();
        let Some(dialog) = &mut self.files else {
            return;
        };
        if let Some(cancel) = dialog.thumb_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        dialog.folder_previews.clear();
        dialog.thumbs_seen = 0;
        dialog.thumbs_dark = dark;
        if dialog.mode != FilesMode::Open {
            return;
        }
        let mut builder = PreviewBuilder::new(thumbs.as_deref(), dark);
        let mut title_reads = 0usize;
        for entry in dialog.entries.iter().filter(|e| !e.folder) {
            if let Some(existing) = dialog
                .previews
                .iter()
                .find(|p| !p.missing && p.path == entry.path)
            {
                dialog.folder_previews.push(existing.clone());
                continue;
            }
            let recent_title = self
                .recents
                .files
                .iter()
                .find(|r| r.path == entry.path)
                .map(recent_name);
            let label = match recent_title {
                Some(name) => name,
                None if title_reads < MAX_FOLDER_PREVIEW_JOBS => {
                    title_reads += 1;
                    match file_title(&entry.path).as_deref().map(str::trim) {
                        Some(title) if !title.is_empty() && title != UNTITLED => title.to_string(),
                        _ => entry.label.clone(),
                    }
                }
                None => entry.label.clone(),
            };
            let allow_job = builder.jobs.len() < MAX_FOLDER_PREVIEW_JOBS;
            let preview = builder.build(
                entry.path.clone(),
                label,
                entry.modified.unwrap_or(0),
                allow_job,
            );
            dialog.folder_previews.push(preview);
        }
        // A project folder surfaces its `.crtalo/drawings` thumbnails right here, beside the
        // drawings in the folder itself, instead of hiding them behind the `.crtalo` folder.
        let folder_now = dialog.folder.clone();
        let mut extra_paths: Vec<PathBuf> = Vec::new();
        if let Some(root) = super::projects::project_root_for_folder(&folder_now) {
            for path in super::projects::drawing_files(&super::projects::drawings_folder(&root)) {
                let listed = dialog.folder_previews.iter().any(|p| p.path == path)
                    || dialog.entries.iter().any(|e| !e.folder && e.path == path);
                if !listed {
                    extra_paths.push(path);
                }
            }
        }
        for path in extra_paths {
            let recent_title = self
                .recents
                .files
                .iter()
                .find(|r| r.path == path)
                .map(recent_name);
            let label = match recent_title {
                Some(name) => name,
                None if title_reads < MAX_FOLDER_PREVIEW_JOBS => {
                    title_reads += 1;
                    match file_title(&path).as_deref().map(str::trim) {
                        Some(title) if !title.is_empty() && title != UNTITLED => title.to_string(),
                        _ => label(&path),
                    }
                }
                None => label(&path),
            };
            let allow_job = builder.jobs.len() < MAX_FOLDER_PREVIEW_JOBS;
            let at = std::fs::metadata(&path)
                .ok()
                .and_then(|m| m.modified().ok())
                .map(secs)
                .unwrap_or(0);
            let preview = builder.build(path.clone(), label, at, allow_job);
            dialog.folder_previews.push(preview);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        dialog.thumb_cancel = Some(cancel.clone());
        builder.spawn(&self.waker, cancel, false);
    }

    /// Whether a preview was drawn or its picture loaded since the window last drew the Open
    /// dialog or the File menu. Called from the poll hook: the worker and the image loader only
    /// wake the window.
    pub(super) fn files_poll(&mut self) -> bool {
        let mut changed = false;
        let dark = self.dark.get();
        let refresh_theme = self
            .files
            .as_ref()
            .is_some_and(|d| d.mode == FilesMode::Open && d.thumbs_dark != dark);
        if refresh_theme {
            let previews = self.previews(MAX_PREVIEWS);
            if let Some(dialog) = &mut self.files {
                dialog.previews = previews;
                dialog.thumbs_dark = dark;
            }
            self.refresh_folder_previews();
            changed = true;
        }
        let mut filter_changed_projects = false;
        if let Some(dialog) = &mut self.files {
            if dialog.view == FilesView::Projects && dialog.filter.text != dialog.filter_seen {
                filter_changed_projects = true;
            }
            let progress = Self::preview_progress(&dialog.previews, dialog.thumbs.as_ref())
                + Self::preview_progress(&dialog.folder_previews, dialog.thumbs.as_ref());
            changed |= progress != dialog.thumbs_seen;
            dialog.thumbs_seen = progress;
        }
        if filter_changed_projects {
            self.refresh_dialog_projects();
            changed = true;
        }
        if self.popover == Some(Popover::FileMenu) {
            let progress = Self::preview_progress(&self.menu_previews, self.menu_thumbs.as_ref());
            changed |= progress != self.menu_thumbs_seen;
            self.menu_thumbs_seen = progress;
        }
        // The quick-start card's thumbnails: prepare them when the card becomes eligible,
        // refresh them when the recent list or theme changes, and report progress so a
        // finished thumbnail repaints the card without any other wake-up. Snapshot and
        // canvas-only runs never prepare them: the thumbnail worker draws through a
        // headless subprocess of this program, which must not recurse into preparing
        // previews of its own. While the card is hidden its worker is cancelled so a
        // dismissed card never keeps drawing thumbnails in the background.
        if self.quick_start_visible() && !self.snapshot_only && !self.canvas_only {
            // Stat the recents at most once a second: quick_start_signature hits the
            // filesystem (is_file per recent), which is wasteful every poll tick.
            let due = self
                .quick_start_last_stat
                .is_none_or(|at| at.elapsed() >= std::time::Duration::from_secs(1));
            if due {
                self.quick_start_last_stat = Some(std::time::Instant::now());
                self.ensure_quick_start_previews();
            }
            let progress = Self::preview_progress(
                &self.quick_start_previews,
                self.quick_start_thumbs.as_ref(),
            );
            changed |= progress != self.quick_start_thumbs_seen;
            self.quick_start_thumbs_seen = progress;
        } else if let Some(cancel) = self.quick_start_thumb_cancel.take() {
            cancel.store(true, std::sync::atomic::Ordering::Release);
            self.quick_start_previews.clear();
            self.quick_start_preview_sig = None;
            self.quick_start_thumbs_seen = 0;
        }
        changed
    }

    /// How far a set of previews has got: one for each preview drawn or given up on, and one more
    /// for each whose picture has loaded.
    pub(super) fn preview_progress(previews: &[Preview], thumbs: Option<&Assets>) -> u64 {
        let mut progress = 0u64;
        for preview in previews {
            let state = preview.state();
            progress += u64::from(state != THUMB_PENDING);
            if let (THUMB_READY, Some(name), Some(thumbs)) = (state, preview.thumb.get(), thumbs)
                && !matches!(thumbs.picture(name), assets::Picture::Loading)
            {
                progress += 1;
            }
        }
        progress
    }

    /// Reads the list again, so a drawing saved in another window shows here too.
    fn reload_recents(&mut self) {
        if let Some(path) = &self.recents_path {
            self.recents = Recents::load(path);
        }
    }

    /// Reads the titles of recent drawings listed before titles were kept, and saves the list if any
    /// changed. Called when the File menu or the Open dialog opens, never while a view is drawn.
    fn fill_recent_titles(&mut self) {
        if !fill_missing_titles(&mut self.recents) {
            return;
        }
        // Snapshot runs never write the list; the titles still serve their picture.
        if let (Some(path), false) = (&self.recents_path, self.snapshot_only) {
            let _ = self.recents.save(path);
        }
    }

    /// File menu opened: reads the recent list, fills in missing titles and makes the previews for
    /// the menu's rows. Only the pictures are drawn later, in the background.
    pub fn open_file_menu(&mut self) {
        self.reload_recents();
        self.fill_recent_titles();
        let items = self
            .recents
            .files
            .iter()
            .filter(|item| item.path.is_file())
            .take(MENU_RECENTS);
        self.menu_previews = self.preview_list(items, true);
        self.menu_thumbs = self.thumbs_dir().map(|dir| self.assets.for_folder(dir));
        self.menu_thumbs_seen = 0;
        self.popover = Some(Popover::FileMenu);
    }

    /// Puts a drawing that was just opened or saved at the top of the recent lists, and
    /// registers its project (when it lives in `.crtalo/drawings`) in the project index.
    pub(super) fn remember_recent(&mut self, file: &Path) {
        self.register_drawing_project(file);
        self.reload_recents();
        let title = self.store.document.meta.title.clone();
        self.recents.remember(file, &title, now_secs());
        if let Some(path) = &self.recents_path {
            // Recents are a convenience: failing to write them never stops an open or a save.
            let _ = self.recents.save(path);
        }
    }

    /// Takes a missing drawing or folder off the recent lists.
    pub fn forget_recent(&mut self, path: &Path) {
        self.reload_recents();
        self.recents.forget(path);
        if let Some(file) = &self.recents_path {
            let _ = self.recents.save(file);
        }
        if let Some(dialog) = &mut self.files {
            dialog.previews.retain(|p| p.path != path);
        }
    }

    pub fn close_files(&mut self) {
        if let Some(dialog) = &mut self.files
            && let Some(cancel) = dialog.thumb_cancel.take()
        {
            cancel.store(true, Ordering::Release);
        }
        self.files = None;
        if self.modal == Modal::Files {
            self.modal = Modal::None;
        }
    }

    pub fn open_external_dialog(&mut self, tx: &mut Tx) {
        self.open_files(FilesMode::Open, tx);
        self.files_select_external(tx);
    }

    pub fn open_projects_dialog(&mut self, tx: &mut Tx) {
        self.open_files(FilesMode::Open, tx);
        self.files_select_projects(tx);
    }

    pub fn files_select_external(&mut self, tx: &mut Tx) {
        if let Some(dialog) = &mut self.files
            && dialog.mode == FilesMode::Open
        {
            dialog.view = FilesView::External;
            dialog.path_edit = None;
            dialog.new_folder = None;
            dialog.error = None;
            self.collab.external_error = None;
            tx.focus(EXTERNAL_LINK_KEY, false);
        }
    }

    pub fn files_select_projects(&mut self, tx: &mut Tx) {
        if self.files.is_none() {
            return;
        }
        self.reload_projects_index();
        self.refresh_dialog_projects();
        if let Some(dialog) = &mut self.files {
            dialog.view = FilesView::Projects;
            dialog.path_edit = None;
            dialog.new_folder = None;
            dialog.error = None;
            dialog.selected = None;
            if dialog.selected_project.is_none() {
                dialog.selected_project = dialog.project_rows.first().map(|r| r.root.clone());
            }
        }
        tx.focus(FILTER_KEY, false);
    }

    pub fn files_select_project(&mut self, root: PathBuf) {
        if let Some(dialog) = &mut self.files {
            dialog.selected_project = Some(root);
            dialog.error = None;
        }
    }

    pub fn files_open_project(&mut self, root: PathBuf) {
        let drawings = super::projects::drawings_folder(&root);
        self.register_project_root(&root);
        let Some(dialog) = &mut self.files else {
            return;
        };
        dialog.view = FilesView::Project(root);
        dialog.selected_project = None;
        dialog.selected = None;
        dialog.filter = TextEdit::new("");
        dialog.filter_seen.clear();
        if dialog.folder != drawings {
            let previous = std::mem::replace(&mut dialog.folder, drawings.clone());
            dialog.back.push(previous);
        }
        if dialog.mode == FilesMode::Save && !dialog.save_place_explicit {
            dialog.save_place = SavePlace::ProjectDrawings;
        }
        dialog.path_edit = None;
        dialog.new_folder = None;
        dialog.error = None;
        relist(dialog);
        self.refresh_folder_previews();
    }

    pub fn files_browse_project_folder(&mut self, root: PathBuf) {
        self.files_go(root);
    }

    pub fn files_cycle_project_sort(&mut self) {
        if let Some(dialog) = &mut self.files {
            dialog.project_sort = dialog.project_sort.next();
            self.projects_panel.sort = dialog.project_sort;
        }
        self.refresh_dialog_projects();
    }

    pub(super) fn refresh_dialog_projects(&mut self) {
        let Some((query, sort)) = self
            .files
            .as_ref()
            .map(|d| (d.filter.text.clone(), d.project_sort))
        else {
            return;
        };
        let rows = self.build_project_rows(&query, sort);
        let Some(dialog) = &mut self.files else {
            return;
        };
        dialog.filter_seen = query;
        if let Some(sel) = &dialog.selected_project
            && !rows.iter().any(|r| &r.root == sel)
        {
            dialog.selected_project = rows.first().map(|r| r.root.clone());
        }
        if let FilesView::Project(root) = &dialog.view
            && !self.projects.projects.iter().any(|p| &p.root == root)
        {
            dialog.view = FilesView::Projects;
        }
        dialog.project_rows = rows;
    }

    pub fn files_paste_external_link(&mut self, tx: &mut Tx) {
        tx.request_paste();
    }

    pub fn files_go(&mut self, folder: PathBuf) {
        // Navigation discovers projects: a folder in (or holding) a project joins the index.
        if let Some(root) = super::projects::project_root_for_folder(&folder) {
            self.register_project_root(&root);
        }
        let Some(dialog) = &mut self.files else {
            return;
        };
        dialog.view = FilesView::Folder;
        if dialog.folder != folder {
            let previous = std::mem::replace(&mut dialog.folder, folder.clone());
            dialog.back.push(previous);
        }
        // Save As's unoffered default follows the folder being browsed into.
        if dialog.mode == FilesMode::Save && !dialog.save_place_explicit {
            dialog.save_place = default_save_place(&folder);
        }
        dialog.path_edit = None;
        dialog.new_folder = None;
        relist(dialog);
        self.refresh_folder_previews();
    }

    pub fn files_back(&mut self) {
        let Some(dialog) = &mut self.files else {
            return;
        };
        if matches!(dialog.view, FilesView::Project(_)) {
            dialog.view = FilesView::Projects;
            dialog.filter = TextEdit::new("");
            dialog.filter_seen.clear();
            dialog.selected = None;
            self.refresh_dialog_projects();
            return;
        }
        if let Some(folder) = dialog.back.pop() {
            dialog.view = FilesView::Folder;
            dialog.folder = folder;
            dialog.path_edit = None;
            dialog.new_folder = None;
            relist(dialog);
            self.refresh_folder_previews();
        }
    }

    pub fn files_up(&mut self) {
        let parent = self
            .files
            .as_ref()
            .and_then(|d| d.folder.parent().map(Path::to_path_buf));
        if let Some(parent) = parent {
            self.files_go(parent);
        }
    }

    pub fn files_select(&mut self, path: PathBuf) {
        let Some(dialog) = &mut self.files else {
            return;
        };
        if dialog.mode == FilesMode::Save && !path.is_dir() {
            dialog.name = TextEdit::new(label(&path));
        }
        dialog.selected = Some(path);
        dialog.error = None;
    }

    /// Double-click or Enter on a row: a folder opens, a drawing opens (Open) or lends its
    /// name (Save As).
    pub fn files_activate(&mut self, path: PathBuf) {
        if path.is_dir() {
            self.files_go(path);
            return;
        }
        match self.files.as_ref().map(|d| d.mode) {
            Some(FilesMode::Open) => self.files_open(path),
            Some(FilesMode::Save) => self.files_select(path),
            None => {}
        }
    }

    /// The Open or Save button, or Enter.
    pub fn files_confirm(&mut self) {
        let Some(dialog) = &self.files else {
            return;
        };
        if dialog.path_edit.is_some() {
            self.files_submit_path();
            return;
        }
        if dialog.new_folder.is_some() {
            self.files_create_folder();
            return;
        }
        if dialog.view == FilesView::Projects {
            if let Some(root) = dialog.selected_project.clone() {
                self.files_open_project(root);
            } else if let Some(first) = dialog.project_rows.first().map(|r| r.root.clone()) {
                self.files_open_project(first);
            }
            return;
        }
        match dialog.mode {
            FilesMode::Save => self.files_save(),
            FilesMode::Open if dialog.view == FilesView::External => {
                let link = dialog.external_link.text.trim().to_owned();
                let name = dialog.external_name.text.trim().to_owned();
                if link.is_empty() {
                    self.files_error("Paste a crtalo://join/... share link.");
                    return;
                }
                self.join_external_link(&link, (!name.is_empty()).then_some(name));
            }
            FilesMode::Open if dialog.merge_compare == Some(false) => {
                match self.merge_from_dialog(None) {
                    Ok(()) => self.close_files(),
                    Err(e) => self.files_error(e),
                }
            }
            FilesMode::Open => match dialog.selected.clone() {
                Some(path) => self.files_activate(path),
                None => self.files_error("Choose a drawing to open."),
            },
        }
    }

    pub(crate) fn files_error(&mut self, message: impl Into<String>) {
        if let Some(dialog) = &mut self.files {
            dialog.error = Some(message.into());
        }
    }

    /// Reads the drawing and closes the dialog. An already-open file focuses its existing drawing.
    pub fn files_open(&mut self, path: PathBuf) {
        if let Some(compare) = self.files.as_ref().and_then(|d| d.merge_compare) {
            let started = if compare {
                self.merge_file(path, true)
            } else {
                self.merge_from_dialog(Some(path))
            };
            match started {
                Ok(()) => self.close_files(),
                Err(e) => self.files_error(e),
            }
            return;
        }
        if let Some(index) = self.open_image_index(&path) {
            self.close_files();
            self.switch_image(index);
            return;
        }
        match self.read_for_open(&path) {
            Ok(action) => {
                self.close_files();
                self.request_document_action(action);
            }
            Err(e) => self.files_error(e),
        }
    }

    /// File > a recent drawing.
    pub fn open_recent(&mut self, path: PathBuf) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        if let Some(index) = self.open_image_index(&path) {
            self.switch_image(index);
            return;
        }
        match self.read_for_open(&path) {
            Ok(action) => self.request_document_action(action),
            Err(e) => self.error = Some(e),
        }
    }

    pub(super) fn read_for_open(&mut self, path: &Path) -> Result<DocumentAction, String> {
        match persistence::load(path) {
            Ok((document, Some(bytes))) => Ok(DocumentAction::Open {
                path: path.to_path_buf(),
                document,
                bytes: Some(bytes),
            }),
            Ok((_, None)) => Err("That drawing no longer exists.".into()),
            Err(e) => Err(e),
        }
    }

    /// Save As: the destination offered in the dialog (`SavePlace`).
    pub fn files_set_save_place(&mut self, place: SavePlace) {
        if let Some(dialog) = &mut self.files {
            dialog.save_place = place;
            dialog.save_place_explicit = true;
            dialog.error = None;
        }
    }

    pub fn files_save(&mut self) {
        let Some(dialog) = &self.files else {
            return;
        };
        let folder = dialog.folder.clone();
        let path = match dialog.target() {
            Ok(path) => path,
            Err(e) => return self.files_error(e),
        };
        if path.exists() {
            return self.files_error(
                "A file with this name is already here. Choose another name to keep it.",
            );
        }
        if !folder.is_dir()
            && let Err(e) = std::fs::create_dir_all(&folder)
        {
            return self.files_error(format!("Cannot make this folder: {e}"));
        }
        // The offered destination may be a drawings folder inside this one (a project's
        // `.crtalo/drawings`, created on first save, or the legacy Drawings subfolder).
        if let Some(parent) = path.parent()
            && !parent.is_dir()
            && let Err(e) = std::fs::create_dir_all(parent)
        {
            return self.files_error(format!("Cannot make this folder: {e}"));
        }
        match self.save_named(path.clone()) {
            Ok(()) => {
                self.close_files();
                // A guest's save to a new file is a local copy, a separate file from the shared one.
                if self.collab.is_guest_window() {
                    self.local_copy_saved(path);
                }
            }
            Err(e) => self.files_error(e),
        }
    }

    /// Ctrl+L: type a folder or a drawing's path.
    pub fn files_edit_path(&mut self, tx: &mut Tx) {
        if let Some(dialog) = &mut self.files {
            let mut shown = display(&dialog.folder);
            if !shown.ends_with('/') {
                shown.push('/');
            }
            dialog.path_edit = Some(TextEdit::new(shown));
            dialog.new_folder = None;
            tx.focus(PATH_KEY, false);
        }
    }

    pub fn files_cancel_path(&mut self) {
        if let Some(dialog) = &mut self.files {
            dialog.path_edit = None;
        }
    }

    /// A typed folder opens in the list. A typed drawing opens (Open) or names the file in its
    /// folder (Save As).
    pub fn files_submit_path(&mut self) {
        let Some(typed) = self
            .files
            .as_ref()
            .and_then(|d| d.path_edit.as_ref())
            .map(|e| e.text.clone())
        else {
            return;
        };
        if self
            .files
            .as_ref()
            .is_some_and(|d| d.mode == FilesMode::Open)
            && crate::collab::looks_like_share_link(&typed)
        {
            self.join_external_link(&typed, None);
            return;
        }
        let path = expand(&typed);
        if !path.is_absolute() {
            return self.files_error("Type a full path, starting with / or ~.");
        }
        if path.is_dir() {
            return self.files_go(path);
        }
        let mode = self.files.as_ref().map(|d| d.mode);
        match mode {
            Some(FilesMode::Open) if path.is_file() => self.files_open(path),
            Some(FilesMode::Save) if path.parent().is_some_and(Path::is_dir) => {
                let parent = path.parent().unwrap_or(&path).to_path_buf();
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.files_go(parent);
                if let Some(dialog) = &mut self.files {
                    dialog.name = TextEdit::new(name);
                }
            }
            _ => self.files_error(format!("There is no {} here.", display(&path))),
        }
    }

    pub fn files_begin_new_folder(&mut self, tx: &mut Tx) {
        if let Some(dialog) = &mut self.files {
            dialog.new_folder = Some(TextEdit::new("New folder"));
            dialog.path_edit = None;
            tx.focus(NEW_FOLDER_KEY, false);
        }
    }

    pub fn files_cancel_new_folder(&mut self) {
        if let Some(dialog) = &mut self.files {
            dialog.new_folder = None;
        }
    }

    pub fn files_create_folder(&mut self) {
        let Some(dialog) = &self.files else {
            return;
        };
        let Some(name) = dialog
            .new_folder
            .as_ref()
            .map(|e| e.text.trim().to_string())
        else {
            return;
        };
        if name.is_empty() || name.contains('/') || name == "." || name == ".." {
            return self.files_error("Type a folder name without /.");
        }
        let path = dialog.folder.join(&name);
        let made = std::fs::create_dir_all(&dialog.folder)
            .and_then(|_| std::fs::create_dir(&path))
            .map_err(|e| format!("Cannot make the folder: {e}"));
        match made {
            Ok(()) => self.files_go(path),
            Err(e) => self.files_error(e),
        }
    }

    /// "Other folder": the desktop's own folder chooser, then the list shows that folder.
    pub fn files_other_folder(&mut self, tx: &mut Tx) {
        let directory = self
            .files
            .as_ref()
            .map(|d| d.folder.clone())
            .filter(|f| f.is_dir());
        tx.open_folder(
            FileDialogOptions {
                title: "Choose a folder".into(),
                directory,
                ..Default::default()
            },
            |s: &mut AppState, result, _| match result {
                Ok(Some(folder)) => s.files_go(folder),
                Ok(None) => {}
                Err(e) => s.files_error(e.to_string()),
            },
        );
    }

    /// Moves the selection through the active list (projects or folder rows).
    pub fn files_step(&mut self, by: isize) {
        let Some(dialog) = &mut self.files else {
            return;
        };
        if dialog.view == FilesView::Projects {
            let roots: Vec<PathBuf> = dialog.project_rows.iter().map(|r| r.root.clone()).collect();
            if roots.is_empty() {
                return;
            }
            let at = dialog
                .selected_project
                .as_ref()
                .and_then(|s| roots.iter().position(|p| p == s));
            let next = match at {
                None if by > 0 => 0,
                None => roots.len() - 1,
                Some(i) => (i as isize + by).clamp(0, roots.len() as isize - 1) as usize,
            };
            let root = roots[next].clone();
            self.files_select_project(root);
            return;
        }
        let visible: Vec<PathBuf> = dialog.visible().iter().map(|e| e.path.clone()).collect();
        if visible.is_empty() {
            return;
        }
        let at = dialog
            .selected
            .as_ref()
            .and_then(|s| visible.iter().position(|p| p == s));
        let next = match at {
            None if by > 0 => 0,
            None => visible.len() - 1,
            Some(i) => (i as isize + by).clamp(0, visible.len() as isize - 1) as usize,
        };
        let path = visible[next].clone();
        self.files_select(path);
    }

    /// The dialog's own keys. They come before the text fields, which keep everything else.
    pub fn files_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let Some(dialog) = &self.files else {
            return false;
        };
        let typing_path = dialog.path_edit.is_some();
        let naming_folder = dialog.new_folder.is_some();
        let external_mode = dialog.view == FilesView::External;
        let in_project = matches!(dialog.view, FilesView::Project(_));
        let in_projects = dialog.view == FilesView::Projects;
        let filter_empty = dialog.filter.text.is_empty();
        let mode = dialog.mode;
        match &ev.key {
            Key::Escape if typing_path => self.files_cancel_path(),
            Key::Escape if naming_folder => self.files_cancel_new_folder(),
            Key::Escape => self.close_files(),
            Key::Enter => self.files_confirm(),
            Key::Up if ev.mods.alt && !in_projects && !external_mode => self.files_up(),
            Key::Left if ev.mods.alt && (in_project || !in_projects) => self.files_back(),
            Key::Up if !typing_path && !naming_folder && !external_mode => self.files_step(-1),
            Key::Down if !typing_path && !naming_folder && !external_mode => self.files_step(1),
            Key::Backspace
                if in_project && filter_empty && !typing_path && !naming_folder =>
            {
                self.files_select_projects(tx)
            }
            Key::Backspace
                if mode == FilesMode::Open
                    && !external_mode
                    && !in_projects
                    && filter_empty
                    && !typing_path
                    && !naming_folder =>
            {
                self.files_up()
            }
            Key::Command('l') => self.files_edit_path(tx),
            _ => return false,
        }
        true
    }
}

/// A preview picture to draw.
struct ThumbJob {
    path: PathBuf,
    /// The key file that will name the picture.
    key: PathBuf,
    dark: bool,
    state: Arc<AtomicU8>,
    thumb: Arc<std::sync::OnceLock<String>>,
}

struct PreviewBuilder<'a> {
    thumbs: Option<&'a Path>,
    dark: bool,
    jobs: Vec<ThumbJob>,
}

impl<'a> PreviewBuilder<'a> {
    fn new(thumbs: Option<&'a Path>, dark: bool) -> Self {
        Self {
            thumbs,
            dark,
            jobs: Vec::new(),
        }
    }

    fn build(&mut self, path: PathBuf, label: String, at: u64, allow_job: bool) -> Preview {
        let meta = std::fs::metadata(&path).ok().filter(|m| m.is_file());
        let state = Arc::new(AtomicU8::new(THUMB_NONE));
        let thumb = Arc::new(std::sync::OnceLock::new());
        if let (Some(meta), Some(dir)) = (&meta, self.thumbs) {
            let key = dir.join(thumb_key(&path, meta, self.dark));
            if let Some(name) = cached_thumbnail(&key) {
                state.store(THUMB_READY, Ordering::Release);
                let _ = thumb.set(name);
            } else if allow_job && meta.len() <= MAX_PREVIEW_BYTES {
                state.store(THUMB_PENDING, Ordering::Release);
                self.jobs.push(ThumbJob {
                    path: path.clone(),
                    key,
                    dark: self.dark,
                    state: state.clone(),
                    thumb: thumb.clone(),
                });
            }
        }
        Preview {
            label,
            at,
            missing: meta.is_none(),
            thumb,
            state,
            path,
        }
    }

    fn spawn(self, waker: &crate::ai::SharedWake, cancel: Arc<AtomicBool>, prune: bool) {
        let Some(dir) = self.thumbs.map(Path::to_path_buf) else {
            return;
        };
        if self.jobs.is_empty() && !prune {
            return;
        }
        let waker = waker.clone();
        let jobs = self.jobs;
        // One worker draws them in turn, newest first, so the window is never starved.
        let _ = std::thread::Builder::new()
            .name("crtalo-thumbnails".into())
            .spawn(move || {
                if prune {
                    prune_thumbnails(&dir);
                }
                for job in jobs {
                    if cancel.load(Ordering::Acquire) {
                        break;
                    }
                    let ok = match draw_thumbnail(&job) {
                        Ok(name) => job.thumb.set(name).is_ok(),
                        Err(_) => false,
                    };
                    job.state
                        .store(if ok { THUMB_READY } else { THUMB_NONE }, Ordering::Release);
                    crate::ai::wake(&waker);
                }
            });
    }
}

/// The key file for a drawing's preview. It changes when the drawing's file or the theme does,
/// and holds the picture's own name: pictures are named by their content, as image assets are,
/// so the window's image loader reads and checks them.
fn thumb_key(path: &Path, meta: &std::fs::Metadata, dark: bool) -> String {
    use sha2::{Digest, Sha256};
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let key = format!(
        "thumbnail-v1|{}|{modified}|{}|{dark}",
        path.display(),
        meta.len()
    );
    let hash = Sha256::digest(key.as_bytes());
    let hex: String = hash.iter().map(|b| format!("{b:02x}")).collect();
    format!("key-{hex}")
}

/// The picture a key file names, when both are still there.
fn cached_thumbnail(key: &Path) -> Option<String> {
    let name = std::fs::read_to_string(key).ok()?.trim().to_string();
    let dir = key.parent()?;
    (crate::scene::valid_asset(&name) && dir.join(&name).is_file()).then_some(name)
}

/// Draws the drawing's ink, framed to the card's proportions, with this program in snapshot
/// mode, as File > Export draws a PNG. Returns the picture's name.
fn draw_thumbnail(job: &ThumbJob) -> Result<String, String> {
    let bytes = std::fs::read(&job.path).map_err(|e| e.to_string())?;
    let document = persistence::read_document(&bytes).map_err(|e| e.to_string())?;
    document.validate()?;
    let dir = job.key.parent().ok_or("No thumbnails folder")?;
    let name = render_thumbnail(
        &document,
        &job.path,
        &assets::home_folder(&job.path, document.embed_assets),
        job.dark,
        dir,
    )?;
    persistence::atomic_write(&job.key, name.as_bytes())?;
    Ok(name)
}

/// Render the supplied snapshot using its original drawing's asset folder.
pub(super) fn render_thumbnail(
    document: &crate::scene::Document,
    path: &Path,
    asset_dir: &Path,
    dark: bool,
    dir: &Path,
) -> Result<String, String> {
    let b = crate::geometry::content_bounds(document, |_| true).ok_or("The drawing is empty")?;
    let pad = 24.0;
    let (bw, bh) = (b[2] - b[0] + 2.0 * pad, b[3] - b[1] + 2.0 * pad);
    let aspect = THUMB_PIXELS[0] as f32 / THUMB_PIXELS[1] as f32;
    let (w, h) = if bw / bh > aspect {
        (bw, bw / aspect)
    } else {
        (bh * aspect, bh)
    };
    let (x, y) = ((b[0] + b[2] - w) / 2.0, (b[1] + b[3] - h) / 2.0);
    persistence::create_private_dir(dir)?;
    let temp = dir.join(format!(".drawing-{}.png", uuid::Uuid::new_v4().simple()));
    let mut thumb =
        std::process::Command::new(crate::process::this_program().map_err(|e| e.to_string())?);
    thumb
        .arg("--headless-document")
        .arg(path)
        .args([
            "--canvas-only",
            "--plain",
            "--view",
            &[x, y, w, h].map(|n| n.to_string()).join(","),
            "--size",
            &format!("{}x{}", THUMB_PIXELS[0], THUMB_PIXELS[1]),
            "--theme",
            if dark { "dark" } else { "light" },
        ])
        .arg("--assets")
        .arg(asset_dir)
        .arg("--snap")
        .arg(&temp)
        .args(["--frames", "1", "--scale", "1"])
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("CRTALO_RECENT_FILE")
        .stdin(std::process::Stdio::null());
    crate::process::hide_console(&mut thumb);
    let output = thumb.output().map_err(|e| e.to_string())?;
    if !output.status.success() || !temp.is_file() {
        let _ = std::fs::remove_file(&temp);
        let why = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "Could not draw the preview: {}",
            why.lines().last().unwrap_or("").trim()
        ));
    }
    let stored = (|| -> Result<String, String> {
        let bytes = std::fs::read(&temp).map_err(|e| e.to_string())?;
        let name = assets::name_for(&bytes, "png");
        std::fs::rename(&temp, dir.join(&name)).map_err(|e| e.to_string())?;
        Ok(name)
    })();
    let _ = std::fs::remove_file(&temp);
    stored
}

/// Deletes previews and keys older than a month. The next Open dialog draws them again.
fn prune_thumbnails(dir: &Path) {
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    let now = SystemTime::now();
    for item in read.flatten() {
        let old = item
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| now.duration_since(t).ok())
            .is_some_and(|age| age > THUMB_MAX_AGE);
        if old {
            let _ = std::fs::remove_file(item.path());
        }
    }
}

fn relist(dialog: &mut FilesDialog) {
    dialog.selected = None;
    dialog.error = None;
    dialog.folder_seq += 1;
    if !dialog.folder.exists() {
        dialog.entries.clear();
        dialog.listing_error = None;
        return;
    }
    match list(&dialog.folder) {
        Ok(entries) => {
            dialog.entries = entries;
            dialog.listing_error = None;
        }
        Err(e) => {
            dialog.entries.clear();
            dialog.listing_error = Some(e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "crtalo-files-{name}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn recents_keep_the_newest_first_without_duplicates_and_drop_the_oldest() {
        let mut recents = Recents::default();
        for i in 0..20 {
            recents.remember(
                Path::new(&format!("/d/{}/f{i}.rune-canvas.json", i % 10)),
                "",
                i,
            );
        }
        recents.remember(Path::new("/d/3/f3.rune-canvas.json"), "", 99);
        assert_eq!(recents.files.len(), MAX_RECENT_FILES);
        assert_eq!(recents.files[0].path, Path::new("/d/3/f3.rune-canvas.json"));
        assert_eq!(
            recents.files[1].path,
            Path::new("/d/9/f19.rune-canvas.json")
        );
        assert_eq!(recents.folders.len(), MAX_RECENT_FOLDERS);
        assert_eq!(recents.folders[0].path, Path::new("/d/3"));
        assert_eq!(
            recents
                .folders
                .iter()
                .filter(|f| f.path == Path::new("/d/3"))
                .count(),
            1
        );
        recents.forget(Path::new("/d/3"));
        assert!(recents.folders.iter().all(|f| f.path != Path::new("/d/3")));
    }

    #[test]
    fn recent_entries_from_before_titles_still_load_and_show_the_file_name() {
        let old = br#"{"files":[{"path":"/d/a.rune-canvas.json","at":5}],"folders":[]}"#;
        let recents: Recents = serde_json::from_slice(old).unwrap();
        assert_eq!(recents.files[0].title, None);
        assert_eq!(recent_name(&recents.files[0]), "a");
        let untitled = RecentItem {
            path: "/d/b.rune-canvas.json".into(),
            at: 1,
            title: None,
        };
        let json = serde_json::to_string(&untitled).unwrap();
        assert!(!json.contains("title"), "{json}");
    }

    #[test]
    fn recent_name_prefers_a_real_title_and_falls_back_to_the_file_name() {
        let item = |title: Option<&str>| RecentItem {
            path: "/d/drawing.rune-canvas.json".into(),
            at: 1,
            title: title.map(str::to_string),
        };
        assert_eq!(
            recent_name(&item(Some("DigiDiggers — Tour"))),
            "DigiDiggers — Tour"
        );
        assert_eq!(recent_name(&item(Some("  Padded  "))), "Padded");
        assert_eq!(recent_name(&item(Some(""))), "drawing");
        assert_eq!(recent_name(&item(Some("   "))), "drawing");
        assert_eq!(recent_name(&item(Some(UNTITLED))), "drawing");
        assert_eq!(recent_name(&item(None)), "drawing");
    }

    #[test]
    fn missing_titles_are_read_from_their_files_and_large_files_are_not_read() {
        let dir = temp("titles");
        std::fs::create_dir_all(&dir).unwrap();
        let titled = dir.join("a.rune-canvas.json");
        std::fs::write(&titled, r#"{"meta":{"title":"Old tour"},"elements":[]}"#).unwrap();
        let big = dir.join("big.rune-canvas.json");
        std::fs::write(&big, vec![b' '; MAX_PREVIEW_BYTES as usize + 1]).unwrap();
        let gone = dir.join("gone.rune-canvas.json");
        let mut recents = Recents {
            files: vec![
                RecentItem {
                    path: titled,
                    at: 5,
                    title: None,
                },
                RecentItem {
                    path: big,
                    at: 4,
                    title: None,
                },
                RecentItem {
                    path: gone,
                    at: 3,
                    title: None,
                },
            ],
            folders: Vec::new(),
        };
        assert!(fill_missing_titles(&mut recents));
        assert_eq!(recents.files[0].title.as_deref(), Some("Old tour"));
        assert_eq!(recents.files[1].title.as_deref(), Some(""));
        assert_eq!(
            recents.files[2].title, None,
            "a missing file is left for the menu to drop"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn recents_round_trip_through_their_file() {
        let dir = temp("recents");
        let file = dir.join("recent.json");
        let mut recents = Recents::default();
        recents.remember(&dir.join("a.rune-canvas.json"), "", 5);
        recents.save(&file).unwrap();
        assert_eq!(Recents::load(&file), recents);
        assert_eq!(Recents::load(&dir.join("missing.json")), Recents::default());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn names_get_the_extension_and_unsafe_names_are_refused() {
        assert_eq!(file_name(" plan ").unwrap(), "plan.rune-canvas.json");
        assert_eq!(file_name("plan.json").unwrap(), "plan.json");
        assert_eq!(
            file_name("plan.rune-canvas.json").unwrap(),
            "plan.rune-canvas.json"
        );
        for bad in ["", "  ", "a/b", "..", ".hidden"] {
            assert!(file_name(bad).is_err(), "{bad:?}");
        }
        assert_eq!(label(Path::new("/x/plan.rune-canvas.json")), "plan");
        assert_eq!(label(Path::new("/x/old.json")), "old");
    }

    #[test]
    fn drawings_and_exports_keep_to_their_own_folders() {
        let dir = temp("folders");
        let drawings = dir.join("Drawings");
        assert_eq!(drawings_folder(&dir), drawings);
        std::fs::create_dir_all(&drawings).unwrap();
        assert_eq!(drawings_folder(&drawings), drawings);
        let nested = drawings.join("Nested");
        assert_eq!(drawings_folder(&nested), nested.join("Drawings"));

        let file = drawings.join("plan.rune-canvas.json");
        assert_eq!(exports_folder(Some(&file)), Some(dir.join("Exports")));
        let loose = dir.join("loose.rune-canvas.json");
        assert_eq!(exports_folder(Some(&loose)), Some(dir.join("Exports")));
        assert_eq!(exports_folder(None), None);

        // A hand-made lowercase folder is used as it is, not joined by a second spelling.
        std::fs::create_dir_all(dir.join("exports")).unwrap();
        assert_eq!(exports_folder(Some(&loose)), Some(dir.join("exports")));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_list_shows_folders_then_drawings_and_hides_assets_and_other_files() {
        let dir = temp("list");
        std::fs::create_dir(dir.join("zeta")).unwrap();
        std::fs::create_dir(dir.join("Alpha")).unwrap();
        std::fs::create_dir(dir.join(".hidden")).unwrap();
        std::fs::write(dir.join("plan.rune-canvas.json"), b"{}").unwrap();
        std::fs::create_dir(dir.join("plan.assets")).unwrap();
        std::fs::write(dir.join("plan.assets/sha256-x.png"), vec![0u8; 1000]).unwrap();
        std::fs::write(dir.join("notes.txt"), b"x").unwrap();
        std::fs::write(dir.join("package.json"), b"{}").unwrap();
        let entries = list(&dir).unwrap();
        let labels: Vec<_> = entries.iter().map(|e| e.label.as_str()).collect();
        assert_eq!(labels, ["Alpha", "zeta", "plan"]);
        assert_eq!(entries[2].bytes, 1002);
        assert_eq!(entries[2].images, 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn free_names_never_reuse_an_existing_drawing() {
        let dir = temp("free");
        assert_eq!(free_name(&dir, "drawing"), "drawing");
        std::fs::write(dir.join("drawing.rune-canvas.json"), b"{}").unwrap();
        std::fs::write(dir.join("drawing-2.rune-canvas.json"), b"{}").unwrap();
        assert_eq!(free_name(&dir, "drawing"), "drawing-3");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Seeds the thumbnail cache for `file` in both themes, so preparing previews in a
    /// test never spawns the background drawing worker.
    fn seed_thumbnail(dir: &Path, file: &Path) {
        let thumbs = dir.join("thumbnails");
        std::fs::create_dir_all(&thumbs).unwrap();
        let name = crate::assets::name_for(b"fake-png", "png");
        std::fs::write(thumbs.join(&name), b"fake-png").unwrap();
        let meta = std::fs::metadata(file).unwrap();
        for dark in [false, true] {
            let key = thumb_key(file, &meta, dark);
            std::fs::write(thumbs.join(key), name.as_bytes()).unwrap();
        }
    }

    #[test]
    fn quick_start_previews_skip_missing_files_cap_at_three_and_rebuild_on_a_theme_change() {
        use crate::app::tests::state;
        use std::sync::atomic::Ordering;
        let dir = temp("qs-previews");
        let item = |path: PathBuf, title: &str, at: u64| RecentItem {
            path,
            at,
            title: Some(title.to_string()),
        };
        let mut files = Vec::new();
        for name in ["a", "b", "c", "d"] {
            let path = dir.join(format!("{name}.rune-canvas.json"));
            std::fs::write(&path, b"{}").unwrap();
            seed_thumbnail(&dir, &path);
            files.push(path);
        }
        let before: Vec<Vec<u8>> = files.iter().map(|p| std::fs::read(p).unwrap()).collect();
        let mut s = state();
        s.recents_path = Some(dir.join("recent.json"));
        s.recents.files = vec![
            item(dir.join("gone.rune-canvas.json"), "Gone", 50),
            item(files[0].clone(), "Alpha", 40),
            item(files[1].clone(), "Beta", 30),
            item(files[2].clone(), "Gamma", 20),
            item(files[3].clone(), "Delta", 10),
        ];
        s.ensure_quick_start_previews();
        let paths: Vec<&Path> = s
            .quick_start_previews
            .iter()
            .map(|p| p.path.as_path())
            .collect();
        assert_eq!(
            paths,
            files[..3],
            "existing files only, most recent first, at most 3"
        );
        assert_eq!(s.quick_start_previews[0].label, "Alpha");
        assert_eq!(
            s.quick_start_previews[0].state(),
            THUMB_READY,
            "the seeded cached thumbnail is ready"
        );
        // Unchanged signature: the same previews are kept, no work is rebuilt.
        let state_arc = s.quick_start_previews[0].state.clone();
        s.ensure_quick_start_previews();
        assert!(
            Arc::ptr_eq(&state_arc, &s.quick_start_previews[0].state),
            "an unchanged recent list and theme keep the prepared previews"
        );
        // A theme change rebuilds and cancels the previous worker's flag.
        let cancel = s.quick_start_thumb_cancel.clone().expect("a worker flag");
        s.dark.set(true);
        s.ensure_quick_start_previews();
        assert!(
            cancel.load(Ordering::Acquire),
            "superseded thumbnail work is cancelled"
        );
        assert!(
            !Arc::ptr_eq(&state_arc, &s.quick_start_previews[0].state),
            "a theme change prepares fresh previews"
        );
        // Loading thumbnails read the drawings; they never wrote them.
        let after: Vec<Vec<u8>> = files.iter().map(|p| std::fs::read(p).unwrap()).collect();
        assert_eq!(
            before, after,
            "drawing files are untouched by thumbnail loading"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn quick_start_previews_list_an_oversized_drawing_without_a_thumbnail() {
        use crate::app::tests::state;
        let dir = temp("qs-oversized");
        let big = dir.join("big.rune-canvas.json");
        std::fs::write(&big, vec![b' '; MAX_PREVIEW_BYTES as usize + 1]).unwrap();
        let mut s = state();
        s.recents_path = Some(dir.join("recent.json"));
        s.recents.files = vec![RecentItem {
            path: big.clone(),
            at: 1,
            title: Some("Big".into()),
        }];
        s.ensure_quick_start_previews();
        assert_eq!(
            s.quick_start_previews.len(),
            1,
            "the drawing is still offered"
        );
        assert_eq!(
            s.quick_start_previews[0].state(),
            THUMB_NONE,
            "an oversized drawing gets the fallback tile, not a preview job"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn snapshot_poll_never_prepares_quick_start_previews() {
        use crate::app::tests::state;
        let dir = temp("qs-snapshot");
        let file = dir.join("a.rune-canvas.json");
        std::fs::write(&file, b"{}").unwrap();
        let mut s = state();
        assert!(s.snapshot_only, "the test state is a snapshot run");
        s.recents_path = Some(dir.join("recent.json"));
        s.recents.files = vec![RecentItem {
            path: file,
            at: 1,
            title: Some("A".into()),
        }];
        assert!(
            s.quick_start_visible(),
            "the card would be eligible in a window"
        );
        s.files_poll();
        assert!(
            s.quick_start_previews.is_empty(),
            "a snapshot run prepares no thumbnails (its headless subprocesses must not recurse)"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_list_shows_crtalo_badged_while_other_hidden_folders_stay_hidden() {
        let dir = temp("crtalo-list");
        let drawings = dir.join(".crtalo/drawings");
        std::fs::create_dir_all(&drawings).unwrap();
        std::fs::write(drawings.join("plan.rune-canvas.json"), b"{}").unwrap();
        std::fs::write(drawings.join("tour.rune-canvas.json"), b"{}").unwrap();
        std::fs::create_dir(dir.join(".git")).unwrap();
        std::fs::create_dir(dir.join("plain")).unwrap();
        let entries = list(&dir).unwrap();
        let labels: Vec<_> = entries.iter().map(|e| e.label.as_str()).collect();
        assert_eq!(
            labels,
            [".crtalo", "plain"],
            "only .crtalo of the hidden folders shows"
        );
        let crtalo = &entries[0];
        assert_eq!(crtalo.badge.as_deref(), Some("Crtalo project · 2 drawings"));
        assert_eq!(crtalo.jump, Some(drawings.clone()));
        assert_eq!(entries[1].badge, None);
        assert_eq!(entries[1].jump, None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_plain_folder_is_badged_when_it_holds_project_drawings() {
        let dir = temp("crtalo-badge");
        let root = dir.join("alpha");
        let drawings = root.join(".crtalo/drawings");
        std::fs::create_dir_all(&drawings).unwrap();
        std::fs::write(drawings.join("only.rune-canvas.json"), b"{}").unwrap();
        let entries = list(&dir).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].label, "alpha");
        assert_eq!(
            entries[0].badge.as_deref(),
            Some("Crtalo project · 1 drawing")
        );
        assert_eq!(entries[0].jump, Some(drawings));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn save_as_targets_the_project_current_or_drawings_folder() {
        let dir = temp("save-place");
        let root = dir.join("alpha");
        std::fs::create_dir_all(root.join(".crtalo/drawings")).unwrap();
        let dialog = |folder: PathBuf, place: SavePlace| FilesDialog {
            mode: FilesMode::Save,
            view: FilesView::Folder,
            project_rows: Vec::new(),
            project_sort: crate::app::projects::ProjectSort::Recent,
            selected_project: None,
            filter_seen: String::new(),
            merge_compare: None,
            merge_picks: Vec::new(),
            folder,
            back: Vec::new(),
            entries: Vec::new(),
            listing_error: None,
            previews: Vec::new(),
            folder_previews: Vec::new(),
            folder_seq: 0,
            thumbs: None,
            thumbs_seen: 0,
            thumbs_dark: false,
            thumb_cancel: None,
            selected: None,
            filter: TextEdit::new(""),
            name: TextEdit::new("plan"),
            save_place: place,
            save_place_explicit: true,
            path_edit: None,
            new_folder: None,
            drawing_bytes: 0,
            image_bytes: 0,
            image_count: 0,
            external_link: TextEdit::new(""),
            external_name: TextEdit::new(""),
            error: None,
        };
        assert_eq!(
            dialog(root.clone(), SavePlace::ProjectDrawings)
                .target()
                .unwrap(),
            root.join(".crtalo/drawings/plan.rune-canvas.json")
        );
        assert_eq!(
            dialog(root.clone(), SavePlace::CurrentFolder)
                .target()
                .unwrap(),
            root.join("plan.rune-canvas.json")
        );
        assert_eq!(
            dialog(root.clone(), SavePlace::DrawingsFolder)
                .target()
                .unwrap(),
            root.join("Drawings/plan.rune-canvas.json")
        );
        // A plain folder gains a project folder of its own when asked for project drawings.
        assert_eq!(
            dialog(dir.clone(), SavePlace::ProjectDrawings)
                .target()
                .unwrap(),
            dir.join(".crtalo/drawings/plan.rune-canvas.json")
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn sizes_and_times_read_as_words() {
        assert_eq!(human_bytes(900), "900 bytes");
        assert_eq!(human_bytes(48 * 1024), "48 KB");
        assert_eq!(human_bytes(1_200 * 1024), "1.2 MB");
        assert_eq!(ago(1_000, 1_030), "just now");
        assert_eq!(ago(0, 7_200), "2 h ago");
        assert_eq!(ago(0, 90_000), "yesterday");
        assert_eq!(ago(0, 3 * 86_400), "3 days ago");
    }
}
