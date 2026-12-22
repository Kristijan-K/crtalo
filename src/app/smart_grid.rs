//! Smart elbow segment handles, grid pinning and release.
//!
//! A selected smart elbow connector (`Style::smart_grid` on `Route::Elbow`) shows a small
//! drag handle at the midpoint of every interior straight segment. Dragging a handle shifts
//! that segment perpendicular to itself, snapped to the style's `grid_step` (0 means the
//! document's grid), and commits the segment in world coordinates as `pinned_segment` in one
//! undo step. Esc cancels the drag. Double-clicking the pinned handle or segment, or running
//! `Command::UnpinSegment`, clears the pin in one undo step.
//!
//! `pinned_segment` holds the world-space `[start, end]` of the pinned segment. The automatic
//! reroute on commit (owned separately) reads it to keep the segment in place while routing the
//! rest of the connector; this module only owns the handle geometry, the live drag edit and
//! the release paths.
use super::AppState;
use crate::geometry::{self, Point};
use crate::scene::{Document, Element, Route};

/// Screen-point half extents of a segment handle's hit box: across the segment and along it.
pub const HANDLE_SCREEN_HALF_ACROSS: f32 = 11.0;
pub const HANDLE_SCREEN_HALF_ALONG: f32 = 18.0;
/// Screen-point reach around a pinned segment for double-click release.
pub const PIN_SCREEN_REACH: f32 = 10.0;
/// World-unit tolerance for matching a route segment to `Style::pinned_segment`.
const SEGMENT_EPS: f32 = 0.05;
/// World-unit tolerance for treating a route segment as horizontal or vertical.
const AXIS_EPS: f32 = 0.02;
/// Smallest pointer travel, in screen points, that counts as dragging a handle.
pub const DRAG_SCREEN_THRESHOLD: f32 = 2.0;

/// One draggable segment handle at the midpoint of a straight interior route segment.
#[derive(Clone, Debug, PartialEq)]
pub struct SegmentHandle {
    /// Index of the segment in `geometry::connector_vertices`: between vertices[index] and
    /// `vertices[index + 1]`.
    pub index: usize,
    pub start: Point,
    pub end: Point,
    pub midpoint: Point,
    /// True for a horizontal segment (which moves vertically); false for a vertical one.
    pub horizontal: bool,
    /// True when the segment matches the connector's stored `pinned_segment`.
    pub pinned: bool,
}

impl SegmentHandle {
    /// The hint shown while this handle is hovered.
    pub fn hint(&self) -> &'static str {
        if self.pinned {
            "Double-click to release pin"
        } else {
            "Drag to pin this segment"
        }
    }
}

/// Whether `e` is a connector whose smart elbow routing applies.
pub fn is_smart_elbow(e: &Element) -> bool {
    geometry::is_connector(e)
        && e.style.smart_grid
        && e.style.route == Route::Elbow
        && e.rotation == 0.0
}

/// Whether `e` is any elbow connector (smart grid or standard) that exposes manual segment handles.
pub fn is_editable_elbow(e: &Element) -> bool {
    geometry::is_connector(e) && e.style.route == Route::Elbow && e.rotation == 0.0
}

/// The grid step for `e`: its own `grid_step` when positive, else the document grid. Falls back
/// to the default document grid if the stored value is unusable.
pub fn grid_step(doc: &Document, e: &Element) -> f32 {
    let step = e.style.effective_grid_step(doc.meta.grid_size);
    if step.is_finite() && step > 0.0 {
        step
    } else {
        16.0
    }
}

/// Snaps a segment coordinate to the nearest multiple of `step`. Non-finite values and
/// non-positive steps pass through unchanged so a bad style never produces NaN geometry.
pub fn snap_coordinate(value: f32, step: f32) -> f32 {
    if !value.is_finite() || !step.is_finite() || step <= 0.0 {
        return value;
    }
    let snapped = (value / step).round() * step;
    if snapped == 0.0 { 0.0 } else { snapped }
}

/// The orientation of an axis-aligned segment: `Some(true)` horizontal, `Some(false)` vertical,
/// `None` when it is degenerate or diagonal.
pub fn segment_orientation(a: Point, b: Point) -> Option<bool> {
    let (dx, dy) = ((b[0] - a[0]).abs(), (b[1] - a[1]).abs());
    if dx <= AXIS_EPS && dy <= AXIS_EPS {
        None
    } else if dy <= AXIS_EPS {
        Some(true)
    } else if dx <= AXIS_EPS {
        Some(false)
    } else {
        None
    }
}

fn same_point(a: Point, b: Point) -> bool {
    (a[0] - b[0]).abs() <= SEGMENT_EPS && (a[1] - b[1]).abs() <= SEGMENT_EPS
}

fn segments_match(a: Point, b: Point, c: Point, d: Point) -> bool {
    (same_point(a, c) && same_point(b, d)) || (same_point(a, d) && same_point(b, c))
}

/// The index of the route segment matching `e.style.pinned_segment`, undirected, if any.
fn pinned_index(e: &Element, route: &[Point]) -> Option<usize> {
    let pin = e.style.pinned_segment?;
    route
        .windows(2)
        .position(|w| segments_match(w[0], w[1], pin[0], pin[1]))
}

/// The straight segments of `e`'s elbow route, each with its midpoint handle.
/// Works for both smart-grid and standard `Route::Elbow` connectors, including 2-point straight
/// elbows and 3-point L-elbows (which split into a 4-point Z-elbow when dragged).
pub fn segment_handles(doc: &Document, e: &Element) -> Vec<SegmentHandle> {
    if e.locked || e.hidden || !is_editable_elbow(e) {
        return Vec::new();
    }
    let route = geometry::connector_vertices(doc, e);
    if route.len() < 2 {
        return Vec::new();
    }
    let pin = if e.style.smart_grid {
        pinned_index(e, &route)
    } else {
        None
    };
    let mut handles = Vec::new();
    let range = if route.len() >= 4 {
        1..route.len() - 2
    } else {
        0..route.len() - 1
    };
    for index in range {
        let (a, b) = (route[index], route[index + 1]);
        let horizontal = segment_orientation(a, b)
            .unwrap_or_else(|| (b[0] - a[0]).abs() >= (b[1] - a[1]).abs());
        handles.push(SegmentHandle {
            index,
            start: a,
            end: b,
            midpoint: [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0],
            horizontal,
            pinned: pin == Some(index),
        });
    }
    handles
}

/// The segment handles for the current selection when exactly one unlocked smart elbow
/// connector is selected.
pub fn selection_handles(
    doc: &Document,
    selected: &[String],
) -> Option<(String, Vec<SegmentHandle>)> {
    let [id] = selected else {
        return None;
    };
    let e = doc.elements.iter().find(|e| &e.id == id)?;
    let handles = segment_handles(doc, e);
    if handles.is_empty() {
        return None;
    }
    Some((id.clone(), handles))
}

/// The handle under `point` (world units) at `zoom`, if any. Hit boxes match the drawn handle
/// sizes with a little slack; when boxes overlap, the one whose midpoint is closest wins.
pub fn hit_handle(handles: &[SegmentHandle], point: Point, zoom: f32) -> Option<SegmentHandle> {
    let zoom = if zoom.is_finite() && zoom > 0.0 {
        zoom
    } else {
        1.0
    };
    let mut best: Option<(f32, &SegmentHandle)> = None;
    for handle in handles {
        let dx = (point[0] - handle.midpoint[0]).abs() * zoom;
        let dy = (point[1] - handle.midpoint[1]).abs() * zoom;
        let (half_x, half_y) = if handle.horizontal {
            (HANDLE_SCREEN_HALF_ALONG, HANDLE_SCREEN_HALF_ACROSS)
        } else {
            (HANDLE_SCREEN_HALF_ACROSS, HANDLE_SCREEN_HALF_ALONG)
        };
        if dx > half_x || dy > half_y {
            continue;
        }
        let distance = dx * dx + dy * dy;
        if best.is_none_or(|(closest, _)| distance < closest) {
            best = Some((distance, handle));
        }
    }
    best.map(|(_, handle)| handle.clone())
}

/// The selected connector's handle under `point`, with its connector id.
pub fn hit_selected_handle(
    doc: &Document,
    selected: &[String],
    point: Point,
    zoom: f32,
) -> Option<(String, SegmentHandle)> {
    let (id, handles) = selection_handles(doc, selected)?;
    let handle = hit_handle(&handles, point, zoom)?;
    Some((id, handle))
}

/// Distance from `point` to the segment `a`-`b`.
pub fn distance_to_segment(point: Point, a: Point, b: Point) -> f32 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len2 = dx * dx + dy * dy;
    if len2 <= f32::EPSILON {
        return (point[0] - a[0]).hypot(point[1] - a[1]);
    }
    let t = (((point[0] - a[0]) * dx + (point[1] - a[1]) * dy) / len2).clamp(0.0, 1.0);
    let near = [a[0] + dx * t, a[1] + dy * t];
    (point[0] - near[0]).hypot(point[1] - near[1])
}

/// The id of a pinned smart elbow connector whose pinned segment is under `point` (within
/// `PIN_SCREEN_REACH` screen points at `zoom`), for double-click release. The selected
/// connector is checked first; otherwise visible connectors are searched from the top down,
/// so double-clicking a pinned segment releases it even before it is selected.
pub fn pinned_at(doc: &Document, selected: &[String], point: Point, zoom: f32) -> Option<String> {
    let zoom = if zoom.is_finite() && zoom > 0.0 {
        zoom
    } else {
        1.0
    };
    let hits = |e: &Element| {
        !e.locked
            && !e.hidden
            && is_smart_elbow(e)
            && e.style
                .pinned_segment
                .is_some_and(|[a, b]| distance_to_segment(point, a, b) * zoom <= PIN_SCREEN_REACH)
    };
    if let [id] = selected
        && let Some(e) = doc.elements.iter().find(|e| &e.id == id)
        && hits(e)
    {
        return Some(id.clone());
    }
    doc.elements
        .iter()
        .rev()
        .find(|e| hits(e))
        .map(|e| e.id.clone())
}

/// Shifts segment `index` of `route` by `shift` world units on the axis perpendicular to the
/// segment: the y axis for a horizontal segment, the x axis for a vertical one. Both of the
/// segment's endpoints move together, so the adjacent segments stay orthogonal. `None` when
/// the index is out of range, the shift is not finite, or the segment is not axis-aligned.
pub fn segment_shifted_route(route: &[Point], index: usize, shift: f32) -> Option<Vec<Point>> {
    if index + 1 >= route.len() || !shift.is_finite() {
        return None;
    }
    let horizontal = segment_orientation(route[index], route[index + 1])?;
    let axis = usize::from(horizontal);
    let mut out = route.to_vec();
    out[index][axis] += shift;
    out[index + 1][axis] += shift;
    Some(out)
}

/// The route for dragging a segment handle from `origin` to `pointer` (world units): the
/// pointer delta moves the segment perpendicular to itself, and the segment's resulting
/// coordinate snaps to the nearest multiple of `step` (pass `step = 0.0` for free off-grid drag).
/// Handles 2-point straight elbows and 3-point L-elbows by splitting into a 4-point orthogonal
/// Z-elbow while keeping both endpoints anchored.
pub fn dragged_route(
    route0: &[Point],
    index: usize,
    horizontal: bool,
    origin: Point,
    pointer: Point,
    step: f32,
) -> Option<Vec<Point>> {
    if route0.len() < 2 || index + 1 >= route0.len() {
        return None;
    }
    let axis = usize::from(horizontal);
    let start = route0[index][axis];
    let raw = start + (pointer[axis] - origin[axis]);
    let target = if step > 0.0 {
        snap_coordinate(raw, step)
    } else {
        raw
    };
    if route0.len() >= 4 {
        if index < 1 || index + 2 >= route0.len() {
            return None;
        }
        let shifted = target - start;
        let route = segment_shifted_route(route0, index, shifted)?;
        let actual = segment_shifted_route(route0, index, 0.0)?;
        let actual_horizontal = segment_orientation(actual[index], actual[index + 1])?;
        return (actual_horizontal == horizontal).then_some(route);
    }
    // 2-point straight elbow or 3-point L-elbow: split the dragged leg into a jog so endpoints
    // remain anchored on their targets.
    let (a, b) = (route0[index], route0[index + 1]);
    let mut out = Vec::with_capacity(route0.len() + 2);
    out.extend_from_slice(&route0[..index]);
    if horizontal {
        out.push(a);
        out.push([a[0], target]);
        out.push([b[0], target]);
        out.push(b);
    } else {
        out.push(a);
        out.push([target, a[1]]);
        out.push([target, b[1]]);
        out.push(b);
    }
    out.extend_from_slice(&route0[index + 2..]);
    Some(out)
}

/// Writes a world-space route into a connector element: its box becomes the route's bounds
/// and its stored points become local coordinates inside that box.
pub fn write_route(e: &mut Element, route: &[Point]) {
    if route.is_empty() {
        return;
    }
    let (mut min_x, mut min_y) = (f32::INFINITY, f32::INFINITY);
    let (mut max_x, mut max_y) = (f32::NEG_INFINITY, f32::NEG_INFINITY);
    for p in route {
        min_x = min_x.min(p[0]);
        min_y = min_y.min(p[1]);
        max_x = max_x.max(p[0]);
        max_y = max_y.max(p[1]);
    }
    e.x = min_x;
    e.y = min_y;
    e.w = max_x - min_x;
    e.h = max_y - min_y;
    e.points = route.iter().map(|p| [p[0] - min_x, p[1] - min_y]).collect();
}

impl AppState {
    /// Cached interior-segment handles for the current selection, keyed on `store.cache_key()`
    /// and the selected element ids so pointer moves never rebuild `geometry::Index::new(doc)`.
    pub(crate) fn cached_selection_handles(&self) -> Option<(String, Vec<SegmentHandle>)> {
        let key = self.store.cache_key();
        if let Some((cached_key, cached_sel, cached_handles)) =
            self.flow.segment_handles_cache.borrow().as_ref()
            && *cached_key == key
            && cached_sel.as_slice() == self.selected.as_slice()
        {
            return cached_handles.clone();
        }
        let computed = selection_handles(&self.store.document, &self.selected);
        *self.flow.segment_handles_cache.borrow_mut() =
            Some((key, self.selected.clone(), computed.clone()));
        computed
    }

    /// Whether a smart elbow segment handle under the pointer is showing its drag hint right
    /// now. Pointer moves use this to rebuild the view when the hint appears, moves or clears.
    pub fn segment_hint_shown(&self) -> bool {
        if self.is_gesture_active() {
            return false;
        }
        let Some(cursor) = self.cursor else {
            return false;
        };
        let viewport = &self.store.document.viewport;
        let zoom = if viewport.zoom.is_finite() && viewport.zoom > 0.0 {
            viewport.zoom
        } else {
            1.0
        };
        let world = [
            (cursor[0] - viewport.pan_x) / zoom,
            (cursor[1] - viewport.pan_y) / zoom,
        ];
        let Some((_, handles)) = self.cached_selection_handles() else {
            return false;
        };
        hit_handle(&handles, world, zoom).is_some()
    }

    /// Whether the single selected connector has a pinned segment that can be released.
    pub fn can_unpin_segment(&self) -> bool {
        let [id] = self.selected.as_slice() else {
            return false;
        };
        self.store.document.elements.iter().any(|e| {
            &e.id == id
                && !e.locked
                && !e.hidden
                && geometry::is_connector(e)
                && e.style.pinned_segment.is_some()
        })
    }

    /// Releases the selected connector's pinned segment as one undo step.
    pub fn unpin_selected_segment(&mut self) -> bool {
        let [id] = self.selected.as_slice() else {
            return false;
        };
        let id = id.clone();
        self.release_pinned_segment(&id)
    }

    /// Clears `pinned_segment` on connector `id` as one undo step. Returns false when the
    /// connector is missing, locked, or has no pin. The commit's router then reroutes the
    /// connector freely; undo restores the pinned state and route.
    pub fn release_pinned_segment(&mut self, id: &str) -> bool {
        let mut next = self.store.document.clone();
        let Some(e) = next.elements.iter_mut().find(|e| e.id == id) else {
            return false;
        };
        if e.locked || e.style.pinned_segment.take().is_none() {
            return false;
        }
        if self.commit(next) {
            self.status = "Segment released · Ctrl+Z undo".into();
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::command::Command;
    use crate::app::tests::{rt_for, state};
    use rune::{Key, KeyEvent, Mods, Runtime, Tx};

    /// A smart elbow arrow with one route run through the middle of the window (clear of the
    /// editor panels), six vertices / five segments: only 1, 2 and 3 are interior.
    fn elbow() -> Element {
        let mut e = Element::new("arrow", 0.0, 0.0);
        e.id = "rel".into();
        e.x = 400.0;
        e.y = 200.0;
        e.w = 320.0;
        e.h = 200.0;
        e.points = vec![
            [0.0, 0.0],
            [80.0, 0.0],
            [80.0, 130.0],
            [260.0, 130.0],
            [260.0, 200.0],
            [320.0, 200.0],
        ];
        e.style.route = Route::Elbow;
        e.style.smart_grid = true;
        e.style.grid_step = 0.0;
        e
    }

    /// Whether `route` contains the segment `pin` in either direction.
    fn route_has_segment(route: &[Point], pin: [[f32; 2]; 2]) -> bool {
        route
            .windows(2)
            .any(|w| segments_match(w[0], w[1], pin[0], pin[1]))
    }

    fn setup(elbow: Element) -> AppState {
        let mut s = state();
        s.store.document.elements.push(elbow);
        s.selected = vec!["rel".into()];
        s
    }

    fn rel(rt: &Runtime<AppState>) -> Element {
        rt.state
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "rel")
            .expect("the connector stays in the document")
            .clone()
    }

    fn drag(rt: &mut Runtime<AppState>, from: [f32; 2], to: [f32; 2]) {
        rt.pointer_down(from[0], from[1]);
        rt.pointer_move((from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0);
        rt.pointer_move(to[0], to[1]);
        rt.pointer_up(to[0], to[1]);
        rt.frame(0.02);
    }

    fn double_click(rt: &mut Runtime<AppState>, at: [f32; 2]) {
        rt.pointer_down(at[0], at[1]);
        rt.pointer_up(at[0], at[1]);
        rt.frame(0.02);
        rt.pointer_down(at[0], at[1]);
        rt.pointer_up(at[0], at[1]);
        rt.frame(0.04);
    }

    fn has(rt: &Runtime<AppState>, key: &str) -> bool {
        rt.elements().iter().any(|e| e.key.as_deref() == Some(key))
    }

    #[test]
    fn handles_are_the_interior_straight_segments_with_midpoints() {
        let s = setup(elbow());
        let e = &s.store.document.elements[0];
        let handles = segment_handles(&s.store.document, e);
        assert_eq!(
            handles.iter().map(|h| h.index).collect::<Vec<_>>(),
            vec![1, 2, 3],
            "start and end segments are not draggable"
        );
        assert_eq!(handles[0].midpoint, [480.0, 265.0]);
        assert!(!handles[0].horizontal, "vertical segment");
        assert_eq!(handles[1].midpoint, [570.0, 330.0]);
        assert!(handles[1].horizontal, "horizontal segment");
        assert_eq!(handles[2].midpoint, [660.0, 365.0]);
        assert!(handles.iter().all(|h| !h.pinned));
    }

    #[test]
    fn handles_require_an_unlocked_unrotated_elbow() {
        let mut s = setup(elbow());
        {
            let e = &mut s.store.document.elements[0];
            e.style.smart_grid = false;
        }
        assert!(
            !segment_handles(&s.store.document, &s.store.document.elements[0]).is_empty(),
            "standard non-smart elbow connectors now also expose manual segment handles"
        );
        {
            let e = &mut s.store.document.elements[0];
            e.style.smart_grid = true;
            e.style.route = Route::Curved;
        }
        assert!(segment_handles(&s.store.document, &s.store.document.elements[0]).is_empty());
        let mut locked = elbow();
        locked.locked = true;
        assert!(segment_handles(&s.store.document, &locked).is_empty());
        let mut rotated = elbow();
        rotated.rotation = 15.0;
        assert!(segment_handles(&s.store.document, &rotated).is_empty());
    }

    #[test]
    fn selection_handles_need_exactly_one_connector() {
        let s = setup(elbow());
        assert!(selection_handles(&s.store.document, &["rel".into()]).is_some());
        assert!(selection_handles(&s.store.document, &[]).is_none());
        assert!(selection_handles(&s.store.document, &["rel".into(), "other".into()]).is_none());
    }

    #[test]
    fn grid_step_prefers_the_style_and_falls_back_to_the_document() {
        let mut s = setup(elbow());
        let mut e = s.store.document.elements.remove(0);
        assert_eq!(grid_step(&s.store.document, &e), 16.0);
        s.store.document.meta.grid_size = 20.0;
        assert_eq!(grid_step(&s.store.document, &e), 20.0);
        e.style.grid_step = 24.0;
        assert_eq!(grid_step(&s.store.document, &e), 24.0);
        e.style.grid_step = f32::NAN;
        assert_eq!(grid_step(&s.store.document, &e), 20.0);
        assert_eq!(snap_coordinate(-8.0, 16.0), -16.0);
        assert_eq!(snap_coordinate(8.1, 16.0), 16.0);
        assert_eq!(snap_coordinate(7.9, 16.0), 0.0);
        assert_eq!(snap_coordinate(3.0, 0.0), 3.0);
        assert_eq!(snap_coordinate(-0.0, 16.0).to_bits(), 0.0_f32.to_bits());
    }

    #[test]
    fn hit_testing_uses_the_handle_box_and_zoom() {
        let s = setup(elbow());
        let e = &s.store.document.elements[0];
        let handles = segment_handles(&s.store.document, e);
        // Horizontal segment handle: wide along x, narrow along y.
        assert!(hit_handle(&handles, [583.0, 334.0], 1.0).is_some());
        assert!(hit_handle(&handles, [570.0, 346.0], 1.0).is_none());
        // At 2x zoom the same screen reach is half the world distance.
        assert!(hit_handle(&handles, [570.0, 330.0], 2.0).is_some());
        assert!(hit_handle(&handles, [570.0, 339.0], 2.0).is_none());
        assert!(
            hit_selected_handle(&s.store.document, &["rel".into()], [660.0, 365.0], 1.0)
                .is_some_and(|(id, h)| id == "rel" && h.index == 3)
        );
        assert!(
            hit_selected_handle(&s.store.document, &["rel".into()], [400.0, 200.0], 1.0).is_none(),
            "the connector's start is not a segment handle"
        );
    }

    #[test]
    fn shifting_a_route_moves_only_the_pinned_segment_and_keeps_it_orthogonal() {
        let route = vec![
            [400.0, 200.0],
            [480.0, 200.0],
            [480.0, 330.0],
            [660.0, 330.0],
            [660.0, 400.0],
            [720.0, 400.0],
        ];
        let shifted = dragged_route(&route, 2, true, [570.0, 330.0], [570.0, 350.0], 16.0)
            .expect("the horizontal interior segment drags");
        assert_eq!(
            shifted,
            vec![
                [400.0, 200.0],
                [480.0, 200.0],
                [480.0, 352.0],
                [660.0, 352.0],
                [660.0, 400.0],
                [720.0, 400.0],
            ]
        );
        let vertical = dragged_route(&route, 1, false, [480.0, 265.0], [499.0, 265.0], 24.0)
            .expect("the vertical interior segment drags");
        assert_eq!(vertical[1], [504.0, 200.0]);
        assert_eq!(vertical[2], [504.0, 330.0]);
        assert_eq!(vertical[0], [400.0, 200.0]);
        assert!(dragged_route(&route, 0, true, [440.0, 200.0], [440.0, 230.0], 16.0).is_none());
        assert!(dragged_route(&route, 9, true, [0.0, 0.0], [0.0, 0.0], 16.0).is_none());
        let mut e = elbow();
        write_route(&mut e, &shifted);
        assert_eq!((e.x, e.y, e.w, e.h), (400.0, 200.0, 320.0, 200.0));
        assert_eq!(e.points[2], [80.0, 152.0]);
        assert_eq!(e.points[3], [260.0, 152.0]);
    }

    #[test]
    fn dragging_a_horizontal_segment_snaps_it_to_the_doc_grid_and_undoes_as_one_step() {
        let mut rt = rt_for(setup(elbow()));
        let revision = rt.state.store.revision;
        // Grab the horizontal handle at (570, 330), drag down 20 -> raw y 350 -> grid 352.
        drag(&mut rt, [570.0, 330.0], [570.0, 350.0]);
        let e = rel(&rt);
        let pin = [[480.0, 352.0], [660.0, 352.0]];
        assert_eq!(e.style.pinned_segment, Some(pin));
        let route = geometry::connector_vertices(&rt.state.store.document, &e);
        assert!(
            route_has_segment(&route, pin),
            "the committed route keeps the pinned segment: {route:?}"
        );
        assert_eq!(rt.state.store.revision, revision + 1, "one undo step");
        assert_eq!(rt.state.selected, vec!["rel".to_string()]);
        assert!(rt.state.can_unpin_segment());
        // The pinned handle is marked from the stored pin.
        let handles = segment_handles(&rt.state.store.document, &e);
        let pinned_handles: Vec<_> = handles.iter().filter(|h| h.pinned).collect();
        assert_eq!(
            pinned_handles.len(),
            1,
            "exactly the pinned segment is marked"
        );
        assert!(route_has_segment(
            &[pinned_handles[0].start, pinned_handles[0].end],
            pin
        ));
        assert!(!handles[0].pinned);

        rt.state.undo(false);
        let undone = rel(&rt);
        assert_eq!(undone.style.pinned_segment, None);
        let before = geometry::connector_vertices(&rt.state.store.document, &undone);
        assert_eq!(before[2], [480.0, 330.0]);
        assert_eq!(before[3], [660.0, 330.0]);
        rt.state.undo(true);
        let redone = rel(&rt);
        assert_eq!(redone.style.pinned_segment, Some(pin));
        assert!(route_has_segment(
            &geometry::connector_vertices(&rt.state.store.document, &redone),
            pin
        ));
    }

    #[test]
    fn dragging_a_vertical_segment_uses_the_style_grid_step() {
        let mut e = elbow();
        e.style.grid_step = 24.0;
        let mut rt = rt_for(setup(e));
        // Grab the vertical handle at (480, 265), drag right 19 -> raw x 499 -> 21 * 24 = 504.
        drag(&mut rt, [480.0, 265.0], [499.0, 265.0]);
        let e = rel(&rt);
        let pin = [[504.0, 200.0], [504.0, 330.0]];
        assert_eq!(e.style.pinned_segment, Some(pin));
        let route = geometry::connector_vertices(&rt.state.store.document, &e);
        assert!(
            route_has_segment(&route, pin),
            "the pinned vertical segment survives the reroute: {route:?}"
        );
    }

    #[test]
    fn a_click_or_tiny_drag_does_not_pin() {
        let mut rt = rt_for(setup(elbow()));
        let revision = rt.state.store.revision;
        rt.pointer_down(570.0, 330.0);
        rt.pointer_up(570.0, 330.0);
        rt.frame(0.02);
        assert_eq!(rel(&rt).style.pinned_segment, None);
        assert_eq!(rt.state.store.revision, revision);
        // Less than the drag threshold, even though the segment may snap on the live frame.
        rt.pointer_down(570.0, 330.0);
        rt.pointer_move(570.0, 331.0);
        rt.pointer_up(570.0, 331.0);
        rt.frame(0.02);
        assert_eq!(rel(&rt).style.pinned_segment, None);
        assert_eq!(rt.state.store.revision, revision);
        assert_eq!(
            geometry::connector_vertices(&rt.state.store.document, &rel(&rt))[2],
            [480.0, 330.0],
            "the cancelled live frame is restored"
        );
    }

    #[test]
    fn escape_cancels_a_segment_drag_and_restores_the_route() {
        let mut rt = rt_for(setup(elbow()));
        let revision = rt.state.store.revision;
        rt.pointer_down(570.0, 330.0);
        rt.pointer_move(570.0, 355.0);
        rt.frame(0.016);
        assert_eq!(
            geometry::connector_vertices(&rt.state.store.document, &rel(&rt))[2],
            [480.0, 352.0],
            "the live drag moves the segment before release"
        );
        let esc = KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        };
        rt.key(esc);
        rt.pointer_up(570.0, 355.0);
        rt.frame(0.02);
        assert_eq!(rel(&rt).style.pinned_segment, None);
        assert_eq!(rt.state.store.revision, revision);
        let route = geometry::connector_vertices(&rt.state.store.document, &rel(&rt));
        assert_eq!(route[2], [480.0, 330.0]);
        assert_eq!(route[3], [660.0, 330.0]);
    }

    #[test]
    fn double_click_on_the_pinned_handle_or_segment_releases_the_pin() {
        let mut rt = rt_for(setup(elbow()));
        drag(&mut rt, [570.0, 330.0], [570.0, 350.0]);
        let pinned = rel(&rt);
        assert!(pinned.style.pinned_segment.is_some());
        let revision = rt.state.store.revision;

        // Double-click the moved handle at (570, 352).
        double_click(&mut rt, [570.0, 352.0]);
        assert_eq!(rel(&rt).style.pinned_segment, None);
        assert_eq!(
            rt.state.store.revision,
            revision + 1,
            "release is one undo step"
        );
        assert!(!rt.state.can_unpin_segment());
        rt.state.undo(false);
        assert_eq!(
            rel(&rt).style.pinned_segment,
            Some([[480.0, 352.0], [660.0, 352.0]])
        );

        // Double-click anywhere on the pinned segment line, away from its handle.
        let revision = rt.state.store.revision;
        double_click(&mut rt, [505.0, 352.0]);
        assert_eq!(rel(&rt).style.pinned_segment, None);
        assert_eq!(rt.state.store.revision, revision + 1);
    }

    #[test]
    fn double_click_on_an_unpinned_handle_does_not_pin() {
        let mut rt = rt_for(setup(elbow()));
        let revision = rt.state.store.revision;
        double_click(&mut rt, [570.0, 330.0]);
        assert_eq!(rel(&rt).style.pinned_segment, None);
        assert_eq!(rt.state.store.revision, revision);
    }

    #[test]
    fn unpin_command_is_available_only_for_a_pinned_connector_and_undoes() {
        let s = setup(elbow());
        assert!(!s.can_unpin_segment());
        assert!(!s.can(&Command::UnpinSegment));
        let mut rt = rt_for(s);
        drag(&mut rt, [570.0, 330.0], [570.0, 350.0]);
        let pinned = rel(&rt);
        let mut tx = Tx::default();
        assert!(rt.state.can(&Command::UnpinSegment));
        // The command palette registers the explicit release action.
        let actions = crate::app::action_registry::builtin_actions();
        assert!(
            actions.iter().any(|a| {
                a.id == "layout.unpin-segment"
                    && a.kind
                        == crate::app::action_registry::ActionKind::Command(Command::UnpinSegment)
            }),
            "the command palette offers Release pinned segment"
        );
        rt.state.run(Command::UnpinSegment, &mut tx);
        assert_eq!(rel(&rt).style.pinned_segment, None);
        assert!(!rt.state.can(&Command::UnpinSegment));
        rt.state.undo(false);
        assert_eq!(rel(&rt).style.pinned_segment, pinned.style.pinned_segment);
        rt.state.undo(false);
        assert_eq!(rel(&rt).style.pinned_segment, None);
        assert!(!rt.state.can_unpin_segment());
    }

    #[test]
    fn overlay_draws_segment_handles_and_hover_hint_for_the_selected_smart_connector() {
        let s = setup(elbow());
        let mut rt = rt_for(s);
        for index in 1..=3 {
            assert!(
                has(&rt, &format!("connector-segment-handle-rel-{index}")),
                "handle {index} is drawn"
            );
        }
        assert!(!has(&rt, "connector-segment-handle-rel-0"));
        assert!(!has(&rt, "connector-segment-handle-rel-4"));
        assert!(!has(&rt, "connector-segment-hint"), "no hint without hover");

        rt.pointer_move(570.0, 330.0);
        rt.frame(0.02);
        assert!(has(&rt, "connector-segment-hint"), "hover shows the hint");
        let hint = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("connector-segment-hint"))
            .unwrap();
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some("Drag to pin this segment")),
            "the hint text is drag to pin: {hint:?}"
        );

        rt.pointer_move(900.0, 600.0);
        rt.frame(0.02);
        assert!(
            !has(&rt, "connector-segment-hint"),
            "leaving hides the hint"
        );

        // A connector that is not smart still exposes manual elbow handles; multi-selection does not.
        let mut disabled = elbow();
        disabled.style.smart_grid = false;
        let off = rt_for(setup(disabled));
        assert!(has(&off, "connector-segment-handle-rel-1"));
        let multi = rt_for({
            let mut s = setup(elbow());
            s.selected.push("other".into());
            s
        });
        assert!(!has(&multi, "connector-segment-handle-rel-1"));
    }
}
