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
use std::collections::HashSet;

use super::bridge::{Additions, Mode, UnitInfo};
use super::controller::{Arrange, Phase};
use crate::app::AppState;
use crate::scene::Document;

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
    Ok(doc)
}

impl AppState {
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
        let chosen: Vec<(String, Additions)> = self
            .doc_import
            .chosen()
            .into_iter()
            .map(|(key, additions)| (key, additions.clone()))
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
