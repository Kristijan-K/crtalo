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

/// The most versions kept beside a drawing; the oldest automatic ones go first.
pub const MAX_VERSIONS: usize = 200;
const SUFFIX: &str = ".rune-canvas.json";
const STAMP: &str = "%Y-%m-%dT%H-%M-%S";
const RESTORE_NAME: &str = "Before restore";

#[derive(Clone, Debug, PartialEq)]
pub struct Version {
    pub path: PathBuf,
    pub name: String,
    pub when: chrono::NaiveDateTime,
    pub automatic: bool,
}

#[derive(Default)]
pub struct VersionState {
    /// The History panel is open.
    pub open: bool,
    /// The versions beside the drawing, oldest first.
    pub list: Vec<Version>,
    /// The version being previewed, read-only, with its file.
    pub preview: Option<(PathBuf, Document)>,
    /// The version whose name is being edited, with the edit.
    pub renaming: Option<(PathBuf, TextEdit)>,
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
fn parse_name(file_name: &str) -> Option<(chrono::NaiveDateTime, bool)> {
    let stem = file_name.strip_suffix(SUFFIX)?;
    let (stem, automatic) = match stem.strip_suffix("-auto") {
        Some(rest) => (rest, true),
        None => (stem, false),
    };
    let (time, index) = stem.rsplit_once('-')?;
    index.parse::<u32>().ok()?;
    let when = chrono::NaiveDateTime::parse_from_str(time, STAMP).ok()?;
    Some((when, automatic))
}

/// The versions in `folder`, oldest first. Unreadable files are skipped.
pub fn list(folder: &Path) -> Vec<Version> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut versions: Vec<Version> = entries
        .flatten()
        .filter_map(|entry| {
            let file_name = entry.file_name().to_string_lossy().into_owned();
            let (when, automatic) = parse_name(&file_name)?;
            let path = entry.path();
            let (document, _) = persistence::load(&path).ok()?;
            Some(Version {
                path,
                name: document.meta.title,
                when,
                automatic,
            })
        })
        .collect();
    versions.sort_by(|a, b| a.when.cmp(&b.when).then_with(|| a.path.cmp(&b.path)));
    versions
}

/// Writes a new version into `folder` and returns its path. Never overwrites an existing file.
fn write(
    folder: &Path,
    document: &Document,
    name: &str,
    automatic: bool,
    when: chrono::NaiveDateTime,
) -> Result<PathBuf, String> {
    persistence::create_private_dir(folder)?;
    let stamp = when.format(STAMP);
    let suffix = if automatic { "-auto" } else { "" };
    let mut index = 1u32;
    loop {
        let path = folder.join(format!("{stamp}-{index}{suffix}{SUFFIX}"));
        if !path.exists() {
            let mut copy = document.clone();
            copy.meta.title = name.to_owned();
            persistence::write_private(&path, &copy)?;
            return Ok(path);
        }
        index += 1;
    }
}

/// Removes the oldest automatic versions first, then the oldest of any kind, beyond the limit.
pub fn prune(folder: &Path) {
    let mut versions = list(folder);
    while versions.len() > MAX_VERSIONS {
        let at = versions.iter().position(|v| v.automatic).unwrap_or(0);
        let gone = versions.remove(at);
        let _ = std::fs::remove_file(gone.path);
    }
}

fn rename_file(path: &Path, name: &str) -> Result<(), String> {
    let (mut document, _) = persistence::load(path)?;
    document.meta.title = name.to_owned();
    persistence::write_private(path, &document)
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
    }

    /// Writes `document` as a version and returns its name. Automatic versions are named by
    /// what made them; named ones are "Version N, HH:MM".
    fn save_version(&mut self, document: &Document, automatic: bool) -> Result<String, String> {
        let folder = self.version_folder()?;
        let now = chrono::Local::now().naive_local();
        let name = if automatic {
            RESTORE_NAME.to_owned()
        } else {
            let named = list(&folder).iter().filter(|v| !v.automatic).count();
            format!("Version {}, {}", named + 1, now.format("%H:%M"))
        };
        write(&folder, document, &name, automatic, now)?;
        prune(&folder);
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
        let document = self.store.document.clone();
        match self.save_version(&document, false) {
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
        self.refresh_versions();
    }

    pub fn close_history(&mut self) {
        self.versions.open = false;
        self.versions.renaming = None;
        self.end_preview();
    }

    /// Shows a version read-only on the canvas until the preview is closed.
    pub fn preview_version(&mut self, path: PathBuf) {
        match persistence::load(&path) {
            Ok((document, _)) => {
                self.selected.clear();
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
        let (version, _) = match persistence::load(path) {
            Ok(loaded) => loaded,
            Err(e) => {
                self.error = Some(e);
                return;
            }
        };
        let missing = assets::missing(&version, self.assets.folder());
        if !missing.is_empty() {
            self.error = Some("An image in this version is missing; restore paused".into());
            return;
        }
        let current = self.store.document.clone();
        if let Err(e) = self.save_version(&current, true) {
            self.error = Some(e);
            return;
        }
        // The drawing keeps its own title, paper and palette; the version supplies the content.
        let mut next = version;
        next.meta = current.meta.clone();
        next.viewport = current.viewport.clone();
        self.versions.preview = None;
        self.commit(next);
        self.refresh_versions();
        if self.error.is_none() {
            self.status = "Restored a version · Undo goes back".into();
        }
    }

    pub fn begin_rename_version(&mut self, path: PathBuf, current: &str) {
        self.versions.renaming = Some((path, TextEdit::new(current)));
    }

    pub fn finish_rename_version(&mut self) {
        let Some((path, edit)) = self.versions.renaming.take() else {
            return;
        };
        let name = edit.text.trim().to_owned();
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
        let versions = super::list(&super::history_folder(s.file.as_ref().unwrap()));
        assert_eq!(versions.len(), 2);
        assert!(versions[0].when <= versions[1].when);
        assert!(versions[0].name.starts_with("Version 1, "));
        assert!(versions[1].name.starts_with("Version 2, "));
        assert!(!versions[0].automatic);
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
        let versions = super::list(&super::history_folder(s.file.as_ref().unwrap()));
        assert!(
            versions
                .iter()
                .any(|v| v.automatic && v.name == "Before restore")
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
    fn renaming_changes_the_name_without_touching_the_content() {
        let dir = temp("rename");
        let mut s = saved(&dir);
        s.save_version_now();
        let path = super::list(&super::history_folder(s.file.as_ref().unwrap()))[0]
            .path
            .clone();
        s.begin_rename_version(path.clone(), "Version 1");
        s.versions.renaming.as_mut().unwrap().1.text = "  Before the hand-off  ".into();
        s.finish_rename_version();
        let versions = super::list(&super::history_folder(s.file.as_ref().unwrap()));
        assert_eq!(versions[0].name, "Before the hand-off");
        assert_eq!(versions[0].path, path);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn at_most_the_limit_is_kept_and_automatic_ones_go_first() {
        let dir = temp("prune");
        let folder = super::history_folder(&dir.join("plan.rune-canvas.json"));
        std::fs::create_dir_all(&folder).unwrap();
        let doc = Document::default();
        let when = chrono::NaiveDate::from_ymd_opt(2026, 12, 4)
            .unwrap()
            .and_hms_opt(10, 0, 0)
            .unwrap();
        // One automatic version, then the limit's worth of named ones, all older than now.
        super::write(&folder, &doc, "auto", true, when).unwrap();
        for n in 0..super::MAX_VERSIONS {
            let at = when + chrono::Duration::minutes(n as i64 + 1);
            super::write(&folder, &doc, &format!("v{n}"), false, at).unwrap();
        }
        super::prune(&folder);
        let kept = super::list(&folder);
        assert_eq!(kept.len(), super::MAX_VERSIONS);
        assert!(kept.iter().all(|v| !v.automatic));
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
