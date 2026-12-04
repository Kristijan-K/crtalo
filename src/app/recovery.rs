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
}

#[derive(Clone, Debug)]
pub struct Offer {
    pub path: PathBuf,
    pub when: NaiveDateTime,
}

pub fn recovery_dir() -> PathBuf {
    app_data().join("recovery")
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
        let path = match &self.recovery.path {
            Some(path) => path.clone(),
            None => {
                let path = dir.join(format!(
                    "{PREFIX}{}-{}{SUFFIX}",
                    std::process::id(),
                    uuid::Uuid::new_v4().simple()
                ));
                self.recovery.path = Some(path.clone());
                path
            }
        };
        let document = persistence::embedded(&self.store.document, &self.assets.folders())?;
        if !document.embed_assets {
            self.assets.copy_to(
                &assets::folder_for(&path),
                &self.store.document,
                self.store.history(),
            )?;
        }
        persistence::write_private(&path, &document)?;
        self.recovery.written = Some(self.store.revision);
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
            eprintln!("OpenDraw: could not write a recovery copy: {e}");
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
        // Deleting old trash is a side effect a picture must not have.
        if !self.snapshot_only {
            purge_trash(
                &dir.join("trash"),
                SystemTime::now(),
                Duration::from_secs(TRASH_DAYS * 24 * 60 * 60),
            );
        }
        self.recovery.offer = orphans(&dir, std::process::id(), process_running)
            .into_iter()
            .next()
            .map(|(path, modified)| Offer {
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
        let blank = match Store::new(Default::default()) {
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
        if let Err(e) = move_to_trash(
            &recovery_dir().join("trash"),
            &offer.path,
            SystemTime::now(),
        ) {
            self.error = Some(e);
        }
    }

    /// Discard: moves the offered copy to the trash and offers the next one, if any.
    pub fn discard_offer(&mut self) {
        let Some(offer) = self.recovery.offer.take() else {
            return;
        };
        if let Err(e) = move_to_trash(
            &recovery_dir().join("trash"),
            &offer.path,
            SystemTime::now(),
        ) {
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
            "opendraw-recovery-{name}-{}",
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
        let dir = std::env::temp_dir().join(format!(
            "opendraw-headless-{}",
            uuid::Uuid::new_v4().simple()
        ));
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
