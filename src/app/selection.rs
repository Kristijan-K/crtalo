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

/// Every element id reachable from ids by following parent: a frame's children, and the
/// marks drawn over an image or code card.
pub fn with_descendants(document: &Document, ids: &[String]) -> Vec<String> {
    let mut all: Vec<String> = ids.to_vec();
    loop {
        let before = all.len();
        for e in &document.elements {
            if let Some(parent) = &e.parent
                && all.iter().any(|id| id == parent)
                && !all.iter().any(|id| id == &e.id)
            {
                all.push(e.id.clone());
            }
        }
        if all.len() == before {
            return all;
        }
    }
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

/// Rescales an element in place, carrying its points (or path, flattened to points) with it.
/// Shared by a resize drag and the match-size command.
pub fn resize_element(e: &mut Element, new_w: f32, new_h: f32) {
    let (old_w, old_h) = (e.w, e.h);
    e.w = new_w.max(1.0);
    e.h = new_h.max(1.0);
    if matches!(e.kind.as_str(), "freehand" | "line" | "arrow") {
        let sx = if old_w.abs() > f32::EPSILON {
            e.w / old_w
        } else {
            1.0
        };
        let sy = if old_h.abs() > f32::EPSILON {
            e.h / old_h
        } else {
            1.0
        };
        if let Some(stroke) =
            e.d.as_deref()
                .map(geometry::svg_path)
                .filter(|strokes| strokes.len() == 1)
                .and_then(|mut strokes| strokes.pop())
        {
            e.d = None;
            e.points = stroke.iter().map(|p| [p[0] * sx, p[1] * sy]).collect();
            (e.pressure, e.time_ms, e.tilt) = (Vec::new(), Vec::new(), Vec::new());
        } else {
            e.points = e.points.iter().map(|p| [p[0] * sx, p[1] * sy]).collect();
        }
    }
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
        self.selected = self
            .store
            .document
            .elements
            .iter()
            .filter(|e| !e.hidden && !e.locked)
            .map(|e| e.id.clone())
            .collect();
        self.tool = super::command::Tool::Select;
    }

    /// Tab (Shift+Tab backward) moves the selection to the next element in document order.
    pub fn cycle_selection(&mut self, backward: bool) {
        let ids: Vec<&str> = self
            .store
            .document
            .elements
            .iter()
            .filter(|e| !e.hidden && !e.locked)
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
                for i in (0..n.saturating_sub(1)).rev() {
                    if sel.contains(&next.elements[i].id) && !sel.contains(&next.elements[i + 1].id)
                    {
                        next.elements.swap(i, i + 1);
                    }
                }
            }
            Order::Backward => {
                for i in 1..n {
                    if sel.contains(&next.elements[i].id) && !sel.contains(&next.elements[i - 1].id)
                    {
                        next.elements.swap(i, i - 1);
                    }
                }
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
        let mut next = self.store.document.clone();
        for (id, b) in &bounds {
            let (dx, dy) = match align {
                Align2::Left => (whole[0] - b[0], 0.0),
                Align2::Right => (whole[2] - b[2], 0.0),
                Align2::CenterH => ((whole[0] + whole[2] - b[0] - b[2]) / 2.0, 0.0),
                Align2::Top => (0.0, whole[1] - b[1]),
                Align2::Bottom => (0.0, whole[3] - b[3]),
                Align2::CenterV => (0.0, (whole[1] + whole[3] - b[1] - b[3]) / 2.0),
            };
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
        self.commit(next);
    }

    pub fn distribute_selected(&mut self, horizontal: bool) {
        let mut bounds = self.selected_bounds();
        if bounds.len() < 3 {
            return;
        }
        let axis = |b: &[f32; 4]| {
            if horizontal {
                (b[0] + b[2]) / 2.0
            } else {
                (b[1] + b[3]) / 2.0
            }
        };
        bounds.sort_by(|a, b| axis(&a.1).total_cmp(&axis(&b.1)));
        let first = axis(&bounds[0].1);
        let last = axis(&bounds[bounds.len() - 1].1);
        let steps = (bounds.len() - 1) as f32;
        let mut next = self.store.document.clone();
        for (i, (id, b)) in bounds.iter().enumerate() {
            if i == 0 || i == bounds.len() - 1 {
                continue;
            }
            let delta = first + (last - first) * i as f32 / steps - axis(b);
            if let Some(e) = next.elements.iter_mut().find(|e| &e.id == id) {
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
            resize_element(e, w, h);
        }
        self.commit(next);
    }

    pub fn flip_selected(&mut self, horizontal: bool) {
        let ids = self.selected.clone();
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
            .filter(|e| ids.contains(&e.id) && !e.locked)
        {
            left = left.min(e.x);
            top = top.min(e.y);
            right = right.max(e.x + e.w);
            bottom = bottom.max(e.y + e.h);
        }
        if !left.is_finite() {
            return;
        }
        let mut next = self.store.document.clone();
        for e in next
            .elements
            .iter_mut()
            .filter(|e| ids.contains(&e.id) && !e.locked)
        {
            if horizontal {
                let w = e.w;
                e.x = left + right - e.x - w;
                for p in &mut e.points {
                    p[0] = w - p[0];
                }
            } else {
                let h = e.h;
                e.y = top + bottom - e.y - h;
                for p in &mut e.points {
                    p[1] = h - p[1];
                }
            }
            e.rotation = (360.0 - e.rotation) % 360.0;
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
