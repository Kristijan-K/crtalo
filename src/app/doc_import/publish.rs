//! Apply for Smart Import: one candidate drawing, one commit.
//!
//! The chosen units are placed beside what the drawing already holds, then appended to a clone of the
//! current document in source order. That candidate goes through `AppState::commit` once, so it is one
//! undo step, and the same guards as any other edit apply (read-only, collaboration, version preview,
//! claims). Nothing is written to the drawing before the commit, and a refused commit leaves the review
//! open with the reason shown.
//!
//! Before the commit, Apply checks that the drawing still has the revision the review was planned
//! against. A changed drawing needs a replan, never a silent merge.
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::Path;

use super::bridge::{Additions, Mode, StagedAsset, UnitInfo};
use super::controller::{Arrange, Phase};
use crate::app::AppState;
use crate::assets;
use crate::scene::{Document, valid_asset};

/// Gap between placed units, in world units.
pub const GAP: f32 = 80.0;
/// Gap between the drawing's content and the first imported unit, in world units.
pub const MARGIN: f32 = 240.0;
/// 1 pt is 4/3 world units: the scale every import uses.
pub const PT_TO_WORLD: f32 = 4.0 / 3.0;
/// The extent used when a unit reports none: a 16:9 slide.
pub const FALLBACK_EXTENT: [f32; 2] = [1280.0, 720.0];

/// Where new units start: right of the drawing's content, top-aligned with it. An empty drawing
/// starts at the origin.
pub fn origin_for(doc: &Document) -> [f32; 2] {
    let mut right: Option<f32> = None;
    let mut top: Option<f32> = None;
    for e in &doc.elements {
        if !(e.x.is_finite() && e.y.is_finite() && e.w.is_finite() && e.h.is_finite()) {
            continue;
        }
        right = Some(right.map_or(e.x + e.w, |r| r.max(e.x + e.w)));
        top = Some(top.map_or(e.y, |t| t.min(e.y)));
    }
    match (right, top) {
        (Some(r), Some(t)) => [r + MARGIN, t],
        _ => [0.0, 0.0],
    }
}

/// The extent a unit occupies in world units, from its page or slide size.
pub fn extent_of(unit: Option<&UnitInfo>) -> [f32; 2] {
    match unit.and_then(|u| u.size_pt) {
        Some([w, h]) if w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0 => {
            [w * PT_TO_WORLD, h * PT_TO_WORLD]
        }
        _ => FALLBACK_EXTENT,
    }
}

/// Top-left corners for `extents` placed in source order. Every cell is as large as the largest unit,
/// so no two units overlap and a mixed-size deck keeps an even grid.
pub fn offsets(
    extents: &[[f32; 2]],
    origin: [f32; 2],
    arrange: Arrange,
    columns: u32,
) -> Vec<[f32; 2]> {
    let cell_w = extents.iter().map(|e| e[0]).fold(0.0_f32, f32::max);
    let cell_h = extents.iter().map(|e| e[1]).fold(0.0_f32, f32::max);
    let cols = match arrange {
        Arrange::Grid => columns.max(1) as usize,
        Arrange::Vertical => 1,
    };
    (0..extents.len())
        .map(|i| {
            let (col, row) = (i % cols, i / cols);
            [
                origin[0] + col as f32 * (cell_w + GAP),
                origin[1] + row as f32 * (cell_h + GAP),
            ]
        })
        .collect()
}

/// Largest total of images one import may install, in bytes (§8.2 / assets budget).
const MAX_STAGED_TOTAL: u64 = 256 * 1024 * 1024;

/// One staged image read and checked before any asset folder is touched.
#[derive(Debug)]
struct CheckedAsset {
    name: String,
    bytes: Vec<u8>,
}

/// Reads one staged image file safely: the name must be a content address, the path a bounded
/// regular file (never a link), and the bytes must match the name.
fn read_staged_asset(asset: &StagedAsset) -> Result<CheckedAsset, String> {
    if !valid_asset(&asset.name) {
        return Err("The import has an image name that is not a content address".into());
    }
    let meta = fs::symlink_metadata(&asset.path)
        .map_err(|_| "A staged image file is missing".to_string())?;
    if !meta.is_file() {
        return Err("A staged image is not a regular file".into());
    }
    if meta.len() > assets::MAX_BYTES {
        return Err("A staged image is too large".into());
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(0o400000); // O_NOFOLLOW
    }
    let file = options
        .open(&asset.path)
        .map_err(|_| "A staged image cannot be read".to_string())?;
    let meta = file
        .metadata()
        .map_err(|_| "A staged image cannot be read".to_string())?;
    if !meta.is_file() || meta.len() > assets::MAX_BYTES {
        return Err("A staged image is not a regular file or is too large".into());
    }
    let mut bytes = Vec::new();
    file.take(assets::MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "A staged image cannot be read".to_string())?;
    if bytes.len() as u64 > assets::MAX_BYTES {
        return Err("A staged image is too large".into());
    }
    let (extension, _) =
        assets::sniff(&bytes).map_err(|e| format!("A staged image is not a valid picture: {e}"))?;
    let expected = assets::name_for(&bytes, extension);
    if expected != asset.name {
        return Err("A staged image does not match its content name".into());
    }
    Ok(CheckedAsset {
        name: expected,
        bytes,
    })
}

/// Checks only the staged images the additions actually reference, before any asset folder write.
/// Images already present in the drawing's asset store are left alone; a referenced new image
/// that the backend did not stage is refused rather than committed broken.
fn checked_assets_for_apply(
    additions: &[&Additions],
    store: &assets::Assets,
) -> Result<Vec<CheckedAsset>, String> {
    let mut needed = Vec::new();
    let mut seen = HashSet::new();
    for additions in additions {
        for element in &additions.elements {
            if let Some(image) = &element.image
                && seen.insert(image.asset.clone())
            {
                needed.push(image.asset.clone());
            }
        }
    }
    let mut staged: HashMap<&str, &StagedAsset> = HashMap::new();
    for additions in additions {
        for asset in &additions.assets {
            staged.entry(asset.name.as_str()).or_insert(asset);
        }
    }
    let mut checked = Vec::new();
    let mut total = 0u64;
    for name in needed {
        if let Some(asset) = staged.get(name.as_str()) {
            let item = read_staged_asset(asset)?;
            total = total
                .checked_add(item.bytes.len() as u64)
                .ok_or_else(|| "The import's images are too large".to_string())?;
            if total > MAX_STAGED_TOTAL {
                return Err("The import's images are larger than 256 MiB".into());
            }
            checked.push(item);
        } else if store.load(&name).is_err() {
            return Err(format!("The import is missing the image {name}"));
        }
    }
    Ok(checked)
}

/// Removes files this Apply just created in its private asset folder. Never called for the shared
/// embedded folder, where an unreferenced file is deferred to GC instead.
fn remove_created(folder: &Path, created: &[String], keep: impl Fn(&str) -> bool) {
    if folder == assets::embedded_folder() {
        return;
    }
    for name in created.iter().rev() {
        if !keep(name) && valid_asset(name) {
            let _ = fs::remove_file(folder.join(name));
        }
    }
}

/// Installs checked staged images into the drawing's asset store. Existing identical content is
/// accepted untouched; an existing file with different content is refused, never overwritten.
fn install_checked(
    store: &assets::Assets,
    checked: &[CheckedAsset],
) -> Result<Vec<String>, String> {
    let folder = store.folder().to_path_buf();
    let mut created = Vec::new();
    for asset in checked {
        match assets::load_from(std::slice::from_ref(&folder), &asset.name) {
            Ok(existing) => {
                if existing == asset.bytes {
                    continue;
                }
                remove_created(&folder, &created, |_| false);
                return Err(format!(
                    "An image named {} already exists with different content",
                    asset.name
                ));
            }
            Err(error) if error == "The image file is missing" => {}
            Err(error) => {
                remove_created(&folder, &created, |_| false);
                return Err(format!(
                    "An image named {} already exists or cannot be read: {error}",
                    asset.name
                ));
            }
        }
        match store.add_bytes(&asset.bytes) {
            Ok(added) if added.name == asset.name => created.push(asset.name.clone()),
            Ok(_) => {
                remove_created(&folder, &created, |_| false);
                return Err("An imported image was stored under a different name".into());
            }
            Err(error) => {
                remove_created(&folder, &created, |_| false);
                return Err(format!("Cannot save an imported image: {error}"));
            }
        }
    }
    Ok(created)
}

/// The drawing with each part's elements appended in order, shifted by that part's offset. Refuses a
/// candidate that reuses an ID, and one the document validator rejects.
pub fn candidate(base: &Document, parts: &[(&Additions, [f32; 2])]) -> Result<Document, String> {
    let mut doc = base.clone();
    let mut ids: HashSet<String> = base.elements.iter().map(|e| e.id.clone()).collect();
    for (additions, [dx, dy]) in parts {
        for element in &additions.elements {
            if !ids.insert(element.id.clone()) {
                return Err(format!(
                    "The import reuses the ID {} already in the drawing: import again",
                    element.id
                ));
            }
            let mut placed = element.clone();
            placed.x += dx;
            placed.y += dy;
            doc.elements.push(placed);
        }
    }
    doc.validate()
        .map_err(|e| format!("The import does not fit this drawing: {e}"))?;
    // Final-reference checks on the combined document: imported parents and chart-to-table links
    // must resolve to elements that are actually in the candidate.
    let by_id: HashMap<&str, &crate::scene::Element> = doc
        .elements
        .iter()
        .map(|element| (element.id.as_str(), element))
        .collect();
    for (additions, _) in parts {
        for element in &additions.elements {
            if let Some(parent) = element.parent.as_deref() {
                if !by_id.contains_key(parent) {
                    return Err(format!(
                        "The import's element {} belongs to a parent that is not in the drawing",
                        element.id
                    ));
                }
            }
            if let Some(table) = crate::chart_source::linked_table(element) {
                match by_id.get(table.as_str()) {
                    Some(target) if target.kind == "table" => {}
                    _ => {
                        return Err(format!(
                            "The imported chart {} links to a table that is not in the drawing",
                            element.id
                        ));
                    }
                }
            }
        }
    }
    Ok(doc)
}

impl AppState {
    pub(crate) fn doc_import_theme(&self) -> crate::render::Theme {
        let paper = self.store.document.meta.paper.as_deref();
        let unset_or_auto =
            paper.is_none_or(|p| p.is_empty() || p == "auto" || p == "transparent");
        if unset_or_auto && self.themed() {
            let resolved = self.resolved_theme(self.system_dark.get());
            crate::render::Theme::from_chrome(&resolved.chrome)
        } else {
            crate::render::Theme::on_paper(paper, self.dark.get())
        }
    }

    /// Apply: builds the candidate and commits it once. Returns whether the drawing changed.
    pub(crate) fn doc_import_apply(&mut self) -> bool {
        match self.doc_import.phase {
            Phase::Review => {}
            // Double presses and late presses change nothing.
            _ => return false,
        }
        let revision = self.store.revision;
        if self.doc_import.stale(revision) {
            self.doc_import.notice =
                Some("The drawing changed since this review: Replan to see it again".into());
            return false;
        }
        if let Some(reason) = self.doc_import.apply_blocker() {
            self.doc_import.notice = Some(reason);
            return false;
        }
        let theme = self.doc_import_theme();
        let chosen: Vec<(String, Additions)> = self
            .doc_import
            .chosen()
            .into_iter()
            .map(|(key, additions)| {
                let mut adapted = additions.clone();
                crate::contrast::adapt_imported_elements(&mut adapted.elements, &theme);
                (key, adapted)
            })
            .collect();
        let extents: Vec<[f32; 2]> = chosen
            .iter()
            .map(|(key, _)| extent_of(self.doc_import.units().iter().find(|u| &u.key == key)))
            .collect();
        let origin = origin_for(&self.store.document);
        let columns = self.doc_import.options.grid_columns(chosen.len());
        let placed = offsets(&extents, origin, self.doc_import.options.arrange, columns);
        let parts: Vec<(&Additions, [f32; 2])> = chosen
            .iter()
            .map(|(_, additions)| additions)
            .zip(placed)
            .collect();
        let document = match candidate(&self.store.document, &parts) {
            Ok(document) => document,
            Err(message) => {
                self.doc_import.notice = Some(message);
                return false;
            }
        };
        let additions: Vec<&Additions> = parts.iter().map(|(a, _)| *a).collect();
        let checked = match checked_assets_for_apply(&additions, &self.assets) {
            Ok(checked) => checked,
            Err(message) => {
                self.doc_import.notice = Some(message);
                return false;
            }
        };
        let asset_folder = self.assets.folder().to_path_buf();
        let created = match install_checked(&self.assets, &checked) {
            Ok(created) => created,
            Err(message) => {
                self.doc_import.notice = Some(message);
                return false;
            }
        };
        let elements: usize = parts.iter().map(|(a, _)| a.elements.len()).sum();
        let units = chosen.len();
        let noun = self
            .doc_import
            .units()
            .first()
            .map_or("slide", |u| u.kind.noun());
        let redraws = chosen
            .iter()
            .filter(|(key, _)| {
                self.doc_import.mode_of(key) == Mode::Redraw
                    && self.doc_import.redrawn.contains_key(key)
            })
            .count();
        self.doc_import.set_applying();
        if self.commit(document) {
            self.status = format!(
                "Imported {units} {noun}{}, {elements} elements{}. Undo removes them all.",
                if units == 1 { "" } else { "s" },
                if redraws > 0 {
                    format!(", {redraws} AI redrawn")
                } else {
                    String::new()
                }
            );
            self.close_doc_import_after_apply();
            true
        } else {
            let live: HashSet<&str> = std::iter::once(&self.store.document)
                .chain(self.store.history())
                .flat_map(assets::referenced)
                .collect();
            remove_created(&asset_folder, &created, |name| live.contains(name));
            let reason = self.error.clone().unwrap_or_else(|| self.status.clone());
            self.doc_import.apply_refused(reason);
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::doc_import::bridge::Additions;
    use crate::scene::Element;

    fn rect(id: &str, x: f32, y: f32) -> Element {
        // Element::new takes its centre; these tests place boxes by their top-left corner.
        let mut e = Element::new("rect", x, y);
        e.id = id.into();
        e.x = x;
        e.y = y;
        e.w = 100.0;
        e.h = 80.0;
        e
    }

    fn additions(unit: &str, ids: &[&str]) -> Additions {
        Additions {
            unit: unit.into(),
            elements: ids.iter().map(|id| rect(id, 10.0, 20.0)).collect(),
            assets: Vec::new(),
            issues: Vec::new(),
        }
    }

    #[test]
    fn candidate_refuses_a_chart_link_to_a_missing_or_non_table_target() {
        let base = Document::default();
        let mut chart = Element::new("chart", 0.0, 0.0);
        chart.id = "chart".into();
        chart.chart = Some(crate::scene::ChartData {
            text: "chart bar\ndata_from missing-table\n".into(),
            reveal: None,
        });
        let add = Additions {
            unit: "u".into(),
            elements: vec![chart.clone()],
            assets: Vec::new(),
            issues: Vec::new(),
        };
        let err = candidate(&base, &[(&add, [0.0, 0.0])]).unwrap_err();
        assert!(err.contains("links to a table"), "{err}");

        let mut not_table = rect("box", 0.0, 0.0);
        not_table.id = "missing-table".into();
        let add = Additions {
            unit: "u".into(),
            elements: vec![not_table, chart],
            assets: Vec::new(),
            issues: Vec::new(),
        };
        let err = candidate(&base, &[(&add, [0.0, 0.0])]).unwrap_err();
        assert!(err.contains("links to a table"), "{err}");
    }

    #[test]
    fn staged_asset_checks_refuse_unsafe_names_and_non_regular_files() {
        let dir = std::env::temp_dir().join(format!(
            "crtalo-staged-asset-check-{}",
            uuid::Uuid::new_v4().simple()
        ));
        fs::create_dir_all(&dir).unwrap();
        let bytes = crate::canvas_api::testing::png(8, 8);
        let actual = dir.join("picture.png");
        fs::write(&actual, &bytes).unwrap();
        let valid_name = assets::name_for(&bytes, "png");

        let unsafe_name = StagedAsset {
            name: "../escape.png".into(),
            path: actual.clone(),
        };
        assert!(
            read_staged_asset(&unsafe_name)
                .unwrap_err()
                .contains("content address")
        );
        let wrong_name = StagedAsset {
            name: assets::name_for(b"other bytes", "png"),
            path: actual.clone(),
        };
        assert!(
            read_staged_asset(&wrong_name)
                .unwrap_err()
                .contains("does not match its content name")
        );
        let folder = StagedAsset {
            name: valid_name.clone(),
            path: dir.clone(),
        };
        assert!(
            read_staged_asset(&folder)
                .unwrap_err()
                .contains("not a regular file")
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let link = dir.join("link.png");
            symlink(&actual, &link).unwrap();
            let staged_link = StagedAsset {
                name: valid_name.clone(),
                path: link,
            };
            assert!(
                read_staged_asset(&staged_link)
                    .unwrap_err()
                    .contains("not a regular file")
            );
        }
        let checked = read_staged_asset(&StagedAsset {
            name: valid_name,
            path: actual,
        })
        .unwrap();
        assert_eq!(checked.bytes, bytes);

        // A staged file that no element references is not installed or even read.
        let unreferenced = StagedAsset {
            name: "../unused.png".into(),
            path: dir.join("missing.png"),
        };
        let plain = Additions {
            unit: "u".into(),
            elements: vec![rect("r", 0.0, 0.0)],
            assets: vec![unreferenced],
            issues: Vec::new(),
        };
        let store = assets::Assets::at(dir.join("assets"));
        assert!(
            checked_assets_for_apply(&[&plain], &store)
                .unwrap()
                .is_empty()
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn grid_places_units_row_major_with_uniform_cells_and_gutters() {
        let extents = vec![
            [100.0, 50.0],
            [200.0, 80.0],
            [100.0, 50.0],
            [100.0, 50.0],
            [100.0, 50.0],
        ];
        let at = offsets(&extents, [0.0, 0.0], Arrange::Grid, 2);
        assert_eq!(at[0], [0.0, 0.0]);
        assert_eq!(at[1], [200.0 + GAP, 0.0]);
        assert_eq!(at[2], [0.0, 80.0 + GAP]);
        assert_eq!(at[4], [0.0, 2.0 * (80.0 + GAP)]);
        // No two cells overlap: each starts past the last cell's right edge or bottom edge.
        for (i, a) in at.iter().enumerate() {
            for b in at.iter().skip(i + 1) {
                let apart = a[0] + 200.0 <= b[0]
                    || b[0] + 200.0 <= a[0]
                    || a[1] + 80.0 <= b[1]
                    || b[1] + 80.0 <= a[1];
                assert!(apart, "{a:?} overlaps {b:?}");
            }
        }
    }

    #[test]
    fn vertical_is_one_column_and_origin_clears_existing_content() {
        let mut doc = Document::default();
        doc.elements.push(rect("old", 100.0, -40.0));
        let origin = origin_for(&doc);
        assert_eq!(origin, [100.0 + 100.0 + MARGIN, -40.0]);
        let at = offsets(&[[10.0, 10.0], [10.0, 10.0]], origin, Arrange::Vertical, 4);
        assert_eq!(at[0][0], at[1][0]);
        assert!(at[1][1] > at[0][1]);
        assert_eq!(origin_for(&Document::default()), [0.0, 0.0]);
    }

    #[test]
    fn extent_uses_points_or_a_sixteen_nine_fallback() {
        let unit = UnitInfo {
            key: "s1".into(),
            ordinal: 1,
            kind: crate::app::doc_import::bridge::UnitKind::Slide,
            label: "Intro".into(),
            hidden: false,
            size_pt: Some([960.0, 540.0]),
            objects: 3,
        };
        assert_eq!(extent_of(Some(&unit)), [1280.0, 720.0]);
        assert_eq!(extent_of(None), FALLBACK_EXTENT);
        let mut odd = unit.clone();
        odd.size_pt = Some([0.0, f32::NAN]);
        assert_eq!(extent_of(Some(&odd)), FALLBACK_EXTENT);
    }

    #[test]
    fn candidate_appends_in_order_shifted_and_refuses_reused_ids() {
        let mut base = Document::default();
        base.elements.push(rect("keep", 0.0, 0.0));
        let a = additions("u1", &["a", "b"]);
        let b = additions("u2", &["c"]);
        let doc = candidate(&base, &[(&a, [100.0, 0.0]), (&b, [0.0, 50.0])]).unwrap();
        let ids: Vec<&str> = doc.elements.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["keep", "a", "b", "c"]);
        assert_eq!((doc.elements[1].x, doc.elements[1].y), (110.0, 20.0));
        assert_eq!((doc.elements[3].x, doc.elements[3].y), (10.0, 70.0));
        // The base is untouched: the candidate is a copy.
        assert_eq!(base.elements.len(), 1);

        let clash = additions("u3", &["keep"]);
        let err = candidate(&base, &[(&clash, [0.0, 0.0])]).unwrap_err();
        assert!(err.contains("keep"), "{err}");
        let dup = additions("u4", &["x", "x"]);
        assert!(candidate(&base, &[(&dup, [0.0, 0.0])]).is_err());
    }
}
