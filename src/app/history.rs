//! Named versions of a saved drawing. Each one is a document kept beside the drawing in
//! `<stem>.history/<timestamp>-<n>.rune-canvas.json`; automatic ones (made before a restore)
//! end in `-auto`. A version's name is its document's title. Images stay in the shared assets
//! folder, so a version only refers to them. Preview shows a version read-only; Restore makes the
//! version the drawing's content in one undo step, after saving a "Before restore" version.
use super::{AppState, Modal};
use crate::assets;
use crate::persistence;
use crate::scene::Document;
use rune::TextEdit;
use std::path::{Path, PathBuf};

/// Bound the number of version documents and UI rows loaded for any one page.
pub const PAGE_SIZE: usize = 6;
const SUFFIX: &str = ".rune-canvas.json";
const STAMP: &str = "%Y-%m-%dT%H-%M-%S";
const RESTORE_NAME: &str = "Before restore";

#[derive(Clone, Debug, PartialEq)]
pub struct Version {
    pub path: PathBuf,
    /// Loaded only while this version's page is open.
    pub name: Option<String>,
    pub when: chrono::NaiveDateTime,
    pub automatic: bool,
    sequence: u32,
}

#[derive(Default)]
pub struct VersionState {
    /// The History panel is open.
    pub open: bool,
    /// The versions beside the drawing, oldest first.
    pub list: Vec<Version>,
    /// The current page, zero being the newest page.
    pub page: usize,
    /// The version being previewed, read-only, with its file.
    pub preview: Option<(PathBuf, Document)>,
    /// The version whose name is being edited.
    pub renaming: Option<PathBuf>,
    /// Lives beyond dismissal: Rune can blur the old input on its following frame.
    pub rename_edit: TextEdit,
}

impl VersionState {
    pub fn pages(&self) -> usize {
        self.list.len().div_ceil(PAGE_SIZE).max(1)
    }

    pub fn visible(&self) -> impl Iterator<Item = &Version> {
        self.list
            .iter()
            .rev()
            .skip(self.page * PAGE_SIZE)
            .take(PAGE_SIZE)
    }

    /// Names live inside the documents. Open only this page, not the whole history.
    fn load_page(&mut self) {
        let skip = self.page * PAGE_SIZE;
        for version in self.list.iter_mut().rev().skip(skip).take(PAGE_SIZE) {
            if version.name.is_none() {
                version.name = Some(match load_version(&version.path) {
                    Ok(document) => document.meta.title,
                    _ => "Unavailable version".into(),
                });
            }
        }
    }
}

/// `<stem>.history` beside the drawing file.
pub fn history_folder(file: &Path) -> PathBuf {
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stem = name
        .strip_suffix(SUFFIX)
        .map(str::to_owned)
        .or_else(|| file.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "drawing".into());
    file.parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!("{stem}.history"))
}

/// The time and whether it is automatic, from a version's file name.
fn parse_name(file_name: &str) -> Option<(chrono::NaiveDateTime, u32, bool)> {
    let stem = file_name.strip_suffix(SUFFIX)?;
    let (stem, automatic) = match stem.strip_suffix("-auto") {
        Some(rest) => (rest, true),
        None => (stem, false),
    };
    let (time, index) = stem.rsplit_once('-')?;
    let index = index.parse::<u32>().ok()?;
    let when = chrono::NaiveDateTime::parse_from_str(time, STAMP).ok()?;
    Some((when, index, automatic))
}

/// The versions in `folder`, oldest first. Building the index never reads document bodies;
/// a missing or damaged document stays visible and reports an error when used.
pub fn list(folder: &Path) -> Vec<Version> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut versions: Vec<Version> = entries
        .flatten()
        .filter_map(|entry| {
            let file_name = entry.file_name().to_string_lossy().into_owned();
            let (when, sequence, automatic) = parse_name(&file_name)?;
            let path = entry.path();
            if !entry.file_type().ok()?.is_file() {
                return None;
            }
            Some(Version {
                path,
                name: None,
                when,
                automatic,
                sequence,
            })
        })
        .collect();
    versions.sort_by(|a, b| {
        a.when
            .cmp(&b.when)
            .then_with(|| a.sequence.cmp(&b.sequence))
            .then_with(|| a.path.cmp(&b.path))
    });
    versions
}

/// Writes a new version into `folder` and returns its path. Never overwrites an existing file.
/// Takes the document by value: it is the caller's own copy, so no second full clone is made just
/// to put the version's name on it.
fn write(
    folder: &Path,
    mut document: Document,
    name: &str,
    automatic: bool,
    when: chrono::NaiveDateTime,
    images: &[PathBuf],
) -> Result<PathBuf, String> {
    persistence::create_private_dir(folder)?;
    let stamp = when.format(STAMP);
    let suffix = if automatic { "-auto" } else { "" };
    let mut index = 1u32;
    loop {
        let path = folder.join(format!("{stamp}-{index}{suffix}{SUFFIX}"));
        if !path.exists() {
            document.meta.title = name.to_owned();
            persistence::write_private(&path, &persistence::embedded(&document, images)?)?;
            return Ok(path);
        }
        index += 1;
    }
}

/// Unlike opening a new drawing, a version must already exist.
fn load_version(path: &Path) -> Result<Document, String> {
    let (document, bytes) = persistence::load(path)?;
    bytes.ok_or_else(|| format!("Version no longer exists: {}", path.display()))?;
    Ok(document)
}

fn rename_file(path: &Path, name: &str) -> Result<(), String> {
    let mut document = load_version(path)?;
    document.meta.title = name.to_owned();
    persistence::write_private(path, &persistence::embedded(&document, &[])?)
}

impl AppState {
    fn version_folder(&self) -> Result<PathBuf, String> {
        let file = self
            .file
            .as_ref()
            .ok_or("Save this drawing first to keep named versions.")?;
        Ok(history_folder(file))
    }

    /// Reloads the History panel's list; empty for an unsaved drawing.
    pub fn refresh_versions(&mut self) {
        self.versions.list = self
            .version_folder()
            .map(|folder| list(&folder))
            .unwrap_or_default();
        self.versions.page = self.versions.page.min(self.versions.pages() - 1);
        self.versions.load_page();
    }

    pub fn history_older(&mut self) {
        if self.versions.page + 1 < self.versions.pages() {
            self.history_page(self.versions.page + 1);
        }
    }

    pub fn history_newer(&mut self) {
        if self.versions.page > 0 {
            self.history_page(self.versions.page - 1);
        }
    }

    pub fn history_first(&mut self) {
        self.history_page(0);
    }

    pub fn history_last(&mut self) {
        self.history_page(self.versions.pages() - 1);
    }

    fn history_page(&mut self, page: usize) {
        let skip = self.versions.page * PAGE_SIZE;
        for version in self
            .versions
            .list
            .iter_mut()
            .rev()
            .skip(skip)
            .take(PAGE_SIZE)
        {
            version.name = None;
        }
        self.versions.page = page;
        self.versions.renaming = None;
        self.versions.load_page();
    }

    /// Writes `document` as a version and returns its name. Automatic versions are named by
    /// what made them; named ones are "Version N, HH:MM". The document is the caller's copy and
    /// is written as given apart from the view: one clone per save, not one per step.
    fn save_version(&mut self, mut document: Document, automatic: bool) -> Result<String, String> {
        let folder = self.version_folder()?;
        let now = chrono::Local::now().naive_local();
        let name = if automatic {
            RESTORE_NAME.to_owned()
        } else {
            let named = list(&folder).iter().filter(|v| !v.automatic).count();
            format!("Version {}, {}", named + 1, now.format("%H:%M"))
        };
        // A version keeps the view the file keeps, as the drawing itself does.
        document.viewport = self.file_viewport.clone();
        write(
            &folder,
            document,
            &name,
            automatic,
            now,
            &self.assets.folders(),
        )?;
        if self.versions.open {
            self.refresh_versions();
        }
        Ok(name)
    }

    /// Ctrl+Alt+S: saves a named version of the drawing as it is now.
    pub fn save_version_now(&mut self) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        match self.save_version(self.store.document.clone(), false) {
            Ok(name) => self.status = format!("Saved {name}"),
            Err(e) => self.error = Some(e),
        }
    }

    pub fn open_history(&mut self) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        self.popover = None;
        self.versions.open = true;
        self.versions.page = 0;
        self.refresh_versions();
    }

    pub fn close_history(&mut self) {
        self.versions.open = false;
        self.versions.renaming = None;
        self.end_preview();
    }

    /// Shows a version read-only on the canvas until the preview is closed.
    pub fn preview_version(&mut self, path: PathBuf) {
        match load_version(&path) {
            Ok(document) => {
                self.selected.clear();
                self.region = None;
                self.status = "Previewing a version · Esc to return".into();
                self.versions.preview = Some((path, document));
            }
            Err(e) => self.error = Some(e),
        }
    }

    pub fn end_preview(&mut self) {
        if self.versions.preview.take().is_some() {
            self.status = "Back to the drawing".into();
        }
    }

    /// Makes a version the drawing's content, as one undo step. The drawing's current content is
    /// first saved as a "Before restore" version, so the restore itself can be undone later.
    pub fn restore_version(&mut self, path: &Path) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let version = match load_version(path) {
            Ok(loaded) => loaded,
            Err(e) => {
                self.error = Some(e);
                return;
            }
        };
        // A version a newer build wrote would bring in what this build cannot keep.
        if let Some(message) = crate::scene::read_only_refusal(&version) {
            self.error = Some(message);
            return;
        }
        let missing = assets::missing_in(&version, &self.assets.folders());
        if !missing.is_empty() {
            self.error = Some("An image in this version is missing; restore paused".into());
            return;
        }
        let current = self.store.document.clone();
        // The drawing keeps its own title, paper and palette; the version supplies the content.
        let mut next = version;
        next.meta = current.meta.clone();
        next.viewport = current.viewport.clone();
        next.embed_assets = current.embed_assets;
        // The current content is kept as an automatic version first. `current` is handed over:
        // it is no longer needed once its title and view are on `next`.
        if let Err(e) = self.save_version(current, true) {
            self.error = Some(e);
            return;
        }
        self.versions.preview = None;
        self.commit(next);
        self.refresh_versions();
        if self.error.is_none() {
            self.status = "Restored a version · Undo goes back".into();
        }
    }

    pub fn begin_rename_version(&mut self, path: PathBuf, current: &str) {
        self.versions.rename_edit = TextEdit::new(current);
        self.versions.renaming = Some(path);
    }

    pub fn finish_rename_version(&mut self) {
        let Some(path) = self.versions.renaming.take() else {
            return;
        };
        let name = self.versions.rename_edit.text.trim().to_owned();
        if name.is_empty() {
            return;
        }
        if let Err(e) = rename_file(&path, &name) {
            self.error = Some(e);
        }
        self.refresh_versions();
    }
}

#[cfg(test)]
mod tests {
    use crate::app::tests::{rect_at, state};
    use crate::app::{AppState, Modal};
    use crate::scene::{Document, Store};
    use std::path::PathBuf;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "opendraw-history-{name}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A saved drawing in `dir` with one rectangle, the way a person would have it open.
    fn saved(dir: &std::path::Path) -> AppState {
        let file = dir.join("plan.rune-canvas.json");
        let mut s = state();
        s.file = Some(file);
        let mut doc = Document::default();
        doc.elements.push(rect_at("first", 0.0, 0.0));
        s.store = Store::new(doc).unwrap();
        s
    }

    #[test]
    fn older_than_forty_versions_are_reachable_in_the_panel() {
        use crate::app::tests::rt_for;

        let dir = temp("paged-panel");
        let mut s = saved(&dir);
        let folder = super::history_folder(s.file.as_ref().unwrap());
        std::fs::create_dir_all(&folder).unwrap();
        let base = chrono::NaiveDate::from_ymd_opt(2026, 1, 1)
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap();
        let mut oldest = PathBuf::new();
        for n in 0..55 {
            let when = base + chrono::Duration::minutes(n);
            let path = folder.join(format!("{}-1.rune-canvas.json", when.format(super::STAMP)));
            let mut document = s.store.document.clone();
            document.meta.title = format!("Version {n}");
            std::fs::write(&path, serde_json::to_vec(&document).unwrap()).unwrap();
            if n == 0 {
                oldest = path;
            }
        }
        let mut changed = s.store.document.clone();
        changed.elements.push(rect_at("later", 300.0, 0.0));
        s.commit(changed);
        s.open_history();
        let mut rt = rt_for(s);
        fn click(rt: &mut rune::Runtime<AppState>, key: &str) {
            let [x, y, w, h] = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("{key} must be accessible"))
                .rect;
            rt.pointer_down(x + w / 2.0, y + h / 2.0);
            rt.pointer_up(x + w / 2.0, y + h / 2.0);
            rt.frame(0.02);
        }
        let row_key = format!("history-row-{}", oldest.display());
        for _ in 0..55 {
            if rt
                .elements()
                .iter()
                .any(|e| e.key.as_deref() == Some(&row_key))
            {
                break;
            }
            click(&mut rt, "history-older");
        }
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some(&row_key))
        );
        click(&mut rt, "history-first");
        assert!(
            !rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some(&row_key))
        );
        click(&mut rt, "history-last");
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some(&row_key))
        );
        click(&mut rt, &format!("history-preview-{}", oldest.display()));
        assert_eq!(rt.state.drawn_document().elements.len(), 1);
        assert_eq!(rt.state.store.document.elements.len(), 2);
        click(&mut rt, "history-back");
        click(
            &mut rt,
            &format!("history-rename-button-{}", oldest.display()),
        );
        click(&mut rt, &format!("history-rename-{}", oldest.display()));
        rt.state.versions.rename_edit.replace_text("Old plan");
        rt.key(rune::KeyEvent {
            key: rune::Key::Enter,
            mods: rune::Mods::default(),
        });
        rt.frame(0.02);
        assert_eq!(
            crate::persistence::load(&oldest).unwrap().0.meta.title,
            "Old plan"
        );
        click(&mut rt, &format!("history-restore-{}", oldest.display()));
        assert_eq!(rt.state.store.document.elements.len(), 1);
        assert!(rt.state.store.undo());
        assert_eq!(rt.state.store.document.elements.len(), 2);
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 56);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn thousands_of_versions_remain_listed_and_saving_does_not_delete_them() {
        use std::fs::{File, OpenOptions};

        let dir = temp("large-list");
        let mut s = saved(&dir);
        let folder = super::history_folder(s.file.as_ref().unwrap());
        std::fs::create_dir_all(&folder).unwrap();
        let bytes = serde_json::to_vec(&s.store.document).unwrap();
        let base = chrono::NaiveDate::from_ymd_opt(2026, 1, 1)
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap();
        for n in 0..2_000 {
            let when = base + chrono::Duration::seconds(n);
            let path = folder.join(format!("{}-1.rune-canvas.json", when.format(super::STAMP)));
            std::fs::write(&path, &bytes).unwrap();
            if n == 0 {
                // This off-page file is deliberately larger than the document limit. Listing
                // must use filenames rather than opening and validating all document bodies.
                let file: File = OpenOptions::new().write(true).open(path).unwrap();
                file.set_len(20 * 1024 * 1024 + 1).unwrap();
            }
        }
        s.open_history();
        assert_eq!(s.versions.list.len(), 2_000);
        assert_eq!(
            s.versions.list.iter().filter(|v| v.name.is_some()).count(),
            super::PAGE_SIZE
        );
        assert!(s.versions.list[0].name.is_none());
        s.history_last();
        assert_eq!(
            s.versions.visible().last().unwrap().path,
            s.versions.list[0].path
        );
        assert_eq!(
            s.versions.list[0].name.as_deref(),
            Some("Unavailable version")
        );
        assert!(
            s.versions.list.iter().filter(|v| v.name.is_some()).count() <= super::PAGE_SIZE * 2
        );
        s.save_version_now();
        assert!(s.error.is_none());
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2_001);
        assert_eq!(s.versions.list.len(), 2_001);
        let old_version = s.versions.list[1].path.clone();
        s.restore_version(&old_version);
        assert!(s.error.is_none());
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2_002);
        assert_eq!(s.versions.list.len(), 2_002);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_short_window_can_scroll_each_page_and_change_page_while_renaming() {
        let dir = temp("short-panel");
        let mut s = saved(&dir);
        let folder = super::history_folder(s.file.as_ref().unwrap());
        std::fs::create_dir_all(&folder).unwrap();
        let bytes = serde_json::to_vec(&s.store.document).unwrap();
        let base = chrono::NaiveDate::from_ymd_opt(2026, 1, 1)
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap();
        for n in 0..12 {
            let when = base + chrono::Duration::minutes(n);
            let path = folder.join(format!("{}-1.rune-canvas.json", when.format(super::STAMP)));
            std::fs::write(path, &bytes).unwrap();
        }
        s.open_history();
        let latest = s.versions.list.last().unwrap().path.clone();
        let mut rt = rune::Runtime::new(
            s,
            crate::view::view,
            (900.0, 600.0),
            rune::Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.frame(0.0);
        fn rect(rt: &rune::Runtime<AppState>, key: &str) -> [f32; 4] {
            rt.elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap()
                .rect
        }
        fn click(rt: &mut rune::Runtime<AppState>, key: &str) {
            let [x, y, w, h] = rect(rt, key);
            rt.pointer_down(x + w / 2.0, y + h / 2.0);
            rt.pointer_up(x + w / 2.0, y + h / 2.0);
            rt.frame(0.02);
        }
        let [_, y, _, h] = rect(&rt, "history-panel");
        assert!(y + h <= 550.0, "panel must stay above the bottom controls");
        click(
            &mut rt,
            &format!("history-rename-button-{}", latest.display()),
        );
        assert!(rt.state.versions.renaming.is_some());
        click(&mut rt, "history-older");
        assert!(rt.state.versions.renaming.is_none());
        let first = rt.state.versions.visible().next().unwrap().path.clone();
        let key = format!("history-row-{}", first.display());
        let before_y = rect(&rt, &key)[1];
        let viewport = rt.state.store.document.viewport.clone();
        let [x, y, w, h] = rect(&rt, "history-scroll");
        rt.wheel(x + w / 2.0, y + h / 2.0, -500.0);
        for _ in 0..80 {
            rt.frame(0.016);
        }
        assert!(rect(&rt, &key)[1] < before_y - 10.0, "the list must scroll");
        assert_eq!(
            rt.state.store.document.viewport, viewport,
            "scrolling the list must not pan the drawing"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_history_folder_sits_beside_the_drawing() {
        let folder = super::history_folder(&PathBuf::from("/x/plan.rune-canvas.json"));
        assert_eq!(folder, PathBuf::from("/x/plan.history"));
    }

    #[test]
    fn saved_versions_are_listed_oldest_first_with_names_and_times() {
        let dir = temp("list");
        let mut s = saved(&dir);
        s.save_version_now();
        s.commit(s.store.document.clone());
        let mut next = s.store.document.clone();
        next.elements.push(rect_at("second", 300.0, 0.0));
        s.commit(next);
        s.save_version_now();
        s.open_history();
        let versions = &s.versions.list;
        assert_eq!(versions.len(), 2);
        assert!(versions[0].when <= versions[1].when);
        assert!(
            versions[0]
                .name
                .as_deref()
                .unwrap()
                .starts_with("Version 1, ")
        );
        assert!(
            versions[1]
                .name
                .as_deref()
                .unwrap()
                .starts_with("Version 2, ")
        );
        assert!(!versions[0].automatic);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn versions_saved_in_the_same_second_are_sorted_by_numeric_sequence() {
        let dir = temp("same-second");
        let mut s = saved(&dir);
        let folder = super::history_folder(s.file.as_ref().unwrap());
        std::fs::create_dir_all(&folder).unwrap();
        let bytes = serde_json::to_vec(&s.store.document).unwrap();
        for n in 1..=60 {
            std::fs::write(
                folder.join(format!("2026-01-01T10-00-00-{n}.rune-canvas.json")),
                &bytes,
            )
            .unwrap();
        }
        s.open_history();
        assert!(
            s.versions
                .visible()
                .next()
                .unwrap()
                .path
                .ends_with("2026-01-01T10-00-00-60.rune-canvas.json")
        );
        s.history_last();
        assert!(
            s.versions
                .visible()
                .last()
                .unwrap()
                .path
                .ends_with("2026-01-01T10-00-00-1.rune-canvas.json")
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_unsaved_drawing_has_no_versions_and_says_so() {
        let mut s = state();
        s.save_version_now();
        assert!(s.error.is_some());
        s.open_history();
        assert!(s.versions.list.is_empty());
    }

    #[test]
    fn restore_is_one_undo_step_and_first_saves_the_current_content() {
        let dir = temp("restore");
        let mut s = saved(&dir);
        s.save_version_now();
        let version = s.versions.list.len();
        assert_eq!(version, 0);
        s.open_history();
        let saved_path = super::list(&super::history_folder(s.file.as_ref().unwrap()))[0]
            .path
            .clone();
        // Change the drawing after the version was saved.
        let mut next = s.store.document.clone();
        next.elements.push(rect_at("later", 500.0, 0.0));
        s.commit(next);
        assert_eq!(s.store.document.elements.len(), 2);

        s.restore_version(&saved_path);
        assert_eq!(s.store.document.elements.len(), 1);
        assert_eq!(s.store.document.elements[0].id, "first");
        assert!(s.error.is_none());
        // The current content was kept as an automatic version named "Before restore".
        let versions = &s.versions.list;
        assert!(
            versions
                .iter()
                .any(|v| v.automatic && v.name.as_deref() == Some("Before restore"))
        );
        // One undo step returns to the content just before the restore.
        assert!(s.store.undo());
        assert_eq!(s.store.document.elements.len(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn preview_is_read_only_until_closed() {
        let dir = temp("preview");
        let mut s = saved(&dir);
        s.save_version_now();
        let path = super::list(&super::history_folder(s.file.as_ref().unwrap()))[0]
            .path
            .clone();
        let mut next = s.store.document.clone();
        next.elements.push(rect_at("later", 500.0, 0.0));
        s.commit(next);
        s.preview_version(path);
        assert!(s.versions.preview.is_some());
        assert_eq!(s.drawn_document().elements.len(), 1);
        let before = s.store.document.clone();
        let mut edited = s.store.document.clone();
        edited.elements.clear();
        s.commit(edited);
        assert_eq!(s.store.document, before);
        s.end_preview();
        assert!(matches!(s.modal, Modal::None));
        assert_eq!(s.drawn_document().elements.len(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_version_deleted_after_listing_cannot_be_restored_as_a_blank_drawing() {
        let dir = temp("deleted-version");
        let mut s = saved(&dir);
        s.save_version_now();
        s.open_history();
        let path = s.versions.list[0].path.clone();
        std::fs::remove_file(&path).unwrap();
        let before = s.store.document.clone();
        s.restore_version(&path);
        assert_eq!(s.store.document, before);
        assert!(s.error.is_some());
        assert!(super::list(&super::history_folder(s.file.as_ref().unwrap())).is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn renaming_changes_the_name_without_touching_the_content() {
        let dir = temp("rename");
        let mut s = saved(&dir);
        s.save_version_now();
        let path = super::list(&super::history_folder(s.file.as_ref().unwrap()))[0]
            .path
            .clone();
        s.begin_rename_version(path.clone(), "Version 1");
        s.versions.rename_edit.text = "  Before the hand-off  ".into();
        s.finish_rename_version();
        let versions = &s.versions.list;
        assert_eq!(versions[0].name.as_deref(), Some("Before the hand-off"));
        assert_eq!(versions[0].path, path);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn escape_cancels_a_version_rename_and_keeps_the_name() {
        let dir = temp("rename-escape");
        let mut s = saved(&dir);
        s.save_version_now();
        s.open_history();
        let path = s.versions.list[0].path.clone();
        let before = s.versions.list[0].name.clone();
        s.begin_rename_version(path.clone(), "Version 1");
        let mut rt = rune::Runtime::new(
            s,
            crate::view::view,
            (900.0, 600.0),
            rune::Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.frame(0.0);
        let [x, y, w, h] = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(&format!("history-rename-{}", path.display())))
            .unwrap()
            .rect;
        rt.pointer_down(x + w / 2.0, y + h / 2.0);
        rt.pointer_up(x + w / 2.0, y + h / 2.0);
        rt.frame(0.02);
        rt.key(rune::KeyEvent {
            key: rune::Key::Text("x".into()),
            mods: rune::Mods::default(),
        });
        rt.frame(0.02);
        assert_eq!(rt.state.versions.rename_edit.text, "Version 1x");
        rt.key(rune::KeyEvent {
            key: rune::Key::Escape,
            mods: rune::Mods::default(),
        });
        rt.frame(0.02);
        assert!(
            rt.state.versions.renaming.is_none(),
            "Escape closes the version rename"
        );
        assert_eq!(rt.state.versions.list[0].name, before);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_history_folder_is_private() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir = temp("private");
            let mut s = saved(&dir);
            s.save_version_now();
            let folder = super::history_folder(s.file.as_ref().unwrap());
            let mode = std::fs::metadata(&folder).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o700);
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
}
