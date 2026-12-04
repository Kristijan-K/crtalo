//! Debounced, conflict-aware atomic persistence. No worker holds Rune or scene locks.
use crate::ai::{SharedWake, wake};
use crate::assets::{self, Assets};
use crate::scene::Document;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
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
        Self::start_at_revision(path, initial, 0, waker)
    }
    pub fn start_at_revision(
        path: PathBuf,
        initial: Option<Vec<u8>>,
        revision: u64,
        waker: SharedWake,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let (events_tx, events) = mpsc::channel();
        thread::spawn(move || worker(path, initial, revision, rx, events_tx, waker));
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
    let document =
        read_document(&bytes).map_err(|e| format!("Cannot parse {}: {e}", path.display()))?;
    document.validate()?;
    Ok((document, Some(bytes)))
}

/// A document as it loads from disk: old plans' retired default fill is dropped (see
/// [`crate::scene::retire_default_fills`]).
pub fn read_document(bytes: &[u8]) -> Result<Document, serde_json::Error> {
    let mut document: Document = serde_json::from_slice(bytes)?;
    crate::scene::retire_default_fills(&mut document);
    Ok(document)
}

fn read_bytes(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match fs::File::open(path) {
        Ok(file) => {
            let mut bytes = Vec::new();
            file.take(MAX_DOCUMENT_BYTES + 1)
                .read_to_end(&mut bytes)
                .map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
            if bytes.len() as u64 > MAX_DOCUMENT_BYTES {
                return Err("Document exceeds the 20 MiB safety limit".into());
            }
            Ok(Some(bytes))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("Cannot read {}: {e}", path.display())),
    }
}

// Every persisted canvas, including recovery files and the worker's disconnect path,
// must satisfy the same validation and size limit as load().
fn document_bytes(document: &Document) -> Result<Vec<u8>, String> {
    document.validate()?;
    let pretty = serde_json::to_vec_pretty(document).map_err(|e| e.to_string())?;
    if pretty.len() as u64 <= MAX_DOCUMENT_BYTES {
        return Ok(pretty);
    }
    let compact = serde_json::to_vec(document).map_err(|e| e.to_string())?;
    if compact.len() as u64 <= MAX_DOCUMENT_BYTES {
        return Ok(compact);
    }
    Err("Document exceeds the 20 MiB safety limit; cannot save a reopenable copy".into())
}

/// Create a new document without ever replacing an existing path, even if another
/// process creates it after the save dialog or filename selection.
/// `Ok(None)` means the destination was already taken.
pub fn create_new(path: &Path, document: &Document) -> Result<Option<Vec<u8>>, String> {
    let bytes = document_bytes(document)?;
    ensure_assets(path, document)?;
    let parent = path.parent().ok_or("Document has no parent directory")?;
    fs::create_dir_all(parent).map_err(|e| format!("Cannot create {}: {e}", parent.display()))?;
    let temp = parent.join(format!(".opendraw-{}.tmp", Uuid::new_v4().simple()));
    let result = (|| -> Result<Option<Vec<u8>>, String> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temp).map_err(|e| e.to_string())?;
        file.write_all(&bytes).map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        match fs::hard_link(&temp, path) {
            Ok(()) => {
                sync_directory(parent);
                Ok(Some(bytes))
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(None),
            Err(e) => Err(format!("Cannot save {}: {e}", path.display())),
        }
    })();
    let _ = fs::remove_file(temp);
    result
}

/// Writes a document atomically with private permissions, for named versions and recovery
/// copies. Its images are the caller's to keep beside it.
pub fn write_private(path: &Path, document: &Document) -> Result<(), String> {
    atomic_write(path, &document_bytes(document)?)
}

/// Creates a directory only this user can enter (for versions and recovery copies).
pub fn create_private_dir(directory: &Path) -> Result<(), String> {
    fs::create_dir_all(directory)
        .map_err(|e| format!("Cannot create {}: {e}", directory.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(directory, fs::Permissions::from_mode(0o700))
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Makes a rename or a new link in `directory` survive a crash. The entry is already in place
/// when this runs, so a failure is reported rather than turned into a failed save. Windows cannot
/// open a directory to sync it, and its rename is a single metadata operation.
fn sync_directory(directory: &Path) {
    #[cfg(unix)]
    {
        let synced = fs::File::open(directory).and_then(|handle| handle.sync_all());
        if let Err(e) = synced {
            eprintln!("OpenDraw: could not sync {}: {e}", directory.display());
        }
    }
    #[cfg(not(unix))]
    {
        let _ = directory;
    }
}

/// Writes `bytes` to a temporary file in the same folder, syncs it, renames it over `path` and
/// syncs the folder. A failure leaves `path` as it was and no temporary file behind.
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
        sync_directory(parent);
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
    let bytes = document_bytes(document)?;
    if read_bytes(path)? != *last_seen {
        return Err("File changed before save; autosave paused".into());
    }
    ensure_assets(path, document)?;
    atomic_write(path, &bytes)?;
    Ok(bytes)
}

/// A saved document must not introduce or retain references to missing assets.
fn ensure_assets(path: &Path, document: &Document) -> Result<(), String> {
    if assets::missing(document, &assets::folder_for(path)).is_empty() {
        Ok(())
    } else {
        Err("An image in this drawing is missing; save paused".into())
    }
}

/// Write a recovery copy, copying images before the document.
pub fn save_recovery(
    directory: &Path,
    document: &Document,
    images: Option<&Assets>,
) -> Result<PathBuf, String> {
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
    if let Some(images) = images {
        images.copy_to(&assets::folder_for(&path), document, [])?;
    }
    ensure_assets(&path, document)?;
    atomic_write(&path, &document_bytes(document)?)?;
    Ok(path)
}

/// Preserve text that cannot be committed as a valid canvas during an unavoidable close.
pub fn save_text_recovery(directory: &Path, text: &str) -> Result<PathBuf, String> {
    fs::create_dir_all(directory).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(directory, fs::Permissions::from_mode(0o700))
            .map_err(|e| e.to_string())?;
    }
    let path = directory.join(format!("recovered-text-{}.txt", Uuid::new_v4().simple()));
    atomic_write(&path, text.as_bytes())?;
    Ok(path)
}

fn worker(
    path: PathBuf,
    initial: Option<Vec<u8>>,
    initial_revision: u64,
    rx: Receiver<Command>,
    tx: Sender<Event>,
    waker: SharedWake,
) {
    let mut last_seen = initial;
    let mut last_saved_revision = initial_revision;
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
                if let Some((doc, _, _)) = pending
                    && !paused
                    && let Err(e) = save_if_unchanged(&path, &last_seen, &doc)
                {
                    eprintln!("OpenDraw: could not save on worker shutdown: {e}");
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
                    let parsed = read_document(&bytes)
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
    fn new_file_creation_is_exclusive_even_under_concurrency() {
        let dir = std::env::temp_dir().join(format!("opendraw-create-{}", Uuid::new_v4().simple()));
        let path = dir.join("drawing.json");
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(8));
        let threads: Vec<_> = (0..8)
            .map(|index| {
                let path = path.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    let mut doc = Document::default();
                    doc.meta.title = format!("Drawing {index}");
                    barrier.wait();
                    (index, create_new(&path, &doc).unwrap().is_some())
                })
            })
            .collect();
        let results: Vec<_> = threads.into_iter().map(|t| t.join().unwrap()).collect();
        let winners: Vec<_> = results.iter().filter(|(_, won)| *won).collect();
        assert_eq!(winners.len(), 1);
        assert_eq!(
            load(&path).unwrap().0.meta.title,
            format!("Drawing {}", winners[0].0)
        );
        assert_eq!(
            fs::read_dir(&dir).unwrap().count(),
            1,
            "temporary files were cleaned up"
        );
        fs::remove_dir_all(dir).unwrap();
    }

    /// The sleeping fox an old headless plan saved, with lavender on every element it did not colour.
    #[test]
    fn an_old_plan_loses_its_lavender_on_load_and_the_next_save_keeps_that() {
        let dir = std::env::temp_dir().join(format!("opendraw-legacy-{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("fox.rune-canvas.json");
        let old = include_bytes!("../tests/fixtures/legacy-plan-fox.json");
        fs::write(&path, old).unwrap();
        assert!(String::from_utf8_lossy(old).contains("#eeebff"));
        let (document, _) = load(&path).unwrap();
        assert!(document.elements.iter().all(|e| e.style.fill != "#eeebff"));
        assert!(
            document.elements.iter().any(|e| e.style.fill == "#e67e22"),
            "the colours were chosen"
        );
        // The next save writes the drawing as it now renders, and loading that again changes nothing.
        write_private(&path, &document).unwrap();
        let saved = fs::read_to_string(&path).unwrap();
        assert!(!saved.contains("#eeebff") && saved.contains("\"fill\": \"transparent\""));
        assert_eq!(load(&path).unwrap().0, document);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_editor_shape_keeps_the_lavender_it_was_drawn_with() {
        let dir = std::env::temp_dir().join(format!("opendraw-editor-{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("shapes.rune-canvas.json");
        let mut document = Document::default();
        // The shape tool's drag gives no author; the insert key gives one.
        document
            .elements
            .push(crate::scene::Element::new("ellipse", 100.0, 100.0));
        let mut inserted = crate::scene::Element::new("rect", 300.0, 100.0);
        inserted.author = Some(crate::scene::Author::User);
        document.elements.push(inserted);
        write_private(&path, &document).unwrap();
        let (loaded, _) = load(&path).unwrap();
        assert_eq!(loaded, document);
        assert!(loaded.elements.iter().all(|e| e.style.fill == "#eeebff"));
        fs::remove_dir_all(dir).unwrap();
    }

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
        let recovered = save_recovery(&dir.join("recovery"), &document, None).unwrap();
        assert_eq!(load(&recovered).unwrap().0.meta.title, "Unsaved local");
        drop(p);
        let _ = fs::remove_file(path);
        let _ = fs::remove_file(recovered);
        let _ = fs::remove_dir(dir.join("recovery"));
        let _ = fs::remove_dir(dir);
    }

    #[test]
    fn oversized_canvas_never_replaces_the_original() {
        let dir = std::env::temp_dir().join(format!("opendraw-size-{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("drawing.json");
        let original = Document::default();
        let bytes = document_bytes(&original).unwrap();
        fs::write(&path, &bytes).unwrap();
        let mut huge = original;
        huge.meta.title = "a".repeat(MAX_DOCUMENT_BYTES as usize + 1);
        assert!(save_if_unchanged(&path, &Some(bytes.clone()), &huge).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
        let _ = fs::remove_file(path);
        let _ = fs::remove_dir(dir);
    }

    fn private_test_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("opendraw-{name}-{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The write is synced, renamed and its folder synced: the document is replaced, it keeps its
    /// owner-only permissions, and no temporary file is left behind.
    #[test]
    fn replacing_a_document_leaves_only_the_document_behind() {
        let dir = private_test_dir("replace");
        let path = dir.join("drawing.rune-canvas.json");
        let mut document = Document::default();
        document.meta.title = "First".into();
        write_private(&path, &document).unwrap();
        document.meta.title = "Second".into();
        write_private(&path, &document).unwrap();
        assert_eq!(load(&path).unwrap().0.meta.title, "Second");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        fs::remove_dir_all(dir).unwrap();
    }

    /// A folder cannot be renamed over, so the replace fails after the temporary file is synced:
    /// the error comes back, the existing entry is untouched, and the temporary file is removed.
    #[test]
    fn a_refused_replace_keeps_the_original_and_leaves_no_temporary_file() {
        let dir = private_test_dir("refused");
        let path = dir.join("drawing.rune-canvas.json");
        write_private(&path, &Document::default()).unwrap();
        let before = fs::read(&path).unwrap();
        let blocked = dir.join("blocked.rune-canvas.json");
        fs::create_dir(&blocked).unwrap();
        assert!(atomic_write(&blocked, b"{}").is_err());
        assert_eq!(fs::read(&path).unwrap(), before);
        assert_eq!(
            fs::read_dir(&dir).unwrap().count(),
            2,
            "the drawing and the folder only"
        );
        fs::remove_dir_all(dir).unwrap();
    }

    /// Images are copied before the document that refers to them: a copy whose image cannot be
    /// copied is not written at all, so no document ever points at a missing image.
    #[test]
    fn a_recovery_copy_is_not_written_when_its_image_cannot_be_copied() {
        let dir = private_test_dir("recovery-order");
        let recovery = dir.join("recovery");
        let mut document = Document::default();
        let mut picture = crate::scene::Element::new("image", 0.0, 0.0);
        picture.image = Some(crate::scene::ImageData {
            asset: format!("sha256-{}.png", "0".repeat(64)),
            natural: [1.0, 1.0],
            ..Default::default()
        });
        document.elements.push(picture);
        let no_images = Assets::at(dir.join("no-images"));
        assert!(save_recovery(&recovery, &document, Some(&no_images)).is_err());
        assert_eq!(fs::read_dir(&recovery).unwrap().count(), 0);
        fs::remove_dir_all(dir).unwrap();
    }
}
