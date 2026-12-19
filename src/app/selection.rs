//! Multi-element selection: marquee, groups, cycling, ordering, alignment and nudging.
//! Resize/rotate handle geometry lives here too; gesture.rs drives the drag with it, and
//! view/canvas.rs draws the handles from the same positions.
use super::AppState;
use crate::geometry::{self, Index};
use crate::scene::{Document, Element};
use std::collections::HashSet;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    ToFront,
    ToBack,
    Forward,
    Backward,
}

/// One of the eight resize handles, or the rotation handle above them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    N,
    S,
    E,
    W,
    Ne,
    Nw,
    Se,
    Sw,
    Rotate,
}

pub const HANDLES: [Handle; 9] = [
    Handle::Nw,
    Handle::N,
    Handle::Ne,
    Handle::E,
    Handle::Se,
    Handle::S,
    Handle::Sw,
    Handle::W,
    Handle::Rotate,
];

impl Handle {
    /// Whether dragging this handle changes width, and whether it changes height.
    pub fn axes(self) -> (bool, bool) {
        match self {
            Handle::N | Handle::S => (false, true),
            Handle::E | Handle::W => (true, false),
            Handle::Rotate => (false, false),
            _ => (true, true),
        }
    }
}

/// Where a selection's handles are: an axis-aligned box, rotated around its centre.
#[derive(Clone, Copy, Debug)]
pub struct HandleSet {
    pub bounds: [f32; 4],
    pub rotation: f32,
}

impl HandleSet {
    pub fn centre(&self) -> [f32; 2] {
        let [l, t, r, b] = self.bounds;
        [(l + r) / 2.0, (t + b) / 2.0]
    }

    pub fn contains(&self, point: [f32; 2]) -> bool {
        let local = geometry::rotate(point, self.centre(), -self.rotation);
        let [l, t, r, b] = self.bounds;
        local[0] >= l && local[0] <= r && local[1] >= t && local[1] <= b
    }

    pub fn point(&self, handle: Handle) -> [f32; 2] {
        let [l, t, r, b] = self.bounds;
        let local = match handle {
            Handle::Nw => [l, t],
            Handle::N => [(l + r) / 2.0, t],
            Handle::Ne => [r, t],
            Handle::E => [r, (t + b) / 2.0],
            Handle::Se => [r, b],
            Handle::S => [(l + r) / 2.0, b],
            Handle::Sw => [l, b],
            Handle::W => [l, (t + b) / 2.0],
            Handle::Rotate => [(l + r) / 2.0, t - 26.0],
        };
        geometry::rotate(local, self.centre(), self.rotation)
    }
}

/// The handles to draw and hit-test for the current selection: the single element's own box,
/// rotated with it, when exactly one ordinary shape is selected; otherwise the axis-aligned
/// box around every selected element, which never rotates. None for an empty, locked,
/// connector-only or path-only selection (those get no box handles).
pub fn handles_for(document: &Document, selected: &[String]) -> Option<HandleSet> {
    let elements: Vec<&Element> = document
        .elements
        .iter()
        .filter(|e| selected.contains(&e.id) && !e.locked && !e.hidden)
        .collect();
    if elements.is_empty() || elements.iter().any(|e| geometry::is_connector(e)) {
        return None;
    }
    if let [only] = elements[..] {
        let bound = only
            .bindings
            .as_ref()
            .is_some_and(|b| b.start_id.is_some() || b.end_id.is_some());
        if bound {
            return None;
        }
        return Some(HandleSet {
            bounds: [only.x, only.y, only.x + only.w, only.y + only.h],
            rotation: only.rotation,
        });
    }
    let index = Index::new(document);
    let bounds = elements
        .iter()
        .map(|e| geometry::bounds(&index, e))
        .reduce(geometry::union)?;
    Some(HandleSet {
        bounds,
        rotation: 0.0,
    })
}

/// Every element id reachable from ids by following parent (a frame's children, marks
/// drawn over an image or code card) as well as spatially contained children (such as
/// standalone text or items inside a box or unparented frame).
pub fn with_descendants(document: &Document, ids: &[String]) -> Vec<String> {
    let mut all = crate::objects::descendants(document, ids);
    if !ids.is_empty() {
        let tree = crate::canvas_api::containment::ContainmentTree::build(document);
        let mut seen: std::collections::HashSet<String> = all.iter().cloned().collect();
        for id in ids {
            for child in tree.all_descendants(id) {
                if seen.insert(child.clone()) {
                    all.push(child);
                }
            }
        }
    }
    all
}

/// Every element sharing group.
pub fn group_members(document: &Document, group: &str) -> Vec<String> {
    document
        .elements
        .iter()
        .filter(|e| e.group.as_deref() == Some(group))
        .map(|e| e.id.clone())
        .collect()
}

/// Places an element at a new box, rescaling its points (or path, flattened to points) from
/// `original` rather than from its own (possibly already-modified) current state. Used by a
/// resize drag, which recomputes every frame from the gesture's starting snapshot.
pub fn place_scaled(e: &mut Element, original: &Element, x: f32, y: f32, w: f32, h: f32) {
    e.x = x;
    e.y = y;
    e.w = w.max(1.0);
    e.h = h.max(1.0);
    if matches!(e.kind.as_str(), "freehand" | "line" | "arrow") {
        let sx = if original.w.abs() > f32::EPSILON {
            e.w / original.w
        } else {
            1.0
        };
        let sy = if original.h.abs() > f32::EPSILON {
            e.h / original.h
        } else {
            1.0
        };
        if let Some(stroke) = original
            .d
            .as_deref()
            .map(geometry::svg_path)
            .filter(|strokes| strokes.len() == 1)
            .and_then(|mut strokes| strokes.pop())
        {
            e.d = None;
            e.points = stroke.iter().map(|p| [p[0] * sx, p[1] * sy]).collect();
            (e.pressure, e.time_ms, e.tilt) = (Vec::new(), Vec::new(), Vec::new());
        } else if let Some(scaled) = original.d.as_deref().and_then(|d| {
            geometry::transform_svg_path(
                d,
                kurbo::Affine::new([f64::from(sx), 0.0, 0.0, f64::from(sy), 0.0, 0.0]),
            )
        }) {
            // A compound path (a boolean result's rings) cannot flatten to one point list:
            // scale its path data whole and keep every ring.
            e.d = Some(scaled);
            e.points.clear();
            (e.pressure, e.time_ms, e.tilt) = (Vec::new(), Vec::new(), Vec::new());
        } else {
            e.points = original
                .points
                .iter()
                .map(|p| [p[0] * sx, p[1] * sy])
                .collect();
        }
    }
}

impl AppState {
    pub fn select_all(&mut self) {
        let scenes_on = self.scenes_layer;
        self.selected = self
            .store
            .document
            .elements
            .iter()
            .filter(|e| !e.hidden && !e.locked && super::scene_edit::can_pick_with(scenes_on, e))
            .map(|e| e.id.clone())
            .collect();
        self.tool = super::command::Tool::Select;
    }

    /// Tab (Shift+Tab backward) moves the selection to the next element in document order.
    pub fn cycle_selection(&mut self, backward: bool) {
        let scenes_on = self.scenes_layer;
        let ids: Vec<&str> = self
            .store
            .document
            .elements
            .iter()
            .filter(|e| !e.hidden && !e.locked && super::scene_edit::can_pick_with(scenes_on, e))
            .map(|e| e.id.as_str())
            .collect();
        if ids.is_empty() {
            self.selected.clear();
            return;
        }
        let at = self
            .selected
            .first()
            .and_then(|id| ids.iter().position(|x| *x == id));
        let next = match (at, backward) {
            (Some(i), false) => (i + 1) % ids.len(),
            (Some(i), true) => (i + ids.len() - 1) % ids.len(),
            (None, false) => 0,
            (None, true) => ids.len() - 1,
        };
        self.selected = vec![ids[next].to_owned()];
        self.drop_claimed_selection();
    }

    /// Each selected element's id and world bounds, for alignment, distribution and flipping.
    fn selected_bounds(&self) -> Vec<(String, [f32; 4])> {
        let index = Index::new(&self.store.document);
        self.store
            .document
            .elements
            .iter()
            .filter(|e| self.selected.contains(&e.id) && !e.locked)
            .map(|e| (e.id.clone(), geometry::bounds(&index, e)))
            .collect()
    }

    pub fn group_selected(&mut self) {
        let group = format!("grp_{}", Uuid::new_v4().simple());
        let mut next = self.store.document.clone();
        for e in next
            .elements
            .iter_mut()
            .filter(|e| self.selected.contains(&e.id) && !e.locked)
        {
            e.group = Some(group.clone());
        }
        self.commit(next);
    }

    pub fn ungroup_selected(&mut self) {
        let groups: HashSet<String> = self
            .store
            .document
            .elements
            .iter()
            .filter(|e| self.selected.contains(&e.id))
            .filter_map(|e| e.group.clone())
            .collect();
        if groups.is_empty() {
            return;
        }
        let mut next = self.store.document.clone();
        for e in &mut next.elements {
            if e.group.as_ref().is_some_and(|g| groups.contains(g)) {
                e.group = None;
            }
        }
        self.commit(next);
    }

    pub fn set_locked(&mut self, locked: bool) {
        let mut next = self.store.document.clone();
        for e in next
            .elements
            .iter_mut()
            .filter(|e| self.selected.contains(&e.id))
        {
            e.locked = locked;
        }
        self.commit(next);
        if locked {
            self.selected.clear();
        }
    }

    pub fn set_hidden(&mut self, hidden: bool) {
        let mut next = self.store.document.clone();
        for e in next
            .elements
            .iter_mut()
            .filter(|e| self.selected.contains(&e.id))
        {
            e.hidden = hidden;
        }
        self.commit(next);
    }

    /// Locks or hides a single element by id, regardless of the current selection: the layer
    /// list's row toggles act on their own row, not on whatever else is selected.
    pub fn toggle_lock(&mut self, id: &str) {
        let mut next = self.store.document.clone();
        if let Some(e) = next.elements.iter_mut().find(|e| e.id == id) {
            e.locked = !e.locked;
        }
        self.commit(next);
    }

    pub fn toggle_hide(&mut self, id: &str) {
        let mut next = self.store.document.clone();
        if let Some(e) = next.elements.iter_mut().find(|e| e.id == id) {
            e.hidden = !e.hidden;
        }
        self.commit(next);
    }

    pub fn reorder_selected(&mut self, order: Order) {
        let sel: HashSet<String> = self.selected.iter().cloned().collect();
        let mut next = self.store.document.clone();
        let n = next.elements.len();
        match order {
            Order::ToFront | Order::ToBack => {
                let (mut rest, mut picked) = (Vec::with_capacity(n), Vec::new());
                for e in next.elements.drain(..) {
                    if sel.contains(&e.id) {
                        picked.push(e);
                    } else {
                        rest.push(e);
                    }
                }
                next.elements = if order == Order::ToFront {
                    rest.into_iter().chain(picked).collect()
                } else {
                    picked.into_iter().chain(rest).collect()
                };
            }
            Order::Forward => {
                crate::objects::raise(&mut next.elements, &sel, true, 0);
            }
            Order::Backward => {
                crate::objects::raise(&mut next.elements, &sel, false, 0);
            }
        }
        self.commit(next);
    }

    pub fn align_selected(&mut self, align: super::command::Align2) {
        use super::command::Align2;
        let bounds = self.selected_bounds();
        let Some(whole) = bounds.iter().map(|(_, b)| *b).reduce(geometry::union) else {
            return;
        };
        let edge = match align {
            Align2::Left => crate::objects::Edge::Left,
            Align2::Right => crate::objects::Edge::Right,
            Align2::CenterH => crate::objects::Edge::HorizontalCentre,
            Align2::Top => crate::objects::Edge::Top,
            Align2::Bottom => crate::objects::Edge::Bottom,
            Align2::CenterV => crate::objects::Edge::VerticalCentre,
        };
        let mut next = self.store.document.clone();
        for (id, b) in &bounds {
            let [dx, dy] = crate::objects::align_offset(whole, *b, edge);
            if let Some(e) = next.elements.iter_mut().find(|e| &e.id == id) {
                e.x += dx;
                e.y += dy;
            }
        }
        if let Err(error) =
            crate::architecture::carry_moved_lanes(&self.store.document, &mut next, &self.selected)
        {
            self.error = Some(error);
            return;
        }
        carry_contained_children(&self.store.document, &mut next, &self.selected);
        self.commit(next);
    }

    pub fn distribute_selected(&mut self, horizontal: bool) {
        let bounds = self.selected_bounds();
        if bounds.len() < 3 {
            return;
        }
        let mut next = self.store.document.clone();
        for (id, delta) in crate::objects::distribute_offsets(&bounds, horizontal) {
            if let Some(e) = next.elements.iter_mut().find(|e| e.id == id) {
                if horizontal {
                    e.x += delta;
                } else {
                    e.y += delta;
                }
            }
        }
        if let Err(error) =
            crate::architecture::carry_moved_lanes(&self.store.document, &mut next, &self.selected)
        {
            self.error = Some(error);
            return;
        }
        carry_contained_children(&self.store.document, &mut next, &self.selected);
        self.commit(next);
    }

    /// Resizes every selected element after the first to the first's width, height, or both.
    pub fn match_size_selected(&mut self, width: bool, height: bool) {
        if self.selected.len() < 2 {
            return;
        }
        let Some(reference) = self
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == self.selected[0])
        else {
            return;
        };
        let (rw, rh) = (reference.w, reference.h);
        let mut next = self.store.document.clone();
        for e in next
            .elements
            .iter_mut()
            .filter(|e| self.selected[1..].contains(&e.id) && !e.locked)
        {
            let w = if width { rw } else { e.w };
            let h = if height { rh } else { e.h };
            crate::objects::resize(e, w, h);
        }
        self.commit(next);
    }

    pub fn selected_any(&self, predicate: impl Fn(&Element) -> bool) -> bool {
        self.store
            .document
            .elements
            .iter()
            .any(|e| self.selected.contains(&e.id) && predicate(e))
    }

    pub fn unlocked_selected_count(&self) -> usize {
        self.store
            .document
            .elements
            .iter()
            .filter(|e| self.selected.contains(&e.id) && !e.locked)
            .count()
    }

    /// Whether grouping would put at least two unlocked selected elements into a new shared group.
    pub fn can_group(&self) -> bool {
        let unlocked: Vec<&Element> = self
            .store
            .document
            .elements
            .iter()
            .filter(|e| self.selected.contains(&e.id) && !e.locked)
            .collect();
        if unlocked.len() < 2 {
            return false;
        }
        let first_group = unlocked[0].group.as_deref();
        first_group.is_none() || unlocked.iter().any(|e| e.group.as_deref() != first_group)
    }

    /// Whether moving the selection forward or backward changes painted element order.
    pub fn can_reorder(&self, forward: bool) -> bool {
        let mut has_unlocked = false;
        let mut first_sel = None;
        let mut last_sel = None;
        let mut first_unsel = None;
        let mut last_unsel = None;
        let mut pos = 0_usize;
        for e in &self.store.document.elements {
            if e.kind == "scene" {
                continue;
            }
            if self.selected.contains(&e.id) {
                if !e.locked {
                    has_unlocked = true;
                }
                first_sel.get_or_insert(pos);
                last_sel = Some(pos);
            } else {
                first_unsel.get_or_insert(pos);
                last_unsel = Some(pos);
            }
            pos += 1;
        }
        if !has_unlocked {
            return false;
        }
        if forward {
            matches!((first_sel, last_unsel), (Some(s), Some(u)) if s < u)
        } else {
            matches!((last_sel, first_unsel), (Some(s), Some(u)) if s > u)
        }
    }

    /// Whether matching width, height, or both would resize at least one unlocked selected
    /// element after `selected[0]`.
    pub fn can_match_size(&self, width: bool, height: bool) -> bool {
        let Some(first_id) = self.selected.first().filter(|_| self.selected.len() >= 2) else {
            return false;
        };
        let Some(reference) = self
            .store
            .document
            .elements
            .iter()
            .find(|e| &e.id == first_id)
        else {
            return false;
        };
        let (rw, rh) = (reference.w, reference.h);
        self.store.document.elements.iter().any(|e| {
            self.selected[1..].contains(&e.id)
                && !e.locked
                && !is_fully_bound_connector(e)
                && ((width && (e.w - rw).abs() > 1e-3) || (height && (e.h - rh).abs() > 1e-3))
        })
    }

    fn flip_axis(&self, horizontal: bool) -> Option<f32> {
        let (mut left, mut top, mut right, mut bottom) = (
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        );
        for e in self
            .store
            .document
            .elements
            .iter()
            .filter(|e| self.selected.contains(&e.id) && !e.locked)
        {
            left = left.min(e.x);
            top = top.min(e.y);
            right = right.max(e.x + e.w);
            bottom = bottom.max(e.y + e.h);
        }
        left.is_finite().then(|| {
            if horizontal {
                (left + right) / 2.0
            } else {
                (top + bottom) / 2.0
            }
        })
    }

    /// Whether flipping horizontally or vertically would change at least one unlocked selected
    /// element.
    pub fn can_flip(&self, horizontal: bool) -> bool {
        let Some(axis) = self.flip_axis(horizontal) else {
            return false;
        };
        self.store
            .document
            .elements
            .iter()
            .filter(|e| self.selected.contains(&e.id) && !e.locked)
            .any(|e| element_changes_on_flip(e, horizontal, axis))
    }

    pub fn flip_selected(&mut self, horizontal: bool) {
        let Some(axis) = self.flip_axis(horizontal) else {
            return;
        };
        let ids = self.selected.clone();
        let mut next = self.store.document.clone();
        for e in next
            .elements
            .iter_mut()
            .filter(|e| ids.contains(&e.id) && !e.locked)
        {
            crate::objects::flip_element(e, horizontal, axis);
        }
        self.commit(next);
    }

    pub fn nudge_selected(&mut self, dx: f32, dy: f32) {
        let ids = with_descendants(&self.store.document, &self.selected);
        let mut next = self.store.document.clone();
        for e in next
            .elements
            .iter_mut()
            .filter(|e| ids.contains(&e.id) && !e.locked)
        {
            e.x += dx;
            e.y += dy;
        }
        crate::architecture::adopt(&mut next, &ids);
        self.commit(next);
    }
}

fn is_fully_bound_connector(e: &Element) -> bool {
    geometry::is_connector(e)
        && e.bindings
            .as_ref()
            .is_some_and(|b| b.start_id.is_some() && b.end_id.is_some())
}

fn element_changes_on_flip(e: &Element, horizontal: bool, axis: f32) -> bool {
    if is_fully_bound_connector(e) && e.points.len() <= 2 {
        return false;
    }
    let center = if horizontal {
        e.x + e.w * 0.5
    } else {
        e.y + e.h * 0.5
    };
    if (center - axis).abs() > 1e-3 {
        return true;
    }
    if !crate::source_element::is_source(&e.kind) && e.kind != "scene" {
        let rem = e.rotation.rem_euclid(180.0);
        if rem > 1e-3 && (180.0 - rem) > 1e-3 {
            return true;
        }
    }
    let points_change = if horizontal {
        e.points.iter().any(|p| (2.0 * p[0] - e.w).abs() > 1e-3)
    } else {
        e.points.iter().any(|p| (2.0 * p[1] - e.h).abs() > 1e-3)
    };
    if points_change {
        return true;
    }
    if let Some(d) = e.d.as_deref() {
        let affine = if horizontal {
            kurbo::Affine::new([-1.0, 0.0, 0.0, 1.0, f64::from(e.w), 0.0])
        } else {
            kurbo::Affine::new([1.0, 0.0, 0.0, -1.0, 0.0, f64::from(e.h)])
        };
        if geometry::transform_svg_path(d, affine).as_deref() != Some(d) {
            return true;
        }
    }
    let axis_idx = usize::from(!horizontal);
    e.tilt.iter().any(|t| t[axis_idx].abs() > 1e-3)
}

/// Carries spatially contained, unselected children when their enclosing element is
/// aligned or distributed. Elements already moved by `carry_moved_lanes` (whose stored
/// position in `after` already differs from `before`) are left untouched so nothing
/// is ever shifted twice.
fn carry_contained_children(before: &Document, after: &mut Document, selected: &[String]) {
    let tree = crate::canvas_api::containment::ContainmentTree::build(before);
    let selected_set: HashSet<&str> = selected.iter().map(String::as_str).collect();
    let mut carried: HashSet<String> = HashSet::new();
    for id in selected {
        let Some(old) = before.elements.iter().find(|e| &e.id == id) else {
            continue;
        };
        let Some(new) = after.elements.iter().find(|e| &e.id == id) else {
            continue;
        };
        let delta = [new.x - old.x, new.y - old.y];
        if delta == [0.0, 0.0] {
            continue;
        }
        for child_id in tree.all_descendants(id) {
            if selected_set.contains(child_id.as_str()) || !carried.insert(child_id.clone()) {
                continue;
            }
            let Some(before_child) = before.elements.iter().find(|e| e.id == child_id) else {
                continue;
            };
            let Some(after_child) = after.elements.iter_mut().find(|e| e.id == child_id) else {
                continue;
            };
            if !after_child.locked
                && (after_child.x, after_child.y) == (before_child.x, before_child.y)
            {
                after_child.x += delta[0];
                after_child.y += delta[1];
            }
        }
    }
}

#[cfg(test)]
mod containment_move_tests {
    use super::*;
    use crate::scene::{Align, Document, Element, Store};

    fn state_with(elements: Vec<Element>) -> AppState {
        let mut s = crate::app::tests::state();
        s.store = Store::new(Document {
            elements,
            ..Document::default()
        })
        .unwrap();
        s
    }

    #[test]
    fn with_descendants_carries_contained_text_when_box_selected_but_not_box_when_text_selected() {
        let mut box_el = Element::new("rect", 200.0, 200.0);
        box_el.id = "box1".into();
        let mut txt = Element::new("text", 200.0, 200.0);
        txt.id = "txt1".into();
        txt.w = 60.0;
        txt.h = 28.0;
        txt.x = 170.0;
        txt.y = 186.0;
        txt.style.align = Some(Align::Center);
        txt.label = Some("asdas".into());
        let doc = Document {
            elements: vec![box_el, txt],
            ..Document::default()
        };

        let carried = with_descendants(&doc, &["box1".into()]);
        assert!(carried.contains(&"box1".to_owned()));
        assert!(carried.contains(&"txt1".to_owned()));

        let text_only = with_descendants(&doc, &["txt1".into()]);
        assert_eq!(text_only, vec!["txt1".to_owned()]);
    }

    #[test]
    fn nudge_and_align_carry_contained_text_with_their_boxes() {
        let mut b1 = Element::new("rect", 0.0, 0.0);
        b1.id = "b1".into();
        b1.x = 100.0;
        b1.y = 100.0;
        b1.w = 140.0;
        b1.h = 60.0;
        let mut t1 = Element::new("text", 0.0, 0.0);
        t1.id = "t1".into();
        t1.x = 140.0;
        t1.y = 118.0;
        t1.w = 60.0;
        t1.h = 24.0;
        t1.label = Some("asdas".into());

        let mut b2 = Element::new("rect", 0.0, 0.0);
        b2.id = "b2".into();
        b2.x = 300.0;
        b2.y = 220.0;
        b2.w = 140.0;
        b2.h = 60.0;
        let mut t2 = Element::new("text", 0.0, 0.0);
        t2.id = "t2".into();
        t2.x = 340.0;
        t2.y = 238.0;
        t2.w = 60.0;
        t2.h = 24.0;
        t2.label = Some("sdasd".into());

        let mut s = state_with(vec![b1, t1, b2, t2]);
        s.selected = vec!["b1".into()];
        s.nudge_selected(40.0, -25.0);
        let get = |s: &AppState, id: &str| {
            s.store
                .document
                .elements
                .iter()
                .find(|e| e.id == id)
                .unwrap()
                .clone()
        };
        assert_eq!((get(&s, "b1").x, get(&s, "b1").y), (140.0, 75.0));
        assert_eq!((get(&s, "t1").x, get(&s, "t1").y), (180.0, 93.0));

        // Align b1 and b2 by top edge: both t1 and t2 move with their boxes.
        s.selected = vec!["b1".into(), "b2".into()];
        s.align_selected(crate::app::command::Align2::Top);
        assert_eq!(get(&s, "b2").y, 75.0);
        assert_eq!(get(&s, "t2").y, 93.0);
    }
}
