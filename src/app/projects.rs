//! The Crtalo project index: folders that hold a `.crtalo/drawings` folder, remembered across
//! runs in `projects.json` beside the recent list. A project is registered when a drawing in it
//! is opened or saved (in the editor or by the headless service), when the Open dialog navigates
//! into it, and by a background scan of the configured home roots. Removing a project here only
//! drops it from the list; its files stay where they are. See `view/projects_panel.rs`.
use super::files::{self, Preview, RecentItem};
use super::{AppState, document};
use rune::TextEdit;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Folders in a scan root that never hold a project worth finding.
const SKIP_DIRS: &[&str] = &[
    "node_modules",
    "target",
    "build",
    "dist",
    "out",
    "vendor",
    "__pycache__",
];
const MAX_SCAN_DEPTH: usize = 5;
const MAX_SCAN_DIRS: usize = 20_000;
/// The scan roots offered in Settings, as typed (with `~` for home).
pub const DEFAULT_SCAN_ROOTS: [&str; 3] = ["~/dev", "~/Documents", "~/Desktop"];

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct ProjectRecord {
    /// The project folder: the one holding `.crtalo`.
    pub root: PathBuf,
    #[serde(default)]
    pub favorite: bool,
    /// Seconds since 1970 when a drawing here was last opened or saved; 0 when only discovered.
    #[serde(default)]
    pub last_opened: u64,
}

impl ProjectRecord {
    /// The folder's own name, or its whole path for a root folder.
    pub fn name(&self) -> String {
        self.root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.root.display().to_string())
    }
}

/// One project row in the explorer: the record plus what its drawings folder holds right now.
pub struct ProjectRow {
    pub root: PathBuf,
    pub name: String,
    pub favorite: bool,
    pub count: usize,
    /// Seconds since 1970 of the newest drawing, else of the drawings folder itself.
    pub modified: u64,
    /// Drawing titles seen when the rows were built, for search.
    pub titles: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProjectSort {
    #[default]
    Recent,
    Name,
    MostDrawings,
}

impl ProjectSort {
    pub fn next(self) -> Self {
        match self {
            Self::Recent => Self::Name,
            Self::Name => Self::MostDrawings,
            Self::MostDrawings => Self::Recent,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Recent => "Recent",
            Self::Name => "Name",
            Self::MostDrawings => "Most drawings",
        }
    }
}

/// Cached disk metadata for one project so search/sort/favorite never stall the UI thread.
#[derive(Clone, Debug, Default)]
struct ProjectMeta {
    count: usize,
    modified: u64,
    titles: Vec<String>,
}

/// The Projects explorer's window state. The rows are rebuilt only on open, refresh, search or
/// sort changes and index edits, never per view frame.
#[derive(Default)]
pub struct ProjectsPanel {
    pub open: bool,
    pub query: TextEdit,
    pub sort: ProjectSort,
    /// The project whose drawings grid is showing; None lists the projects.
    pub selected: Option<PathBuf>,
    pub rows: Vec<ProjectRow>,
    /// The selected project's drawing previews, and the folder they were built for.
    pub previews: Vec<Preview>,
    pub previews_for: Option<PathBuf>,
    pub thumbs: Option<crate::assets::Assets>,
    pub thumbs_seen: u64,
    thumbs_dark: bool,
    thumb_cancel: Option<Arc<AtomicBool>>,
    /// Per-project cached count, newest mtime, and drawing titles for in-memory filtering.
    meta_cache: HashMap<PathBuf, ProjectMeta>,
    /// Metadata precomputed by the background scan thread, drained on poll when the scan finishes.
    scan_meta: Arc<Mutex<Option<HashMap<PathBuf, ProjectMeta>>>>,
    /// True while a background scan runs; the poll watches it fall to reload the index.
    pub scanning: Arc<AtomicBool>,
    scan_running_seen: bool,
    /// The query the current rows were filtered by; the poll rebuilds when it changes, so
    /// search narrows live as the person types.
    rows_query: String,
}

impl Drop for ProjectsPanel {
    fn drop(&mut self) {
        if let Some(cancel) = self.thumb_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
    }
}

/// The persistent index. `removed` tombstones keep a removed project out of later scans until
/// it is opened or saved in again.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct ProjectIndex {
    #[serde(default)]
    pub projects: Vec<ProjectRecord>,
    #[serde(default)]
    pub removed: Vec<PathBuf>,
}

impl ProjectIndex {
    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        crate::migrate::write_allowed()?;
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        crate::persistence::atomic_write(path, &bytes)
    }

    /// Adds the project (clearing any tombstone). Returns whether anything changed.
    pub fn register(&mut self, root: &Path, now: u64) -> bool {
        let before = self.removed.len();
        self.removed.retain(|r| r != root);
        let cleared = self.removed.len() != before;
        if let Some(record) = self.projects.iter_mut().find(|p| p.root == root) {
            if now > record.last_opened {
                record.last_opened = now;
                return true;
            }
            return cleared;
        }
        self.projects.push(ProjectRecord {
            root: root.to_path_buf(),
            favorite: false,
            last_opened: now,
        });
        true
    }

    /// Drops the project from the list and tombstones it, so a scan does not bring it straight
    /// back. No file is touched.
    pub fn remove(&mut self, root: &Path) {
        self.projects.retain(|p| p.root != root);
        if !self.removed.iter().any(|r| r == root) {
            self.removed.push(root.to_path_buf());
        }
    }

    pub fn set_favorite(&mut self, root: &Path, favorite: bool) {
        if let Some(record) = self.projects.iter_mut().find(|p| p.root == root) {
            record.favorite = favorite;
        }
    }

    /// Merges scan results and index additions from another copy (the background scanner).
    /// Tombstoned folders are skipped and existing favorites and open times win.
    pub fn merge(&mut self, other: &ProjectIndex) {
        for record in &other.projects {
            if self.removed.iter().any(|r| r == &record.root) {
                continue;
            }
            match self.projects.iter_mut().find(|p| p.root == record.root) {
                Some(existing) => {
                    existing.last_opened = existing.last_opened.max(record.last_opened);
                }
                None => self.projects.push(record.clone()),
            }
        }
    }
}

/// The home folder itself is never a project root: its `.crtalo` is the app-data folder
/// (recent list, project index, and the global drawings library), so counting it would make
/// every folder under home look like it lives in a project rooted at home.
fn is_home_dir(path: &Path) -> bool {
    directories::UserDirs::new().is_some_and(|d| d.home_dir() == path)
}

/// `<root>/.crtalo/drawings`.
pub fn drawings_folder(root: &Path) -> PathBuf {
    root.join(".crtalo").join("drawings")
}

/// The project root a drawing file belongs to: its `<root>/.crtalo/drawings` folder's project.
/// A path in `.crtalo/drawings` itself resolves the same way.
pub fn project_root_for(path: &Path) -> Option<PathBuf> {
    // A drawing file's project is its drawings folder's project; the drawings folder itself
    // resolves the same way.
    let drawings = if path
        .file_name()
        .is_some_and(|n| files::is_drawing(&n.to_string_lossy()))
    {
        path.parent()?
    } else {
        path
    };
    if !named(drawings, "drawings") {
        return None;
    }
    let crtalo = drawings.parent().filter(|p| named(p, ".crtalo"))?;
    let root = crtalo.parent().map(Path::to_path_buf)?;
    if is_home_dir(&root) { None } else { Some(root) }
}

fn named(path: &Path, name: &str) -> bool {
    path.file_name()
        .is_some_and(|n| n.to_string_lossy() == name)
}

/// The project root containing `folder` (itself or an ancestor holding `.crtalo/drawings`),
/// for Save As and navigation discovery. A `.crtalo/drawings` folder resolves to its root.
pub fn project_root_for_folder(folder: &Path) -> Option<PathBuf> {
    let mut at = Some(folder);
    while let Some(dir) = at {
        if named(dir, "drawings") && dir.parent().is_some_and(|p| named(p, ".crtalo")) {
            if let Some(root) = dir.parent()?.parent().map(Path::to_path_buf)
                && !is_home_dir(&root)
            {
                return Some(root);
            }
        } else if drawings_folder(dir).is_dir() && !is_home_dir(dir) {
            return Some(dir.to_path_buf());
        }
        at = dir.parent();
    }
    None
}

/// Where Save As puts a drawing in the project's own folder: the project's
/// `.crtalo/drawings`, or a new one inside `folder` when it is not in a project yet.
pub fn project_drawings_folder(folder: &Path) -> PathBuf {
    if named(folder, "drawings") && folder.parent().is_some_and(|p| named(p, ".crtalo")) {
        return folder.to_path_buf();
    }
    match project_root_for_folder(folder) {
        Some(root) => drawings_folder(&root),
        None => drawings_folder(folder),
    }
}

/// The drawing files directly inside a drawings folder, newest first, paired with their mtime so
/// callers never stat each file repeatedly during sorting or stats calculation.
fn drawing_files_with_mtime(drawings: &Path) -> Vec<(PathBuf, u64)> {
    let Ok(read) = std::fs::read_dir(drawings) else {
        return Vec::new();
    };
    let mut files: Vec<(PathBuf, u64)> = read
        .flatten()
        .filter(|item| {
            item.file_type().is_ok_and(|t| t.is_file())
                && files::is_drawing(&item.file_name().to_string_lossy())
        })
        .map(|item| {
            let path = item.path();
            let mtime = modified_secs(&path);
            (path, mtime)
        })
        .collect();
    files.sort_by_key(|(_, mtime)| std::cmp::Reverse(*mtime));
    files
}

/// The drawing files directly inside a drawings folder, newest first.
pub fn drawing_files(drawings: &Path) -> Vec<PathBuf> {
    drawing_files_with_mtime(drawings)
        .into_iter()
        .map(|(path, _)| path)
        .collect()
}

pub fn drawing_count(drawings: &Path) -> usize {
    let Ok(read) = std::fs::read_dir(drawings) else {
        return 0;
    };
    read.flatten()
        .filter(|item| {
            item.file_type().is_ok_and(|t| t.is_file())
                && files::is_drawing(&item.file_name().to_string_lossy())
        })
        .count()
}

fn modified_secs(path: &Path) -> u64 {
    std::fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn load_project_meta(root: &Path) -> ProjectMeta {
    let drawings = drawings_folder(root);
    let files = drawing_files_with_mtime(&drawings);
    let count = files.len();
    let modified = files
        .first()
        .map(|(_, mtime)| *mtime)
        .unwrap_or_else(|| modified_secs(&drawings));
    let titles = files
        .iter()
        .take(50)
        .filter_map(|(p, _)| files::file_title(p))
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .collect();
    ProjectMeta {
        count,
        modified,
        titles,
    }
}

/// A project's drawing count and newest drawing time (the drawings folder's own time when it
/// holds no drawing).
pub fn project_stats(root: &Path) -> (usize, u64) {
    let drawings = drawings_folder(root);
    let files = drawing_files_with_mtime(&drawings);
    let count = files.len();
    let modified = files
        .first()
        .map(|(_, mtime)| *mtime)
        .unwrap_or_else(|| modified_secs(&drawings));
    (count, modified)
}

/// Every project under the roots: a folder holding `.crtalo/drawings` with at least one
/// drawing. Hidden folders (other than the `.crtalo` being looked for), dependency and build
/// folders, and symlinks are never descended into.
pub fn scan_roots(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut visited = 0usize;
    let mut stack: Vec<(PathBuf, usize)> = roots
        .iter()
        .filter(|r| r.is_dir())
        .map(|r| (r.clone(), 0))
        .collect();
    while let Some((dir, depth)) = stack.pop() {
        visited += 1;
        if visited > MAX_SCAN_DIRS {
            break;
        }
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        for item in read.flatten() {
            let Ok(kind) = item.file_type() else {
                continue;
            };
            if kind.is_symlink() || !kind.is_dir() {
                continue;
            }
            let name = item.file_name().to_string_lossy().into_owned();
            let path = item.path();
            if name == ".crtalo" {
                if drawing_count(&path.join("drawings")) > 0 && !is_home_dir(&dir) {
                    found.push(dir.clone());
                }
                continue;
            }
            if name.starts_with('.') || SKIP_DIRS.contains(&name.as_str()) {
                continue;
            }
            if depth < MAX_SCAN_DEPTH {
                stack.push((path, depth + 1));
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

/// The scan roots in force: the configured list, or the defaults when nothing is configured.
pub fn effective_scan_roots(configured: &[String]) -> Vec<String> {
    if configured.is_empty() {
        DEFAULT_SCAN_ROOTS.iter().map(|r| r.to_string()).collect()
    } else {
        configured.to_vec()
    }
}

/// The typed scan roots with `~` expanded, existing folders only.
pub fn expand_roots(typed: &[String]) -> Vec<PathBuf> {
    let home = directories::UserDirs::new().map(|d| d.home_dir().to_path_buf());
    typed
        .iter()
        .filter_map(|root| {
            let root = root.trim();
            if root == "~" {
                home.clone()
            } else if let Some(rest) = root.strip_prefix("~/") {
                home.as_ref().map(|h| h.join(rest))
            } else if root.starts_with('/') {
                Some(PathBuf::from(root))
            } else {
                None
            }
        })
        .filter(|root| root.is_dir())
        .collect()
}

/// Where the shared project index lives: `$CRTALO_PROJECT_INDEX`, else `projects.json` in the
/// app data folder.
pub fn default_index_path() -> PathBuf {
    if let Some(path) = std::env::var_os("CRTALO_PROJECT_INDEX") {
        return PathBuf::from(path);
    }
    #[cfg(test)]
    if document::test_data_dir().is_none() {
        // Tests that never set up a data folder must not touch the real index.
        return std::env::temp_dir().join("crtalo-test-projects.json");
    }
    document::app_data().join("projects.json")
}

/// Registers a just-saved or just-opened drawing file in the shared index, when it lives in a
/// project's drawings folder. Best-effort: the index is a convenience and never stops the save
/// or open that earned it. The headless service calls this after every project save.
pub fn register_drawing_file(path: &Path) {
    #[cfg(test)]
    if document::test_data_dir().is_none() && std::env::var_os("CRTALO_PROJECT_INDEX").is_none() {
        return;
    }
    let Some(root) = project_root_for(path) else {
        return;
    };
    let index_path = default_index_path();
    let mut index = ProjectIndex::load(&index_path);
    if index.register(&root, files::now_secs()) {
        let _ = index.save(&index_path);
    }
}

impl AppState {
    /// The window's own index path: beside the recent list, under the same conditions.
    pub(super) fn save_projects_index(&self) {
        if let Some(path) = &self.projects_path {
            let _ = self.projects.save(path);
        }
    }

    fn reload_projects_index(&mut self) {
        if let Some(path) = &self.projects_path {
            self.projects = ProjectIndex::load(path);
        }
    }

    /// Registers a project folder the person is working in (navigation, open, save). In-memory
    /// only in tests and snapshots, like the recent list.
    pub(super) fn register_project_root(&mut self, root: &Path) {
        if self.projects.register(root, files::now_secs()) {
            self.save_projects_index();
            if self.projects_panel.open {
                self.rebuild_project_rows();
            }
        }
    }

    /// Registers the project a drawing file belongs to, if any.
    pub(super) fn register_drawing_project(&mut self, file: &Path) {
        if let Some(root) = project_root_for(file) {
            self.register_project_root(&root);
        }
    }

    pub fn toggle_projects_panel(&mut self) {
        if self.projects_panel.open {
            self.close_projects_panel();
        } else {
            self.open_projects_panel();
        }
    }

    pub fn open_projects_panel(&mut self) {
        self.reload_projects_index();
        self.projects_panel.meta_cache.clear();
        let current = self.file.as_deref().and_then(project_root_for);
        if self.projects_panel.selected.is_none() {
            self.projects_panel.selected = current;
        }
        self.rebuild_project_rows();
        if let Some(root) = self.projects_panel.selected.clone() {
            self.build_project_previews(&root);
        }
        self.projects_panel.open = true;
    }

    pub fn close_projects_panel(&mut self) {
        if let Some(cancel) = self.projects_panel.thumb_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        self.projects_panel.open = false;
    }

    /// Rebuilds the explorer's rows from the index using cached per-project metadata so search
    /// keystrokes, sort toggles, and favorite changes filter purely in memory.
    pub fn rebuild_project_rows(&mut self) {
        let query = self.projects_panel.query.text.trim().to_lowercase();
        self.projects_panel.rows_query = self.projects_panel.query.text.clone();
        let mut rows: Vec<ProjectRow> = Vec::new();
        for record in &self.projects.projects {
            let meta = self
                .projects_panel
                .meta_cache
                .entry(record.root.clone())
                .or_insert_with(|| load_project_meta(&record.root));
            let row = ProjectRow {
                root: record.root.clone(),
                name: record.name(),
                favorite: record.favorite,
                count: meta.count,
                modified: meta.modified,
                titles: meta.titles.clone(),
            };
            if !query.is_empty() {
                let haystacks = [
                    row.name.to_lowercase(),
                    files::display(&row.root).to_lowercase(),
                    row.root.to_string_lossy().to_lowercase(),
                ];
                let hits = haystacks.iter().any(|h| h.contains(&query))
                    || row.titles.iter().any(|t| t.to_lowercase().contains(&query));
                if !hits {
                    continue;
                }
            }
            rows.push(row);
        }
        let sort = self.projects_panel.sort;
        rows.sort_by(|a, b| {
            b.favorite
                .cmp(&a.favorite)
                .then_with(|| match sort {
                    ProjectSort::Recent => b.modified.cmp(&a.modified),
                    ProjectSort::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                    ProjectSort::MostDrawings => b.count.cmp(&a.count),
                })
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        self.projects_panel.rows = rows;
    }

    /// Shows a project's drawings grid in the panel, with background thumbnails.
    pub fn projects_open_project(&mut self, root: PathBuf) {
        self.projects_panel.selected = Some(root.clone());
        self.build_project_previews(&root);
    }

    pub fn projects_back(&mut self) {
        self.projects_panel.selected = None;
        self.projects_panel.previews.clear();
        self.projects_panel.previews_for = None;
    }

    fn build_project_previews(&mut self, root: &Path) {
        if let Some(cancel) = self.projects_panel.thumb_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        let drawings = drawings_folder(root);
        let all_files = drawing_files_with_mtime(&drawings);
        let count = all_files.len();
        let modified = all_files
            .first()
            .map(|(_, at)| *at)
            .unwrap_or_else(|| modified_secs(&drawings));
        let mut titles = Vec::new();
        let items: Vec<RecentItem> = all_files
            .into_iter()
            .take(48)
            .map(|(path, at)| {
                let title = files::file_title(&path);
                if let Some(t) = title.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
                    titles.push(t.to_string());
                }
                RecentItem { at, title, path }
            })
            .collect();
        self.projects_panel.meta_cache.insert(
            root.to_path_buf(),
            ProjectMeta {
                count,
                modified,
                titles,
            },
        );
        let cancel = Arc::new(AtomicBool::new(false));
        self.projects_panel.thumb_cancel = Some(cancel.clone());
        self.projects_panel.previews = self.preview_list_with_cancel(items.iter(), cancel, false);
        self.projects_panel.thumbs = self.thumbs_dir().map(|dir| self.assets.for_folder(dir));
        self.projects_panel.thumbs_seen = 0;
        self.projects_panel.thumbs_dark = self.dark.get();
        self.projects_panel.previews_for = Some(root.to_path_buf());
    }

    pub fn projects_toggle_favorite(&mut self, root: &Path) {
        let favorite = self
            .projects
            .projects
            .iter()
            .find(|p| p.root == root)
            .is_some_and(|p| !p.favorite);
        self.projects.set_favorite(root, favorite);
        self.save_projects_index();
        self.rebuild_project_rows();
    }

    /// Removes the project from the index only. Its folder and drawings are left untouched.
    pub fn projects_remove(&mut self, root: &Path) {
        self.projects.remove(root);
        self.save_projects_index();
        if self.projects_panel.selected.as_deref() == Some(root) {
            self.projects_back();
        }
        self.rebuild_project_rows();
    }

    /// Opens the project folder in the file manager.
    pub fn projects_reveal(&mut self, root: &Path) {
        let mut command = std::process::Command::new("xdg-open");
        command.arg(root).stdin(std::process::Stdio::null());
        crate::process::hide_console(&mut command);
        match command.spawn() {
            Ok(_) => self.status = format!("Opened {}", root.display()),
            Err(e) => self.error = Some(format!("Cannot open the folder: {e}")),
        }
    }

    /// Starts a background scan of the configured roots (unless one is already running) and
    /// turns the panel's scanning flag on. The poll reloads the index when it finishes.
    pub fn scan_projects_now(&mut self) {
        let flag = self.projects_panel.scanning.clone();
        if flag.swap(true, Ordering::AcqRel) {
            return;
        }
        self.projects_panel.scan_running_seen = true;
        let roots = expand_roots(&effective_scan_roots(&self.settings.project_scan_roots));
        let index_path = self
            .projects_path
            .clone()
            .unwrap_or_else(default_index_path);
        let waker = self.waker.clone();
        let scan_meta = self.projects_panel.scan_meta.clone();
        let _ = std::thread::Builder::new()
            .name("crtalo-project-scan".into())
            .spawn(move || {
                let mut index = ProjectIndex::load(&index_path);
                let now = files::now_secs();
                let mut found = ProjectIndex::default();
                for root in scan_roots(&roots) {
                    let _ = found.register(&root, now);
                }
                // register() stamps last_opened; a scan discovery is not an open, so clear it
                // back: merge keeps the in-index time (max) either way and 0 marks "found".
                for record in found.projects.iter_mut() {
                    record.last_opened = 0;
                }
                index.merge(&found);
                let _ = index.save(&index_path);
                // Precompute metadata off the UI thread so rebuild_project_rows never stalls.
                let mut meta_map = HashMap::with_capacity(index.projects.len());
                for record in &index.projects {
                    meta_map.insert(record.root.clone(), load_project_meta(&record.root));
                }
                if let Ok(mut slot) = scan_meta.lock() {
                    *slot = Some(meta_map);
                }
                flag.store(false, Ordering::Release);
                crate::ai::wake(&waker);
            });
    }

    /// Poll hook beside `files_poll`: starts the one background scan a launch owes (when enabled),
    /// reloads the index when a scan finishes, and reports thumbnail progress in the grid.
    pub(super) fn projects_poll(&mut self) -> bool {
        let mut changed = false;
        // Only a window with a persisted index auto-scans: without one (tests, snapshots)
        // a scan finishing mid-interaction would surface as a spurious change, and there
        // is nowhere to keep its results. The Scan now buttons still work anywhere.
        if !self.snapshot_only
            && !self.canvas_only
            && self.projects_path.is_some()
            && self.settings.project_scan_enabled
            && !self.projects_scan_started
            && !self.projects_panel.scanning.load(Ordering::Acquire)
        {
            self.projects_scan_started = true;
            self.scan_projects_now();
        }
        let running = self.projects_panel.scanning.load(Ordering::Acquire);
        if self.projects_panel.scan_running_seen && !running {
            self.projects_panel.scan_running_seen = false;
            self.reload_projects_index();
            if let Ok(mut slot) = self.projects_panel.scan_meta.lock()
                && let Some(meta_map) = slot.take()
            {
                self.projects_panel.meta_cache = meta_map;
            }
            if self.projects_panel.open {
                self.rebuild_project_rows();
            }
            changed = true;
        }
        if self.projects_panel.open {
            if self.projects_panel.query.text != self.projects_panel.rows_query {
                self.rebuild_project_rows();
                changed = true;
            }
            if let Some(root) = self.projects_panel.selected.clone()
                && self.projects_panel.thumbs_dark != self.dark.get()
            {
                self.build_project_previews(&root);
                changed = true;
            }
            let progress = Self::preview_progress(
                &self.projects_panel.previews,
                self.projects_panel.thumbs.as_ref(),
            );
            changed |= progress != self.projects_panel.thumbs_seen;
            self.projects_panel.thumbs_seen = progress;
        }
        changed
    }

    /// Settings > Files & recovery: the background-scan switch. Saves at once, like smart snap.
    pub fn toggle_project_scan(&mut self) {
        let on = !self.settings.project_scan_enabled;
        if self.snapshot_only || self.canvas_only {
            self.settings.project_scan_enabled = on;
            return;
        }
        let mut next = self.settings.clone();
        next.project_scan_enabled = on;
        match next.save() {
            Ok(()) => {
                self.settings = next;
                if on {
                    self.projects_scan_started = false;
                }
            }
            Err(error) => self.error = Some(format!("Settings: {error}")),
        }
    }

    /// Settings > Files & recovery: include or drop one of the offered scan roots.
    pub fn toggle_project_scan_root(&mut self, root: &str) {
        let mut roots = self.settings.project_scan_roots.clone();
        if roots.iter().any(|r| r == root) {
            roots.retain(|r| r != root);
        } else {
            roots.push(root.to_string());
        }
        if self.snapshot_only || self.canvas_only {
            self.settings.project_scan_roots = roots;
            return;
        }
        let mut next = self.settings.clone();
        next.project_scan_roots = roots;
        match next.save() {
            Ok(()) => {
                self.settings = next;
                self.projects_scan_started = false;
            }
            Err(error) => self.error = Some(format!("Settings: {error}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "crtalo-projects-{name}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn project(root: &Path, drawings: &[&str]) {
        let dir = drawings_folder(root);
        std::fs::create_dir_all(&dir).unwrap();
        for name in drawings {
            std::fs::write(dir.join(format!("{name}.rune-canvas.json")), b"{}").unwrap();
        }
    }

    #[test]
    fn project_roots_resolve_from_drawings_files_folders_and_save_targets() {
        let root = PathBuf::from("/work/alpha");
        let file = root.join(".crtalo/drawings/plan.rune-canvas.json");
        assert_eq!(project_root_for(&file), Some(root.clone()));
        assert_eq!(
            project_root_for(&root.join(".crtalo/drawings")),
            Some(root.clone())
        );
        assert_eq!(project_root_for(&root.join("notes.txt")), None);
        assert_eq!(project_root_for_folder(&root), None);
        assert_eq!(
            project_root_for_folder(&root.join(".crtalo/drawings")),
            Some(root.clone())
        );
        assert_eq!(
            project_drawings_folder(&root),
            root.join(".crtalo/drawings")
        );
        let dir = temp("roots");
        project(&dir, &["plan"]);
        assert_eq!(project_root_for_folder(&dir), Some(dir.clone()));
        assert_eq!(project_stats(&dir).0, 1);
        std::fs::remove_dir_all(dir).unwrap();
        // The home folder's own `.crtalo/drawings` is the global library, not a project:
        // it must not make every folder under home a project folder.
        let home = directories::UserDirs::new()
            .unwrap()
            .home_dir()
            .to_path_buf();
        assert_eq!(
            project_root_for(&home.join(".crtalo/drawings/plan.rune-canvas.json")),
            None
        );
        assert_eq!(
            project_root_for_folder(&home.join(".crtalo/drawings")),
            None
        );
    }

    #[test]
    fn the_index_registers_dedups_tombstones_removed_projects_and_keeps_favorites() {
        let mut index = ProjectIndex::default();
        assert!(index.register(Path::new("/work/alpha"), 10));
        assert!(!index.register(Path::new("/work/alpha"), 5));
        assert!(index.register(Path::new("/work/alpha"), 20));
        index.set_favorite(Path::new("/work/alpha"), true);
        index.remove(Path::new("/work/alpha"));
        assert!(
            !index
                .projects
                .iter()
                .any(|r| r.root == Path::new("/work/alpha"))
        );
        let mut scanned = ProjectIndex::default();
        scanned.register(Path::new("/work/alpha"), 0);
        index.merge(&scanned);
        assert!(
            !index
                .projects
                .iter()
                .any(|r| r.root == Path::new("/work/alpha")),
            "a scan must not resurrect a removed project"
        );
        assert!(
            index.register(Path::new("/work/alpha"), 30),
            "opening or saving in it again clears the tombstone"
        );
        assert_eq!(index.projects[0].last_opened, 30);
        assert!(
            !index.projects[0].favorite,
            "a fresh registration is not a favorite"
        );
    }

    #[test]
    fn the_index_round_trips_through_its_file() {
        let dir = temp("roundtrip");
        let file = dir.join("projects.json");
        let mut index = ProjectIndex::default();
        index.register(Path::new("/work/beta"), 7);
        index.set_favorite(Path::new("/work/beta"), true);
        index.save(&file).unwrap();
        assert_eq!(ProjectIndex::load(&file), index);
        assert_eq!(
            ProjectIndex::load(&dir.join("gone.json")),
            ProjectIndex::default()
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn scanning_finds_projects_and_skips_hidden_dependency_build_and_linked_folders() {
        let base = temp("scan");
        project(&base.join("alpha"), &["one"]);
        project(&base.join("group/beta"), &["two", "three"]);
        // An empty drawings folder is not a project worth listing.
        std::fs::create_dir_all(drawings_folder(&base.join("empty"))).unwrap();
        // Hidden, dependency and build folders are never descended into.
        project(&base.join(".hidden/secret"), &["x"]);
        project(&base.join("app/node_modules/pkg"), &["x"]);
        project(&base.join("app/target/out"), &["x"]);
        // A symlink to a project is not followed.
        #[cfg(unix)]
        std::os::unix::fs::symlink(base.join("alpha"), base.join("linked")).unwrap();
        let found = scan_roots(std::slice::from_ref(&base));
        assert_eq!(
            found,
            vec![base.join("alpha"), base.join("group/beta")],
            "found: {found:?}"
        );
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn rows_search_name_path_and_titles_favorites_first_then_sort() {
        use crate::app::tests::state;
        let base = temp("rows");
        let alpha = base.join("alpha");
        let beta = base.join("beta");
        project(&alpha, &["plan"]);
        std::fs::write(
            drawings_folder(&alpha).join("plan.rune-canvas.json"),
            br#"{"meta":{"title":"Harbour ferry"},"elements":[]}"#,
        )
        .unwrap();
        project(&beta, &["a", "b", "c"]);
        let mut s = state();
        s.projects.register(&alpha, 10);
        s.projects.register(&beta, 20);
        s.projects.set_favorite(&beta, true);
        s.rebuild_project_rows();
        let names: Vec<_> = s
            .projects_panel
            .rows
            .iter()
            .map(|r| r.name.as_str())
            .collect();
        assert_eq!(names, ["beta", "alpha"], "favorites first");
        assert_eq!(s.projects_panel.rows[1].count, 1);
        // Search by drawing title.
        s.projects_panel.query = TextEdit::new("harbour");
        s.rebuild_project_rows();
        assert_eq!(s.projects_panel.rows.len(), 1);
        assert_eq!(s.projects_panel.rows[0].name, "alpha");
        // Search by path.
        s.projects_panel.query = TextEdit::new("beta");
        s.rebuild_project_rows();
        assert_eq!(s.projects_panel.rows.len(), 1);
        s.projects_panel.sort = ProjectSort::MostDrawings;
        s.projects_panel.query = TextEdit::new("");
        s.rebuild_project_rows();
        assert_eq!(s.projects_panel.rows[0].name, "beta");
        std::fs::remove_dir_all(base).unwrap();
    }
}
