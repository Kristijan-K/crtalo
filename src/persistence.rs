//! Debounced, conflict-aware atomic persistence. No worker holds Rune or scene locks.
use crate::ai::{SharedWake, wake};
use crate::scene::Document;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};
use uuid::Uuid;

const MAX_DOCUMENT_BYTES: u64 = 20 * 1024 * 1024;

#[derive(Debug)]
pub enum Event {
    Saved(u64),
    External {
        document: Document,
        base_revision: u64,
    },
    Conflict(String),
    Error(String),
}

enum Command {
    Save { document: Document, revision: u64 },
    AcceptExternal { revision: u64 },
    RejectExternal,
    Flush(Sender<Result<(), String>>),
}

pub struct Persistence {
    tx: Sender<Command>,
    pub events: Receiver<Event>,
}

impl Persistence {
    pub fn start(path: PathBuf, initial: Option<Vec<u8>>, waker: SharedWake) -> Self {
        let (tx, rx) = mpsc::channel();
        let (events_tx, events) = mpsc::channel();
        thread::spawn(move || worker(path, initial, rx, events_tx, waker));
        Self { tx, events }
    }
    pub fn save(&self, document: Document, revision: u64) {
        let _ = self.tx.send(Command::Save { document, revision });
    }
    pub fn accept_external(&self, revision: u64) {
        let _ = self.tx.send(Command::AcceptExternal { revision });
    }
    pub fn reject_external(&self) {
        let _ = self.tx.send(Command::RejectExternal);
    }
    pub fn flush(&self) -> Result<(), String> {
        let (reply, result) = mpsc::channel();
        self.tx
            .send(Command::Flush(reply))
            .map_err(|_| "Save worker stopped".to_string())?;
        result
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| "Save worker timed out".to_string())?
    }
}

pub fn load(path: &Path) -> Result<(Document, Option<Vec<u8>>), String> {
    let Some(bytes) = read_bytes(path)? else {
        return Ok((Document::default(), None));
    };
    let document: Document = serde_json::from_slice(&bytes)
        .map_err(|e| format!("Cannot parse {}: {e}", path.display()))?;
    document.validate()?;
    Ok((document, Some(bytes)))
}

fn read_bytes(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match fs::metadata(path) {
        Ok(meta) if meta.len() > MAX_DOCUMENT_BYTES => {
            Err("Document exceeds the 20 MiB safety limit".into())
        }
        Ok(_) => fs::read(path)
            .map(Some)
            .map_err(|e| format!("Cannot read {}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("Cannot inspect {}: {e}", path.display())),
    }
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or("Document has no parent directory")?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let temp = parent.join(format!(".opendraw-{}.tmp", Uuid::new_v4().simple()));
    let result = (|| -> Result<(), String> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut f = options.open(&temp).map_err(|e| e.to_string())?;
        f.write_all(bytes).map_err(|e| e.to_string())?;
        f.sync_all().map_err(|e| e.to_string())?;
        fs::rename(&temp, path).map_err(|e| e.to_string())?;
        if let Ok(directory) = fs::File::open(parent) {
            let _ = directory.sync_all();
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

fn save_if_unchanged(
    path: &Path,
    last_seen: &Option<Vec<u8>>,
    document: &Document,
) -> Result<Vec<u8>, String> {
    let bytes = serde_json::to_vec_pretty(document).map_err(|e| e.to_string())?;
    if read_bytes(path)? != *last_seen {
        return Err("File changed before save; autosave paused".into());
    }
    atomic_write(path, &bytes)?;
    Ok(bytes)
}

pub fn save_recovery(directory: &Path, document: &Document) -> Result<PathBuf, String> {
    fs::create_dir_all(directory).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(directory, fs::Permissions::from_mode(0o700))
            .map_err(|e| e.to_string())?;
    }
    let path = directory.join(format!(
        "recovered-{}.rune-canvas.json",
        Uuid::new_v4().simple()
    ));
    atomic_write(
        &path,
        &serde_json::to_vec_pretty(document).map_err(|e| e.to_string())?,
    )?;
    Ok(path)
}

fn worker(
    path: PathBuf,
    initial: Option<Vec<u8>>,
    rx: Receiver<Command>,
    tx: Sender<Event>,
    waker: SharedWake,
) {
    let mut last_seen = initial;
    let mut last_saved_revision = 0;
    let mut pending: Option<(Document, u64, Instant)> = None;
    let mut external: Option<Vec<u8>> = None;
    let mut paused = false;
    loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(Command::Save { document, revision }) => {
                if external.is_some() {
                    paused = true;
                    let _ = tx.send(Event::Conflict(
                        "The file changed on disk while you edited. Autosave paused.".into(),
                    ));
                    wake(&waker);
                }
                pending = Some((document, revision, Instant::now()));
            }
            Ok(Command::AcceptExternal { revision }) => {
                last_seen = external.take();
                last_saved_revision = revision;
            }
            Ok(Command::RejectExternal) => {
                paused = true;
                let _ = tx.send(Event::Conflict(
                    "The file changed on disk while you edited. Autosave paused.".into(),
                ));
                wake(&waker);
            }
            Ok(Command::Flush(reply)) => {
                if paused || external.is_some() {
                    let _ = reply.send(Err(
                        "Autosave is paused because the file changed or could not be saved".into(),
                    ));
                    continue;
                }
                if let Some((document, revision, _)) = pending.take() {
                    match save_if_unchanged(&path, &last_seen, &document) {
                        Ok(bytes) => {
                            last_seen = Some(bytes);
                            last_saved_revision = revision;
                            let _ = tx.send(Event::Saved(revision));
                            let _ = reply.send(Ok(()));
                            wake(&waker);
                        }
                        Err(e) => {
                            pending = Some((document, revision, Instant::now()));
                            paused = true;
                            let _ = tx.send(Event::Error(e.clone()));
                            let _ = reply.send(Err(e));
                            wake(&waker);
                        }
                    }
                } else {
                    let _ = reply.send(Ok(()));
                }
                continue;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                if let Some((doc, _, _)) = pending {
                    if !paused && read_bytes(&path).ok().flatten() == last_seen {
                        if let Ok(bytes) = serde_json::to_vec_pretty(&doc) {
                            let _ = atomic_write(&path, &bytes);
                        }
                    }
                }
                break;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if paused || external.is_some() {
            continue;
        }
        let current = match read_bytes(&path) {
            Ok(v) => v,
            Err(e) => {
                paused = true;
                let _ = tx.send(Event::Error(e));
                wake(&waker);
                continue;
            }
        };
        if current != last_seen {
            if pending.is_some() {
                paused = true;
                let _ = tx.send(Event::Conflict(
                    "The file changed on disk while you edited. Autosave paused.".into(),
                ));
                wake(&waker);
                continue;
            }
            match current {
                Some(bytes) => {
                    let parsed = serde_json::from_slice::<Document>(&bytes)
                        .map_err(|e| e.to_string())
                        .and_then(|doc| doc.validate().map(|_| doc));
                    match parsed {
                        Ok(document) => {
                            external = Some(bytes);
                            let _ = tx.send(Event::External {
                                document,
                                base_revision: last_saved_revision,
                            });
                            wake(&waker);
                        }
                        Err(e) => {
                            paused = true;
                            let _ = tx.send(Event::Error(format!(
                                "External document is invalid; local canvas preserved: {e}"
                            )));
                            wake(&waker);
                        }
                    }
                }
                None => {
                    paused = true;
                    let _ = tx.send(Event::Conflict(
                        "The document was removed externally. Autosave paused.".into(),
                    ));
                    wake(&waker);
                }
            }
            continue;
        }
        if pending
            .as_ref()
            .is_some_and(|(_, _, at)| at.elapsed() >= Duration::from_millis(300))
        {
            let Some((document, revision, _)) = pending.take() else {
                continue;
            };
            match save_if_unchanged(&path, &last_seen, &document) {
                Ok(bytes) => {
                    last_seen = Some(bytes);
                    last_saved_revision = revision;
                    let _ = tx.send(Event::Saved(revision));
                    wake(&waker);
                }
                Err(e) => {
                    pending = Some((document, revision, Instant::now()));
                    paused = true;
                    let _ = tx.send(Event::Error(e));
                    wake(&waker);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn atomic_round_trip_and_external_change_detection() {
        let dir = std::env::temp_dir().join(format!("opendraw-test-{}", Uuid::new_v4().simple()));
        let path = dir.join("test.rune-canvas.json");
        let p = Persistence::start(
            path.clone(),
            None,
            std::sync::Arc::new(std::sync::Mutex::new(None)),
        );
        let mut d = Document::default();
        d.meta.title = "Original".into();
        p.save(d.clone(), 1);
        assert!(matches!(
            p.events.recv_timeout(Duration::from_secs(4)).unwrap(),
            Event::Saved(1)
        ));
        assert_eq!(load(&path).unwrap().0.meta.title, "Original");
        d.meta.title = "External".into();
        fs::write(&path, serde_json::to_vec(&d).unwrap()).unwrap();
        assert!(matches!(
            p.events.recv_timeout(Duration::from_secs(4)).unwrap(),
            Event::External {
                base_revision: 1,
                ..
            }
        ));
        p.accept_external(2);
        drop(p);
        let _ = fs::remove_file(path);
        let _ = fs::remove_dir(dir);
    }

    #[test]
    fn flush_waits_for_durable_save_and_never_overwrites_a_conflict() {
        let dir = std::env::temp_dir().join(format!("opendraw-flush-{}", Uuid::new_v4().simple()));
        let path = dir.join("test.rune-canvas.json");
        let p = Persistence::start(
            path.clone(),
            None,
            std::sync::Arc::new(std::sync::Mutex::new(None)),
        );
        let mut document = Document::default();
        document.meta.title = "Local".into();
        p.save(document.clone(), 1);
        p.flush().unwrap();
        assert_eq!(load(&path).unwrap().0.meta.title, "Local");
        let mut external = document.clone();
        external.meta.title = "Outside".into();
        fs::write(&path, serde_json::to_vec(&external).unwrap()).unwrap();
        document.meta.title = "Unsaved local".into();
        p.save(document.clone(), 2);
        assert!(p.flush().is_err());
        assert_eq!(load(&path).unwrap().0.meta.title, "Outside");
        let recovered = save_recovery(&dir.join("recovery"), &document).unwrap();
        assert_eq!(load(&recovered).unwrap().0.meta.title, "Unsaved local");
        drop(p);
        let _ = fs::remove_file(path);
        let _ = fs::remove_file(recovered);
        let _ = fs::remove_dir(dir.join("recovery"));
        let _ = fs::remove_dir(dir);
    }
}
