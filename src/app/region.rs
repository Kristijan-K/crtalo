//! Regions: mark part of the canvas, then tidy it or ask the AI about only what is inside.
//!
//! A region is a rectangle in world units. It is transient (never saved) and stays until it is
//! cleared with Esc, its × button or a click on empty canvas with the Region tool. The elements
//! it holds are worked out from the rectangle, not remembered, so the count stays right while the
//! drawing changes.
//!
//! Two actions use it. **Tidy** is local and needs no model: it snaps, aligns and spaces the
//! region's elements and touches nothing outside. **Ask AI** opens the AI panel with the region
//! as its scope, and the run is confined to it (see `Scope::region`).
use super::command::Tool;
use super::{AppState, Modal};
use crate::geometry::{self, Point};
use crate::scene::{Document, Element};
use std::collections::HashSet;

/// A drag shorter than this many screen points is a click, which clears the region.
const MIN_DRAG: f32 = 8.0;
/// An element belongs to the region when at least this share of it lies inside.
const INSIDE_SHARE: f32 = 0.5;
/// Connectors within this angle of an axis are made straight.
const STRAIGHTEN_DEGREES: f32 = 12.0;

/// The kinds Tidy snaps, aligns and spaces. Frames, lanes and pictures keep their own geometry.
fn is_box(kind: &str) -> bool {
    matches!(
        kind,
        "rect"
            | "ellipse"
            | "diamond"
            | "sticky"
            | "ui_button"
            | "ui_input"
            | "ui_card"
            | "ui_navbar"
            | "ui_modal"
    )
}

/// The elements of `document` that belong to `rect` (`[left, top, right, bottom]`): at least half
/// of each lies inside it, or its centre does when it has no area. Hidden and locked elements are
/// left out, and a group comes whole.
pub fn ids_in(document: &Document, rect: [f32; 4]) -> Vec<String> {
    let index = geometry::Index::new(document);
    let mut hit: Vec<String> = document
        .elements
        .iter()
        .filter(|e| !e.hidden && !e.locked)
        .filter(|e| {
            let b = geometry::bounds(&index, e);
            let area = (b[2] - b[0]).max(0.0) * (b[3] - b[1]).max(0.0);
            if area < 1.0 {
                let c = [(b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0];
                return c[0] >= rect[0] && c[0] <= rect[2] && c[1] >= rect[1] && c[1] <= rect[3];
            }
            let w = (b[2].min(rect[2]) - b[0].max(rect[0])).max(0.0);
            let h = (b[3].min(rect[3]) - b[1].max(rect[1])).max(0.0);
            w * h >= area * INSIDE_SHARE
        })
        .map(|e| e.id.clone())
        .collect();
    drop(index);
    let groups: HashSet<String> = document
        .elements
        .iter()
        .filter(|e| hit.contains(&e.id))
        .filter_map(|e| e.group.clone())
        .collect();
    if !groups.is_empty() {
        for e in &document.elements {
            if !e.hidden
                && !e.locked
                && e.group.as_ref().is_some_and(|g| groups.contains(g))
                && !hit.contains(&e.id)
            {
                hit.push(e.id.clone());
            }
        }
    }
    hit
}

/// A result of tidying: the new document and how many elements actually changed.
pub struct Tidied {
    pub document: Document,
    pub changed: usize,
}

/// Snaps, aligns and spaces the boxes among `ids`, and straightens their loose connectors.
/// Everything not in `ids` is returned exactly as it was. Deterministic, with no model.
///
/// 1. Sizes and corners snap to the document's grid.
/// 2. Boxes whose centres are nearly level become exactly level (rows); likewise nearly
///    stacked ones share a centre line (columns). Boxes that overlap along the axis are not
///    merged, so a pair stacked closely never collapses into one.
/// 3. Rows and columns of three or more get equal gaps, rounded to the grid.
/// 4. Lines and arrows with no bindings that are nearly horizontal or vertical become exactly so.
pub fn tidy(document: &Document, ids: &[String]) -> Tidied {
    let grid = document.meta.grid_size.max(4.0);
    let tolerance = grid * 1.5;
    let wanted: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let mut next = document.clone();
    let movable =
        |e: &Element| wanted.contains(e.id.as_str()) && !e.locked && !e.hidden && e.rotation == 0.0;

    // 1. Grid.
    for e in next
        .elements
        .iter_mut()
        .filter(|e| movable(e) && is_box(&e.kind))
    {
        e.w = ((e.w / grid).round() * grid).max(grid);
        e.h = ((e.h / grid).round() * grid).max(grid);
        e.x = (e.x / grid).round() * grid;
        e.y = (e.y / grid).round() * grid;
    }

    // 2 and 3. Rows, then columns. Each axis is independent of the other.
    for horizontal in [true, false] {
        let members: Vec<usize> = next
            .elements
            .iter()
            .enumerate()
            .filter(|(_, e)| movable(e) && is_box(&e.kind))
            .map(|(i, _)| i)
            .collect();
        for cluster in clusters(&next, &members, horizontal, tolerance) {
            if cluster.len() < 2 {
                continue;
            }
            align(&mut next, &cluster, horizontal);
            if cluster.len() >= 3 {
                space(&mut next, &cluster, horizontal, grid);
            }
        }
    }

    // 4. Loose connectors.
    for e in next
        .elements
        .iter_mut()
        .filter(|e| movable(e) && matches!(e.kind.as_str(), "line" | "arrow"))
    {
        straighten(e);
    }

    let changed = next
        .elements
        .iter()
        .zip(&document.elements)
        .filter(|(a, b)| a != b)
        .count();
    Tidied {
        document: next,
        changed,
    }
}

/// Groups `members` (indices into the elements) whose centres share a line: a row when
/// `horizontal` (centres level), else a column. A box joins a cluster when its centre is within
/// `tolerance` of the cluster's mean and it does not overlap any member along the line.
fn clusters(
    document: &Document,
    members: &[usize],
    horizontal: bool,
    tolerance: f32,
) -> Vec<Vec<usize>> {
    let centre = |i: usize| {
        let e = &document.elements[i];
        if horizontal {
            e.y + e.h / 2.0
        } else {
            e.x + e.w / 2.0
        }
    };
    let span = |i: usize| {
        let e = &document.elements[i];
        if horizontal {
            (e.x, e.x + e.w)
        } else {
            (e.y, e.y + e.h)
        }
    };
    let mut order = members.to_vec();
    order.sort_by(|a, b| centre(*a).total_cmp(&centre(*b)));
    let mut out: Vec<Vec<usize>> = Vec::new();
    for i in order {
        let (a0, a1) = span(i);
        let fit = out.iter_mut().find(|cluster| {
            let mean = cluster.iter().map(|m| centre(*m)).sum::<f32>() / cluster.len() as f32;
            (centre(i) - mean).abs() <= tolerance
                && cluster.iter().all(|m| {
                    let (b0, b1) = span(*m);
                    a1 <= b0 || b1 <= a0
                })
        });
        match fit {
            Some(cluster) => cluster.push(i),
            None => out.push(vec![i]),
        }
    }
    out
}

/// Puts every box of the cluster on the cluster's median centre line.
fn align(document: &mut Document, cluster: &[usize], horizontal: bool) {
    let mut centres: Vec<f32> = cluster
        .iter()
        .map(|i| {
            let e = &document.elements[*i];
            if horizontal {
                e.y + e.h / 2.0
            } else {
                e.x + e.w / 2.0
            }
        })
        .collect();
    centres.sort_by(f32::total_cmp);
    let line = centres[centres.len() / 2];
    for i in cluster {
        let e = &mut document.elements[*i];
        if horizontal {
            e.y = line - e.h / 2.0;
        } else {
            e.x = line - e.w / 2.0;
        }
    }
}

/// Gives the boxes of a row (or column) equal gaps, rounded to the grid, from the first box on.
fn space(document: &mut Document, cluster: &[usize], horizontal: bool, grid: f32) {
    let mut order = cluster.to_vec();
    let start = |d: &Document, i: usize| {
        let e = &d.elements[i];
        if horizontal { e.x } else { e.y }
    };
    let size = |d: &Document, i: usize| {
        let e = &d.elements[i];
        if horizontal { e.w } else { e.h }
    };
    order.sort_by(|a, b| start(document, *a).total_cmp(&start(document, *b)));
    let (first, last) = (order[0], order[order.len() - 1]);
    let total = start(document, last) + size(document, last) - start(document, first);
    let boxes: f32 = order.iter().map(|i| size(document, *i)).sum();
    let gap = ((total - boxes) / (order.len() - 1) as f32 / grid).round() * grid;
    let mut at = start(document, first);
    for i in order {
        let e = &mut document.elements[i];
        if horizontal {
            e.x = at;
            at += e.w + gap;
        } else {
            e.y = at;
            at += e.h + gap;
        }
    }
}

/// Makes a nearly horizontal or vertical loose line or arrow exactly so. A connector bound to a
/// shape follows the shape and is left alone.
fn straighten(e: &mut Element) {
    if e.bindings
        .as_ref()
        .is_some_and(|b| b.start_id.is_some() || b.end_id.is_some())
        || e.points.len() < 2
    {
        return;
    }
    let first = e.points[0];
    let last = e.points[e.points.len() - 1];
    let (dx, dy) = (last[0] - first[0], last[1] - first[1]);
    let limit = STRAIGHTEN_DEGREES.to_radians().tan();
    let end = if dy.abs() <= dx.abs() * limit && dy != 0.0 {
        [last[0], first[1]]
    } else if dx.abs() <= dy.abs() * limit && dx != 0.0 {
        [first[0], last[1]]
    } else {
        return;
    };
    let points = [first, end];
    let min = [first[0].min(end[0]), first[1].min(end[1])];
    let max = [first[0].max(end[0]), first[1].max(end[1])];
    e.points = points
        .iter()
        .map(|p| [p[0] - min[0], p[1] - min[1]])
        .collect();
    e.x += min[0];
    e.y += min[1];
    e.w = max[0] - min[0];
    e.h = max[1] - min[1];
}

impl AppState {
    /// The rectangle being marked right now, or the one already marked: `[left, top, right,
    /// bottom]` in world units.
    pub fn region_world(&self) -> Option<[f32; 4]> {
        self.region_draft().or(self.region)
    }

    /// The elements the region holds now.
    pub fn region_ids(&self) -> Vec<String> {
        match self.region_world() {
            Some(rect) => ids_in(self.drawn_document(), rect),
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
        let ids = ids_in(document, rect);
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
        self.selected = ids_in(&self.store.document, rect);
        self.tool = Tool::Select;
        let n = self.selected.len();
        self.status = format!(
            "Region · {n} object{} — Tidy it or ask AI about it",
            if n == 1 { "" } else { "s" }
        );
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
        let ids = self.scope_ids();
        if ids.is_empty() {
            self.status = "Nothing to tidy here".into();
            return;
        }
        let tidied = tidy(&self.store.document, &ids);
        if tidied.changed == 0 {
            self.status = "Already tidy".into();
            return;
        }
        self.commit(tidied.document);
        self.status = format!("Tidied {} of {} objects", tidied.changed, ids.len());
    }

    /// Opens the AI panel scoped to the region (or the selection).
    pub fn ask_ai_in_scope(&mut self) {
        self.show_prompt(false);
        if self.ai_panel.open {
            self.prompt.focused = self.active_session.is_none();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
