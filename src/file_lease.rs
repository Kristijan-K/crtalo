//! Writer leases: which process may change a drawing's file right now.
//!
//! The editor window and the headless service both write `drawing.rune-canvas.json`. Each keeps
//! one small record per drawing file in `leases/` under the OpenDraw data folder, named by the SHA-256 of the
//! file's canonical path. A record is fresh while its holder refreshes it (every 10 seconds; it
//! goes stale 30 seconds after the last refresh) and its process is alive. A fresh record belongs
//! to its holder: anyone else must not write until it is released, taken over, or goes stale.
//!
//! Records are read and written under a lock file beside each record (persistence::lock_document's
//! approach) and every write is atomic. The lock is held only for one small write, so the window's
//! poll can wait for it. A
//! missing, oversized, symlinked or corrupt record counts as stale; nothing here panics on one.

use crate::persistence;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// A record is fresh for this many seconds after its last heartbeat.
pub const TTL_SECS: u64 = 30;
const MAX_RECORD_BYTES: u64 = 64 * 1024;
const MAX_PATH_BYTES: usize = 4096;
const MAX_LABEL_CHARS: usize = 120;

/// Who holds a drawing: the editor window, or the headless service (an AI chat).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Holder {
    Window,
    Headless,
}

/// One holder's claim on one drawing file, as stored on disk.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub path: String,
    pub holder: Holder,
    pub pid: u32,
    pub label: String,
    pub heartbeat: u64,
}

/// The fresh holder that refused an acquire.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Held {
    pub holder: Holder,
    pub label: String,
}

/// Why an acquire did not succeed: someone else holds the file, or the registry could not be used.
#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    Held(Held),
    Failed(String),
}

impl From<String> for Refusal {
    fn from(message: String) -> Self {
        Self::Failed(message)
    }
}

/// The directory of records. The user's registry is `Registry::user()`; tests use their own.
#[derive(Clone, Debug)]
pub struct Registry {
    dir: PathBuf,
}

/// A held claim. Dropping it releases the record, if the record is still this holder's.
#[derive(Debug)]
pub struct Lease {
    record_file: PathBuf,
    record: Record,
    armed: bool,
}

impl Registry {
    pub fn at(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// The registry every window and service shares: `leases` under the OpenDraw data folder.
    pub fn user() -> Self {
        Self::at(crate::app::app_data().join("leases"))
    }

    /// The fresh record for `path`, if a holder currently has it. Stale, corrupt and foreign
    /// records give None.
    pub fn current(&self, path: &Path) -> Option<Record> {
        let key = canonical(path).ok()?.to_string_lossy().into_owned();
        let record = read_record(&self.record_file(&key))?;
        (record.path == key && fresh(&record, now())).then_some(record)
    }

    /// Claims the file for `holder`. A fresh record of another holder refuses the claim; this
    /// holder's own record (same process, same kind) is simply refreshed.
    pub fn acquire(&self, path: &Path, holder: Holder, label: &str) -> Result<Lease, Refusal> {
        self.locked(path, |record_file, key, existing| {
            let now = now();
            if let Some(other) = existing.filter(|r| fresh(r, now) && !is_ours(r, holder)) {
                return Err(Refusal::Held(Held {
                    holder: other.holder,
                    label: other.label,
                }));
            }
            Lease::write(record_file, key, holder, label, now).map_err(Refusal::Failed)
        })
    }

    /// Claims the file for `holder` whatever record is there now.
    pub fn take_over(&self, path: &Path, holder: Holder, label: &str) -> Result<Lease, String> {
        self.locked(path, |record_file, key, _| {
            Lease::write(record_file, key, holder, label, now())
        })
    }

    /// Leaves a record for `holder` without keeping a claim: it goes stale 30 seconds later
    /// unless the holder writes again. Used by the headless service after each write.
    pub fn record_activity(&self, path: &Path, holder: Holder, label: &str) -> Result<(), String> {
        self.take_over(path, holder, label).map(Lease::keep)
    }

    fn record_file(&self, key: &str) -> PathBuf {
        self.dir
            .join(format!("{:x}.json", Sha256::digest(key.as_bytes())))
    }

    /// Runs `body` under the lock beside this drawing's record, with the current record read, so
    /// only one process edits this registry entry at once.
    fn locked<T, E: From<String>>(
        &self,
        path: &Path,
        body: impl FnOnce(&Path, String, Option<Record>) -> Result<T, E>,
    ) -> Result<T, E> {
        let key = canonical(path)?.to_string_lossy().into_owned();
        let record_file = self.record_file(&key);
        persistence::create_private_dir(&self.dir)?;
        let _lock = persistence::lock_document(&record_file)?;
        let existing = read_record(&record_file);
        body(&record_file, key, existing)
    }
}

impl Lease {
    /// Claims `path` in the user's registry. See `Registry::acquire`.
    pub fn acquire(path: &Path, holder: Holder, label: &str) -> Result<Lease, Refusal> {
        Registry::user().acquire(path, holder, label)
    }

    /// Claims `path` in the user's registry, overwriting any holder. See `Registry::take_over`.
    pub fn take_over(path: &Path, holder: Holder, label: &str) -> Result<Lease, String> {
        Registry::user().take_over(path, holder, label)
    }

    /// Refreshes the record. Fails when another holder has taken the file over since.
    pub fn heartbeat(&mut self) -> Result<(), String> {
        let _lock = persistence::lock_document(&self.record_file)?;
        let now = now();
        if let Some(other) = read_record(&self.record_file)
            .filter(|r| fresh(r, now) && !is_ours(r, self.record.holder))
        {
            return Err(format!(
                "The drawing is now held by {} ({})",
                holder_name(other.holder),
                other.label
            ));
        }
        self.record.heartbeat = now;
        write_record(&self.record_file, &self.record)
    }

    /// Removes the record if it is still this holder's. Drop does the same.
    pub fn release(mut self) {
        self.let_go();
    }

    /// Keeps the record in place for its staleness period and gives up the claim.
    fn keep(mut self) {
        self.armed = false;
    }

    fn write(
        record_file: &Path,
        path: String,
        holder: Holder,
        label: &str,
        heartbeat: u64,
    ) -> Result<Lease, String> {
        let record = Record {
            path,
            holder,
            pid: std::process::id(),
            label: bounded_label(label),
            heartbeat,
        };
        write_record(record_file, &record)?;
        Ok(Lease {
            record_file: record_file.to_path_buf(),
            record,
            armed: true,
        })
    }

    fn let_go(&mut self) {
        if !std::mem::take(&mut self.armed) {
            return;
        }
        let Ok(_lock) = persistence::lock_document(&self.record_file) else {
            return;
        };
        if read_record(&self.record_file).is_some_and(|r| is_ours(&r, self.record.holder)) {
            let _ = fs::remove_file(&self.record_file);
        }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.let_go();
    }
}

fn holder_name(holder: Holder) -> &'static str {
    match holder {
        Holder::Window => "an OpenDraw window",
        Holder::Headless => "an AI chat",
    }
}

/// Mine: same process and same kind of holder.
fn is_ours(record: &Record, holder: Holder) -> bool {
    record.pid == std::process::id() && record.holder == holder
}

fn fresh(record: &Record, now: u64) -> bool {
    now.checked_sub(record.heartbeat)
        .is_some_and(|age| age <= TTL_SECS)
        && alive(record.pid)
}

#[cfg(target_os = "linux")]
fn alive(pid: u32) -> bool {
    pid != 0
        && (!Path::new("/proc/self").exists() || Path::new("/proc").join(pid.to_string()).exists())
}

#[cfg(not(target_os = "linux"))]
fn alive(_pid: u32) -> bool {
    true
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn bounded_label(label: &str) -> String {
    label
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_LABEL_CHARS)
        .collect()
}

/// The drawing's path as the registry names it: canonical, or for a file not yet written, its
/// canonical folder with the file name.
fn canonical(path: &Path) -> Result<PathBuf, String> {
    match fs::canonicalize(path) {
        Ok(found) => Ok(found),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let name = path.file_name().ok_or("The drawing has no file name")?;
            let parent = path.parent().ok_or("The drawing has no folder")?;
            let folder = fs::canonicalize(parent)
                .map_err(|e| format!("Cannot find {}: {e}", parent.display()))?;
            Ok(folder.join(name))
        }
        Err(e) => Err(format!("Cannot find {}: {e}", path.display())),
    }
}

/// Missing, oversized, symlinked, unreadable or corrupt records read as None (stale).
fn read_record(path: &Path) -> Option<Record> {
    let bytes = persistence::read_regular_bounded(path, MAX_RECORD_BYTES)
        .ok()
        .flatten()?;
    let record: Record = serde_json::from_slice(&bytes).ok()?;
    (record.path.len() <= MAX_PATH_BYTES && record.label.chars().count() <= MAX_LABEL_CHARS)
        .then_some(record)
}

fn write_record(path: &Path, record: &Record) -> Result<(), String> {
    let bytes = serde_json::to_vec(record).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_RECORD_BYTES {
        return Err("The lease record is too large".into());
    }
    persistence::atomic_write(path, &bytes)
}

#[cfg(test)]
impl Registry {
    /// Writes a record as another process would have, `age` seconds ago.
    pub(crate) fn plant(&self, path: &Path, holder: Holder, pid: u32, label: &str, age: u64) {
        let key = canonical(path).unwrap().to_string_lossy().into_owned();
        let record = Record {
            path: key.clone(),
            holder,
            pid,
            label: label.into(),
            heartbeat: now().saturating_sub(age),
        };
        write_record(&self.record_file(&key), &record).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    struct Fixture {
        dir: PathBuf,
        file: PathBuf,
        registry: Registry,
    }

    impl Fixture {
        fn new() -> Self {
            let dir =
                std::env::temp_dir().join(format!("opendraw-lease-{}", Uuid::new_v4().simple()));
            fs::create_dir_all(&dir).unwrap();
            let dir = fs::canonicalize(dir).unwrap();
            let file = dir.join("drawing.rune-canvas.json");
            fs::write(&file, b"{}").unwrap();
            let registry = Registry::at(dir.join("leases"));
            Self {
                dir,
                file,
                registry,
            }
        }

        fn record_file(&self) -> PathBuf {
            let key = canonical(&self.file)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            self.registry.record_file(&key)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    /// A process id that cannot be alive on Linux (above the kernel's pid limit).
    const DEAD_PID: u32 = u32::MAX - 1;

    #[test]
    fn acquiring_a_free_file_records_this_process() {
        let f = Fixture::new();
        let lease = f.registry.acquire(&f.file, Holder::Window, "Plan").unwrap();
        let record = f.registry.current(&f.file).expect("a fresh record");
        assert_eq!(record.holder, Holder::Window);
        assert_eq!(record.pid, std::process::id());
        assert_eq!(record.label, "Plan");
        assert_eq!(lease.record, record);
    }

    #[test]
    fn a_second_holder_is_told_who_holds_the_file() {
        let f = Fixture::new();
        let _window = f.registry.acquire(&f.file, Holder::Window, "Plan").unwrap();
        match f.registry.acquire(&f.file, Holder::Headless, "chat") {
            Err(Refusal::Held(held)) => {
                assert_eq!(held.holder, Holder::Window);
                assert_eq!(held.label, "Plan");
            }
            other => panic!("expected Held, got {other:?}"),
        }
    }

    #[test]
    fn the_same_holder_kind_in_this_process_reacquires() {
        let f = Fixture::new();
        let _first = f.registry.acquire(&f.file, Holder::Window, "Plan").unwrap();
        assert!(f.registry.acquire(&f.file, Holder::Window, "Plan").is_ok());
    }

    #[test]
    fn a_record_stale_by_time_can_be_acquired() {
        let f = Fixture::new();
        f.registry
            .plant(&f.file, Holder::Window, std::process::id(), "old", 60);
        assert!(f.registry.current(&f.file).is_none());
        let lease = f
            .registry
            .acquire(&f.file, Holder::Headless, "chat")
            .unwrap();
        assert_eq!(lease.record.holder, Holder::Headless);
    }

    #[test]
    fn a_record_of_a_dead_process_can_be_acquired() {
        if !Path::new("/proc/self").exists() {
            return;
        }
        let f = Fixture::new();
        f.registry
            .plant(&f.file, Holder::Window, DEAD_PID, "gone", 0);
        assert!(f.registry.current(&f.file).is_none());
        assert!(
            f.registry
                .acquire(&f.file, Holder::Headless, "chat")
                .is_ok()
        );
    }

    #[test]
    fn take_over_overwrites_a_fresh_holder_and_the_old_lease_cannot_refresh() {
        let f = Fixture::new();
        let mut window = f.registry.acquire(&f.file, Holder::Window, "Plan").unwrap();
        let _chat = f
            .registry
            .take_over(&f.file, Holder::Headless, "chat")
            .unwrap();
        assert_eq!(
            f.registry.current(&f.file).unwrap().holder,
            Holder::Headless
        );
        assert!(window.heartbeat().is_err());
    }

    #[test]
    fn release_removes_only_a_record_that_is_still_ours() {
        let f = Fixture::new();
        let window = f.registry.acquire(&f.file, Holder::Window, "Plan").unwrap();
        let chat = f
            .registry
            .take_over(&f.file, Holder::Headless, "chat")
            .unwrap();
        window.release();
        assert_eq!(
            f.registry.current(&f.file).unwrap().holder,
            Holder::Headless
        );

        chat.release();
        assert!(f.registry.current(&f.file).is_none());
    }

    #[test]
    fn dropping_a_lease_releases_it() {
        let f = Fixture::new();
        let window = f.registry.acquire(&f.file, Holder::Window, "Plan").unwrap();
        assert!(f.registry.current(&f.file).is_some());
        drop(window);
        assert!(f.registry.current(&f.file).is_none());
    }

    #[test]
    fn heartbeat_refreshes_our_record() {
        let f = Fixture::new();
        let mut lease = f.registry.acquire(&f.file, Holder::Window, "Plan").unwrap();
        f.registry
            .plant(&f.file, Holder::Window, std::process::id(), "Plan", 20);
        assert!(
            f.registry.current(&f.file).is_some(),
            "20 seconds old is still fresh"
        );
        lease.heartbeat().unwrap();
        assert!(lease.record.heartbeat + 1 >= now());
    }

    #[test]
    fn corrupt_and_oversized_records_are_stale_and_replaced() {
        let f = Fixture::new();
        fs::create_dir_all(&f.registry.dir).unwrap();
        fs::write(f.record_file(), b"{not json").unwrap();
        assert!(f.registry.current(&f.file).is_none());
        assert!(f.registry.acquire(&f.file, Holder::Window, "Plan").is_ok());

        fs::write(f.record_file(), vec![b'a'; 100_000]).unwrap();
        assert!(f.registry.current(&f.file).is_none());
        assert!(
            f.registry
                .acquire(&f.file, Holder::Headless, "chat")
                .is_ok()
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_record_is_never_followed() {
        let f = Fixture::new();
        f.registry
            .plant(&f.file, Holder::Window, std::process::id(), "Plan", 0);
        let elsewhere = f.dir.join("elsewhere.json");
        fs::rename(f.record_file(), &elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, f.record_file()).unwrap();
        assert!(f.registry.current(&f.file).is_none());
    }

    #[test]
    fn record_activity_leaves_a_headless_record_and_labels_are_bounded() {
        let f = Fixture::new();
        let long = "x".repeat(500);
        f.registry
            .record_activity(&f.file, Holder::Headless, &long)
            .unwrap();
        let record = f.registry.current(&f.file).expect("fresh after activity");
        assert_eq!(record.holder, Holder::Headless);
        assert_eq!(record.label.chars().count(), MAX_LABEL_CHARS);
    }

    #[test]
    fn a_file_not_yet_written_still_gets_a_key() {
        let f = Fixture::new();
        let missing = f.dir.join("new.rune-canvas.json");
        assert!(f.registry.current(&missing).is_none());
        assert!(
            f.registry
                .acquire(&missing, Holder::Headless, "chat")
                .is_ok()
        );
    }
}
