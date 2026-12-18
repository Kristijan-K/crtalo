//! Regions: mark part of the canvas, then tidy it or ask the AI about only what is inside.
//!
//! A region is a rectangle in world units. It is transient (never saved) and stays until it is
//! cleared with Esc, its × button or a click on empty canvas with the Region tool. The elements
//! it holds are worked out from the rectangle, not remembered, so the count stays right while the
//! drawing changes.
//!
//! Two actions use it. **Tidy** is local and needs no model: it runs the shared deterministic
//! engine in [`crate::canvas_api::tidy`], which snaps, aligns and spaces the region's elements and
//! touches nothing outside. This is the same engine as the MCP `tidy` tool; it is not the AI Tidy.
//! **Ask AI** opens the AI panel with the region as its scope, and the run is confined to it (see
//! `Scope::region`).
use super::command::Tool;
use super::{AppState, Modal};
use crate::canvas_api::tidy::tidy;
use crate::geometry::{self, Point};

/// A drag shorter than this many screen points is a click, which clears the region.
const MIN_DRAG: f32 = 8.0;

impl AppState {
    /// The rectangle being marked right now, or the one already marked: `[left, top, right,
    /// bottom]` in world units.
    pub fn region_world(&self) -> Option<[f32; 4]> {
        self.region_draft().or(self.region)
    }

    /// The elements the region holds now.
    pub fn region_ids(&self) -> Vec<String> {
        match self.region_world() {
            Some(rect) => self.pickable_ids_in(self.drawn_document(), rect),
            None => Vec::new(),
        }
    }

    /// What Tidy and the AI act on: the region's elements when there is a region, else the
    /// selection.
    pub fn scope_ids(&self) -> Vec<String> {
        if self.region.is_some() {
            self.region_ids()
        } else {
            self.selected.clone()
        }
    }

    /// The scope as the panels name it: "Region · 3 objects", "Selection · 1 object", or None.
    pub fn scope_name(&self) -> Option<String> {
        let (word, n) = if self.region.is_some() {
            ("Region", self.region_ids().len())
        } else if !self.selected.is_empty() {
            ("Selection", self.selected.len())
        } else {
            return None;
        };
        Some(format!(
            "{word} · {n} object{}",
            if n == 1 { "" } else { "s" }
        ))
    }

    /// The region as an AI request carries it: the marked rectangle grown to hold the elements
    /// that count as inside it, so a half-inside element can still be changed.
    pub fn region_for_ai(&self) -> Option<[f32; 4]> {
        let rect = self.region?;
        let document = self.drawn_document();
        let index = geometry::Index::new(document);
        let ids = self.pickable_ids_in(document, rect);
        let grown = document
            .elements
            .iter()
            .filter(|e| ids.contains(&e.id))
            .map(|e| geometry::bounds(&index, e))
            .fold(rect, |acc, b| {
                [
                    acc[0].min(b[0]),
                    acc[1].min(b[1]),
                    acc[2].max(b[2]),
                    acc[3].max(b[3]),
                ]
            });
        Some(grown)
    }

    /// Marks `rect` (`[left, top, right, bottom]`) as the region and selects what it holds.
    pub fn set_region(&mut self, rect: [f32; 4]) {
        self.region = Some(rect);
        self.selected = self.pickable_ids_in(&self.store.document, rect);
        self.tool = Tool::Select;
        let n = self.selected.len();
        self.status = format!(
            "Region · {n} object{} — Tidy it or ask AI about it",
            if n == 1 { "" } else { "s" }
        );
        self.guide_tick();
    }

    /// Drops the region. What was selected in it stays selected.
    pub fn clear_region(&mut self) {
        if self.region.take().is_some() {
            self.status = "Region cleared".into();
        }
    }

    /// Ends a Region-tool drag: a real drag marks the region, a click clears it.
    pub(super) fn finish_region(&mut self, start: Point, current: Point) {
        let zoom = self.store.document.viewport.zoom;
        let dragged = ((current[0] - start[0]).abs()).max((current[1] - start[1]).abs()) * zoom;
        if dragged < MIN_DRAG {
            self.clear_region();
            return;
        }
        self.set_region([
            start[0].min(current[0]),
            start[1].min(current[1]),
            start[0].max(current[0]),
            start[1].max(current[1]),
        ]);
    }

    /// Tidy: snap, align and space the region's elements (or the selection's) as one undo step.
    /// Nothing outside the scope changes.
    pub fn tidy_scope(&mut self) {
        if self.modal != Modal::None || self.gesture.is_some() {
            return;
        }
        let mut ids = self.scope_ids();
        if ids.is_empty() {
            self.status = "Nothing to tidy here".into();
            return;
        }
        if self.region.is_none() {
            let tree = crate::canvas_api::containment::ContainmentTree::build(&self.store.document);
            let mut seen: std::collections::HashSet<String> = ids.iter().cloned().collect();
            let mut expanded = ids.clone();
            for id in &ids {
                if tree.is_compound_node(id) {
                    for desc in tree.compound_descendants(id) {
                        if seen.insert(desc.clone()) {
                            expanded.push(desc);
                        }
                    }
                } else if tree.is_structural_container(id) {
                    for desc in tree.all_descendants(id) {
                        if tree.parent_is_explicit(&desc) && seen.insert(desc.clone()) {
                            expanded.push(desc.clone());
                            if tree.is_compound_node(&desc) {
                                for cdesc in tree.compound_descendants(&desc) {
                                    if seen.insert(cdesc.clone()) {
                                        expanded.push(cdesc);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            ids = expanded;
        }
        let tidied = tidy(&self.store.document, &ids);
        if tidied.changed == 0 {
            self.status = "Already tidy".into();
            return;
        }
        self.commit(tidied.document);
        self.status = format!("Tidied {} of {} objects", tidied.changed, ids.len());
    }

    /// The world bounds `[left, top, right, bottom]` around every selected element, for the
    /// selection bar to sit under. None when nothing selected is on the drawing.
    pub fn selection_world_bounds(&self) -> Option<[f32; 4]> {
        let index = geometry::Index::new(&self.store.document);
        self.store
            .document
            .elements
            .iter()
            .filter(|e| self.selected.contains(&e.id))
            .map(|e| geometry::bounds(&index, e))
            .reduce(geometry::union)
    }

    /// Clears the selection: the selection bar's ×.
    pub fn clear_selection(&mut self) {
        self.selected.clear();
    }

    /// Opens the AI panel scoped to the region (or the selection).
    pub fn ask_ai_in_scope(&mut self) {
        self.show_prompt();
        if self.ai_panel.open {
            self.prompt.focused = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas_api::tidy::ids_in;
    use crate::scene::{Document, Element};

    fn boxed(id: &str, x: f32, y: f32, w: f32, h: f32) -> Element {
        let mut e = Element::new("rect", x, y);
        e.id = id.into();
        e.x = x;
        e.y = y;
        e.w = w;
        e.h = h;
        e
    }

    fn doc(elements: Vec<Element>) -> Document {
        Document {
            elements,
            ..Document::default()
        }
    }

    fn by<'a>(d: &'a Document, id: &str) -> &'a Element {
        d.elements.iter().find(|e| e.id == id).unwrap()
    }

    #[test]
    fn a_region_holds_what_is_mostly_inside_it() {
        let d = doc(vec![
            boxed("in", 10.0, 10.0, 50.0, 50.0),
            boxed("half", 90.0, 10.0, 40.0, 40.0),
            boxed("edge", 95.0, 10.0, 40.0, 40.0),
            boxed("out", 400.0, 400.0, 50.0, 50.0),
        ]);
        let ids = ids_in(&d, [0.0, 0.0, 110.0, 100.0]);
        assert!(ids.contains(&"in".to_owned()));
        assert!(ids.contains(&"half".to_owned()), "exactly half counts");
        assert!(!ids.contains(&"edge".to_owned()), "under half does not");
        assert!(!ids.contains(&"out".to_owned()));
    }

    #[test]
    fn tidy_changes_nothing_outside_its_ids() {
        let d = doc(vec![
            boxed("a", 13.0, 21.0, 151.0, 61.0),
            boxed("b", 213.0, 27.0, 151.0, 61.0),
            boxed("far", 1003.0, 507.0, 151.0, 61.0),
        ]);
        let before_far = by(&d, "far").clone();
        let out = tidy(&d, &["a".into(), "b".into()]);
        assert_eq!(by(&out.document, "far"), &before_far);
        assert_eq!(out.changed, 2);
        let (a, b) = (by(&out.document, "a"), by(&out.document, "b"));
        assert_eq!(a.y + a.h / 2.0, b.y + b.h / 2.0, "level after tidy");
        assert_eq!(a.w % 16.0, 0.0, "sizes on the grid");
    }

    #[test]
    fn rows_and_columns_do_not_merge_overlapping_boxes() {
        // Two boxes stacked closely: their centres are within tolerance but they share columns.
        let d = doc(vec![
            boxed("top", 100.0, 100.0, 96.0, 48.0),
            boxed("below", 100.0, 120.0, 96.0, 48.0),
        ]);
        let out = tidy(&d, &["top".into(), "below".into()]);
        let (t, b) = (by(&out.document, "top"), by(&out.document, "below"));
        assert_ne!(
            t.y, b.y,
            "they were not collapsed into one row: {t:?} {b:?}"
        );
    }

    #[test]
    fn three_in_a_row_get_equal_gaps() {
        let d = doc(vec![
            boxed("a", 0.0, 0.0, 96.0, 48.0),
            boxed("b", 150.0, 5.0, 96.0, 48.0),
            boxed("c", 400.0, -4.0, 96.0, 48.0),
        ]);
        let out = tidy(&d, &["a".into(), "b".into(), "c".into()]);
        let (a, b, c) = (
            by(&out.document, "a"),
            by(&out.document, "b"),
            by(&out.document, "c"),
        );
        assert_eq!(a.y, b.y);
        assert_eq!(b.y, c.y);
        assert_eq!(b.x - (a.x + a.w), c.x - (b.x + b.w), "equal gaps");
    }

    #[test]
    fn loose_connectors_straighten_but_bound_ones_are_left_alone() {
        let mut loose = Element::new("arrow", 100.0, 100.0);
        loose.id = "loose".into();
        loose.points = vec![[0.0, 0.0], [200.0, 9.0]];
        loose.w = 200.0;
        loose.h = 9.0;
        let mut bound = loose.clone();
        bound.id = "bound".into();
        bound.bindings = Some(crate::scene::Bindings {
            start_id: Some("x".into()),
            ..Default::default()
        });
        let d = doc(vec![loose, bound.clone()]);
        let out = tidy(&d, &["loose".into(), "bound".into()]);
        let l = by(&out.document, "loose");
        assert_eq!(l.points[0][1], l.points[1][1], "flat");
        assert_eq!(l.h, 0.0);
        assert_eq!(by(&out.document, "bound"), &bound);
    }

    #[test]
    fn tidy_is_idempotent() {
        let d = doc(vec![
            boxed("a", 13.0, 21.0, 151.0, 61.0),
            boxed("b", 213.0, 27.0, 151.0, 61.0),
            boxed("c", 433.0, 14.0, 151.0, 61.0),
        ]);
        let ids: Vec<String> = ["a", "b", "c"].iter().map(|s| (*s).to_owned()).collect();
        let once = tidy(&d, &ids);
        let twice = tidy(&once.document, &ids);
        assert_eq!(twice.changed, 0);
        assert_eq!(twice.document, once.document);
    }

    #[test]
    fn locked_and_rotated_elements_stay_put() {
        let mut locked = boxed("locked", 13.0, 21.0, 151.0, 61.0);
        locked.locked = true;
        let mut turned = boxed("turned", 13.0, 121.0, 151.0, 61.0);
        turned.rotation = 20.0;
        let d = doc(vec![locked.clone(), turned.clone()]);
        let out = tidy(&d, &["locked".into(), "turned".into()]);
        assert_eq!(by(&out.document, "locked"), &locked);
        assert_eq!(by(&out.document, "turned"), &turned);
        assert_eq!(out.changed, 0);
    }

    #[test]
    fn selection_tidy_expands_compound_descendants() {
        let mut t1 = Element::new("text", 85.0, 128.0);
        t1.id = "t1".into();
        t1.x = 85.0;
        t1.y = 128.0;
        t1.w = 160.0;
        t1.h = 36.0;
        t1.label = Some("A".into());
        t1.style.align = Some(crate::scene::Align::Center);

        let d = doc(vec![boxed("r1", 103.0, 105.0, 140.0, 70.0), t1]);
        let mut app = crate::app::tests::state();
        app.store = crate::scene::Store::new(d).unwrap();
        app.selected = vec!["r1".into()];
        app.region = None;
        app.tidy_scope();

        let r1 = by(&app.store.document, "r1");
        let t1_after = by(&app.store.document, "t1");
        let vb = crate::render::text::visual_bounds(t1_after);
        assert!(((vb[0] + vb[2]) / 2.0 - (r1.x + r1.w / 2.0)).abs() < 0.05);
        assert!(((vb[1] + vb[3]) / 2.0 - (r1.y + r1.h / 2.0)).abs() < 0.05);
        assert!(t1_after.w <= r1.w);
    }
}
