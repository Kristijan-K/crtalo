//! Stamps: a selection saved as a small drawing to place again, in any window.
//!
//! A stamp is a document with one JSON file (`<slug>.rune-canvas.json`, the title is its name)
//! and a folder of the images it uses (`<slug>.assets`), in `$XDG_DATA_HOME/opendraw/stamps`.
use crate::app::{AppState, Modal, Popover};
use crate::assets::{Assets, referenced};
use crate::canvas_api::render::{private_directory, replace_private};
use crate::geometry;
use crate::scene::{Document, Element};
use rune::TextEdit;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use uuid::Uuid;

const SUFFIX: &str = ".rune-canvas.json";
/// Larger stamp files are not read.
const MAX_BYTES: u64 = 16 * 1024 * 1024;
const MAX_NAME: usize = 80;

/// A saved stamp, as listed.
#[derive(Clone)]
pub struct Stamp {
    pub slug: String,
    pub name: String,
    /// Width and height in document units.
    pub size: [f32; 2],
    pub document: Document,
    /// The stamp's own image folder and its preview cache.
    pub assets: Arc<Assets>,
}

/// `$XDG_DATA_HOME/opendraw/stamps`, or the same under `~/.local/share`.
pub fn dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
        })?;
    Some(base.join("opendraw").join("stamps"))
}

/// A file-name safe name: lower case words joined by dashes.
pub fn slug_of(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let out: String = out.trim_end_matches('-').chars().take(60).collect();
    let out = out.trim_end_matches('-');
    if out.is_empty() {
        "stamp".to_owned()
    } else {
        out.to_owned()
    }
}

/// Only what `slug` makes, so a name from outside cannot reach another folder.
fn checked(slug: &str) -> Result<&str, String> {
    let ok = !slug.is_empty()
        && slug.len() <= 80
        && slug
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if ok {
        Ok(slug)
    } else {
        Err("That is not a stamp name".into())
    }
}

fn file_of(dir: &Path, slug: &str) -> PathBuf {
    dir.join(format!("{slug}{SUFFIX}"))
}

/// The folder of a stamp's images.
pub fn assets_folder(dir: &Path, slug: &str) -> PathBuf {
    dir.join(format!("{slug}.assets"))
}

/// A slug not used by any stamp yet, from `base`: base, base-2, base-3...
fn unique(dir: &Path, base: &str) -> String {
    let mut candidate = base.to_owned();
    let mut n = 2;
    while file_of(dir, &candidate).exists() || assets_folder(dir, &candidate).exists() {
        candidate = format!("{base}-{n}");
        n += 1;
    }
    candidate
}

fn clean_name(name: &str) -> String {
    let name: String = name.trim().chars().take(MAX_NAME).collect();
    if name.is_empty() {
        "Stamp".to_owned()
    } else {
        name
    }
}

/// The size of what a document draws, or none when it is empty.
fn size_of(document: &Document) -> [f32; 2] {
    geometry::content_bounds(document, |_| true).map_or([0.0, 0.0], |b| [b[2] - b[0], b[3] - b[1]])
}

/// Reads one stamp.
pub fn load(dir: &Path, slug: &str) -> Result<Stamp, String> {
    let slug = checked(slug)?;
    let path = file_of(dir, slug);
    let meta = std::fs::metadata(&path).map_err(|e| format!("No such stamp: {e}"))?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return Err("That stamp file is not a plain file of a sensible size".into());
    }
    let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
    let document = crate::persistence::read_document(&bytes).map_err(|e| e.to_string())?;
    document.validate()?;
    Ok(Stamp {
        slug: slug.to_owned(),
        name: document.meta.title.clone(),
        size: size_of(&document),
        document,
        assets: Arc::new(Assets::at(assets_folder(dir, slug))),
    })
}

/// Every readable stamp, by name.
pub fn list(dir: &Path) -> Vec<Stamp> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut stamps: Vec<Stamp> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let slug = name.strip_suffix(SUFFIX)?;
            load(dir, slug).ok()
        })
        .collect();
    stamps.sort_by_key(|s| s.name.to_lowercase());
    stamps
}

/// Saves `elements` as a stamp named `name`, moved to the origin, with fresh ids and the images
/// they use copied from `source`. Returns the stamp's slug.
pub fn save(
    dir: &Path,
    name: &str,
    elements: Vec<Element>,
    source: &Assets,
) -> Result<String, String> {
    if elements.is_empty() {
        return Err("Select something to save as a stamp".into());
    }
    let name = clean_name(name);
    let mut document = Document::default();
    document.meta.title = name.clone();
    document.elements = elements;
    let [left, top, _, _] = geometry::content_bounds(&document, |_| true).unwrap_or([0.0; 4]);
    // Fresh ids, and links only to what is in the stamp.
    let ids: HashMap<String, String> = document
        .elements
        .iter()
        .map(|e| (e.id.clone(), format!("el_{}", Uuid::new_v4().simple())))
        .collect();
    for e in &mut document.elements {
        e.x -= left;
        e.y -= top;
        e.id = ids[&e.id].clone();
        e.parent = e.parent.as_ref().and_then(|p| ids.get(p).cloned());
        if let Some(bindings) = &mut e.bindings {
            bindings.start_id = bindings
                .start_id
                .as_ref()
                .and_then(|id| ids.get(id).cloned());
            bindings.end_id = bindings.end_id.as_ref().and_then(|id| ids.get(id).cloned());
        }
    }
    document.validate()?;
    private_directory(dir)?;
    let slug = unique(dir, &slug_of(&name));
    let bytes = serde_json::to_vec_pretty(&document).map_err(|e| e.to_string())?;
    replace_private(&file_of(dir, &slug), &bytes)?;
    if let Err(e) = source.copy_to(&assets_folder(dir, &slug), &document, std::iter::empty()) {
        let _ = std::fs::remove_file(file_of(dir, &slug));
        return Err(e);
    }
    Ok(slug)
}

/// Renames a stamp. Returns its slug, which changes with the name.
///
/// The images move first, then the new document is written, then the old document is removed. A
/// failure at any step undoes the steps before it, so the stamp stays usable under its old name.
pub fn rename(dir: &Path, slug: &str, name: &str) -> Result<String, String> {
    let mut stamp = load(dir, slug)?;
    let name = clean_name(name);
    stamp.document.meta.title = name.clone();
    let base = slug_of(&name);
    let next = if base == slug {
        slug.to_owned()
    } else {
        unique(dir, &base)
    };
    let bytes = serde_json::to_vec_pretty(&stamp.document).map_err(|e| e.to_string())?;
    if next == slug {
        return replace_private(&file_of(dir, slug), &bytes).map(|()| next);
    }
    let old_assets = assets_folder(dir, slug);
    let moved = old_assets.is_dir();
    if moved {
        std::fs::rename(&old_assets, assets_folder(dir, &next)).map_err(|e| e.to_string())?;
    }
    let undo_images = || {
        if moved {
            let _ = std::fs::rename(assets_folder(dir, &next), &old_assets);
        }
    };
    if let Err(e) = replace_private(&file_of(dir, &next), &bytes) {
        undo_images();
        return Err(e);
    }
    if let Err(e) = std::fs::remove_file(file_of(dir, slug)) {
        let _ = std::fs::remove_file(file_of(dir, &next));
        undo_images();
        return Err(e.to_string());
    }
    Ok(next)
}

/// Deletes a stamp and its images.
pub fn delete(dir: &Path, slug: &str) -> Result<(), String> {
    let slug = checked(slug)?;
    std::fs::remove_file(file_of(dir, slug))
        .map_err(|e| format!("Cannot delete the stamp: {e}"))?;
    let assets = assets_folder(dir, slug);
    if assets.is_dir() {
        std::fs::remove_dir_all(&assets).map_err(|e| e.to_string())?;
    }
    Ok(())
}

impl AppState {
    fn stamp_folder(&self) -> Option<PathBuf> {
        self.stamp_dir.clone().or_else(dir)
    }

    /// Re-reads the stamps. Called when the list opens and after any change to it.
    pub fn refresh_stamps(&mut self) {
        self.stamps = self.stamp_folder().map(|d| list(&d)).unwrap_or_default();
        for stamp in &mut self.stamps {
            // Share the window's bounded cache, decoder limit and waker, but keep the stamp's
            // own folder. In snapshot mode this also keeps image decoding synchronous.
            stamp.assets = Arc::new(self.assets.for_folder(stamp.assets.folder().to_path_buf()));
        }
    }

    pub fn open_stamps(&mut self) {
        self.refresh_stamps();
        self.popover = Some(Popover::Stamps);
    }

    /// Asks for a name, then saves the selection as a stamp.
    pub fn begin_save_stamp(&mut self) {
        if self.selected.is_empty() || self.modal != Modal::None {
            return;
        }
        let count = self.stamps.len() + 1;
        self.stamp_target = None;
        self.stamp_name = TextEdit::new(format!("Stamp {count}"));
        self.modal = Modal::StampName;
    }

    /// Asks for a new name for a stamp.
    pub fn begin_rename_stamp(&mut self, slug: &str) {
        let Some(stamp) = self.stamps.iter().find(|s| s.slug == slug) else {
            return;
        };
        self.stamp_name = TextEdit::new(stamp.name.clone());
        self.stamp_target = Some(slug.to_owned());
        self.modal = Modal::StampName;
    }

    pub fn close_stamp_name(&mut self) {
        self.modal = Modal::None;
        self.stamp_target = None;
    }

    /// Saves the selection under the typed name, or renames the stamp being renamed.
    pub fn confirm_stamp_name(&mut self) {
        let Some(folder) = self.stamp_folder() else {
            self.error = Some("No folder to keep stamps in".into());
            return;
        };
        let name = self.stamp_name.text.clone();
        let result = match self.stamp_target.clone() {
            Some(slug) => rename(&folder, &slug, &name).map(|_| ()),
            None => {
                let elements: Vec<Element> = self
                    .store
                    .document
                    .elements
                    .iter()
                    .filter(|e| self.selected.contains(&e.id))
                    .cloned()
                    .collect();
                save(&folder, &name, elements, &self.assets).map(|_| ())
            }
        };
        match result {
            Ok(()) => {
                self.status = format!("Stamp “{}” saved", clean_name(&name));
                self.close_stamp_name();
                self.refresh_stamps();
            }
            Err(e) => self.error = Some(e),
        }
    }

    pub fn delete_stamp(&mut self, slug: &str) {
        let Some(folder) = self.stamp_folder() else {
            return;
        };
        match delete(&folder, slug) {
            Ok(()) => self.refresh_stamps(),
            Err(e) => self.error = Some(e),
        }
    }

    /// Places a stamp at the pointer, with fresh ids, and selects it.
    pub fn insert_stamp(&mut self, slug: &str) {
        let Some(folder) = self.stamp_folder() else {
            return;
        };
        let stamp = match load(&folder, slug) {
            Ok(stamp) => stamp,
            Err(e) => {
                self.error = Some(e);
                return;
            }
        };
        // Images are stored by content, so the same name works in this window's folder.
        let source = Assets::at(assets_folder(&folder, slug));
        for name in referenced(&stamp.document) {
            match source
                .load(name)
                .and_then(|bytes| self.assets.add_bytes(&bytes))
            {
                Ok(_) => {}
                Err(e) => {
                    self.error = Some(format!("An image in this stamp cannot be used: {e}"));
                    return;
                }
            }
        }
        self.popover = None;
        self.paste_elements(stamp.document.elements, self.cursor_world());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Element, ImageData};

    fn folder(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "opendraw-stamps-{name}-{}",
            Uuid::new_v4().simple()
        ))
    }

    fn png(side: u32) -> Vec<u8> {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(side, side)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }

    fn boxed(id: &str, x: f32, y: f32) -> Element {
        let mut e = Element::new("rect", 0.0, 0.0);
        e.id = id.into();
        (e.x, e.y, e.w, e.h) = (x, y, 60.0, 40.0);
        e
    }

    #[cfg(unix)]
    #[test]
    fn a_rename_that_cannot_move_the_images_leaves_the_stamp_as_it_was() {
        use std::os::unix::fs::PermissionsExt;
        let dir = folder("rename");
        let source = Assets::at(folder("rename-source"));
        let added = source.add_bytes(&png(4)).unwrap();
        let mut e = boxed("a", 0.0, 0.0);
        e.kind = "image".into();
        e.image = Some(ImageData {
            asset: added.name.clone(),
            natural: added.natural,
            ..ImageData::default()
        });
        let slug = save(&dir, "Fox", vec![e], &source).unwrap();
        let before = std::fs::read(file_of(&dir, &slug)).unwrap();

        // The folder refuses new names, so the first step fails before anything has moved.
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
        let result = rename(&dir, &slug, "Owl");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();

        assert!(result.is_err());
        assert_eq!(std::fs::read(file_of(&dir, &slug)).unwrap(), before);
        assert!(assets_folder(&dir, &slug).is_dir());
        assert!(!file_of(&dir, "owl").exists());
        let stamp = load(&dir, &slug).expect("the stamp still loads under its old name");
        assert_eq!(stamp.name, "Fox");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn names_become_file_names_and_never_paths() {
        assert_eq!(slug_of("Fox & Friends!"), "fox-friends");
        assert_eq!(slug_of("  Café 2  "), "caf-2");
        assert_eq!(slug_of("   "), "stamp");
        assert_eq!(slug_of("../../etc"), "etc");
        assert!(checked("../escape").is_err());
        assert!(checked("").is_err());
        assert!(checked("fox-2").is_ok());
    }

    #[test]
    fn a_saved_stamp_starts_at_the_origin_with_fresh_ids_and_lists() {
        let dir = folder("save");
        let mut a = boxed("a", 100.0, 200.0);
        let mut b = boxed("b", 140.0, 260.0);
        b.parent = Some("a".into());
        a.parent = Some("gone".into());
        let source = Assets::at(folder("src"));
        let slug = save(&dir, "Fox box", vec![a, b], &source).expect("saves");
        assert_eq!(slug, "fox-box");

        let listed = list(&dir);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "Fox box");
        // Painted size: the box plus the stroke's edge, as the canvas draws it.
        assert!((listed[0].size[0] - 100.0).abs() < 4.0 && (listed[0].size[1] - 100.0).abs() < 4.0);

        let stamp = load(&dir, &slug).expect("loads");
        let (first, second) = (&stamp.document.elements[0], &stamp.document.elements[1]);
        // Moved so the painted area starts at the origin, with the layout kept.
        let painted = geometry::content_bounds(&stamp.document, |_| true).expect("content");
        assert!(painted[0].abs() < 0.01 && painted[1].abs() < 0.01);
        assert_eq!((second.x - first.x, second.y - first.y), (40.0, 60.0));
        assert!(first.id.starts_with("el_") && first.id != "a" && second.id != "b");
        assert_eq!(
            second.parent.as_deref(),
            Some(first.id.as_str()),
            "links follow"
        );
        assert_eq!(first.parent, None, "links to what is outside are dropped");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_same_name_twice_gets_its_own_file_and_images_are_copied() {
        let dir = folder("twice");
        let source = Assets::at(folder("images"));
        let added = source.add_bytes(&png(4)).expect("image stored");
        let mut picture = boxed("p", 0.0, 0.0);
        picture.kind = "image".into();
        picture.image = Some(ImageData {
            asset: added.name.clone(),
            natural: added.natural,
            ..Default::default()
        });
        let first = save(&dir, "Fox", vec![picture.clone()], &source).expect("saves");
        let second = save(&dir, "Fox", vec![boxed("q", 0.0, 0.0)], &source).expect("saves");
        assert_eq!((first.as_str(), second.as_str()), ("fox", "fox-2"));
        assert!(
            dir.join("fox.assets").join(&added.name).is_file(),
            "the image comes along"
        );
        assert_eq!(list(&dir).len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rename_moves_the_file_and_images_and_delete_removes_both() {
        let dir = folder("rename");
        let source = Assets::at(folder("images"));
        let added = source.add_bytes(&png(4)).expect("image stored");
        let mut picture = boxed("p", 0.0, 0.0);
        picture.kind = "image".into();
        picture.image = Some(ImageData {
            asset: added.name.clone(),
            natural: added.natural,
            ..Default::default()
        });
        let slug = save(&dir, "Fox", vec![picture], &source).expect("saves");

        let renamed = rename(&dir, &slug, "Owl").expect("renames");
        assert_eq!(renamed, "owl");
        assert!(!file_of(&dir, "fox").exists() && !dir.join("fox.assets").exists());
        assert!(dir.join("owl.assets").join(&added.name).is_file());
        assert_eq!(load(&dir, "owl").expect("loads").name, "Owl");

        let same = rename(&dir, "owl", "Owl!").expect("renames in place");
        assert_eq!(same, "owl", "a name that makes the same file keeps it");

        delete(&dir, "owl").expect("deletes");
        assert!(list(&dir).is_empty());
        assert!(!dir.join("owl.assets").exists());
        assert!(delete(&dir, "owl").is_err(), "nothing left to delete");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unreadable_files_are_skipped_and_empty_selections_are_refused() {
        let dir = folder("junk");
        std::fs::create_dir_all(&dir).expect("made");
        std::fs::write(file_of(&dir, "junk"), "{not a drawing").expect("written");
        assert!(list(&dir).is_empty());
        let source = Assets::at(folder("none"));
        assert!(save(&dir, "Nothing", Vec::new(), &source).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
