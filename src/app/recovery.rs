//! Recovery for untitled drawings. While an untitled drawing has changes it is copied, every 30
//! seconds and on close, to the private recovery folder as `untitled-<pid>-<id>.rune-canvas.json`
//! with its images beside it. The next start with no file offers the newest copy left by a window
//! that is no longer running: Recover loads it as an untitled drawing, Discard moves it to
//! `recovery/trash`, where it is deleted after seven days. Saving the drawing removes its copy.
use super::document::app_data;
use super::{AppState, UNSAVED_STATUS};
use crate::assets::{self, Assets};
use crate::persistence;
use crate::scene::Store;
use chrono::{DateTime, Local, NaiveDateTime};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How long an untitled drawing's change waits before it is copied.
pub const INTERVAL: Duration = Duration::from_secs(30);
const TRASH_DAYS: u64 = 7;
const PREFIX: &str = "untitled-";
const SUFFIX: &str = ".rune-canvas.json";

#[derive(Default)]
pub struct RecoveryState {
    /// This window's copy of its untitled drawing, once one has been written.
    pub path: Option<PathBuf>,
    /// The revision last copied, so an unchanged drawing is not copied again.
    written: Option<u64>,
    /// When the first change since the last copy was seen; the copy is due 30 seconds later.
    due: Option<Instant>,
    /// The banner's offer: the newest copy left by a window that is gone.
    pub offer: Option<Offer>,
    /// The last close request kept the window open because nothing could be kept. Another one
    /// closes the window anyway.
    pub refused_close: bool,
    /// The close-time copies were already made by the close request, so the close hook makes none.
    pub kept_for_close: bool,
}

#[derive(Clone, Debug)]
pub struct Offer {
    pub path: PathBuf,
    pub when: NaiveDateTime,
}

pub fn recovery_dir() -> PathBuf {
    app_data().join("recovery")
}

/// Where a window's copies at close go, first choice first: the recovery folder, then the
/// per-user runtime folder, then a folder of this process in the system temp directory. Each is
/// private to this user, and the first that takes the copy is the one named on stderr.
pub fn close_recovery_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![recovery_dir()];
    if let Some(runtime) = crate::paths::PathEnv::current().xdg_runtime_dir {
        dirs.push(runtime.join("crtalo-recovery"));
    }
    dirs.push(std::env::temp_dir().join(format!("crtalo-recovery-{}", std::process::id())));
    dirs
}

/// Where the start looks for copies left by a window that is gone: the recovery folder and every
/// close-time fallback that can hold one. Temp fallbacks of other processes are included only when
/// they belong to this user, as the recovery folder does.
pub fn recovery_search_dirs() -> Vec<PathBuf> {
    let mut dirs = close_recovery_dirs();
    // The last one is this process's own temp fallback; others' are found by name below.
    dirs.pop();
    let temp = std::env::temp_dir();
    if let Ok(entries) = std::fs::read_dir(&temp) {
        let mut found: Vec<PathBuf> = entries
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("crtalo-recovery-")
            })
            .map(|entry| entry.path())
            .filter(|path| owned_by_this_user(path))
            .collect();
        found.sort();
        dirs.extend(found);
    }
    dirs
}

/// A private folder (not a link) owned by the same user as the app data folder.
#[cfg(unix)]
fn owned_by_this_user(path: &Path) -> bool {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    let Ok(home) = std::fs::metadata(app_data()).or_else(|_| {
        crate::paths::current()
            .home
            .map_or_else(|| Err(std::io::Error::other("no home")), std::fs::metadata)
    }) else {
        return false;
    };
    meta.is_dir() && meta.uid() == home.uid() && meta.permissions().mode() & 0o077 == 0
}

#[cfg(not(unix))]
fn owned_by_this_user(path: &Path) -> bool {
    path.is_dir()
}

/// The trash beside a copy: a copy in a fallback folder is discarded within that folder, because a
/// rename cannot cross from a runtime or temp file system into the data folder.
fn trash_for(copy: &Path) -> PathBuf {
    copy.parent()
        .map_or_else(|| recovery_dir().join("trash"), |dir| dir.join("trash"))
}

/// The process that wrote a recovery copy, from its file name.
pub fn owner_pid(file_name: &str) -> Option<u32> {
    file_name
        .strip_prefix(PREFIX)?
        .split('-')
        .next()?
        .parse()
        .ok()
}

/// A process with unknown liveness is treated as running to protect its recovery copy.
pub fn process_running(pid: u32) -> bool {
    crate::process::running(pid)
}

/// Recovery copies whose window is gone, newest first, with when they were last written.
pub fn orphans(
    dir: &Path,
    own_pid: u32,
    running: impl Fn(u32) -> bool,
) -> Vec<(PathBuf, SystemTime)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<(PathBuf, SystemTime)> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.ends_with(SUFFIX) {
                return None;
            }
            let pid = owner_pid(&name)?;
            if pid == own_pid || running(pid) {
                return None;
            }
            let modified = entry.metadata().ok()?.modified().ok()?;
            Some((entry.path(), modified))
        })
        .collect();
    found.sort_by_key(|a| std::cmp::Reverse(a.1));
    found
}

fn secs(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Moves a copy and its image folder into `trash`, named with the time it was discarded.
pub fn move_to_trash(trash: &Path, path: &Path, now: SystemTime) -> Result<(), String> {
    persistence::create_private_dir(trash)?;
    let name = path
        .file_name()
        .ok_or("Recovery copy has no name")?
        .to_string_lossy()
        .into_owned();
    let tag = format!("{}-{}", secs(now), uuid::Uuid::new_v4().simple());
    std::fs::rename(path, trash.join(format!("{tag}-{name}")))
        .map_err(|e| format!("Cannot discard {}: {e}", path.display()))?;
    let images = assets::folder_for(path);
    if images.is_dir() {
        let images_name = images
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        std::fs::rename(&images, trash.join(format!("{tag}-{images_name}")))
            .map_err(|e| format!("Cannot discard {}: {e}", images.display()))?;
    }
    Ok(())
}

/// Deletes what was discarded more than `max_age` ago. Trash names start with the time in seconds.
pub fn purge_trash(trash: &Path, now: SystemTime, max_age: Duration) {
    let Ok(entries) = std::fs::read_dir(trash) else {
        return;
    };
    let now = secs(now);
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(discarded) = name.split('-').next().and_then(|s| s.parse::<u64>().ok()) else {
            continue;
        };
        if now.saturating_sub(discarded) <= max_age.as_secs() {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            let _ = std::fs::remove_dir_all(path);
        } else {
            let _ = std::fs::remove_file(path);
        }
    }
}

impl AppState {
    /// Copies the untitled drawing into `dir` if it changed since the last copy. Returns the copy.
    /// A copy in another folder is replaced by one in `dir`, so only the newest one is left.
    pub fn write_recovery_to(&mut self, dir: &Path) -> Result<Option<PathBuf>, String> {
        // Headless renders, scripted runs and tests are not someone's unsaved work.
        if self.snapshot_only
            || self.persistence.is_some()
            || self.store.revision == 0
            || self.recovery.written == Some(self.store.revision)
        {
            return Ok(None);
        }
        persistence::create_private_dir(dir)?;
        let path = match self.recovery.path.clone() {
            Some(path) if path.parent() == Some(dir) => path,
            _ => dir.join(format!(
                "{PREFIX}{}-{}{SUFFIX}",
                std::process::id(),
                uuid::Uuid::new_v4().simple()
            )),
        };
        let previous = self.recovery.path.replace(path.clone());
        let written = self.file_form(&self.store.document).and_then(|document| {
            if !document.embed_assets {
                self.assets.copy_to(
                    &assets::folder_for(&path),
                    &self.store.document,
                    self.store.history(),
                )?;
            }
            persistence::write_private(&path, &document)
        });
        if let Err(e) = written {
            // The window keeps pointing at the copy it had, which is still on disk.
            self.recovery.path = previous;
            return Err(e);
        }
        self.recovery.written = Some(self.store.revision);
        if let Some(old) = previous.filter(|old| *old != path) {
            let _ = std::fs::remove_file(&old);
            let _ = std::fs::remove_dir_all(assets::folder_for(&old));
        }
        Ok(Some(path))
    }

    /// Whether the copy is due at `now`: a change has waited for `INTERVAL`.
    pub(super) fn recovery_due(&mut self, now: Instant) -> bool {
        if self.snapshot_only || self.persistence.is_some() || self.store.revision == 0 {
            self.recovery.due = None;
            return false;
        }
        if self.recovery.written == Some(self.store.revision) {
            self.recovery.due = None;
            return false;
        }
        let due = *self.recovery.due.get_or_insert(now + INTERVAL);
        if now >= due {
            self.recovery.due = None;
            return true;
        }
        false
    }

    pub(super) fn tick_recovery(&mut self, now: Instant) {
        if self.recovery_due(now)
            && let Err(e) = self.write_recovery_to(&recovery_dir())
        {
            eprintln!("Crtalo: could not write a recovery copy: {e}");
        }
    }

    /// Removes this window's copy, once the drawing has a file or has been discarded.
    pub(super) fn forget_recovery(&mut self) {
        if let Some(path) = self.recovery.path.take() {
            let _ = std::fs::remove_file(&path);
            let _ = std::fs::remove_dir_all(assets::folder_for(&path));
        }
        self.recovery.written = None;
        self.recovery.due = None;
    }

    /// At the start with no file: the newest copy from a window that is gone, for the banner.
    pub fn find_recovery_offer(&mut self) {
        if self.file.is_some() {
            return;
        }
        let dir = recovery_dir();
        // Deleting old trash and unused embedded images is a side effect a picture must not have.
        if !self.snapshot_only {
            purge_trash(
                &dir.join("trash"),
                SystemTime::now(),
                Duration::from_secs(TRASH_DAYS * 24 * 60 * 60),
            );
            assets::prune_embedded(
                &assets::embedded_folder(),
                SystemTime::now(),
                assets::EMBEDDED_MAX_AGE,
            );
        }
        let own = std::process::id();
        let mut found: Vec<(PathBuf, SystemTime)> = recovery_search_dirs()
            .iter()
            .flat_map(|dir| orphans(dir, own, process_running))
            .collect();
        found.sort_by_key(|a| std::cmp::Reverse(a.1));
        self.recovery.offer = found.into_iter().next().map(|(path, modified)| Offer {
            path,
            when: DateTime::<Local>::from(modified).naive_local(),
        });
    }

    /// Recover: loads the offered copy as this untitled drawing, as one undo step on a blank one.
    pub fn recover_offer(&mut self) {
        if self.store.revision > 0 || self.file.is_some() {
            return;
        }
        let Some(offer) = self.recovery.offer.clone() else {
            return;
        };
        // Answering a recovery offer takes precedence over the first-run welcome.
        self.guide.recovery_seen = true;
        let (document, _) = match persistence::load(&offer.path) {
            Ok(loaded) => loaded,
            Err(e) => {
                self.error = Some(e);
                return;
            }
        };
        if let Err(e) = Assets::for_document(&offer.path, document.embed_assets).copy_to(
            self.assets.folder(),
            &document,
            [],
        ) {
            self.error = Some(e);
            return;
        }
        let blank = match Store::new(super::document::new_drawing()) {
            Ok(store) => store,
            Err(e) => {
                self.error = Some(e);
                return;
            }
        };
        self.store = blank;
        self.commit(document);
        self.selected.clear();
        self.recovery.offer = None;
        self.recovery.path = None;
        self.recovery.written = None;
        self.status = UNSAVED_STATUS.into();
        if let Err(e) = move_to_trash(&trash_for(&offer.path), &offer.path, SystemTime::now()) {
            self.error = Some(e);
        }
    }

    /// Discard: moves the offered copy to the trash and offers the next one, if any.
    pub fn discard_offer(&mut self) {
        let Some(offer) = self.recovery.offer.take() else {
            return;
        };
        // Answering a recovery offer takes precedence over the first-run welcome.
        self.guide.recovery_seen = true;
        if let Err(e) = move_to_trash(&trash_for(&offer.path), &offer.path, SystemTime::now()) {
            self.error = Some(e);
        }
        self.find_recovery_offer();
    }
}

#[cfg(test)]
mod tests {
    use crate::app::AppState;
    use crate::app::tests::{rect_at, state};
    use crate::scene::{Document, Store};
    use std::path::PathBuf;
    use std::time::{Duration, Instant, SystemTime};

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "crtalo-recovery-{name}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// An untitled drawing with one edit, as a window would hold it.
    fn drawing() -> AppState {
        let mut s = state();
        // The test state is a headless snapshot; a window keeps its recovery copies.
        s.snapshot_only = false;
        let mut doc = Document::default();
        doc.elements.push(rect_at("sketch", 0.0, 0.0));
        s.store = Store::new(Document::default()).unwrap();
        s.commit(doc);
        s
    }

    #[test]
    fn a_change_is_copied_once_after_the_interval_and_not_again_until_it_changes() {
        let dir = temp("write");
        let mut s = drawing();
        let start = Instant::now();
        assert!(!s.recovery_due(start));
        assert!(!s.recovery_due(start + Duration::from_secs(29)));
        assert!(s.recovery_due(start + Duration::from_secs(31)));
        let path = s.write_recovery_to(&dir).unwrap().expect("written");
        assert!(path.exists());
        let (document, _) = crate::persistence::load(&path).unwrap();
        assert_eq!(document.elements.len(), 1);
        // Unchanged: nothing more to write.
        assert_eq!(s.write_recovery_to(&dir).unwrap(), None);
        // Changed again: the same file is refreshed.
        let mut next = s.store.document.clone();
        next.elements.push(rect_at("more", 300.0, 0.0));
        s.commit(next);
        assert_eq!(s.write_recovery_to(&dir).unwrap(), Some(path.clone()));
        let (document, _) = crate::persistence::load(&path).unwrap();
        assert_eq!(document.elements.len(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_saved_or_empty_drawing_writes_nothing() {
        let dir = temp("nothing");
        let mut empty = state();
        assert_eq!(empty.write_recovery_to(&dir).unwrap(), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn listing_skips_this_process_and_running_owners() {
        let dir = temp("list");
        let mine = std::process::id();
        let other = mine.wrapping_add(7_777_777);
        let theirs = format!("untitled-{other}-aaa.rune-canvas.json");
        let running = format!("untitled-{}-bbb.rune-canvas.json", other + 1);
        let ours = format!("untitled-{mine}-ccc.rune-canvas.json");
        for name in [&theirs, &running, &ours, "recovered-x.rune-canvas.json"] {
            std::fs::write(dir.join(name), b"{}").unwrap();
        }
        let found = super::orphans(&dir, mine, |pid| pid == other + 1);
        let names: Vec<String> = found
            .iter()
            .map(|(p, _)| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec![theirs]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn headless_runs_never_write_recovery_copies() {
        let dir =
            std::env::temp_dir().join(format!("crtalo-headless-{}", uuid::Uuid::new_v4().simple()));
        let mut s = super::super::tests::state();
        s.snapshot_only = true;
        let mut next = s.store.document.clone();
        next.elements
            .push(crate::scene::Element::new("rect", 10.0, 10.0));
        s.commit(next);
        assert_eq!(s.write_recovery_to(&dir).unwrap(), None);
        assert!(!dir.exists());
    }

    #[test]
    fn discarding_moves_to_trash_and_the_trash_is_purged_after_seven_days() {
        let dir = temp("discard");
        let trash = dir.join("trash");
        let copy = dir.join("untitled-1-x.rune-canvas.json");
        std::fs::write(&copy, b"{}").unwrap();
        std::fs::create_dir_all(dir.join("untitled-1-x.assets")).unwrap();
        let when = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        super::move_to_trash(&trash, &copy, when).unwrap();
        assert!(!copy.exists());
        assert!(!dir.join("untitled-1-x.assets").exists());
        assert_eq!(std::fs::read_dir(&trash).unwrap().count(), 2);

        // A day later it is still there; after seven days it is gone.
        super::purge_trash(
            &trash,
            when + Duration::from_secs(86_400),
            Duration::from_secs(7 * 86_400),
        );
        assert_eq!(std::fs::read_dir(&trash).unwrap().count(), 2);
        super::purge_trash(
            &trash,
            when + Duration::from_secs(8 * 86_400),
            Duration::from_secs(7 * 86_400),
        );
        assert_eq!(std::fs::read_dir(&trash).unwrap().count(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn saving_removes_the_recovery_copy_of_the_drawing() {
        let mut s = drawing();
        let dir = temp("forget");
        let path = s.write_recovery_to(&dir).unwrap().unwrap();
        s.recovery.path = Some(path.clone());
        s.forget_recovery();
        assert!(!path.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A folder that cannot be made, because a plain file is in its place.
    fn blocked(dir: &std::path::Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, b"not a folder").unwrap();
        path
    }

    /// The recovery copy in `dir`, the one a window writes for an untitled drawing.
    fn copy_in(dir: &std::path::Path) -> Option<PathBuf> {
        std::fs::read_dir(dir)
            .ok()?
            .flatten()
            .map(|entry| entry.path())
            .find(|p| p.to_string_lossy().ends_with(super::SUFFIX))
    }

    #[test]
    fn a_close_copy_goes_to_the_next_folder_when_the_recovery_folder_refuses_it() {
        let dir = temp("fallback");
        let mut s = drawing();
        let fallback = dir.join("runtime");
        let dirs = vec![blocked(&dir, "recovery"), fallback.clone()];
        crate::app::document::keep_unsaved_work(&mut s, &dirs).unwrap();
        let copy = copy_in(&fallback).expect("the copy is in the fallback folder");
        assert_eq!(crate::persistence::load(&copy).unwrap().0.elements.len(), 1);
        assert_eq!(s.recovery.path.as_deref(), Some(copy.as_path()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&copy).unwrap().permissions().mode() & 0o777,
                0o600
            );
            assert_eq!(
                std::fs::metadata(&fallback).unwrap().permissions().mode() & 0o777,
                0o700
            );
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_close_that_nothing_can_keep_stays_open_once_and_closes_on_the_second_request() {
        use rune::CloseResponse;
        let dir = temp("refused");
        let mut s = drawing();
        let dirs = vec![blocked(&dir, "recovery"), blocked(&dir, "runtime")];
        assert_eq!(
            crate::app::document::decide_close(&mut s, &dirs),
            CloseResponse::Defer
        );
        let error = s.error.clone().expect("the reason is shown");
        assert!(error.contains("stays open"), "{error}");
        assert!(s.recovery.refused_close && !s.recovery.kept_for_close);
        assert_eq!(
            crate::app::document::decide_close(&mut s, &dirs),
            CloseResponse::Close
        );
        assert!(s.recovery.kept_for_close && !s.recovery.refused_close);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_close_that_keeps_the_drawing_closes_the_window_without_a_second_request() {
        use rune::CloseResponse;
        let dir = temp("kept");
        let mut s = drawing();
        let dirs = vec![blocked(&dir, "recovery"), dir.join("runtime")];
        assert_eq!(
            crate::app::document::decide_close(&mut s, &dirs),
            CloseResponse::Close
        );
        assert!(copy_in(&dir.join("runtime")).is_some());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A saved drawing's pending autosave is written when the window closes, before the window goes.
    #[test]
    fn closing_flushes_the_autosave_of_a_saved_drawing() {
        let dir = temp("flush-on-close");
        let path = dir.join("drawing.rune-canvas.json");
        let mut s = super::super::tests::state();
        s.insert("rect");
        s.save_named(path.clone()).unwrap();
        s.insert("ellipse");
        let latest = s.store.document.clone();
        crate::app::document::keep_unsaved_work(&mut s, &[dir.join("unused")]).unwrap();
        assert_eq!(crate::persistence::load(&path).unwrap().0, latest);
        assert!(copy_in(&dir.join("unused")).is_none(), "no copy was needed");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// When the autosave cannot write because the file changed outside, the window's version is
    /// kept in the first folder that takes it, and the file on disk is left as the other editor left it.
    #[test]
    fn a_saved_drawing_that_conflicts_at_close_keeps_its_version_in_a_fallback_folder() {
        let dir = temp("conflict-on-close");
        let path = dir.join("drawing.rune-canvas.json");
        let mut s = super::super::tests::state();
        s.insert("rect");
        s.save_named(path.clone()).unwrap();
        let mut outside = s.store.document.clone();
        outside.meta.title = "Outside".into();
        std::fs::write(&path, serde_json::to_vec(&outside).unwrap()).unwrap();
        s.insert("ellipse");
        let local = s.store.document.clone();
        let fallback = dir.join("runtime");
        crate::app::document::keep_unsaved_work(
            &mut s,
            &[blocked(&dir, "recovery"), fallback.clone()],
        )
        .unwrap();
        let copy = copy_in(&fallback).expect("the local version is kept");
        assert_eq!(crate::persistence::load(&copy).unwrap().0, local);
        assert_eq!(
            crate::persistence::load(&path).unwrap().0.meta.title,
            "Outside"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A copy that moves to another folder replaces the one it superseded, so one copy is left.
    #[test]
    fn a_copy_written_to_another_folder_replaces_the_one_it_supersedes() {
        let first = temp("supersede-first");
        let second = temp("supersede-second");
        let mut s = drawing();
        let old = s.write_recovery_to(&first).unwrap().unwrap();
        let mut next = s.store.document.clone();
        next.elements.push(rect_at("more", 300.0, 0.0));
        s.commit(next);
        let new = s.write_recovery_to(&second).unwrap().unwrap();
        assert!(!old.exists());
        assert_eq!(crate::persistence::load(&new).unwrap().0.elements.len(), 2);
        assert_eq!(std::fs::read_dir(&first).unwrap().count(), 0);
        std::fs::remove_dir_all(first).unwrap();
        std::fs::remove_dir_all(second).unwrap();
    }

    /// The images of a copy are written before the copy, so a copy that cannot get its image is
    /// not written and the window keeps the copy it had.
    #[test]
    fn a_copy_with_a_missing_image_is_not_written_and_keeps_the_previous_copy() {
        let dir = temp("copy-order");
        let mut s = drawing();
        let good = s.write_recovery_to(&dir).unwrap().unwrap();
        let mut next = s.store.document.clone();
        let mut picture = crate::scene::Element::new("image", 0.0, 0.0);
        picture.image = Some(crate::scene::ImageData {
            asset: format!("sha256-{}.png", "0".repeat(64)),
            natural: [1.0, 1.0],
            ..Default::default()
        });
        next.elements.push(picture);
        s.commit(next);
        assert!(s.write_recovery_to(&dir).is_err());
        assert_eq!(s.recovery.path.as_deref(), Some(good.as_path()));
        assert_eq!(crate::persistence::load(&good).unwrap().0.elements.len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A copy that closing left in a fallback folder is discarded inside that folder, not moved
    /// across file systems into the data folder's trash.
    #[test]
    fn a_fallback_copy_is_trashed_beside_itself() {
        let dir = temp("fallback-trash");
        let copy = dir.join(format!("{}1-x{}", super::PREFIX, super::SUFFIX));
        std::fs::write(&copy, b"{}").unwrap();
        assert_eq!(super::trash_for(&copy), dir.join("trash"));
        super::move_to_trash(
            &super::trash_for(&copy),
            &copy,
            std::time::SystemTime::now(),
        )
        .unwrap();
        assert!(!copy.exists());
        assert_eq!(std::fs::read_dir(dir.join("trash")).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_owner_is_read_from_the_file_name() {
        assert_eq!(
            super::owner_pid("untitled-4242-abc.rune-canvas.json"),
            Some(4242)
        );
        assert_eq!(super::owner_pid("recovered-abc.rune-canvas.json"), None);
    }

    #[test]
    fn liveness_recognizes_this_process_and_a_nonexistent_pid() {
        assert!(super::process_running(std::process::id()));
        assert!(!super::process_running(0));
        #[cfg(any(unix, windows))]
        assert!(!super::process_running(u32::MAX));
    }
}
