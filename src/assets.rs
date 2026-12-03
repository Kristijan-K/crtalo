//! Content-addressed images beside a document.
//!
//! `name.rune-canvas.json` keeps its images in `name.assets/sha256-<hash>.<ext>`. A drawing that
//! has no file yet uses a private folder for the session. Names come only from content hashes, so
//! nothing in a document can name a path, and nothing is read through a symlink.
use crate::scene::{Document, valid_asset};
use rune::{Image, ImageCache, Waker};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use uuid::Uuid;

const MAX_BYTES: u64 = 32 * 1024 * 1024;
const MAX_SVG_BYTES: usize = 4 * 1024 * 1024;
/// The largest side Rune decodes.
const MAX_SIDE: u32 = 8_192;
const MAX_PIXELS: u64 = 48_000_000;
/// Decoded images kept; the least recently drawn go first.
const MAX_DECODED: usize = 64;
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
}

#[derive(Default)]
struct Decoded {
    slots: HashMap<String, Slot>,
    clock: u64,
}

pub struct Assets {
    folder: PathBuf,
    /// Deletes a session folder with its owner.
    temporary: bool,
    decoded: Arc<Mutex<Decoded>>,
    cache: Arc<OnceLock<ImageCache>>,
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
    let mut names: Vec<&str> = referenced(document)
        .into_iter()
        .filter(|name| locate(folder, name).is_err())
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
    let path = locate(folder, name)?;
    let file = fs::File::open(&path).map_err(|e| format!("Cannot read the image: {e}"))?;
    // The opened file must be the one that was checked, not a link swapped in since.
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let opened = file.metadata().map_err(|e| e.to_string())?;
        let named = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        if (opened.dev(), opened.ino()) != (named.dev(), named.ino()) || !named.is_file() {
            return Err("The image is not a regular file".into());
        }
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
    fs::create_dir_all(path).map_err(|e| format!("Cannot create the image folder: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    }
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
    let temp = folder.join(format!(".opendraw-{}.tmp", Uuid::new_v4().simple()));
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
        fs::rename(&temp, folder.join(name)).map_err(|e| e.to_string())?;
        if let Ok(directory) = fs::File::open(folder) {
            let _ = directory.sync_all();
        }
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
            temporary: false,
            decoded: Arc::default(),
            cache: Arc::default(),
            waker: Arc::default(),
            blocking: false,
        }
    }

    /// The images beside a document file.
    pub fn for_document(path: &Path) -> Self {
        Self::at(folder_for(path))
    }

    /// A private folder for a drawing that has no file yet. Created when first used and removed
    /// with this value.
    pub fn untitled() -> Self {
        let state = std::env::var_os("XDG_RUNTIME_DIR")
            .or_else(|| std::env::var_os("XDG_STATE_HOME"))
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| {
                PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/state")
            });
        let mut assets = Self::at(
            state
                .join("opendraw")
                .join(format!("session-{}.assets", Uuid::new_v4().simple())),
        );
        assets.temporary = true;
        assets
    }

    /// Wait for images to decode instead of drawing a placeholder first.
    pub fn blocking(mut self) -> Self {
        self.blocking = true;
        self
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

    /// Check image bytes and store them. The same bytes always get the same name.
    #[allow(dead_code)] // Paste, Insert and image placement call this.
    pub fn add_bytes(&self, bytes: &[u8]) -> Result<Added, String> {
        let (extension, natural) = sniff(bytes)?;
        let name = format!("{}{extension}", hash_prefix(bytes));
        if self.temporary {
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
        read(&self.folder, name)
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

    /// The picture for an asset. The first request starts loading it; the window wakes when it
    /// is ready.
    pub fn picture(&self, name: &str) -> Picture {
        let Ok(mut decoded) = self.decoded.lock() else {
            return Picture::Broken("Images are unavailable".into());
        };
        decoded.clock += 1;
        let clock = decoded.clock;
        if let Some(slot) = decoded.slots.get_mut(name) {
            let stale = matches!(slot.picture, Picture::Broken(_)) && slot.since.elapsed() > RETRY;
            if !stale {
                slot.used = clock;
                return settle(slot);
            }
        }
        while decoded.slots.len() >= MAX_DECODED {
            let Some(oldest) = decoded
                .slots
                .iter()
                .min_by_key(|(_, s)| s.used)
                .map(|(n, _)| n.clone())
            else {
                break;
            };
            decoded.slots.remove(&oldest);
        }
        decoded.slots.insert(
            name.to_owned(),
            Slot {
                picture: Picture::Loading,
                since: Instant::now(),
                used: clock,
            },
        );
        drop(decoded);
        let (folder, owned) = (self.folder.clone(), name.to_owned());
        let (cache, slots, waker) = (self.cache.clone(), self.decoded.clone(), self.waker.clone());
        let blocking = self.blocking;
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
            let picture = match read(&folder, &owned).and_then(|bytes| {
                // Files may have been put there by someone else, so check them again.
                inspect(&bytes, false).map(|found| (bytes, found))
            }) {
                Ok((bytes, ("svg", _))) => Picture::Ready(cache.svg(bytes, 512.0, 2.0)),
                Ok((bytes, _)) => Picture::Ready(cache.load(bytes)),
                Err(e) => Picture::Broken(e),
            };
            if blocking && let Picture::Ready(image) = &picture {
                let _ = image.wait();
            }
            if let Ok(mut decoded) = slots.lock()
                && let Some(slot) = decoded.slots.get_mut(&owned)
            {
                slot.picture = picture;
                slot.since = Instant::now();
            }
            wake();
        };
        if self.blocking {
            work();
        } else {
            std::thread::spawn(work);
        }
        self.decoded
            .lock()
            .ok()
            .and_then(|mut d| d.slots.get_mut(name).map(settle))
            .unwrap_or(Picture::Loading)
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

#[cfg(test)]
#[path = "assets_tests.rs"]
mod tests;
