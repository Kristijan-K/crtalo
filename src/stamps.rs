//! Stamps: a selection saved as a small drawing to place again, in any window.
//!
//! A stamp is a document with one JSON file (`<slug>.rune-canvas.json`, the title is its name)
//! and a folder of the images it uses (`<slug>.assets`), in the stamps folder of Crtalo's data folder.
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

/// The stamps folder in Crtalo's data folder, or `None` when no home folder can be found.
pub fn dir() -> Option<PathBuf> {
    crate::paths::try_current()
        .ok()
        .map(|dirs| dirs.data.join("stamps"))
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

/// Makes elements independent copies, for a stamp snapshot: drops the link to a component
/// master, the named-style reference and any named connector port from each element.
///
/// Everything visible stays: geometry, the resolved concrete style (a valid element's colours
/// are literals, not token references), groups, parents and bindings. A port's fraction is kept
/// as its ordinary anchor, so a connector still attaches at the same point, just without the
/// port name. Only the elements given are touched; callers pass copies they own, so a source
/// drawing, its live elements and any stamp file on disk are never changed here.
pub fn make_independent(elements: &mut [Element]) {
    for e in elements {
        e.component = None;
        e.style_ref = None;
        if let Some(bindings) = &mut e.bindings {
            bindings.start_port = None;
            bindings.end_port = None;
        }
    }
}

/// Saves `elements` as a stamp named `name`, moved to the origin, with fresh ids and the images
/// they use copied from `source`. Returns the stamp's slug.
pub fn save(
    dir: &Path,
    name: &str,
    elements: Vec<Element>,
    source: &Assets,
) -> Result<String, String> {
    crate::migrate::write_allowed()?;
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
    // A stamp is a snapshot: no master list, token or named style is saved with it, so the
    // elements must not carry links to one. This document's lists stay empty, as `default` made
    // them, and the elements keep their resolved look.
    make_independent(&mut document.elements);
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
    crate::migrate::write_allowed()?;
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
    crate::migrate::write_allowed()?;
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
        // Stamps saved before snapshots were independent may still carry component, style and
        // port links. They are stripped from this placement's copies only: the loaded stamp is
        // a fresh read of the file, and nothing writes it back.
        let mut elements = stamp.document.elements;
        make_independent(&mut elements);
        self.paste_elements(elements, self.cursor_world());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::{
        ComponentLink, ComponentMaster, ComponentOverrides, ConnectionPort, DesignToken,
        NamedStyle, ParamValue, TokenKind,
    };
    use crate::scene::{Anchor, Bindings, Element, ImageData};

    fn folder(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("crtalo-stamps-{name}-{}", Uuid::new_v4().simple()))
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

    /// Component-instance boxes with a named style, a parent, and connectors bound to named
    /// ports (with the port fraction kept as the anchor), in resolved literal colours. The
    /// last-derived baseline and the target definitions below disagree with those colours, so a
    /// copy that followed either would be visibly different.
    fn linked_elements() -> Vec<Element> {
        let mut derived = boxed("derived-a", 100.0, 200.0);
        derived.style.stroke = "#ff0000".into();
        derived.style.fill = "#00ff00".into();
        let link = |template: &str, root: bool, derived: Option<Element>| {
            Some(ComponentLink {
                master_id: "master-1".into(),
                template_id: template.into(),
                root,
                params: if root {
                    [("accent".to_owned(), ParamValue::Text("$accent".into()))].into()
                } else {
                    Default::default()
                },
                last_derived: derived.map(Box::new),
                overrides: Some(ComponentOverrides {
                    stroke: Some("#123456".into()),
                    ..Default::default()
                }),
            })
        };
        let mut a = boxed("inst-a", 100.0, 200.0);
        (a.w, a.h) = (80.0, 50.0);
        a.label = Some("A".into());
        a.style.stroke = "#123456".into();
        a.style.fill = "#abcdef".into();
        a.style.stroke_width = 3.0;
        a.component = link("tpl-a", true, Some(derived));
        a.style_ref = Some("style-1".into());
        a.group = Some("pair".into());
        let mut b = boxed("inst-b", 200.0, 220.0);
        b.kind = "ellipse".into();
        (b.w, b.h) = (60.0, 40.0);
        b.style.stroke = "#123456".into();
        b.style.fill = "#abcdef".into();
        b.component = link("tpl-b", false, None);
        b.style_ref = Some("style-1".into());
        b.parent = Some("inst-a".into());
        b.group = Some("pair".into());
        let mut wire = Element::new("arrow", 180.0, 245.0);
        wire.id = "wire".into();
        (wire.w, wire.h) = (20.0, 0.0);
        wire.points = vec![[0.0, 0.0], [20.0, 0.0]];
        wire.style_ref = Some("style-1".into());
        wire.bindings = Some(Bindings {
            start_id: Some("inst-a".into()),
            end_id: Some("inst-b".into()),
            start_anchor: Some(Anchor::At([1.0, 0.5])),
            end_anchor: Some(Anchor::At([0.0, 0.5])),
            start_port: Some("out".into()),
            end_port: Some("in".into()),
        });
        // Bound to the instance at one end and to something outside the stamp at the other.
        let mut outside = wire.clone();
        outside.id = "outside-wire".into();
        outside.y = 280.0;
        if let Some(bindings) = &mut outside.bindings {
            bindings.start_anchor = Some(Anchor::At([0.5, 1.0]));
            bindings.end_anchor = Some(Anchor::At([0.25, 0.0]));
            bindings.end_id = Some("elsewhere".into());
        }
        vec![a, b, wire, outside]
    }

    fn target_master() -> ComponentMaster {
        let mut a = boxed("tpl-a", 0.0, 0.0);
        a.style.stroke = "#ff0000".into();
        ComponentMaster {
            id: "master-1".into(),
            name: "Target master".into(),
            description: String::new(),
            revision: 1,
            root_template_id: "tpl-a".into(),
            size: [140.0, 50.0],
            elements: vec![a, boxed("tpl-b", 100.0, 0.0)],
            ports: vec![
                ConnectionPort {
                    name: "out".into(),
                    template_id: "tpl-a".into(),
                    at: [1.0, 0.5],
                },
                ConnectionPort {
                    name: "in".into(),
                    template_id: "tpl-b".into(),
                    at: [0.0, 0.5],
                },
            ],
            parameters: Vec::new(),
        }
    }

    fn target_definitions(document: &mut Document) {
        document.components = vec![target_master()];
        document.tokens = vec![DesignToken {
            name: "accent".into(),
            kind: TokenKind::Color,
            value: "#0000ff".into(),
        }];
        document.named_styles = vec![NamedStyle {
            id: "style-1".into(),
            name: "Target style".into(),
            stroke: Some("#ff0000".into()),
            fill: Some("$accent".into()),
            text_color: None,
            stroke_width: None,
            corner_radius: None,
            opacity: None,
            font_size: None,
            dash: None,
            fill_style: None,
            font: None,
            align: None,
        }];
    }

    /// Writes a stamp the way the old `save` did: fresh ids were assigned, but component, style
    /// and port links were copied verbatim and no definitions were saved with it.
    fn write_legacy_stamp(dir: &Path, slug: &str, elements: Vec<Element>) -> Vec<u8> {
        let mut document = Document::default();
        document.meta.title = "Legacy".into();
        document.elements = elements;
        // A binding to outside the stamp lost its target id when the old save remapped ids.
        for e in &mut document.elements {
            if let Some(bindings) = &mut e.bindings
                && bindings.end_id.as_deref() == Some("elsewhere")
            {
                bindings.end_id = None;
            }
        }
        std::fs::create_dir_all(dir).expect("made");
        let bytes = serde_json::to_vec_pretty(&document).expect("serializes");
        std::fs::write(file_of(dir, slug), &bytes).expect("written");
        bytes
    }

    fn assert_independent(placed: &[Element], source: &[Element], fresh_group: bool) {
        assert_eq!(placed.len(), source.len());
        for (copy, original) in placed.iter().zip(source) {
            assert!(copy.component.is_none(), "no master link on {}", copy.id);
            assert!(copy.style_ref.is_none(), "no style link on {}", copy.id);
            if let Some(bindings) = &copy.bindings {
                assert!(
                    bindings.start_port.is_none(),
                    "no start port on {}",
                    copy.id
                );
                assert!(bindings.end_port.is_none(), "no end port on {}", copy.id);
            }
            assert_eq!(
                copy.style, original.style,
                "resolved look kept on {}",
                copy.id
            );
            assert_eq!(copy.label, original.label);
            assert_ne!(copy.id, original.id, "fresh id");
        }
        // Parent and connector structure follow the copies, with anchors untouched.
        assert_eq!(placed[1].parent.as_deref(), Some(placed[0].id.as_str()));
        let wire = placed[2].bindings.as_ref().expect("wire bindings");
        assert_eq!(wire.start_id.as_deref(), Some(placed[0].id.as_str()));
        assert_eq!(wire.end_id.as_deref(), Some(placed[1].id.as_str()));
        assert_eq!(wire.start_anchor, Some(Anchor::At([1.0, 0.5])));
        assert_eq!(wire.end_anchor, Some(Anchor::At([0.0, 0.5])));
        let outside = placed[3].bindings.as_ref().expect("outside bindings");
        assert_eq!(outside.start_id.as_deref(), Some(placed[0].id.as_str()));
        assert_eq!(
            outside.end_id, None,
            "a target outside the stamp is dropped"
        );
        assert_eq!(outside.start_anchor, Some(Anchor::At([0.5, 1.0])));
        assert_eq!(outside.end_anchor, Some(Anchor::At([0.25, 0.0])));
        assert_eq!(placed[0].group, placed[1].group, "the group stays together");
        if fresh_group {
            assert_ne!(
                placed[0].group.as_deref(),
                Some("pair"),
                "placed in a fresh group"
            );
        } else {
            assert_eq!(
                placed[0].group.as_deref(),
                Some("pair"),
                "a saved stamp keeps its group name"
            );
        }
    }

    #[test]
    fn saving_a_stamp_snapshots_linked_elements_and_copies_their_images() {
        let dir = folder("linked-save");
        let source_assets = Assets::at(folder("linked-src"));
        let added = source_assets.add_bytes(&png(4)).expect("image stored");
        let mut elements = linked_elements();
        let mut picture = boxed("inst-pic", 100.0, 260.0);
        picture.kind = "image".into();
        picture.image = Some(ImageData {
            asset: added.name.clone(),
            natural: added.natural,
            ..Default::default()
        });
        picture.component = Some(ComponentLink {
            master_id: "master-1".into(),
            template_id: "tpl-a".into(),
            root: false,
            params: Default::default(),
            last_derived: None,
            overrides: None,
        });
        picture.style_ref = Some("style-1".into());
        elements.push(picture);
        let before = elements.clone();

        let slug = save(&dir, "Linked", elements, &source_assets).expect("saves");
        let stamp = load(&dir, &slug).expect("loads");
        assert!(
            stamp.document.components.is_empty()
                && stamp.document.tokens.is_empty()
                && stamp.document.named_styles.is_empty(),
            "no definitions are saved with a stamp"
        );
        assert_independent(&stamp.document.elements[..4], &before[..4], false);
        let saved_picture = stamp.document.elements.last().expect("picture");
        assert!(saved_picture.component.is_none() && saved_picture.style_ref.is_none());
        assert_eq!(
            saved_picture.image.as_ref().unwrap().asset,
            added.name,
            "the image asset is kept"
        );
        assert!(
            assets_folder(&dir, &slug).join(&added.name).is_file(),
            "the image bytes are copied"
        );
        // The elements the caller handed over were its own clones; saving changed none of them.
        assert_eq!(before[0].component.as_ref().unwrap().master_id, "master-1");
        assert_eq!(before[0].style_ref.as_deref(), Some("style-1"));
        assert_eq!(
            before[2].bindings.as_ref().unwrap().start_port.as_deref(),
            Some("out")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn editor_placement_of_new_and_legacy_stamps_is_independent_and_leaves_the_rest_alone() {
        let dir = folder("editor-linked");
        let source_elements = linked_elements();
        let mut s = crate::app::tests::state();
        s.stamp_dir = Some(dir.clone());
        let mut document = s.store.document.clone();
        document.elements = source_elements.clone();
        // The outside wire's other end exists in this drawing but is not selected, so saving
        // the selection drops that end (as a real stamp save would).
        document.elements.push(boxed("elsewhere", 300.0, 280.0));
        target_definitions(&mut document);
        document.validate().expect("the target drawing is valid");
        s.commit(document);
        s.selected = source_elements.iter().map(|e| e.id.clone()).collect();
        s.begin_save_stamp();
        s.stamp_name = TextEdit::new("Linked");
        s.confirm_stamp_name();
        assert!(s.error.is_none(), "{:?}", s.error);
        let slug = s.stamps[0].slug.clone();
        // Saving touched only the clones handed to `save`: the live elements are still linked.
        for e in &s.store.document.elements {
            if e.id == "elsewhere" {
                continue;
            }
            assert_eq!(
                e.component.is_some(),
                matches!(e.id.as_str(), "inst-a" | "inst-b"),
                "{}",
                e.id
            );
            assert_eq!(e.style_ref.as_deref(), Some("style-1"), "{}", e.id);
        }
        let saved_bytes = std::fs::read(file_of(&dir, &slug)).expect("stamp file");
        let saved = load(&dir, &slug).expect("loads");
        assert!(
            saved
                .document
                .elements
                .iter()
                .all(|e| e.component.is_none() && e.style_ref.is_none()),
            "a new stamp is saved independent"
        );

        s.cursor = Some([500.0, 400.0]);
        s.insert_stamp(&slug);
        s.insert_stamp(&slug);
        assert!(s.error.is_none(), "{:?}", s.error);
        let placed: Vec<Element> = s.store.document.elements.iter().skip(5).cloned().collect();
        assert_eq!(placed.len(), 8);
        let (first, second) = (&placed[..4], &placed[4..]);
        assert_independent(first, &source_elements, true);
        assert_independent(second, &source_elements, true);
        assert_ne!(
            first[0].group, second[0].group,
            "each placement its own group"
        );
        assert!(
            first
                .iter()
                .all(|e| !second.iter().any(|other| other.id == e.id)),
            "placements do not share ids"
        );
        assert_eq!(
            std::fs::read(file_of(&dir, &slug)).expect("stamp file"),
            saved_bytes,
            "placing a stamp does not rewrite it"
        );
        assert_eq!(s.store.document.components.len(), 1, "no master copied in");
        assert_eq!(s.store.document.named_styles.len(), 1, "no style copied in");

        // A legacy stamp carries the old links verbatim; placement strips its copies only.
        let legacy_bytes = write_legacy_stamp(&dir, "legacy", linked_elements());
        let legacy = load(&dir, "legacy").expect("a legacy stamp loads");
        assert!(
            legacy.document.elements[0].component.is_some(),
            "the legacy file really carries links"
        );
        s.insert_stamp("legacy");
        assert!(s.error.is_none(), "{:?}", s.error);
        let after: Vec<Element> = s.store.document.elements.iter().skip(13).cloned().collect();
        assert_independent(&after, &source_elements, true);
        assert_eq!(
            std::fs::read(file_of(&dir, "legacy")).expect("legacy file"),
            legacy_bytes,
            "the legacy original is not rewritten"
        );
        // And the elements that were already on the canvas never changed.
        assert!(s.store.document.elements[0].component.is_some());
        assert_eq!(
            s.store.document.elements[2]
                .bindings
                .as_ref()
                .unwrap()
                .start_port
                .as_deref(),
            Some("out")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_broken_stamp_is_refused_in_the_editor_and_places_nothing() {
        let dir = folder("editor-broken");
        let mut s = crate::app::tests::state();
        s.stamp_dir = Some(dir.clone());
        let mut broken = boxed("bad", 0.0, 0.0);
        broken.style.stroke = "$accent".into();
        let bytes = write_legacy_stamp(&dir, "broken", vec![broken]);
        let before = s.store.document.elements.len();
        s.insert_stamp("broken");
        assert_eq!(s.store.document.elements.len(), before, "nothing placed");
        assert!(s.error.is_some(), "the refusal is reported");
        assert_eq!(
            std::fs::read(file_of(&dir, "broken")).expect("file"),
            bytes,
            "the broken original is untouched"
        );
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
