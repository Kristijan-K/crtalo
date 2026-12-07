//! Debounced, conflict-aware atomic persistence. No worker holds Rune or scene locks.
use crate::ai::{SharedWake, wake};
use crate::assets::{self, Assets};
use crate::scene::{Document, EMBEDDED_VERSION, VERSION, valid_asset};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, LazyLock, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use uuid::Uuid;

const MAX_DOCUMENT_BYTES: u64 = 20 * 1024 * 1024;
const MIB: u64 = 1024 * 1024;
/// The most image bytes one drawing may embed. Each image is limited to `assets::MAX_BYTES`.
const MAX_EMBEDDED_TOTAL: u64 = 256 * MIB;
/// The base64 text of `n` bytes.
const fn base64_len(n: u64) -> u64 {
    (n.saturating_add(2) / 3).saturating_mul(4)
}
/// An embedded drawing is its images as base64, plus the ordinary allowance for the drawing.
const MAX_EMBEDDED_DOCUMENT_BYTES: u64 = base64_len(MAX_EMBEDDED_TOTAL) + MAX_DOCUMENT_BYTES;
/// The most base64 text the embedded-image cache keeps. A new image that would pass it empties the
/// cache first, so the cache never holds more than this plus one image.
const BASE64_CACHE_BYTES: u64 = 512 * MIB;

/// Each embedded image's byte count and base64 text, by name. A name is the image's SHA-256 and
/// its extension, so its bytes never change and neither does its text: a save reuses the text
/// rather than encoding the image again.
#[derive(Default)]
struct Base64Cache {
    texts: HashMap<String, (u64, Arc<str>)>,
    bytes: u64,
}

static BASE64_CACHE: LazyLock<Mutex<Base64Cache>> = LazyLock::new(Mutex::default);

#[cfg(test)]
thread_local! {
    /// How many images this thread encoded, so a test can see that a cached text is reused.
    static ENCODED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn cached_base64(name: &str) -> Option<(u64, Arc<str>)> {
    let cache = BASE64_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    cache.texts.get(name).cloned()
}

fn cache_base64(name: &str, entry: (u64, Arc<str>)) {
    let mut cache = BASE64_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    remember(&mut cache, BASE64_CACHE_BYTES, name, entry);
}

/// Stores `entry` under `name`, emptying the cache first if that would take it past `limit`.
fn remember(cache: &mut Base64Cache, limit: u64, name: &str, entry: (u64, Arc<str>)) {
    let len = entry.1.len() as u64;
    if cache.bytes + len > limit {
        cache.texts.clear();
        cache.bytes = 0;
    }
    if let Some(old) = cache.texts.insert(name.to_owned(), entry) {
        cache.bytes -= old.1.len() as u64;
    }
    cache.bytes += len;
}

/// The base64 text of `bytes`.
fn encode(bytes: &[u8]) -> Arc<str> {
    #[cfg(test)]
    ENCODED.with(|n| n.set(n.get() + 1));
    Arc::from(STANDARD.encode(bytes))
}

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
    /// A quiet save only moves the view; see `Persistence::save_quiet`.
    Save {
        document: Document,
        revision: u64,
        quiet: bool,
    },
    AcceptExternal {
        revision: u64,
    },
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
        let _ = self.tx.send(Command::Save {
            document,
            revision,
            quiet: false,
        });
    }
    /// Saves a drawing whose only change is its view (where it is panned or zoomed). It reports
    /// nothing back, so the caller's status and saving flag stay as they are. A save that does
    /// report back and is still waiting keeps reporting.
    pub fn save_quiet(&self, document: Document, revision: u64) {
        let _ = self.tx.send(Command::Save {
            document,
            revision,
            quiet: true,
        });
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
    let document = checked(document, bytes.len() as u64, &assets::embedded_folder())?;
    Ok((document, Some(bytes)))
}

/// A document as read from a file: its size, validity and embedded images are checked. The
/// embedded images are kept in `cache`, and the drawing no longer carries their bytes.
fn checked(mut document: Document, len: u64, cache: &Path) -> Result<Document, String> {
    if !document.embed_assets && len > MAX_DOCUMENT_BYTES {
        return Err("Document exceeds the 20 MiB safety limit".into());
    }
    document.validate()?;
    materialise(&mut document, cache)?;
    Ok(document)
}

/// Keeps the images a drawing embeds, once each, in `cache`. An image whose name is not an image
/// name, whose text is not base64, or whose bytes do not match its name is skipped with a warning
/// and never written. Too large an image or too many bytes in all is an error.
pub fn materialise(document: &mut Document, cache: &Path) -> Result<(), String> {
    materialise_with(document, cache, assets::MAX_BYTES, MAX_EMBEDDED_TOTAL)
}

fn materialise_with(
    document: &mut Document,
    cache: &Path,
    per_image: u64,
    total: u64,
) -> Result<(), String> {
    let embedded = std::mem::take(&mut document.embedded_assets);
    let mut kept = Vec::new();
    let mut sum = 0u64;
    for (name, text) in embedded {
        let skip = |reason: &str| eprintln!("OpenDraw: skipped embedded image {name:?}: {reason}");
        if !valid_asset(&name) {
            skip("not an image name");
            continue;
        }
        if text.len() as u64 > base64_len(per_image) {
            return Err(too_large(&name, per_image));
        }
        let Ok(bytes) = STANDARD.decode(&text) else {
            skip("not base64");
            continue;
        };
        if bytes.len() as u64 > per_image {
            return Err(too_large(&name, per_image));
        }
        if !assets::matches_name(&name, &bytes) {
            skip("its bytes do not match its name");
            continue;
        }
        sum += bytes.len() as u64;
        if sum > total {
            return Err(too_much(total));
        }
        kept.push((name, bytes));
    }
    for (name, bytes) in &kept {
        assets::keep_embedded(cache, name, bytes)?;
        assets::touch(cache, name);
    }
    Ok(())
}

fn too_large(name: &str, limit: u64) -> String {
    format!(
        "The embedded image {name} is larger than {} MB",
        limit / MIB
    )
}

fn too_much(limit: u64) -> String {
    format!(
        "The embedded images are larger than {} MB in total",
        limit / MIB
    )
}

/// The drawing as it is written: with every image it refers to embedded in it, when it embeds
/// them. Images are read from `folders` and then the shared embedded folder. The result is what
/// the write functions expect, and the drawing itself is unchanged.
pub fn embedded(document: &Document, folders: &[PathBuf]) -> Result<Document, String> {
    embedded_with(document, folders, assets::MAX_BYTES, MAX_EMBEDDED_TOTAL)
}

fn embedded_with(
    document: &Document,
    folders: &[PathBuf],
    per_image: u64,
    total: u64,
) -> Result<Document, String> {
    let mut copy = document.clone();
    copy.embedded_assets.clear();
    if !document.embed_assets {
        return Ok(copy);
    }
    copy.version = EMBEDDED_VERSION;
    let mut search = folders.to_vec();
    search.push(assets::embedded_folder());
    let mut names: Vec<&str> = assets::referenced(document).into_iter().collect();
    names.sort_unstable();
    let mut sum = 0u64;
    for name in names {
        let (size, text) = match cached_base64(name) {
            Some(entry) => entry,
            None => {
                let bytes = assets::load_from(&search, name)
                    .map_err(|e| format!("An image in this drawing cannot be saved: {e}"))?;
                if bytes.len() as u64 > per_image {
                    return Err(too_large(name, per_image));
                }
                let entry = (bytes.len() as u64, encode(&bytes));
                cache_base64(name, entry.clone());
                entry
            }
        };
        if size > per_image {
            return Err(too_large(name, per_image));
        }
        sum += size;
        if sum > total {
            return Err(too_much(total));
        }
        assets::touch(&assets::embedded_folder(), name);
        copy.embedded_assets
            .insert(name.to_owned(), text.to_string());
    }
    Ok(copy)
}

/// An embedded drawing carries exactly the images it refers to, and any other drawing none.
fn check_embedded(document: &Document) -> Result<(), String> {
    if !document.embed_assets {
        return if document.embedded_assets.is_empty() {
            Ok(())
        } else {
            Err("Images are embedded only in a drawing that embeds them".into())
        };
    }
    let needed = assets::referenced(document);
    let exact = needed.len() == document.embedded_assets.len()
        && needed
            .iter()
            .all(|name| document.embedded_assets.contains_key(*name));
    if exact {
        Ok(())
    } else {
        Err("An image in this drawing is not embedded; save paused".into())
    }
}

/// A document as it loads from disk: old plans' retired default fill is dropped (see
/// [`crate::scene::retire_default_fills`]).
pub fn read_document(bytes: &[u8]) -> Result<Document, serde_json::Error> {
    let mut document: Document = serde_json::from_slice(bytes)?;
    // A version 3 file is the same drawing as a version 2 one; only the file's own version differs.
    if document.version == EMBEDDED_VERSION {
        document.version = VERSION;
    }
    crate::scene::retire_default_fills(&mut document);
    Ok(document)
}

pub(crate) fn read_bytes(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match fs::File::open(path) {
        Ok(file) => {
            let mut bytes = Vec::new();
            file.take(MAX_EMBEDDED_DOCUMENT_BYTES + 1)
                .read_to_end(&mut bytes)
                .map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
            if bytes.len() as u64 > MAX_EMBEDDED_DOCUMENT_BYTES {
                return Err("Document exceeds the size limit".into());
            }
            Ok(Some(bytes))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("Cannot read {}: {e}", path.display())),
    }
}

/// Read a headless-service file through a non-following descriptor. Opening a FIFO must not
/// block the canvas mutex, and checking a path before `fs::read` is not race-safe.
pub(crate) fn read_regular_bounded(path: &Path, limit: u64) -> Result<Option<Vec<u8>>, String> {
    #[cfg(unix)]
    let file = {
        use std::ffi::CString;
        use std::os::fd::{AsRawFd, FromRawFd};
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::OpenOptionsExt;
        let parent = path.parent().ok_or("File has no parent directory")?;
        let name = path.file_name().ok_or("File has no name")?;
        let name = CString::new(name.as_bytes()).map_err(|_| "Invalid file name")?;
        let mut options = OpenOptions::new();
        options
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC);
        let directory = options
            .open(parent)
            .map_err(|e| format!("Cannot open file directory: {e}"))?;
        let fd = unsafe {
            libc::openat(
                directory.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            let e = std::io::Error::last_os_error();
            if e.kind() == std::io::ErrorKind::NotFound {
                return Ok(None);
            }
            return Err(format!("Cannot open regular file {}: {e}", path.display()));
        }
        // SAFETY: openat returned a new, owned descriptor.
        unsafe { fs::File::from_raw_fd(fd) }
    };
    #[cfg(not(unix))]
    let file = {
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.custom_flags(
                windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT,
            );
        }
        #[cfg(not(windows))]
        if fs::symlink_metadata(path).is_ok_and(|m| !m.file_type().is_file()) {
            return Err("The file is not a regular file".into());
        }
        match options.open(path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("Cannot open {}: {e}", path.display())),
        }
    };
    let meta = file
        .metadata()
        .map_err(|e| format!("Cannot stat {}: {e}", path.display()))?;
    if !meta.file_type().is_file() || meta.file_type().is_symlink() {
        return Err(format!("{} is not a regular file", path.display()));
    }
    if meta.len() > limit {
        return Err("Document exceeds the size limit".into());
    }
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    if bytes.len() as u64 > limit {
        return Err("Document exceeds the size limit".into());
    }
    Ok(Some(bytes))
}

pub(crate) fn read_headless_bytes(path: &Path) -> Result<Option<Vec<u8>>, String> {
    read_regular_bounded(path, MAX_EMBEDDED_DOCUMENT_BYTES)
}

// Every persisted canvas, including recovery files and the worker's disconnect path,
// must satisfy the same validation and size limit as load().
fn document_bytes(document: &Document) -> Result<Vec<u8>, String> {
    document.validate()?;
    check_embedded(document)?;
    if document.embed_assets && document.version != EMBEDDED_VERSION {
        // However it is held, an embedded drawing is written as the embedded version.
        let copy = Document {
            version: EMBEDDED_VERSION,
            ..document.clone()
        };
        return document_bytes(&copy);
    }
    let limit = if document.embed_assets {
        MAX_EMBEDDED_DOCUMENT_BYTES
    } else {
        MAX_DOCUMENT_BYTES
    };
    let pretty = serde_json::to_vec_pretty(document).map_err(|e| e.to_string())?;
    if pretty.len() as u64 <= limit {
        return Ok(pretty);
    }
    let compact = serde_json::to_vec(document).map_err(|e| e.to_string())?;
    if compact.len() as u64 <= limit {
        return Ok(compact);
    }
    Err(if document.embed_assets {
        "The drawing and its images exceed the 256 MB limit; cannot save a reopenable copy"
    } else {
        "Document exceeds the 20 MiB safety limit; cannot save a reopenable copy"
    }
    .into())
}

/// Prepare the exact bytes for a named document before changing either copy of it.
pub(crate) fn checked_bytes(path: &Path, document: &Document) -> Result<Vec<u8>, String> {
    let bytes = document_bytes(document)?;
    ensure_assets(path, document)?;
    Ok(bytes)
}

/// Validate exactly the supplied bytes and materialise embedded images into the caller's cache.
/// Never reread the path after computing an approval token: it could name another version.
pub(crate) fn checked_external_bytes(
    path: &Path,
    bytes: &[u8],
    cache: &Path,
) -> Result<Document, String> {
    let document = read_document(bytes).map_err(|e| format!("Invalid external drawing: {e}"))?;
    document.validate()?;
    check_embedded(&document)?;
    let mut total = 0u64;
    for (name, text) in &document.embedded_assets {
        if !valid_asset(name) || text.len() as u64 > base64_len(assets::MAX_BYTES) {
            return Err(format!("Invalid or oversized embedded image {name}"));
        }
        let data = STANDARD
            .decode(text)
            .map_err(|_| format!("Invalid embedded image {name}"))?;
        if data.len() as u64 > assets::MAX_BYTES || !assets::matches_name(name, &data) {
            return Err(format!("Invalid or oversized embedded image {name}"));
        }
        total = total.saturating_add(data.len() as u64);
        if total > MAX_EMBEDDED_TOTAL {
            return Err(too_much(MAX_EMBEDDED_TOTAL));
        }
    }
    ensure_assets(path, &document)?;
    checked(document, bytes.len() as u64, cache)
}

/// Serialize cooperating writers of a document across processes. The stable lock file is never
/// removed: removing it while another process has it open would create two independent locks.
/// Closing the handle (including on a crash) releases the OS lock.
pub(crate) fn lock_document(path: &Path) -> Result<fs::File, String> {
    let parent = path.parent().ok_or("Document has no parent directory")?;
    // Match atomic_write's existing behavior for a new file in a not-yet-created folder.
    fs::create_dir_all(parent).map_err(|e| format!("Cannot create document directory: {e}"))?;
    let name = path
        .file_name()
        .ok_or("Document has no filename")?
        .to_string_lossy();
    let lock = parent.join(format!(".{name}.opendraw-lock"));
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(not(unix))]
    if fs::symlink_metadata(&lock).is_ok_and(|m| !m.file_type().is_file()) {
        return Err("Document lock is not a regular file".into());
    }
    let file = options
        .open(&lock)
        .map_err(|e| format!("Cannot open document lock: {e}"))?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("Document lock is not a regular file".into());
    }
    file.lock()
        .map_err(|e| format!("Cannot lock document: {e}"))?;
    Ok(file)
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

/// A recovery backup must be durable *before* its source is replaced. Unlike best-effort
/// post-rename syncing, failure here prevents the replacement.
pub(crate) fn sync_recovery_directory(directory: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        fs::File::open(directory)
            .and_then(|handle| handle.sync_all())
            .map_err(|e| format!("Cannot sync recovery backup directory: {e}"))?;
    }
    #[cfg(not(unix))]
    let _ = directory;
    Ok(())
}

/// Writes `bytes` to a temporary file in the same folder, syncs it, renames it over `path` and
/// syncs the folder. A failure leaves `path` as it was and no temporary file behind.
pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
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

/// Writes `document` if the file still holds `last_seen`. `confirmed` is the stamp the file had
/// when it was last found to hold `last_seen`, and is kept up to date with what this write leaves.
fn save_if_unchanged(
    path: &Path,
    last_seen: &Option<Vec<u8>>,
    document: &Document,
    confirmed: &mut Option<FileStamp>,
    checked: &mut CheckedAssets,
) -> Result<Vec<u8>, String> {
    let bytes = document_bytes(document)?;
    let _lock = lock_document(path)?;
    // Length and mtime can be identical after a different writer replaces the file. The watcher
    // may use stamps to avoid repeated reads, but a write must compare the exact bytes under lock.
    if read_bytes(path)? != *last_seen {
        return Err("File changed before save; autosave paused".into());
    }
    ensure_assets_with(path, document, checked)?;
    atomic_write(path, &bytes)?;
    *confirmed = file_stamp(path);
    Ok(bytes)
}

/// The image files that saves have checked, by folder and name, with the length and time each had
/// before it was read. While a file keeps them its bytes are the ones checked, so it is not read
/// again. A new, changed or missing file is still checked, and so is one modified so recently that
/// a later change could keep its length and time.
#[derive(Default)]
struct CheckedAssets {
    files: HashMap<(PathBuf, String), FileStamp>,
}

/// A file modified this recently is not trusted to be unchanged by its time alone.
const RECENT_IMAGE: Duration = Duration::from_secs(2);

impl CheckedAssets {
    /// Whether `name` in `folder` is still the file that was checked.
    fn holds(&self, folder: &Path, name: &str) -> bool {
        let Some(checked) = self.files.get(&(folder.to_path_buf(), name.to_owned())) else {
            return false;
        };
        image_stamp(&folder.join(name)) == Some(*checked)
    }

    /// Records the stamp a file had before its check read it. Nothing is kept when the file was not
    /// a regular file or was modified too recently to be trusted.
    fn remember(&mut self, folder: &Path, name: &str, before: Option<FileStamp>) {
        let key = (folder.to_path_buf(), name.to_owned());
        match before {
            Some((len, modified)) if modified + RECENT_IMAGE <= std::time::SystemTime::now() => {
                self.files.insert(key, (len, modified));
            }
            _ => {
                self.files.remove(&key);
            }
        }
    }
}

/// The length and time of an image file, when it is a regular file and not a link.
fn image_stamp(path: &Path) -> Option<FileStamp> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    Some((meta.len(), meta.modified().ok()?))
}

/// A saved document must not introduce or retain references to missing assets. A drawing that
/// embeds its images has them checked by `check_embedded`.
fn ensure_assets(path: &Path, document: &Document) -> Result<(), String> {
    ensure_assets_with(path, document, &mut CheckedAssets::default())
}

/// `ensure_assets`, skipping the images `checked` already holds unchanged, and recording the ones
/// it checks now.
fn ensure_assets_with(
    path: &Path,
    document: &Document,
    checked: &mut CheckedAssets,
) -> Result<(), String> {
    if !document.embed_assets {
        let folder = assets::folder_for(path);
        if !assets::missing(document, &folder).is_empty() {
            return Err("An image in this drawing is missing; save paused".into());
        }
        for name in assets::referenced(document) {
            if checked.holds(&folder, name) {
                continue;
            }
            let before = image_stamp(&folder.join(name));
            assets::load_from(std::slice::from_ref(&folder), name)
                .map_err(|e| format!("An image in this drawing cannot be saved: {e}"))?;
            checked.remember(&folder, name, before);
        }
    }
    Ok(())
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
    let folders = images.map(Assets::folders).unwrap_or_default();
    let document = embedded(document, &folders)?;
    if let Some(images) = images.filter(|_| !document.embed_assets) {
        images.copy_to(&assets::folder_for(&path), &document, [])?;
    }
    ensure_assets(&path, &document)?;
    atomic_write(&path, &document_bytes(&document)?)?;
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

/// What changes when a file is written: its length and modification time.
type FileStamp = (u64, std::time::SystemTime);

/// The file's stamp, or `None` when it cannot be read (missing, or no modification time).
fn file_stamp(path: &Path) -> Option<FileStamp> {
    let meta = fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()?))
}

/// A save the worker has not written yet. A quiet one reports nothing back when written.
struct Pending {
    document: Document,
    revision: u64,
    at: Instant,
    quiet: bool,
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
    let mut pending: Option<Pending> = None;
    let mut external: Option<Vec<u8>> = None;
    let mut paused = false;
    // The size and time of the file when it was last read and found to be `last_seen`. While the
    // file keeps them it is not read again, so a large drawing is not re-read ten times a second.
    let mut confirmed: Option<FileStamp> = None;
    // The images this worker's saves have checked, so an unchanged one is not read again.
    let mut verified = CheckedAssets::default();
    loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(Command::Save {
                document,
                revision,
                quiet,
            }) => {
                if external.is_some() {
                    paused = true;
                    let _ = tx.send(Event::Conflict(
                        "The file changed on disk while you edited. Autosave paused.".into(),
                    ));
                    wake(&waker);
                }
                // A quiet save replacing one that still reports back must not stop that report.
                let quiet = quiet && pending.as_ref().is_none_or(|p| p.quiet);
                pending = Some(Pending {
                    document,
                    revision,
                    at: Instant::now(),
                    quiet,
                });
            }
            Ok(Command::AcceptExternal { revision }) => {
                last_seen = external.take();
                confirmed = None;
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
                if let Some(saving) = pending.take() {
                    match save_if_unchanged(
                        &path,
                        &last_seen,
                        &saving.document,
                        &mut confirmed,
                        &mut verified,
                    ) {
                        Ok(bytes) => {
                            last_seen = Some(bytes);
                            last_saved_revision = saving.revision;
                            if !saving.quiet {
                                let _ = tx.send(Event::Saved(saving.revision));
                                wake(&waker);
                            }
                            let _ = reply.send(Ok(()));
                        }
                        Err(e) => {
                            pending = Some(Pending {
                                at: Instant::now(),
                                ..saving
                            });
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
                if let Some(saving) = &pending
                    && !paused
                    && let Err(e) = save_if_unchanged(
                        &path,
                        &last_seen,
                        &saving.document,
                        &mut confirmed,
                        &mut verified,
                    )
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
        let stamp = file_stamp(&path);
        if stamp.is_none() || stamp != confirmed {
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
                        let parsed =
                            read_document(&bytes)
                                .map_err(|e| e.to_string())
                                .and_then(|doc| {
                                    checked(doc, bytes.len() as u64, &assets::embedded_folder())
                                });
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
            confirmed = stamp;
        }
        if pending
            .as_ref()
            .is_some_and(|saving| saving.at.elapsed() >= Duration::from_millis(300))
        {
            let Some(saving) = pending.take() else {
                continue;
            };
            match save_if_unchanged(
                &path,
                &last_seen,
                &saving.document,
                &mut confirmed,
                &mut verified,
            ) {
                Ok(bytes) => {
                    last_seen = Some(bytes);
                    last_saved_revision = saving.revision;
                    if !saving.quiet {
                        let _ = tx.send(Event::Saved(saving.revision));
                        wake(&waker);
                    }
                }
                Err(e) => {
                    pending = Some(Pending {
                        at: Instant::now(),
                        ..saving
                    });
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

    /// A small PNG whose colour depends on `seed`, so each picture has its own name.
    fn picture(seed: u8) -> Vec<u8> {
        let pixels = image::RgbImage::from_pixel(8, 8, image::Rgb([seed, 90, 200]));
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(pixels)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }

    /// A drawing folder for one test, whose shared embedded-image folder is the test's own.
    fn drawing_folder(name: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("opendraw-{name}-{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        let cache = dir.join("embedded-assets");
        assets::EMBEDDED_FOLDER.with(|f| *f.borrow_mut() = Some(cache.clone()));
        (dir, cache)
    }

    /// A drawing with one picture per name, and embedding switched on.
    fn embedding_drawing(names: &[String]) -> Document {
        let mut document = Document {
            embed_assets: true,
            ..Document::default()
        };
        for name in names {
            let mut e = crate::scene::Element::new("image", 10.0, 10.0);
            e.image = Some(crate::scene::ImageData {
                asset: name.clone(),
                natural: [8.0, 8.0],
                ..Default::default()
            });
            document.elements.push(e);
        }
        document
    }

    #[test]
    fn an_embedded_drawing_keeps_its_pictures_and_exports_them_without_their_folder() {
        let (dir, cache) = drawing_folder("embed-round");
        let path = dir.join("fox.rune-canvas.json");
        let images = dir.join("fox.assets");
        let name = Assets::at(images.clone())
            .add_bytes(&picture(40))
            .unwrap()
            .name;
        let document = embedding_drawing(std::slice::from_ref(&name));
        write_private(
            &path,
            &embedded(&document, std::slice::from_ref(&images)).unwrap(),
        )
        .unwrap();
        let saved = fs::read_to_string(&path).unwrap();
        assert!(saved.contains("\"embed_assets\": true") && saved.contains(&name));
        // The file alone is the whole drawing.
        fs::remove_dir_all(&images).unwrap();

        let (loaded, _) = load(&path).unwrap();
        assert!(loaded.embed_assets && loaded.embedded_assets.is_empty());
        assert_eq!(loaded.elements, document.elements);
        // The picture is back in the shared folder, checked, and the editor finds it there.
        let editor = Assets::for_document(&path, true);
        assert_eq!(editor.folder(), cache);
        assert_eq!(editor.load(&name).unwrap(), picture(40));
        assert!(assets::missing_in(&loaded, &editor.folders()).is_empty());
        // Writing it again embeds the same bytes, so the file does not change.
        write_private(&path, &embedded(&loaded, &editor.folders()).unwrap()).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), saved);

        let out = dir.join("fox.svg");
        let headless = crate::app::headless::Headless::parse(&[]).unwrap();
        crate::export::files::write(&loaded, &headless, &out, &editor.folders()).unwrap();
        let svg = fs::read_to_string(&out).unwrap();
        assert!(svg.contains("<image") && svg.contains("data:image/png;base64,"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_embedded_image_whose_bytes_do_not_match_its_name_is_skipped_and_never_written() {
        let (dir, cache) = drawing_folder("embed-hash");
        let path = dir.join("drawing.rune-canvas.json");
        let good = picture(1);
        let name = assets::name_for(&good, "png");
        let other = picture(2);
        let mut document = embedding_drawing(std::slice::from_ref(&name));
        document
            .embedded_assets
            .insert(name.clone(), STANDARD.encode(&other));
        document
            .embedded_assets
            .insert("../escape.png".into(), STANDARD.encode(&good));
        document
            .embedded_assets
            .insert(assets::name_for(&other, "png"), "@@ not base64".into());
        fs::write(&path, serde_json::to_vec(&document).unwrap()).unwrap();

        let (loaded, _) = load(&path).unwrap();
        assert!(loaded.embedded_assets.is_empty());
        assert!(!cache.join(&name).exists());
        assert!(!dir.join("escape.png").exists());
        assert_eq!(
            assets::missing_in(&loaded, std::slice::from_ref(&cache)),
            vec![name.as_str()]
        );
        // Correct bytes under their own name are kept.
        let mut right = embedding_drawing(std::slice::from_ref(&name));
        right
            .embedded_assets
            .insert(name.clone(), STANDARD.encode(&good));
        fs::write(&path, serde_json::to_vec(&right).unwrap()).unwrap();
        load(&path).unwrap();
        assert_eq!(fs::read(cache.join(&name)).unwrap(), good);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn embedded_images_are_capped_per_image_and_in_total_and_nothing_is_kept_past_a_cap() {
        let (dir, cache) = drawing_folder("embed-caps");
        let folder = dir.join("drawing.assets");
        let store = Assets::at(folder.clone());
        let first = store.add_bytes(&picture(3)).unwrap().name;
        let second = store.add_bytes(&picture(4)).unwrap().name;
        let document = embedding_drawing(&[first.clone(), second.clone()]);
        let folders = std::slice::from_ref(&folder);
        // One image over its cap, and the whole over the total, are both refused.
        assert!(embedded_with(&document, folders, 10, u64::MAX).is_err());
        assert!(embedded_with(&document, folders, u64::MAX, 10).is_err());
        let all = embedded_with(&document, folders, u64::MAX, u64::MAX).unwrap();
        assert_eq!(all.embedded_assets.len(), 2);
        // The same caps apply when a file is read: nothing is kept from a refused drawing.
        let mut over = all.clone();
        assert!(materialise_with(&mut over.clone(), &cache, u64::MAX, 10).is_err());
        assert!(!cache.exists() || fs::read_dir(&cache).unwrap().count() == 0);
        assert!(materialise_with(&mut over.clone(), &cache, 10, u64::MAX).is_err());
        // A text far longer than its image's base64 is refused before decoding.
        let mut long = all.clone();
        long.embedded_assets.insert(first.clone(), "A".repeat(100));
        assert!(materialise_with(&mut long, &cache, 10, u64::MAX).is_err());
        // Within the caps, both images are kept.
        materialise_with(&mut over, &cache, u64::MAX, u64::MAX).unwrap();
        assert!(over.embedded_assets.is_empty());
        assert!(cache.join(&first).is_file() && cache.join(&second).is_file());
        // A plain drawing is limited to 20 MiB; an embedded one is not limited by that.
        let mut plain = Document::default();
        plain.meta.title = "p".into();
        assert!(checked(plain.clone(), MAX_DOCUMENT_BYTES + 1, &cache).is_err());
        plain.embed_assets = true;
        assert!(checked(plain, MAX_DOCUMENT_BYTES + 1, &cache).is_ok());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_recovery_copy_of_an_embedded_drawing_carries_its_pictures() {
        let (dir, cache) = drawing_folder("embed-recovery");
        let images = Assets::at(dir.join("source.assets"));
        let name = images.add_bytes(&picture(7)).unwrap().name;
        let document = embedding_drawing(std::slice::from_ref(&name));
        let recovered = save_recovery(&dir.join("recovery"), &document, Some(&images)).unwrap();
        // The copy is the only thing kept: no images folder is made beside it.
        assert_eq!(fs::read_dir(dir.join("recovery")).unwrap().count(), 1);
        assert!(fs::read_to_string(&recovered).unwrap().contains(&name));
        let (loaded, _) = load(&recovered).unwrap();
        assert!(assets::missing_in(&loaded, std::slice::from_ref(&cache)).is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_drawing_that_does_not_embed_its_images_saves_without_any_embedding_keys() {
        let (dir, _) = drawing_folder("embed-off");
        let folder = dir.join("drawing.assets");
        let name = Assets::at(folder.clone())
            .add_bytes(&picture(5))
            .unwrap()
            .name;
        let mut document = embedding_drawing(std::slice::from_ref(&name));
        document.embed_assets = false;
        let copy = embedded(&document, std::slice::from_ref(&folder)).unwrap();
        assert_eq!(
            copy, document,
            "nothing is added to a drawing that does not embed"
        );
        let text = String::from_utf8(document_bytes(&document).unwrap()).unwrap();
        assert!(!text.contains("embed_assets") && !text.contains("embedded_assets"));
        // The same drawing with the flag absent from its JSON is the same bytes again.
        let legacy = serde_json::to_string_pretty(&document).unwrap();
        assert_eq!(text, legacy);
        // Keys that do not belong to an embedding drawing are refused, not written.
        let mut stray = document.clone();
        stray
            .embedded_assets
            .insert(name.clone(), STANDARD.encode(picture(5)));
        assert!(document_bytes(&stray).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_embedded_drawing_is_refused_unless_it_carries_exactly_the_images_it_uses() {
        let (dir, _) = drawing_folder("embed-exact");
        let folder = dir.join("drawing.assets");
        let name = Assets::at(folder.clone())
            .add_bytes(&picture(6))
            .unwrap()
            .name;
        let document = embedding_drawing(std::slice::from_ref(&name));
        // Written without embedding, it has an image it does not carry.
        assert!(document_bytes(&document).is_err());
        let mut extra = embedded(&document, std::slice::from_ref(&folder)).unwrap();
        assert!(document_bytes(&extra).is_ok());
        extra
            .embedded_assets
            .insert("sha256-0.png".into(), String::new());
        assert!(document_bytes(&extra).is_err());
        fs::remove_dir_all(dir).unwrap();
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
        assert!(
            save_if_unchanged(
                &path,
                &Some(bytes.clone()),
                &huge,
                &mut None,
                &mut CheckedAssets::default()
            )
            .is_err()
        );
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
    #[test]
    fn a_second_save_reuses_the_base64_text_of_each_image() {
        let (dir, _) = drawing_folder("embed-cache");
        let folder = dir.join("drawing.assets");
        // A picture no other test uses, so its text cannot be cached before this test runs.
        let name = Assets::at(folder.clone())
            .add_bytes(&picture(201))
            .unwrap()
            .name;
        let document = embedding_drawing(std::slice::from_ref(&name));
        let folders = std::slice::from_ref(&folder);
        let before = ENCODED.with(std::cell::Cell::get);
        let first = embedded(&document, folders).unwrap();
        let once = ENCODED.with(std::cell::Cell::get);
        let second = embedded(&document, folders).unwrap();
        assert_eq!(once, before + 1, "the first save encodes the image");
        assert_eq!(
            ENCODED.with(std::cell::Cell::get),
            once,
            "the second save reuses the cached text"
        );
        assert_eq!(first, second);
        assert_eq!(second.embedded_assets[&name], STANDARD.encode(picture(201)));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_base64_cache_is_emptied_before_it_passes_its_limit() {
        let mut cache = Base64Cache::default();
        remember(&mut cache, 10, "a", (1, Arc::from("abcdef")));
        remember(&mut cache, 10, "b", (1, Arc::from("ghijkl")));
        assert_eq!(cache.texts.len(), 1, "the first text was emptied out");
        assert!(cache.texts.contains_key("b"));
        assert_eq!(cache.bytes, 6);
        // Replacing a name's text counts only the new text.
        remember(&mut cache, 10, "b", (1, Arc::from("mn")));
        assert_eq!(cache.bytes, 2);
    }

    /// Even a large file with the same stamp must be read before a save; otherwise an external
    /// writer can change its contents without changing its length and timestamp.
    #[cfg(unix)]
    #[test]
    fn a_large_file_is_read_before_a_save_even_with_an_unchanged_stamp() {
        use std::os::unix::fs::PermissionsExt;
        let dir = private_test_dir("stamp-large");
        let path = dir.join("large.rune-canvas.json");
        let mut document = Document::default();
        document.meta.title = "a".repeat(MIB as usize + 1);
        let bytes = document_bytes(&document).unwrap();
        atomic_write(&path, &bytes).unwrap();
        let last_seen = Some(bytes.clone());
        let mut confirmed = file_stamp(&path);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
        assert!(read_bytes(&path).is_err(), "the file cannot be read");
        document.meta.title = "b".repeat(MIB as usize + 1);
        assert!(
            save_if_unchanged(
                &path,
                &last_seen,
                &document,
                &mut confirmed,
                &mut CheckedAssets::default()
            )
            .is_err()
        );
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        let changed = document_bytes(&document).unwrap();
        assert_eq!(changed.len(), bytes.len());
        fs::write(&path, &changed).unwrap();
        let modified = confirmed.unwrap().1;
        fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(modified))
            .unwrap();
        assert_eq!(file_stamp(&path), confirmed);
        let outside = fs::read(&path).unwrap();
        document.meta.title = "c".repeat(MIB as usize + 1);
        assert!(
            save_if_unchanged(
                &path,
                &last_seen,
                &document,
                &mut confirmed,
                &mut CheckedAssets::default()
            )
            .is_err()
        );
        assert_eq!(fs::read(&path).unwrap(), outside);
        fs::remove_dir_all(dir).unwrap();
    }

    /// A file of 1 MB or less is read before every save, as it always was, whatever its stamp.
    #[cfg(unix)]
    #[test]
    fn a_small_file_is_read_before_every_save_whatever_its_stamp() {
        use std::os::unix::fs::PermissionsExt;
        let dir = private_test_dir("stamp-small");
        let path = dir.join("small.rune-canvas.json");
        let document = Document::default();
        let bytes = document_bytes(&document).unwrap();
        atomic_write(&path, &bytes).unwrap();
        let mut confirmed = file_stamp(&path);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
        assert!(
            save_if_unchanged(
                &path,
                &Some(bytes),
                &document,
                &mut confirmed,
                &mut CheckedAssets::default()
            )
            .is_err()
        );
        fs::remove_dir_all(dir).unwrap();
    }
    /// Ages a file's modification time past `RECENT_IMAGE`, so a save may trust it.
    fn age(path: &Path) {
        fs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_times(
                fs::FileTimes::new()
                    .set_modified(std::time::SystemTime::now() - Duration::from_secs(3600)),
            )
            .unwrap();
    }

    #[test]
    fn a_quiet_save_writes_the_drawing_and_reports_nothing_back() {
        let dir = private_test_dir("quiet-save");
        let path = dir.join("drawing.rune-canvas.json");
        let p = Persistence::start(
            path.clone(),
            None,
            std::sync::Arc::new(std::sync::Mutex::new(None)),
        );
        let mut document = Document::default();
        document.meta.title = "Panned".into();
        p.save_quiet(document.clone(), 0);
        p.flush().unwrap();
        assert_eq!(load(&path).unwrap().0, document);
        assert!(p.events.try_recv().is_err(), "a quiet save is not reported");
        drop(p);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_quiet_save_replacing_a_reporting_save_still_reports_it() {
        let dir = private_test_dir("quiet-merge");
        let path = dir.join("drawing.rune-canvas.json");
        let p = Persistence::start(
            path.clone(),
            None,
            std::sync::Arc::new(std::sync::Mutex::new(None)),
        );
        let mut edited = Document::default();
        edited.meta.title = "Edited".into();
        p.save(edited.clone(), 1);
        p.save_quiet(edited.clone(), 1);
        p.flush().unwrap();
        assert_eq!(load(&path).unwrap().0, edited);
        assert!(
            matches!(p.events.try_recv(), Ok(Event::Saved(1))),
            "the edit's save still reports back"
        );
        drop(p);
        fs::remove_dir_all(dir).unwrap();
    }

    /// An image a save has checked is not read again while its length and time are unchanged; a
    /// changed or missing image is caught, and so is one modified too recently to be trusted.
    #[cfg(unix)]
    #[test]
    fn an_image_checked_by_a_save_is_not_read_again_until_it_changes() {
        let (dir, _) = drawing_folder("assets-checked");
        let path = dir.join("drawing.rune-canvas.json");
        let folder = assets::folder_for(&path);
        let name = Assets::at(folder.clone())
            .add_bytes(&picture(210))
            .unwrap()
            .name;
        let file = folder.join(&name);
        let mut document = embedding_drawing(std::slice::from_ref(&name));
        document.embed_assets = false;
        let mut checked = CheckedAssets::default();

        ensure_assets_with(&path, &document, &mut checked).unwrap();
        assert!(
            !checked.holds(&folder, &name),
            "a picture written just now is not trusted"
        );
        age(&file);
        ensure_assets_with(&path, &document, &mut checked).unwrap();
        assert!(checked.holds(&folder, &name));

        // Same length and time, different bytes: a read would fail, so the save must not read it.
        let stamp = image_stamp(&file).unwrap();
        let mut other = picture(210);
        other[0] ^= 0xff;
        fs::write(&file, &other).unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&file)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(stamp.1))
            .unwrap();
        assert_eq!(image_stamp(&file), Some(stamp));
        ensure_assets_with(&path, &document, &mut checked)
            .expect("an unchanged file is not read again");

        // A longer file is changed: it is read, and its bytes no longer match the name.
        let mut longer = picture(210);
        longer.push(0);
        fs::write(&file, &longer).unwrap();
        assert!(ensure_assets_with(&path, &document, &mut checked).is_err());
        assert!(!checked.holds(&folder, &name));

        // A deleted file is reported as missing, whatever the cache holds.
        fs::write(&file, picture(210)).unwrap();
        age(&file);
        ensure_assets_with(&path, &document, &mut checked).unwrap();
        fs::remove_file(&file).unwrap();
        assert!(ensure_assets_with(&path, &document, &mut checked).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_embedded_drawing_is_written_as_version_three_and_any_other_as_version_two() {
        let (dir, _) = drawing_folder("version-write");
        let folder = dir.join("drawing.assets");
        let name = Assets::at(folder.clone())
            .add_bytes(&picture(202))
            .unwrap()
            .name;
        let mut document = embedding_drawing(std::slice::from_ref(&name));
        let copy = embedded(&document, std::slice::from_ref(&folder)).unwrap();
        assert_eq!(copy.version, EMBEDDED_VERSION);
        let text = String::from_utf8(document_bytes(&copy).unwrap()).unwrap();
        assert!(text.contains("\"version\": 3"));
        // Held as version 2 in memory, an embedded drawing is still written as version 3.
        let mut held = copy.clone();
        held.version = VERSION;
        let held = String::from_utf8(document_bytes(&held).unwrap()).unwrap();
        assert!(held.contains("\"version\": 3"));
        // A drawing that does not embed its images is written as version 2, as before.
        document.embed_assets = false;
        let plain = String::from_utf8(document_bytes(&document).unwrap()).unwrap();
        assert!(plain.contains("\"version\": 2") && !plain.contains("\"version\": 3"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn version_three_loads_as_the_same_drawing_and_version_four_is_refused() {
        let (dir, cache) = drawing_folder("version-load");
        let path = dir.join("fox.rune-canvas.json");
        let folder = dir.join("fox.assets");
        let name = Assets::at(folder.clone())
            .add_bytes(&picture(203))
            .unwrap()
            .name;
        let document = embedding_drawing(std::slice::from_ref(&name));
        let copy = embedded(&document, std::slice::from_ref(&folder)).unwrap();
        write_private(&path, &copy).unwrap();
        assert!(
            fs::read_to_string(&path)
                .unwrap()
                .contains("\"version\": 3")
        );
        fs::remove_dir_all(&folder).unwrap();
        let (loaded, _) = load(&path).unwrap();
        assert_eq!(loaded.version, VERSION);
        assert_eq!(loaded.elements, document.elements);
        assert!(cache.join(&name).is_file());
        // A version 3 file without embedded images is valid, and version 4 is not.
        let plain = Document {
            version: EMBEDDED_VERSION,
            ..Document::default()
        };
        let plain = read_document(&serde_json::to_vec(&plain).unwrap()).unwrap();
        assert_eq!(plain.version, VERSION);
        plain.validate().unwrap();
        let newer = Document {
            version: EMBEDDED_VERSION + 1,
            ..Document::default()
        };
        assert!(newer.validate().is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
