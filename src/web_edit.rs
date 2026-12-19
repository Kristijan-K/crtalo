//! Browser editing operations (milestone D), pure and shared with the viewer shell.
//!
//! The wasm shell owns gestures and rendering; everything that mutates a `Document`
//! here is a small total function the native tests cover: hit-testing at the live
//! camera, move/resize, shape/text/arrow/pen creation, delete, and per-user
//! undo/redo as `WebSyncDelta`s (the same shape the live protocol submits, so an
//! undo is just another op). Nothing here knows about sockets or Rune.

use crate::scene::{Bindings, Document, Element, Viewport};
use crate::web_protocol::WebSyncDelta;
use std::collections::HashSet;

/// The pointer tool the bottom toolbar selects. Pan is always available with a
/// second finger or the wheel regardless of tool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Select,
    Pan,
    Rect,
    Ellipse,
    Arrow,
    Text,
    Pen,
}

impl Tool {
    pub const ALL: [Tool; 7] = [
        Tool::Select,
        Tool::Pan,
        Tool::Rect,
        Tool::Ellipse,
        Tool::Arrow,
        Tool::Text,
        Tool::Pen,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Tool::Select => "Select",
            Tool::Pan => "Pan",
            Tool::Rect => "Rect",
            Tool::Ellipse => "Oval",
            Tool::Arrow => "Arrow",
            Tool::Text => "Text",
            Tool::Pen => "Pen",
        }
    }
}

pub fn fresh_id(prefix: &str) -> String {
    format!("{prefix}-{}", uuid::Uuid::new_v4().simple())
}

pub fn screen_to_world(viewport: &Viewport, point: [f32; 2]) -> [f32; 2] {
    let zoom = viewport.zoom.max(1e-9);
    [
        (point[0] - viewport.pan_x) / zoom,
        (point[1] - viewport.pan_y) / zoom,
    ]
}

/// The topmost element id under a window point at the live camera. `geometry::hit`
/// reads the slack from the document's stored viewport, so the lookup runs on a
/// copy carrying the live one (a tap, not a frame, pays the clone).
pub fn hit_at(document: &Document, viewport: &Viewport, screen: [f32; 2]) -> Option<String> {
    let world = screen_to_world(viewport, screen);
    let mut stamped = document.clone();
    stamped.viewport = viewport.clone();
    crate::geometry::hit_where(&stamped, world[0], world[1], |_| true)
}

/// The element a connector can attach to near a window point (connectors only:
/// not paths, text or scenes — the geometry helper's own rule).
pub fn bindable_at(document: &Document, viewport: &Viewport, screen: [f32; 2]) -> Option<String> {
    let world = screen_to_world(viewport, screen);
    let radius = 12.0 / viewport.zoom.max(1e-9);
    crate::geometry::bindable_near(document, world[0], world[1], radius)
}

/// World bounds of one element at the live document state.
pub fn element_bounds(document: &Document, id: &str) -> Option<[f32; 4]> {
    let index = crate::geometry::Index::new(document);
    let element = document.elements.iter().find(|e| e.id == id)?;
    Some(crate::geometry::bounds(&index, element))
}

/// Whether a world point is on an element's bottom-right resize handle (the
/// editor's corner handle, sized in screen points).
pub fn is_resize_handle(bounds: [f32; 4], zoom: f32, world: [f32; 2]) -> bool {
    let reach = 12.0 / zoom.max(1e-9);
    (world[0] - bounds[2]).abs() <= reach && (world[1] - bounds[3]).abs() <= reach
}

/// The ids a move of `id` carries with it: its group (if any) moves together.
pub fn move_set(document: &Document, id: &str) -> Vec<String> {
    let Some(element) = document.elements.iter().find(|e| e.id == id) else {
        return Vec::new();
    };
    match &element.group {
        Some(group) => document
            .elements
            .iter()
            .filter(|e| e.group.as_deref() == Some(group.as_str()))
            .map(|e| e.id.clone())
            .collect(),
        None => vec![id.to_string()],
    }
}

/// Translates every element in `ids` by a world delta. Returns false when none matched.
pub fn translate(document: &mut Document, ids: &[String], delta: [f32; 2]) -> bool {
    let wanted: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let mut moved = false;
    for e in &mut document.elements {
        if wanted.contains(e.id.as_str()) {
            e.x += delta[0];
            e.y += delta[1];
            moved = true;
        }
    }
    moved
}

/// Sets an element's size from a resize drag: `origin` is its stored box when the
/// drag began, `current` the world point now. Sizes floor at a visible minimum.
pub fn resize_to(document: &mut Document, id: &str, origin: [f32; 4], current: [f32; 2]) -> bool {
    let Some(e) = document.elements.iter_mut().find(|e| e.id == id) else {
        return false;
    };
    e.w = (origin[2] + (current[0] - origin[0])).max(8.0);
    e.h = (origin[3] + (current[1] - origin[1])).max(8.0);
    true
}

/// The full affected set for a drag preview: the moved elements, their group
/// mates, children, pins on them, and connectors bound to any of them. The tile
/// layer excludes this set while the active layer draws it.
pub fn affected_ids(document: &Document, roots: &[String]) -> HashSet<String> {
    let mut affected: HashSet<String> = roots.iter().cloned().collect();
    for e in &document.elements {
        if let Some(group) = &e.group
            && roots.iter().any(|id| {
                document
                    .elements
                    .iter()
                    .find(|r| &r.id == id)
                    .is_some_and(|r| r.group.as_deref() == Some(group.as_str()))
            })
        {
            affected.insert(e.id.clone());
        }
        if let Some(parent) = &e.parent
            && affected.contains(parent)
        {
            affected.insert(e.id.clone());
        }
        if e.pin
            && let Some(bindings) = &e.bindings
            && let Some(start) = &bindings.start_id
            && affected.contains(start)
        {
            affected.insert(e.id.clone());
        }
        if let Some(bindings) = &e.bindings
            && [bindings.start_id.as_deref(), bindings.end_id.as_deref()]
                .into_iter()
                .flatten()
                .any(|target| affected.contains(target))
        {
            affected.insert(e.id.clone());
        }
    }
    affected
}

fn styled(kind: &str, x: f32, y: f32) -> Element {
    let mut e = Element::new(kind, x, y);
    e.id = fresh_id(kind);
    e
}

/// A rectangle or ellipse dragged from `from` to `to` (world), with a readable
/// default style. The stored box is normalized; `Element::new` centres, so the
/// caller reads x/y as the stored top-left after this adjustment.
pub fn new_shape(kind: &str, from: [f32; 2], to: [f32; 2]) -> Element {
    let (x, y) = (from[0].min(to[0]), from[1].min(to[1]));
    let w = (from[0] - to[0]).abs().max(8.0);
    let h = (from[1] - to[1]).abs().max(8.0);
    let mut e = styled(kind, x + w / 2.0, y + h / 2.0);
    e.x = x;
    e.y = y;
    e.w = w;
    e.h = h;
    e.style.fill = "#dbeafe".to_string();
    e.style.stroke = "#2563eb".to_string();
    e.style.stroke_width = 2.0;
    e.style.corner_radius = 8.0;
    e
}

/// A text element at a world point with its label (the text sheet's contents).
pub fn new_text(at: [f32; 2], label: &str) -> Element {
    let mut e = styled("text", at[0], at[1]);
    e.x = at[0];
    e.y = at[1];
    e.w = 240.0;
    e.h = 36.0;
    e.label = Some(label.to_string());
    e
}

/// A bound arrow from one element's centre-ish edge point to another's. The
/// renderer resolves bound endpoints from the targets' bounds, so the stored
/// points only need to span the gap; moving either target later keeps the ends
/// attached, exactly like a natively drawn bound arrow.
pub fn new_arrow(
    document: &Document,
    from_id: &str,
    to_id: &str,
    from: [f32; 2],
    to: [f32; 2],
) -> Option<Element> {
    if from_id == to_id
        || !document.elements.iter().any(|e| e.id == from_id)
        || !document.elements.iter().any(|e| e.id == to_id)
    {
        return None;
    }
    let mut e = styled("arrow", from[0], from[1]);
    e.x = from[0];
    e.y = from[1];
    e.w = to[0] - from[0];
    e.h = to[1] - from[1];
    e.points = vec![[0.0, 0.0], [e.w, e.h]];
    e.bindings = Some(Bindings {
        start_id: Some(from_id.to_string()),
        end_id: Some(to_id.to_string()),
        ..Default::default()
    });
    e.style.stroke = "#112233".to_string();
    e.style.fill = "transparent".to_string();
    e.style.stroke_width = 2.0;
    Some(e)
}

/// A freehand stroke through world `points` (first point is the element origin).
pub fn new_freehand(world: &[[f32; 2]]) -> Element {
    let origin = world.first().copied().unwrap_or([0.0, 0.0]);
    let mut e = styled("freehand", origin[0], origin[1]);
    e.x = origin[0];
    e.y = origin[1];
    e.points = world
        .iter()
        .map(|p| [p[0] - origin[0], p[1] - origin[1]])
        .collect();
    if let Some(max) = e.points.iter().fold(None::<[f32; 2]>, |acc, p| {
        Some(match acc {
            Some(a) => [a[0].max(p[0]), a[1].max(p[1])],
            None => *p,
        })
    }) {
        e.w = max[0].max(1.0);
        e.h = max[1].max(1.0);
    }
    e.style.stroke = "#1d4ed8".to_string();
    e.style.fill = "transparent".to_string();
    e.style.stroke_width = 2.5;
    e
}

/// Removes the given elements; returns the ids actually removed.
pub fn delete_elements(document: &mut Document, ids: &[String]) -> Vec<String> {
    let wanted: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let removed: Vec<String> = document
        .elements
        .iter()
        .filter(|e| wanted.contains(e.id.as_str()))
        .map(|e| e.id.clone())
        .collect();
    document
        .elements
        .retain(|e| !wanted.contains(e.id.as_str()));
    removed
}

/// Per-user undo/redo as deltas (the browser mirror of `collab::CollabHistory`):
/// each entry touches only what this user changed, so undo never reverts a peer.
#[derive(Clone, Debug, Default)]
pub struct EditHistory {
    undo: Vec<(WebSyncDelta, WebSyncDelta)>,
    redo: Vec<(WebSyncDelta, WebSyncDelta)>,
}

impl EditHistory {
    const MAX_ENTRIES: usize = 100;

    pub fn record(&mut self, before: &Document, after: &Document) {
        let forward = WebSyncDelta::between(before, after);
        if forward.is_empty() {
            return;
        }
        let inverse = WebSyncDelta::between(after, before);
        self.undo.push((inverse, forward));
        if self.undo.len() > Self::MAX_ENTRIES {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    pub fn pop_undo(&mut self) -> Option<WebSyncDelta> {
        let (inverse, forward) = self.undo.pop()?;
        self.redo.push((inverse.clone(), forward));
        Some(inverse)
    }

    pub fn pop_redo(&mut self) -> Option<WebSyncDelta> {
        let (inverse, forward) = self.redo.pop()?;
        self.undo.push((inverse, forward.clone()));
        Some(forward)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(id: &str, x: f32, y: f32) -> Element {
        let mut e = Element::new("rect", x, y);
        e.id = id.into();
        e.x = x;
        e.y = y;
        e.w = 100.0;
        e.h = 60.0;
        e.label = Some(id.to_string());
        e
    }

    fn doc(elements: Vec<Element>) -> Document {
        Document {
            elements,
            ..Default::default()
        }
    }

    #[test]
    fn hit_uses_the_live_camera() {
        let d = doc(vec![rect("a", 100.0, 100.0), rect("b", 300.0, 100.0)]);
        let viewport = Viewport {
            pan_x: -100.0,
            pan_y: -100.0,
            zoom: 2.0,
        };
        // World (150, 130) is screen (200, 160) at this camera.
        assert_eq!(hit_at(&d, &viewport, [200.0, 160.0]).as_deref(), Some("a"));
        assert_eq!(hit_at(&d, &viewport, [700.0, 160.0]).as_deref(), Some("b"));
        assert_eq!(hit_at(&d, &viewport, [10.0, 10.0]), None);
    }

    #[test]
    fn move_resize_and_delete_mutate_only_their_targets() {
        let mut d = doc(vec![rect("a", 0.0, 0.0), rect("b", 200.0, 0.0)]);
        assert!(translate(&mut d, &["a".to_string()], [15.0, -5.0]));
        assert_eq!([d.elements[0].x, d.elements[0].y], [15.0, -5.0]);
        assert_eq!([d.elements[1].x, d.elements[1].y], [200.0, 0.0]);

        assert!(resize_to(
            &mut d,
            "a",
            [15.0, -5.0, 100.0, 60.0],
            [215.0, 95.0]
        ));
        assert_eq!([d.elements[0].w, d.elements[0].h], [300.0, 160.0]);
        // The size floors instead of inverting.
        assert!(resize_to(
            &mut d,
            "a",
            [15.0, -5.0, 100.0, 60.0],
            [-500.0, -500.0]
        ));
        assert_eq!([d.elements[0].w, d.elements[0].h], [8.0, 8.0]);

        let removed = delete_elements(&mut d, &["b".to_string(), "missing".to_string()]);
        assert_eq!(removed.len(), 1);
        assert_eq!(d.elements.len(), 1);
    }

    #[test]
    fn group_move_carries_its_members() {
        let mut a = rect("a", 0.0, 0.0);
        a.group = Some("g1".to_string());
        let mut b = rect("b", 150.0, 0.0);
        b.group = Some("g1".to_string());
        let c = rect("c", 400.0, 0.0);
        let mut d = doc(vec![a, b, c]);
        let moved = move_set(&d, "a");
        assert_eq!(moved.len(), 2);
        translate(&mut d, &moved, [10.0, 20.0]);
        let xs: Vec<f32> = d.elements.iter().map(|e| e.x).collect();
        assert_eq!(xs, vec![10.0, 160.0, 400.0]);
    }

    #[test]
    fn created_shapes_have_the_expected_boxes() {
        let s = new_shape("rect", [100.0, 80.0], [40.0, 20.0]);
        assert_eq!([s.x, s.y, s.w, s.h], [40.0, 20.0, 60.0, 60.0]);
        let t = new_text([10.0, 20.0], "Hello");
        assert_eq!(t.kind, "text");
        assert_eq!(t.label.as_deref(), Some("Hello"));
        let pen = new_freehand(&[[10.0, 10.0], [30.0, 5.0], [50.0, 25.0]]);
        assert_eq!(pen.points, vec![[0.0, 0.0], [20.0, -5.0], [40.0, 15.0]]);
        assert_eq!([pen.x, pen.y], [10.0, 10.0]);
    }

    #[test]
    fn bound_arrow_attaches_to_both_targets() {
        let d = doc(vec![rect("a", 0.0, 0.0), rect("b", 300.0, 0.0)]);
        let arrow = new_arrow(&d, "a", "b", [100.0, 30.0], [300.0, 30.0]).expect("arrow");
        assert_eq!(
            arrow.bindings.as_ref().unwrap().start_id.as_deref(),
            Some("a")
        );
        let mut with_arrow = d.clone();
        with_arrow.elements.push(arrow.clone());
        let index = crate::geometry::Index::new(&with_arrow);
        let strokes = crate::geometry::draw_paths(&index, &arrow);
        let first = strokes
            .first()
            .and_then(|s| s.first())
            .copied()
            .expect("stroke");
        let last = strokes
            .first()
            .and_then(|s| s.last())
            .copied()
            .expect("stroke end");
        // Start leaves A's right edge region, end lands on B's left edge region.
        assert!(first[0] >= 90.0 && first[0] <= 110.0, "start {first:?}");
        assert!(last[0] >= 290.0 && last[0] <= 330.0, "end {last:?}");
        assert!(new_arrow(&d, "a", "a", [0.0, 0.0], [1.0, 1.0]).is_none());
        assert!(new_arrow(&d, "a", "nope", [0.0, 0.0], [1.0, 1.0]).is_none());
    }

    #[test]
    fn affected_set_includes_bound_connectors() {
        let mut d = doc(vec![rect("a", 0.0, 0.0), rect("b", 300.0, 0.0)]);
        let arrow = new_arrow(&d, "a", "b", [100.0, 30.0], [300.0, 30.0]).unwrap();
        let arrow_id = arrow.id.clone();
        d.elements.push(arrow);
        let affected = affected_ids(&d, &["a".to_string()]);
        assert!(affected.contains("a"));
        assert!(affected.contains(&arrow_id));
        assert!(!affected.contains("b"));
    }

    #[test]
    fn created_shape_delta_applies_cleanly() {
        let before = doc(vec![rect("a", 0.0, 0.0)]);
        let mut after = before.clone();
        after
            .elements
            .push(new_shape("rect", [300.0, 200.0], [440.0, 270.0]));
        let delta = crate::web_protocol::WebSyncDelta::between(&before, &after);
        assert_eq!(delta.upserts.len(), 1);
        let applied = delta.apply(&before, true).expect("created shape applies");
        assert_eq!(applied.elements.len(), 2);
        applied.validate().expect("applied validates");
    }

    #[test]
    fn history_records_inverse_deltas() {
        let mut history = EditHistory::default();
        let before = doc(vec![rect("a", 0.0, 0.0)]);
        let mut after = before.clone();
        after.elements[0].x += 40.0;
        history.record(&before, &after);
        assert!(history.can_undo());
        let undo = history.pop_undo().expect("undo delta");
        let restored = undo.apply(&after, true).expect("applies");
        assert_eq!(restored.elements[0].x, 0.0);
    }
}
