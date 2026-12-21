//! Content-addressed images beside a document.
//!
//! `name.rune-canvas.json` keeps its images in `name.assets/sha256-<hash>.<ext>`. A drawing that
//! has no file yet uses a private folder for the session. A drawing that embeds its images keeps
//! them in one shared, content-addressed folder under the app data directory, which every lookup
//! also searches. Names come only from content hashes, so nothing in a document can name a path,
//! and nothing is read through a symlink.
use crate::scene::{ColorSwap, Document, Obscure, valid_asset};
use crate::svg_colors;
use rune::{Image, ImageCache, Waker};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime};
// The browser's `std` clock panics; Rune's page clock is the same API on wasm32.
#[cfg(target_arch = "wasm32")]
use rune::time::Instant;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;
use uuid::Uuid;

/// The largest image file, in bytes.
pub const MAX_BYTES: u64 = 32 * 1024 * 1024;
pub(crate) const MAX_SVG_BYTES: usize = 4 * 1024 * 1024;
/// The largest side Rune decodes.
const MAX_SIDE: u32 = 8_192;
const MAX_PIXELS: u64 = 48_000_000;
/// Decoded images kept; the least recently drawn go first.
const MAX_DECODED: usize = 2048;
/// Approximate pixel and mip memory retained by our cache, excluding pictures currently drawn.
const MAX_CACHE_BYTES: u64 = 256 * 1024 * 1024;
/// Reading/validation jobs; Rune bounds its own decoder workers separately.
const MAX_PENDING: usize = 8;
/// A broken or missing image is looked for again after this long.
const RETRY: Duration = Duration::from_secs(2);

/// A stored image.
#[derive(Clone, Debug, PartialEq)]
pub struct Added {
    pub name: String,
    pub natural: [f32; 2],
}

/// What there is to draw for an asset right now.
#[derive(Clone)]
pub enum Picture {
    Loading,
    Ready(Image),
    Broken(String),
}

struct Slot {
    picture: Picture,
    since: Instant,
    used: u64,
    last_epoch: u64,
}

/// One decoded picture: its folder and name, then the colour map hash (0 for a picture with no
/// colour swaps, and for anything not an SVG), the raster size in pixels (0 for non-SVG), and
/// the obscure-regions hash (0 for an unprocessed picture).
type PictureKey = (PathBuf, String, u64, u32, u64);

/// The raster size an SVG is drawn at when nothing asks for another: what it was before sizes.
const DEFAULT_SVG_PIXELS: u32 = 1024;

/// The raster size for an SVG drawn `side` screen points across: the next power of two from 256
/// to 4096, so zooming re-rasterizes only when it crosses a power of two.
pub fn svg_pixels(side: f32) -> u32 {
    let side = side.clamp(1.0, 4096.0).ceil() as u32;
    side.next_power_of_two().clamp(256, 4096)
}

#[derive(Default)]
struct Decoded {
    slots: HashMap<PictureKey, Slot>,
    clock: u64,
    epoch: u64,
}

/// A ready picture of the same asset, colours and folder, at the nearest other size: drawn while
/// the wanted size decodes, so zooming shows the last sharp copy rather than a placeholder.
fn nearby_ready(decoded: &Decoded, key: &PictureKey) -> Option<Picture> {
    decoded
        .slots
        .iter()
        .filter(|(other, _)| {
            other.0 == key.0
                && other.1 == key.1
                && other.2 == key.2
                && other.3 != key.3
                && other.4 == key.4
        })
        .filter_map(|(other, slot)| match &slot.picture {
            Picture::Ready(image) if image.is_ready() => Some((other.3.abs_diff(key.3), image)),
            _ => None,
        })
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, image)| Picture::Ready(image.clone()))
}

impl Decoded {
    fn prune(&mut self, keep: &PictureKey) {
        loop {
            let bytes: u64 = self
                .slots
                .values()
                .filter_map(|slot| match &slot.picture {
                    Picture::Ready(image) => image.size(),
                    _ => None,
                })
                .map(|[w, h]| u64::from(w) * u64::from(h) * 16 / 3)
                .sum();
            let over_count = self.slots.len() > MAX_DECODED;
            let over_bytes = bytes > MAX_CACHE_BYTES && self.slots.len() > 1;
            if !over_count && !over_bytes {
                break;
            }
            // Prefer evicting older-epoch non-Loading slots in LRU order. Never evict Loading
            // slots or current-epoch Ready slots unless we are over MAX_DECODED.
            let Some((oldest, is_protected)) = self
                .slots
                .iter()
                .filter(|(key, _)| *key != keep)
                .min_by_key(|(_, slot)| {
                    let is_loading = matches!(slot.picture, Picture::Loading);
                    let is_current = slot.last_epoch >= self.epoch;
                    (is_loading, is_current, slot.used)
                })
                .map(|(name, slot)| {
                    let is_loading = matches!(slot.picture, Picture::Loading);
                    let is_current_ready =
                        slot.last_epoch >= self.epoch && matches!(slot.picture, Picture::Ready(_));
                    (name.clone(), is_loading || is_current_ready)
                })
            else {
                break;
            };
            if is_protected && !over_count {
                break;
            }
            self.slots.remove(&oldest);
        }
    }
}

#[derive(Clone)]
struct MemoryAsset {
    bytes: Vec<u8>,
    /// True when the server already baked `redact`/`obscure` regions into a PNG, so
    /// the bytes intentionally do not match the original content-hash asset name.
    baked: bool,
}

pub struct Assets {
    folder: PathBuf,
    /// The shared folder of embedded images, searched after `folder`.
    embedded: PathBuf,
    /// Deletes a session folder with its owner.
    temporary: bool,
    decoded: Arc<Mutex<Decoded>>,
    cache: Arc<OnceLock<ImageCache>>,
    /// Images supplied in memory by name (the browser viewer, whose drawings carry
    /// their images embedded). Empty on native, where folders are the only store.
    memory: Arc<Mutex<HashMap<String, MemoryAsset>>>,
    pending: Arc<AtomicUsize>,
    waker: Arc<Mutex<Option<Waker>>>,
    /// Headless renders wait for every image instead of drawing a placeholder first.
    blocking: bool,
}

impl Drop for Assets {
    fn drop(&mut self) {
        if self.temporary && is_real_directory(&self.folder) {
            let _ = fs::remove_dir_all(&self.folder);
        }
    }
}

fn is_real_directory(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

/// Open the final directory itself, never a link. On Linux, subsequent accesses use this
/// handle so replacing the directory name cannot redirect them outside the asset folder.
fn open_folder(folder: &Path) -> Result<fs::File, String> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        const O_DIRECTORY: i32 = 0o200000;
        const O_NOFOLLOW: i32 = 0o400000;
        options.custom_flags(O_DIRECTORY | O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Windows only opens directory handles with FILE_FLAG_BACKUP_SEMANTICS.
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS);
    }
    #[cfg(not(target_os = "linux"))]
    if !is_real_directory(folder) {
        return Err("The image folder is not a plain folder".into());
    }
    let file = options.open(folder).map_err(|e| match e.kind() {
        // A drawing copied without its .assets folder: say what is wrong, not the OS error.
        std::io::ErrorKind::NotFound => "The image file is missing".to_owned(),
        _ => "The image folder cannot be read".to_owned(),
    })?;
    if !file.metadata().map_err(|e| e.to_string())?.is_dir() {
        return Err("The image folder is not a plain folder".into());
    }
    Ok(file)
}

fn anchored_folder(folder: &Path, handle: &fs::File) -> PathBuf {
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        let _ = folder;
        PathBuf::from(format!("/proc/self/fd/{}", handle.as_raw_fd()))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = handle;
        folder.to_path_buf()
    }
}

/// The folder that belongs to a document file.
pub fn folder_for(document: &Path) -> PathBuf {
    let name = document
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stem = name
        .strip_suffix(".rune-canvas.json")
        .or_else(|| name.strip_suffix(".json"))
        .unwrap_or(&name);
    document.with_file_name(format!("{stem}.assets"))
}

/// The folder a document's images live in: beside the file, or the shared embedded folder when
/// the document carries its images in the file.
pub fn home_folder(document: &Path, embed: bool) -> PathBuf {
    if embed {
        embedded_folder()
    } else {
        folder_for(document)
    }
}

#[cfg(test)]
thread_local! {
    /// Tests keep embedded images in their own folder, not in the user's data directory.
    pub static EMBEDDED_FOLDER: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// The shared folder of images that were embedded in a drawing file. Content-addressed, so a
/// name always holds the same bytes, and searched after a drawing's own folder.
pub fn embedded_folder() -> PathBuf {
    #[cfg(test)]
    if let Some(folder) = EMBEDDED_FOLDER.with(|f| f.borrow().clone()) {
        return folder;
    }
    // No app-data directory exists in a browser; embedded images arrive in memory.
    #[cfg(target_arch = "wasm32")]
    return PathBuf::from("embedded-assets");
    #[cfg(not(target_arch = "wasm32"))]
    crate::app::app_data().join("embedded-assets")
}

/// Every asset a document refers to.
pub fn referenced(document: &Document) -> HashSet<&str> {
    document
        .elements
        .iter()
        .filter_map(|e| e.image.as_ref())
        .map(|i| i.asset.as_str())
        .collect()
}

/// The assets a document refers to that are not in `folder`.
pub fn missing<'a>(document: &'a Document, folder: &Path) -> Vec<&'a str> {
    missing_in(document, std::slice::from_ref(&folder.to_path_buf()))
}

/// The assets a document refers to that are in none of `folders`.
pub fn missing_in<'a>(document: &'a Document, folders: &[PathBuf]) -> Vec<&'a str> {
    let mut names: Vec<&str> = referenced(document)
        .into_iter()
        .filter(|name| !folders.iter().any(|folder| locate(folder, name).is_ok()))
        .collect();
    names.sort_unstable();
    names
}

fn locate(folder: &Path, name: &str) -> Result<PathBuf, String> {
    if !valid_asset(name) {
        return Err("Invalid asset name".into());
    }
    if !is_real_directory(folder) {
        return Err("The image folder is missing".into());
    }
    let path = folder.join(name);
    let meta = fs::symlink_metadata(&path).map_err(|_| "The image file is missing".to_string())?;
    if !meta.is_file() {
        return Err("The image is not a regular file".into());
    }
    if meta.len() > MAX_BYTES {
        return Err("The image file is too large".into());
    }
    Ok(path)
}

fn read(folder: &Path, name: &str) -> Result<Vec<u8>, String> {
    if !valid_asset(name) {
        return Err("Invalid asset name".into());
    }
    let directory = open_folder(folder)?;
    let path = anchored_folder(folder, &directory).join(name);
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        const O_NOFOLLOW: i32 = 0o400000;
        options.custom_flags(O_NOFOLLOW);
    }
    #[cfg(not(target_os = "linux"))]
    if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
        return Err("The image is not a regular file".into());
    }
    let file = options.open(&path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => "The image file is missing".to_owned(),
        _ => format!("Cannot read the image: {e}"),
    })?;
    let metadata = file.metadata().map_err(|e| e.to_string())?;
    if !metadata.is_file() || metadata.len() > MAX_BYTES {
        return Err("The image is not a regular file or is too large".into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Cannot read the image: {e}"))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("The image file is too large".into());
    }
    if !name.starts_with(&hash_prefix(&bytes)) {
        return Err("The image does not match its name".into());
    }
    Ok(bytes)
}

/// The bytes of an asset from the first folder that holds a copy which passes its name check.
/// Copies that fail are skipped, and the error reported is the first real one, if any.
pub fn load_from(folders: &[PathBuf], name: &str) -> Result<Vec<u8>, String> {
    const MISSING: &str = "The image file is missing";
    let mut found = None;
    for folder in folders {
        match read(folder, name) {
            Ok(bytes) => return Ok(bytes),
            Err(e) if e != MISSING => {
                found.get_or_insert(e);
            }
            Err(_) => {}
        }
    }
    Err(found.unwrap_or_else(|| MISSING.to_owned()))
}

/// The name an image with these bytes and this extension is stored under.
pub fn name_for(bytes: &[u8], extension: &str) -> String {
    format!("{}{extension}", hash_prefix(bytes))
}

/// Whether `bytes` are the content an asset name was made from.
pub fn matches_name(name: &str, bytes: &[u8]) -> bool {
    name.starts_with(&hash_prefix(bytes))
}

/// Keep checked bytes in an embedded-image folder, which is created private to this user.
pub fn keep_embedded(folder: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    private_directory(folder)?;
    store(folder, name, bytes)
}

/// An embedded image not used for this long is deleted when the app starts. A drawing that uses it
/// carries its own bytes, so the image is restored the next time that drawing opens.
pub const EMBEDDED_MAX_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// Marks an image in `folder` as used now, by updating its modification time. Best effort: an
/// image that cannot be touched is left as it is.
pub fn touch(folder: &Path, name: &str) {
    let Ok(path) = locate(folder, name) else {
        return;
    };
    if let Ok(file) = OpenOptions::new().write(true).open(path) {
        let _ = file.set_modified(SystemTime::now());
    }
}

/// Deletes the regular files in `folder` last modified more than `max_age` before `now`, and
/// returns how many it deleted. Subfolders and links are left alone, and a missing folder deletes
/// nothing.
pub fn prune_embedded(folder: &Path, now: SystemTime, max_age: Duration) -> usize {
    if !is_real_directory(folder) {
        return 0;
    }
    let Ok(entries) = fs::read_dir(folder) else {
        return 0;
    };
    let mut deleted = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        let Ok(modified) = meta.modified() else {
            continue;
        };
        if meta.is_file()
            && now.duration_since(modified).unwrap_or_default() > max_age
            && fs::remove_file(&path).is_ok()
        {
            deleted += 1;
        }
    }
    deleted
}

fn hash_prefix(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::from("sha256-");
    for byte in Sha256::digest(bytes) {
        let _ = write!(out, "{byte:02x}");
    }
    out.push('.');
    out
}

/// Identify and fully check image bytes. Returns the file extension and natural size.
pub fn sniff(bytes: &[u8]) -> Result<(&'static str, [f32; 2]), String> {
    inspect(bytes, true)
}

fn inspect(bytes: &[u8], decode: bool) -> Result<(&'static str, [f32; 2]), String> {
    if bytes.len() as u64 > MAX_BYTES {
        return Err("The image is larger than 32 MiB".into());
    }
    let format = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        (image::ImageFormat::Png, "png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        (image::ImageFormat::Jpeg, "jpg")
    } else if bytes.len() > 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        (image::ImageFormat::WebP, "webp")
    } else {
        return Ok(("svg", svg_size(bytes)?));
    };
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format.0);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let bad = |e: image::ImageError| format!("The image cannot be read: {e}");
    let mut decoder = reader.into_decoder().map_err(bad)?;
    use image::ImageDecoder;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_PIXELS {
        return Err("The image has too many pixels".into());
    }
    // The renderer turns photos upright, so the natural size is the upright one.
    let turned = decoder.orientation().is_ok_and(|o| o.to_exif() >= 5);
    if decode {
        image::DynamicImage::from_decoder(decoder).map_err(bad)?;
    }
    let (w, h) = (w as f32, h as f32);
    Ok((format.1, if turned { [h, w] } else { [w, h] }))
}

fn svg_size(bytes: &[u8]) -> Result<[f32; 2], String> {
    let unknown = || "Not a PNG, JPEG, WebP or SVG image".to_string();
    if bytes.len() > MAX_SVG_BYTES {
        return Err("The image is too large or not a supported format".into());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| unknown())?;
    if !text
        .trim_start_matches('\u{feff}')
        .trim_start()
        .starts_with('<')
    {
        return Err(unknown());
    }
    // No DTDs, so no entities.
    let tree = roxmltree::Document::parse(text).map_err(|e| format!("Invalid SVG: {e}"))?;
    let root = tree.root_element();
    if root.tag_name().name() != "svg" {
        return Err(unknown());
    }
    for node in tree.descendants().filter(roxmltree::Node::is_element) {
        // A picture must not pull in other files.
        let external = node.attributes().any(|a| {
            a.name() == "href" && {
                let v = a.value().trim_start();
                !(v.is_empty() || v.starts_with('#') || v.starts_with("data:image/"))
            }
        });
        let styled = node.tag_name().name() == "style"
            && node
                .text()
                .is_some_and(|t| t.to_ascii_lowercase().contains("@import"));
        if external && !matches!(node.tag_name().name(), "a") || styled {
            return Err("The SVG refers to other files".into());
        }
    }
    let length = |name: &str| {
        let text = root.attribute(name)?.trim();
        let (number, unit) = text.split_at(
            text.find(|c: char| !matches!(c, '0'..='9' | '.' | '+' | '-' | 'e' | 'E'))
                .unwrap_or(text.len()),
        );
        let scale = match unit.trim() {
            "" | "px" => 1.0,
            "pt" => 4.0 / 3.0,
            "mm" => 96.0 / 25.4,
            "cm" => 96.0 / 2.54,
            "in" => 96.0,
            _ => return None,
        };
        number.parse::<f32>().ok().map(|n| n * scale)
    };
    let view_box = root.attribute("viewBox").and_then(|v| {
        let n: Vec<f32> = v
            .split([' ', ','])
            .filter(|s| !s.is_empty())
            .filter_map(|s| s.parse().ok())
            .collect();
        (n.len() == 4).then(|| [n[2], n[3]])
    });
    let ok = |n: &f32| (1.0..=100_000.0).contains(n);
    let size = match (
        length("width").filter(ok),
        length("height").filter(ok),
        view_box,
    ) {
        (Some(w), Some(h), _) => [w, h],
        (Some(w), None, Some(v)) if v[0] > 0.0 => [w, w * v[1] / v[0]],
        (None, Some(h), Some(v)) if v[1] > 0.0 => [h * v[0] / v[1], h],
        (_, _, Some(v)) => v,
        _ => [300.0, 150.0],
    };
    if size.iter().all(ok) {
        Ok(size)
    } else {
        Err("The SVG has no usable size".into())
    }
}

fn private_directory(path: &Path) -> Result<(), String> {
    let parent = path.parent().ok_or("The image folder has no parent")?;
    fs::create_dir_all(parent).map_err(|e| format!("Cannot create the image folder: {e}"))?;
    match fs::create_dir(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(format!("Cannot create the image folder: {e}")),
    }
    let directory = open_folder(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        directory
            .set_permissions(fs::Permissions::from_mode(0o700))
            .map_err(|e| e.to_string())?;
    }
    #[cfg(not(unix))]
    drop(directory);
    Ok(())
}

/// Put checked bytes in a folder under their name, leaving an identical file alone.
fn store(folder: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    if read(folder, name).is_ok_and(|old| old == bytes) {
        return Ok(());
    }
    if !is_real_directory(folder) {
        fs::create_dir_all(folder).map_err(|e| format!("Cannot create the image folder: {e}"))?;
        if !is_real_directory(folder) {
            return Err("The image folder is not a plain folder".into());
        }
    }
    let directory = open_folder(folder)?;
    let anchored = anchored_folder(folder, &directory);
    let temp = anchored.join(format!(".crtalo-{}.tmp", Uuid::new_v4().simple()));
    let result = (|| -> Result<(), String> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temp).map_err(|e| e.to_string())?;
        file.write_all(bytes).map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        // Renaming replaces a link rather than following it.
        fs::rename(&temp, anchored.join(name)).map_err(|e| e.to_string())?;
        let _ = directory.sync_all();
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result.map_err(|e| format!("Cannot store the image: {e}"))
}

impl Assets {
    /// The images in a given folder, which need not exist yet.
    pub fn at(folder: PathBuf) -> Self {
        Self {
            folder,
            embedded: embedded_folder(),
            temporary: false,
            decoded: Arc::default(),
            cache: Arc::default(),
            memory: Arc::default(),
            pending: Arc::default(),
            waker: Arc::default(),
            blocking: false,
        }
    }

    /// The images of a document file: beside it, or in the embedded folder if the document
    /// carries them in the file.
    pub fn for_document(path: &Path, embed: bool) -> Self {
        Self::at(home_folder(path, embed))
    }

    /// Read another folder using the same bounded cache, decode workers and window waker.
    pub fn for_folder(&self, folder: PathBuf) -> Self {
        Self {
            folder,
            embedded: self.embedded.clone(),
            temporary: false,
            decoded: self.decoded.clone(),
            cache: self.cache.clone(),
            memory: self.memory.clone(),
            pending: self.pending.clone(),
            waker: self.waker.clone(),
            blocking: self.blocking,
        }
    }

    /// A private folder for a drawing that has no file yet. Created when first used and removed
    /// with this value.
    pub fn untitled() -> Self {
        // The runtime folder is preferred when the system sets one; otherwise the state folder.
        let folder = match crate::paths::PathEnv::current().xdg_runtime_dir {
            Some(runtime) => runtime.join("crtalo"),
            None => crate::paths::state_dir(),
        };
        let mut assets =
            Self::at(folder.join(format!("session-{}.assets", Uuid::new_v4().simple())));
        assets.temporary = true;
        assets
    }

    /// Wait for images to decode instead of drawing a placeholder first.
    pub fn blocking(mut self) -> Self {
        self.blocking = true;
        self
    }

    /// An `Assets` with no folder access: pictures come only from [`Self::put_memory`]
    /// (checked against their content-hash names exactly like folder images) and are
    /// decoded inline, since wasm32 has no image threads to hand work to. The browser
    /// viewer loads drawings whose images are embedded in the file this way.
    #[allow(dead_code)] // the browser viewer (lib) is the consumer.
    pub fn in_memory() -> Self {
        Self {
            folder: PathBuf::from("crtalo-web-memory"),
            embedded: PathBuf::from("crtalo-web-memory"),
            temporary: false,
            decoded: Arc::default(),
            cache: Arc::default(),
            memory: Arc::default(),
            pending: Arc::default(),
            waker: Arc::default(),
            blocking: true,
        }
    }

    /// Register one in-memory image under its content-hash `name`. The bytes are
    /// checked (size, format, name) when the picture is first decoded, like a file.
    /// Any cached `Broken` slots for `name` are evicted so newly arrived bytes decode
    /// immediately instead of waiting out `RETRY`.
    #[allow(dead_code)]
    pub fn put_memory(&self, name: &str, bytes: Vec<u8>) {
        self.insert_memory(name, bytes, false);
    }

    /// Register a server-baked image (whose `redact`/`obscure` regions were already
    /// flattened to PNG by the Live Share host, so the bytes intentionally differ from
    /// the original content-hash `name`). Skips `matches_name` and avoids double-applying
    /// client-side `obscure` effects.
    #[allow(dead_code)]
    pub fn put_baked_memory(&self, name: &str, bytes: Vec<u8>) {
        self.insert_memory(name, bytes, true);
    }

    fn insert_memory(&self, name: &str, bytes: Vec<u8>, baked: bool) {
        if let Ok(mut memory) = self.memory.lock() {
            memory.insert(name.to_owned(), MemoryAsset { bytes, baked });
        }
        if let Ok(mut decoded) = self.decoded.lock() {
            decoded
                .slots
                .retain(|key, slot| !(key.1 == name && matches!(slot.picture, Picture::Broken(_))));
        }
    }

    /// A read-only fingerprint of the cached decode state for `names`, without starting
    /// any decodes or mutating LRU / epoch tracking. Changes when a slot becomes ready,
    /// broken, or evicted, or when in-memory bytes arrive or change length for a name.
    #[allow(dead_code)] // the browser viewer (lib) is the consumer.
    pub fn ready_fingerprint(&self, names: &[&str]) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        // Read `memory` and drop its lock before locking `decoded` to match `picture_inner`
        // and never hold both locks simultaneously.
        let memory_presence: Vec<Option<usize>> = if let Ok(memory) = self.memory.lock() {
            names
                .iter()
                .map(|name| memory.get(*name).map(|entry| entry.bytes.len()))
                .collect()
        } else {
            vec![None; names.len()]
        };
        let decoded = self.decoded.lock().ok();
        for (name, mem_len) in names.iter().zip(memory_presence) {
            name.hash(&mut hasher);
            mem_len.hash(&mut hasher);
            if let Some(ref decoded) = decoded {
                let mut matching: Vec<(u64, u32, u64, u8)> = decoded
                    .slots
                    .iter()
                    .filter(|(key, _)| key.0 == self.folder && key.1 == *name)
                    .map(|(key, slot)| {
                        let tag = match &slot.picture {
                            Picture::Ready(img) if img.is_ready() => 1u8,
                            Picture::Ready(_) | Picture::Loading => 2u8,
                            Picture::Broken(_) => 3u8,
                        };
                        (key.2, key.3, key.4, tag)
                    })
                    .collect();
                matching.sort_unstable();
                matching.len().hash(&mut hasher);
                for entry in matching {
                    entry.hash(&mut hasher);
                }
            }
        }
        hasher.finish()
    }

    pub fn set_waker(&self, waker: Waker) {
        if let Ok(mut slot) = self.waker.lock() {
            *slot = Some(waker);
        }
    }

    /// Keep the window's waker when the document changes.
    pub fn with_waker_of(self, other: &Assets) -> Self {
        if let Some(waker) = other.waker.lock().ok().and_then(|w| w.clone()) {
            self.set_waker(waker);
        }
        self
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// Every folder an image may be read from, nearest first.
    pub fn folders(&self) -> Vec<PathBuf> {
        if self.embedded == self.folder {
            vec![self.folder.clone()]
        } else {
            vec![self.folder.clone(), self.embedded.clone()]
        }
    }

    /// Check image bytes and store them. The same bytes always get the same name.
    #[allow(dead_code)] // Paste, Insert and image placement call this.
    pub fn add_bytes(&self, bytes: &[u8]) -> Result<Added, String> {
        let (extension, natural) = sniff(bytes)?;
        let name = name_for(bytes, extension);
        if self.temporary || self.folder == self.embedded {
            private_directory(&self.folder)?;
        }
        store(&self.folder, &name, bytes)?;
        Ok(Added { name, natural })
    }

    /// The file of a stored asset, if it is a regular file in the folder.
    #[allow(dead_code)]
    pub fn path(&self, name: &str) -> Result<PathBuf, String> {
        locate(&self.folder, name)
    }

    /// The bytes of a stored asset, checked against its name.
    pub fn load(&self, name: &str) -> Result<Vec<u8>, String> {
        load_from(&self.folders(), name)
    }

    /// Copy what `document` needs, and what its history may bring back, into `folder`. Fails if
    /// the document needs an image that cannot be read; history is best effort.
    pub fn copy_to<'a>(
        &self,
        folder: &Path,
        document: &Document,
        history: impl IntoIterator<Item = &'a Document>,
    ) -> Result<(), String> {
        if folder == self.folder {
            return Ok(());
        }
        let needed = referenced(document);
        for name in &needed {
            let bytes = self
                .load(name)
                .map_err(|e| format!("An image in this drawing cannot be saved: {e}"))?;
            store(folder, name, &bytes)?;
        }
        let older: HashSet<&str> = history.into_iter().flat_map(referenced).collect();
        for name in older.difference(&needed) {
            if let Ok(bytes) = self.load(name) {
                let _ = store(folder, name, &bytes);
            }
        }
        Ok(())
    }

    /// Advance the decoded-cache epoch so slots touched in the new frame are protected from
    /// byte-budget eviction ahead of older-epoch entries.
    pub fn begin_frame(&self) {
        if let Ok(mut decoded) = self.decoded.lock() {
            decoded.epoch = decoded.epoch.wrapping_add(1);
        }
    }

    /// The picture for an asset, at the default SVG size and with no colour swaps. The first request
    /// starts loading it; the window wakes when it is ready.
    pub fn picture(&self, name: &str) -> Picture {
        self.picture_as(name, &[], DEFAULT_SVG_PIXELS)
    }

    /// The picture for an asset drawn with these colour swaps (an SVG only) and, for an SVG, at
    /// `px` pixels on its longer side (see [`svg_pixels`]). Each distinct colour map and size has
    /// its own decoded copy; while a new one decodes, the nearest ready copy is drawn.
    pub fn picture_as(&self, name: &str, colors: &[ColorSwap], px: u32) -> Picture {
        self.picture_inner(name, colors, px, 0, None)
    }

    /// The picture for an asset with its obscure regions applied to its own pixels, drawn at the
    /// same colour swaps and SVG size as [`picture_as`]. Decoded and processed once on the same
    /// worker thread and cached under a key that includes the regions' hash. With no regions this
    /// is exactly [`picture_as`].
    pub fn picture_fx(
        &self,
        name: &str,
        colors: &[ColorSwap],
        px: u32,
        natural: [f32; 2],
        regions: &[Obscure],
    ) -> Picture {
        if regions.is_empty() {
            return self.picture_as(name, colors, px);
        }
        let fx = crate::picture_fx::regions_hash(regions);
        self.picture_inner(name, colors, px, fx, Some((natural, regions.to_vec())))
    }

    /// Replace one raster picture's cache slot without decoding, so a test can hold a state
    /// (Loading or Ready) under the exact key a caller uses.
    #[cfg(test)]
    pub(crate) fn seed_picture_slot_for_test(&self, name: &str, fx: u64, picture: Picture) {
        let key = (self.folder.clone(), name.to_owned(), 0, 0, fx);
        if let Ok(mut decoded) = self.decoded.lock() {
            decoded.clock += 1;
            let clock = decoded.clock;
            let epoch = decoded.epoch;
            decoded.slots.insert(
                key,
                Slot {
                    picture,
                    since: Instant::now(),
                    used: clock,
                    last_epoch: epoch,
                },
            );
        }
    }

    fn picture_inner(
        &self,
        name: &str,
        colors: &[ColorSwap],
        px: u32,
        fx: u64,
        fx_work: Option<([f32; 2], Vec<Obscure>)>,
    ) -> Picture {
        let svg = name.ends_with(".svg");
        let key: PictureKey = (
            self.folder.clone(),
            name.to_owned(),
            if svg {
                svg_colors::colour_key(colors)
            } else {
                0
            },
            if svg { px } else { 0 },
            fx,
        );
        let colors: Vec<ColorSwap> = if svg { colors.to_vec() } else { Vec::new() };
        let folders = self.folders();
        let Ok(mut decoded) = self.decoded.lock() else {
            return Picture::Broken("Images are unavailable".into());
        };
        decoded.clock += 1;
        let clock = decoded.clock;
        let epoch = decoded.epoch;
        if let Some(slot) = decoded.slots.get_mut(&key) {
            let stale = matches!(slot.picture, Picture::Broken(_)) && slot.since.elapsed() > RETRY;
            if !stale {
                slot.used = clock;
                slot.last_epoch = epoch;
                let picture = settle(slot);
                let nearby = matches!(picture, Picture::Loading)
                    .then(|| nearby_ready(&decoded, &key))
                    .flatten();
                if !matches!(picture, Picture::Loading) {
                    decoded.prune(&key);
                }
                return nearby.unwrap_or(picture);
            }
        }
        let nearby = nearby_ready(&decoded, &key);
        if !self.blocking
            && self
                .pending
                .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                    (n < MAX_PENDING).then_some(n + 1)
                })
                .is_err()
        {
            // A finishing job wakes the window, which will ask again.
            return nearby.unwrap_or(Picture::Loading);
        }
        decoded.slots.insert(
            key.clone(),
            Slot {
                picture: Picture::Loading,
                since: Instant::now(),
                used: clock,
                last_epoch: epoch,
            },
        );
        drop(decoded);
        let owned = name.to_owned();
        let (cache, slots, waker) = (self.cache.clone(), self.decoded.clone(), self.waker.clone());
        let memory = self.memory.clone();
        let blocking = self.blocking;
        let pending = self.pending.clone();
        let work_key = key.clone();
        let work = move || {
            let wake = {
                let waker = waker.clone();
                move || {
                    if let Some(waker) = waker.lock().ok().and_then(|w| w.clone()) {
                        waker();
                    }
                }
            };
            let cache = cache.get_or_init(|| ImageCache::new(Arc::new(wake.clone())));
            let from_memory = memory.lock().ok().and_then(|m| m.get(&owned).cloned());
            let mut server_baked = false;
            let loaded = match from_memory {
                Some(entry) if entry.baked => {
                    server_baked = true;
                    Ok(entry.bytes)
                }
                Some(entry) if matches_name(&owned, &entry.bytes) => Ok(entry.bytes),
                Some(_) => Err(format!("The image {owned} does not match its name")),
                None => load_from(&folders, &owned),
            };
            let fx_work = if server_baked { None } else { fx_work };
            let picture = match loaded.and_then(|bytes| {
                // Files may have been put there by someone else, so check them again.
                inspect(&bytes, false).map(|found| (bytes, found))
            }) {
                Ok((bytes, ("svg", _))) => {
                    // Rasterized here at the wanted size: Rune's own SVG path stops at 1024 pixels.
                    let bytes = svg_colors::recolour_bytes(&colors, bytes);
                    match fx_work {
                        Some((natural, regions)) => {
                            match processed_svg_rgba(&bytes, px, natural, &regions) {
                                Ok((w, h, rgba)) => Picture::Ready(cache.rgba(w, h, rgba)),
                                Err(e) => Picture::Broken(e),
                            }
                        }
                        None => match rune::image::svg_rgba(&bytes, px) {
                            Ok((w, h, rgba)) => Picture::Ready(cache.rgba(w, h, rgba)),
                            Err(e) => Picture::Broken(e.to_string()),
                        },
                    }
                }
                Ok((bytes, _)) => match fx_work {
                    Some((natural, regions)) => {
                        match processed_raster_rgba(&bytes, natural, &regions) {
                            Ok((w, h, rgba)) => Picture::Ready(cache.rgba(w, h, rgba)),
                            Err(e) => Picture::Broken(e),
                        }
                    }
                    None => Picture::Ready(cache.load(bytes)),
                },
                Err(e) => Picture::Broken(e),
            };
            // Hold the loading permit through decode as well as file reading. Otherwise a
            // document with many images can flood Rune's decoder queue with encoded bytes.
            if let Picture::Ready(image) = &picture {
                let _ = image.wait();
            }
            if let Ok(mut decoded) = slots.lock()
                && let Some(slot) = decoded.slots.get_mut(&work_key)
            {
                slot.picture = picture;
                slot.since = Instant::now();
                decoded.prune(&work_key);
            }
            if !blocking {
                pending.fetch_sub(1, Ordering::AcqRel);
            }
            wake();
        };
        if self.blocking {
            work();
        } else if std::thread::Builder::new()
            .name("crtalo-image".into())
            .spawn(work)
            .is_err()
        {
            self.pending.fetch_sub(1, Ordering::AcqRel);
            if let Ok(mut decoded) = self.decoded.lock()
                && let Some(slot) = decoded.slots.get_mut(&key)
            {
                slot.picture = Picture::Broken("Could not start image loading".into());
                slot.since = Instant::now();
            }
        }
        let picture = self
            .decoded
            .lock()
            .ok()
            .and_then(|mut d| d.slots.get_mut(&key).map(settle))
            .unwrap_or(Picture::Loading);
        match (&picture, nearby) {
            (Picture::Loading, Some(nearby)) => nearby,
            _ => picture,
        }
    }
}

/// A decoded image is ready, or broken if its decoder failed.
fn settle(slot: &mut Slot) -> Picture {
    let outcome = match &slot.picture {
        Picture::Ready(image) if !image.is_ready() => return Picture::Loading,
        Picture::Ready(image) => image.error().map(|e| e.to_string()),
        _ => None,
    };
    if let Some(error) = outcome {
        slot.picture = Picture::Broken(error);
        slot.since = Instant::now();
    }
    slot.picture.clone()
}

/// A raster processed with its obscure regions: decode upright as EXIF orientation says, apply
/// the pixel effects, and return straight-alpha RGBA8 for `ImageCache::rgba`.
fn processed_raster_rgba(
    bytes: &[u8],
    natural: [f32; 2],
    regions: &[Obscure],
) -> Result<(u32, u32, Vec<u8>), String> {
    let picture = decode_raster_rgba(bytes)?;
    processed_picture(picture, natural, regions)
}

/// An SVG recoloured and rasterized at `px`, then processed with its obscure regions.
fn processed_svg_rgba(
    bytes: &[u8],
    px: u32,
    natural: [f32; 2],
    regions: &[Obscure],
) -> Result<(u32, u32, Vec<u8>), String> {
    let (w, h, rgba) = rune::image::svg_rgba(bytes, px).map_err(|e| e.to_string())?;
    let picture = image::RgbaImage::from_raw(w, h, rgba)
        .ok_or_else(|| "The SVG could not be rasterized".to_owned())?;
    processed_picture(picture, natural, regions)
}

fn processed_picture(
    mut picture: image::RgbaImage,
    natural: [f32; 2],
    regions: &[Obscure],
) -> Result<(u32, u32, Vec<u8>), String> {
    crate::picture_fx::apply(&mut picture, natural, regions);
    let (w, h) = picture.dimensions();
    Ok((w, h, picture.into_raw()))
}

/// Decode PNG, JPEG or WebP bytes to upright RGBA8 with the same EXIF orientation and limits the
/// renderer uses for a picture. Exports use it too, so effects and redactions apply in the same
/// upright frame the editor draws.
pub(crate) fn decode_raster_rgba(bytes: &[u8]) -> Result<image::RgbaImage, String> {
    use image::ImageDecoder as _;
    let format =
        image::guess_format(bytes).map_err(|e| format!("The image cannot be read: {e}"))?;
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let bad = |e: image::ImageError| format!("The image cannot be read: {e}");
    let mut decoder = reader.into_decoder().map_err(bad)?;
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut decoded = image::DynamicImage::from_decoder(decoder).map_err(bad)?;
    decoded.apply_orientation(orientation);
    Ok(decoded.to_rgba8())
}

#[cfg(test)]
#[path = "assets_tests.rs"]
mod tests;

#[cfg(test)]
mod put_memory_tests {
    use super::*;

    fn tiny_png() -> Vec<u8> {
        let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(2, 2, |x, y| {
            image::Rgb([x as u8 * 100, y as u8 * 100, 90])
        }));
        let mut bytes = Cursor::new(Vec::new());
        img.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        bytes.into_inner()
    }

    #[test]
    fn put_memory_evicts_broken_slots_for_that_asset_only() {
        let assets = Assets::in_memory();
        let bytes = tiny_png();
        let name = name_for(&bytes, "png");
        let other = name_for(b"other-bytes", "png");

        // Before the bytes arrive, both lookups fail and cache Broken slots.
        assert!(matches!(assets.picture(&name), Picture::Broken(_)));
        assert!(matches!(assets.picture(&other), Picture::Broken(_)));
        // A second variant (non-zero fx) for `name` should also be evicted.
        assets.seed_picture_slot_for_test(&name, 42, Picture::Broken("missing".into()));

        let before_fp = assets.ready_fingerprint(&[name.as_str()]);
        assets.put_memory(&name, bytes);
        let after_put_fp = assets.ready_fingerprint(&[name.as_str()]);
        assert_ne!(before_fp, after_put_fp);

        {
            let decoded = assets.decoded.lock().unwrap();
            assert!(
                decoded.slots.keys().all(|k| k.1 != name),
                "all Broken slots for the updated asset must be evicted immediately"
            );
            assert!(
                decoded.slots.keys().any(|k| k.1 == other),
                "unrelated Broken slots must stay untouched"
            );
        }

        // Calling picture immediately (without waiting RETRY = 2s) decodes and succeeds.
        assert!(matches!(assets.picture(&name), Picture::Ready(_)));
        let ready_fp = assets.ready_fingerprint(&[name.as_str()]);
        assert_ne!(after_put_fp, ready_fp);
    }

    #[test]
    fn ready_fingerprint_does_not_trigger_decode() {
        let assets = Assets::in_memory();
        let bytes = tiny_png();
        let name = name_for(&bytes, "png");
        assets.put_memory(&name, bytes);
        let _ = assets.ready_fingerprint(&[name.as_str()]);
        assert!(
            assets.decoded.lock().unwrap().slots.is_empty(),
            "ready_fingerprint must be strictly read-only"
        );
    }

    #[test]
    fn put_baked_memory_allows_server_baked_png_while_put_memory_rejects_mismatch() {
        let assets = Assets::in_memory();
        let original_name = name_for(b"original-unredacted-bytes", "png");
        let baked_png = tiny_png();

        assets.put_memory(&original_name, baked_png.clone());
        assert!(matches!(assets.picture(&original_name), Picture::Broken(_)));

        assets.put_baked_memory(&original_name, baked_png);
        assert!(matches!(assets.picture(&original_name), Picture::Ready(_)));
    }
}
