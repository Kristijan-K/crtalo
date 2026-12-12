//! Smart snapping for pointer drags: neighbour alignment, equal-spacing feedback and the
//! point snap used by resize and shape-draw drags.
//!
//! This module is pure drag-start/drag-frame geometry. `gesture.rs` owns the gestures and
//! their history commits; it builds the candidate indexes once when a drag begins (from the
//! spatial `DocCache`, over a padded visible rect) and asks this module for a snapped delta,
//! point or spacing adjustment on each frame, so a frame never scans the whole document.
//!
//! Rules, in precedence order for a move: Ctrl/Cmd grid snapping (existing behaviour) wins,
//! then Alt (or the `smart_snap` setting being off) is a free move, then neighbour alignment,
//! then equal spacing on whichever axis did not align. Resize and shape-draw drags snap the
//! dragged corner/edge point, and are bypassed by Shift/Alt (their own constraints), by
//! Ctrl/Cmd, or by the setting. Locked, hidden, frame/lane containers and pins are never
//! snap candidates, and a scene is a candidate only while the Scenes layer is on (the same
//! rule as picking). The reach is a constant number of screen points at any zoom, so it is
//! `6 / zoom` world units.
use super::AppState;
use super::gesture::SnapAxis;
use crate::camera::InteractiveCamera;
use crate::geometry::Point;
use crate::scene::{Document, Element};
use crate::spatial::DocCache;
use std::collections::HashSet;

/// Screen-point reach of smart snapping: a neighbour coordinate this many window points
/// from the moving edge (at the current zoom) attracts it. At zoom 1 that is 6 world units,
/// which is the reach the original move snap used.
pub(super) const SNAP_SCREEN_REACH: f32 = 6.0;

/// The world-unit reach corresponding to [`SNAP_SCREEN_REACH`] screen points at `zoom`.
/// A degenerate zoom (non-finite or not positive) falls back to the reach at zoom 1.
pub(super) fn reach_for_zoom(zoom: f32) -> f32 {
    if zoom.is_finite() && zoom > 0.0 {
        SNAP_SCREEN_REACH / zoom
    } else {
        SNAP_SCREEN_REACH
    }
}

/// Whether an element may be a snap candidate: visible, unlocked, pickable under the current
/// Scenes-layer setting, and not a container (frame/lane) or a pin marker. Containers are
/// excluded because their edges and especially centres cut across the whole board and would
/// attract unrelated drags; aligning to the shapes inside them stays available.
pub(super) fn is_candidate(e: &Element, scenes_on: bool) -> bool {
    !e.hidden
        && !e.locked
        && !e.pin
        && super::scene_edit::can_pick_with(scenes_on, e)
        && !matches!(e.kind.as_str(), "frame" | "lane")
}

/// Candidate `(index, world AABB)` pairs for `indices`, in the order given. The AABB comes
/// from the spatial cache, so a rotated neighbour contributes its rotated box, not its
/// unrotated stored box.
pub(super) fn candidate_boxes(
    document: &Document,
    indices: &[usize],
    excluded: &HashSet<&str>,
    scenes_on: bool,
    cache: &DocCache,
) -> Vec<(usize, [f32; 4])> {
    let mut boxes = Vec::with_capacity(indices.len());
    for &index in indices {
        let Some(e) = document.elements.get(index) else {
            continue;
        };
        if excluded.contains(e.id.as_str()) || !is_candidate(e, scenes_on) {
            continue;
        }
        boxes.push((index, cache.bounds_of(index)));
    }
    boxes
}

/// Every candidate box in `document` (`indices` = the whole document). Used when a drag
/// starts without a usable canvas size, and by tests.
pub(super) fn all_candidate_boxes(
    document: &Document,
    excluded: &HashSet<&str>,
    scenes_on: bool,
) -> Vec<(usize, [f32; 4])> {
    let indices: Vec<usize> = (0..document.elements.len()).collect();
    DocCache::with_cached(document, |cache| {
        candidate_boxes(document, &indices, excluded, scenes_on, cache)
    })
}

impl AppState {
    /// Candidate boxes for a drag that starts at `focus` (a world box/point): the spatial
    /// cache's answer for the canvas expanded by its own width/height on every side, unioned
    /// with `focus`. Falls back to every candidate when the canvas has no size yet, so the
    /// drag still snaps; that path is a drag-start cost, never a per-frame one.
    pub(super) fn snap_boxes_for(
        &self,
        document: &Document,
        focus: Option<[f32; 4]>,
        excluded: &HashSet<&str>,
    ) -> Vec<(usize, [f32; 4])> {
        let [w, h] = self.canvas_size;
        if w <= 0.0 || h <= 0.0 || !w.is_finite() || !h.is_finite() {
            return all_candidate_boxes(document, excluded, self.scenes_layer);
        }
        let (tl, br) = (self.screen_to_world(0.0, 0.0), self.screen_to_world(w, h));
        let view_w = (br[0] - tl[0]).abs();
        let view_h = (br[1] - tl[1]).abs();
        let pad = view_w.max(view_h);
        let mut rect = [
            tl[0].min(br[0]) - pad,
            tl[1].min(br[1]) - pad,
            tl[0].max(br[0]) + pad,
            tl[1].max(br[1]) + pad,
        ];
        if let Some(f) = focus {
            rect[0] = rect[0].min(f[0]);
            rect[1] = rect[1].min(f[1]);
            rect[2] = rect[2].max(f[2]);
            rect[3] = rect[3].max(f[3]);
        }
        DocCache::with_cached(document, |cache| {
            let mut nearby = Vec::new();
            cache.query_rect(rect, &mut nearby);
            candidate_boxes(document, &nearby, excluded, self.scenes_layer, cache)
        })
    }

    /// Whether smart neighbour snapping is on. This is the persisted `smart_snap` setting;
    /// Ctrl/Cmd grid snapping on a move is separate and keeps working when it is off.
    pub(super) fn smart_snap(&self) -> bool {
        self.settings.smart_snap
    }

    /// Turns smart snapping on or off and persists it (in a snapshot/headless run it only
    /// changes this window). Turning it off also clears any guides on screen.
    pub fn set_smart_snap(&mut self, on: bool) {
        if self.settings.smart_snap == on {
            return;
        }
        if self.snapshot_only || self.canvas_only {
            self.settings.smart_snap = on;
        } else {
            let mut next = self.settings.clone();
            next.smart_snap = on;
            match next.save() {
                Ok(()) => self.settings = next,
                Err(error) => {
                    self.error = Some(format!("Settings: {error}"));
                    return;
                }
            }
        }
        if !on {
            self.snap_guides.clear();
            self.camera.clear_snap_guides();
        }
        self.status = if on {
            "Smart snap on".into()
        } else {
            "Smart snap off".into()
        };
    }

    /// Toggles smart snapping. Bound to Alt+Shift+N and `Command::ToggleSmartSnap`.
    pub fn toggle_smart_snap(&mut self) {
        let on = !self.settings.smart_snap;
        self.set_smart_snap(on);
    }
}

/// Snaps a dragged point (a resize handle or a shape-draw corner) to the nearest candidate
/// coordinate per enabled axis. `axes` is `(affects_x, affects_y)`: an `E` resize handle
/// only snaps x, because snapping its y would move the selection's centre. Returns the
/// snapped point and the snapped world coordinate on each axis, for the guide lines.
pub(super) fn snap_point(
    point: Point,
    axes: (bool, bool),
    snap_x: &SnapAxis,
    snap_y: &SnapAxis,
    reach: f32,
) -> (Point, Option<f32>, Option<f32>) {
    let mut snapped = point;
    let mut sx = None;
    let mut sy = None;
    if axes.0
        && let Some(hit) = snap_x.nearest(point[0])
        && hit.distance <= reach
    {
        snapped[0] += hit.delta;
        sx = Some(snapped[0]);
    }
    if axes.1
        && let Some(hit) = snap_y.nearest(point[1])
        && hit.distance <= reach
    {
        snapped[1] += hit.delta;
        sy = Some(snapped[1]);
    }
    (snapped, sx, sy)
}

/// Shows (or clears) the alignment guides for a point snap: segment guides spanning `span`
/// (the selection box for a resize, the drawn box for a shape) plus the camera's live
/// full-window guides, which are what a tiled view draws during the drag. Any equal-spacing
/// guides from a move are cleared, so a resize never inherits them.
pub(super) fn set_point_guides(
    guides: &mut Vec<[f32; 4]>,
    camera: &InteractiveCamera,
    zoom: f32,
    span: [f32; 4],
    sx: Option<f32>,
    sy: Option<f32>,
) {
    guides.clear();
    if let Some(x) = sx {
        guides.push([x, span[1], x, span[3]]);
    }
    if let Some(y) = sy {
        guides.push([span[0], y, span[2], y]);
    }
    let pan_origin = camera.pan_origin();
    camera.set_snap_guides(
        sx.map(|wx| wx * zoom + pan_origin[0]),
        sy.map(|wy| wy * zoom + pan_origin[1]),
    );
    camera.clear_snap_spacing();
}

/// The candidate boxes a move can equal-space against, built once at drag start from the
/// same indexed query as the alignment axes. [`SpacingIndex::adjust`] is one pass over
/// these nearby boxes per frame - never a scan of the whole document.
#[derive(Clone, Default)]
pub(super) struct SpacingIndex {
    boxes: Vec<[f32; 4]>,
}

impl SpacingIndex {
    /// Builds the index from candidate `(index, AABB)` pairs, keeping document order.
    pub(super) fn from_boxes(boxes: &[(usize, [f32; 4])]) -> Self {
        Self {
            boxes: boxes.iter().map(|&(_, b)| b).collect(),
        }
    }

    /// The `moving` box shifted so its gaps to the nearest overlapping neighbours on each
    /// requested axis are equal, when that shift is within `reach`, plus the world-space
    /// spacing segments to draw for the axes that equalised (zero shift included: the gaps
    /// are already equal, and the feedback is the point). An axis whose neighbour is missing
    /// on either side, or whose shift is out of reach, is returned unchanged.
    pub(super) fn adjust(
        &self,
        moving: [f32; 4],
        reach: f32,
        mask: (bool, bool),
    ) -> ([f32; 4], Vec<[f32; 4]>) {
        fn overlaps(a0: f32, a1: f32, b0: f32, b1: f32) -> bool {
            a0 < b1 && b0 < a1
        }
        let mut dx = 0.0;
        let mut dy = 0.0;
        let mut pair_x: Option<([f32; 4], [f32; 4])> = None;
        let mut pair_y: Option<([f32; 4], [f32; 4])> = None;
        if mask.0 {
            let mut left: Option<[f32; 4]> = None;
            let mut right: Option<[f32; 4]> = None;
            for &b in &self.boxes {
                if !overlaps(b[1], b[3], moving[1], moving[3]) {
                    continue;
                }
                if b[2] <= moving[0] && left.is_none_or(|l| b[2] > l[2]) {
                    left = Some(b);
                }
                if b[0] >= moving[2] && right.is_none_or(|r| b[0] < r[0]) {
                    right = Some(b);
                }
            }
            if let (Some(l), Some(r)) = (left, right) {
                let gap_left = moving[0] - l[2];
                let gap_right = r[0] - moving[2];
                let delta = (gap_right - gap_left) / 2.0;
                if delta.abs() <= reach {
                    dx = delta;
                    pair_x = Some((l, r));
                }
            }
        }
        if mask.1 {
            let mut above: Option<[f32; 4]> = None;
            let mut below: Option<[f32; 4]> = None;
            for &b in &self.boxes {
                if !overlaps(b[0], b[2], moving[0], moving[2]) {
                    continue;
                }
                if b[3] <= moving[1] && above.is_none_or(|a| b[3] > a[3]) {
                    above = Some(b);
                }
                if b[1] >= moving[3] && below.is_none_or(|bb| b[1] < bb[1]) {
                    below = Some(b);
                }
            }
            if let (Some(a), Some(b)) = (above, below) {
                let gap_above = moving[1] - a[3];
                let gap_below = b[1] - moving[3];
                let delta = (gap_below - gap_above) / 2.0;
                if delta.abs() <= reach {
                    dy = delta;
                    pair_y = Some((a, b));
                }
            }
        }
        let adjusted = [
            moving[0] + dx,
            moving[1] + dy,
            moving[2] + dx,
            moving[3] + dy,
        ];
        let mut segments = Vec::with_capacity(4);
        if let Some((l, r)) = pair_x {
            let cy = (adjusted[1] + adjusted[3]) / 2.0;
            if adjusted[0] - l[2] > 0.01 {
                segments.push([l[2], cy, adjusted[0], cy]);
            }
            if r[0] - adjusted[2] > 0.01 {
                segments.push([adjusted[2], cy, r[0], cy]);
            }
        }
        if let Some((a, b)) = pair_y {
            let cx = (adjusted[0] + adjusted[2]) / 2.0;
            if adjusted[1] - a[3] > 0.01 {
                segments.push([cx, a[3], cx, adjusted[1]]);
            }
            if b[1] - adjusted[3] > 0.01 {
                segments.push([cx, adjusted[3], cx, b[1]]);
            }
        }
        (adjusted, segments)
    }
}

#[cfg(test)]
mod snap_tests {
    use super::*;
    use crate::ai::Settings;
    use crate::app::command::Tool;
    use crate::app::tests::{rect_at, rt_for, state};
    use crate::scene::Element;
    use rune::{Key, KeyEvent, Mods};

    fn rect(id: &str, x: f32, y: f32, w: f32, h: f32) -> Element {
        // Element::new centres its default box on (x, y); pin the top-left and size after.
        let mut e = Element::new("rect", x, y);
        e.id = id.into();
        e.x = x;
        e.y = y;
        e.w = w;
        e.h = h;
        e
    }

    fn boxes_of(doc: &Document, excluded: &[&str]) -> Vec<(usize, [f32; 4])> {
        let set: HashSet<&str> = excluded.iter().copied().collect();
        all_candidate_boxes(doc, &set, false)
    }

    fn named<'a>(s: &'a AppState, id: &str) -> &'a Element {
        s.store
            .document
            .elements
            .iter()
            .find(|e| e.id == id)
            .unwrap_or_else(|| panic!("{id} is in the drawing"))
    }

    #[test]
    fn the_reach_is_six_screen_points_at_any_zoom() {
        assert_eq!(reach_for_zoom(1.0), 6.0);
        assert_eq!(reach_for_zoom(2.0), 3.0);
        assert_eq!(reach_for_zoom(0.5), 12.0);
        assert_eq!(
            reach_for_zoom(0.0),
            6.0,
            "a degenerate zoom falls back to zoom 1"
        );
        assert_eq!(reach_for_zoom(f32::NAN), 6.0);
        assert_eq!(reach_for_zoom(f32::INFINITY), 6.0);
    }

    #[test]
    fn candidates_leave_out_locked_hidden_containers_pins_and_off_scenes() {
        let mut locked = rect("locked", 0.0, 0.0, 10.0, 10.0);
        locked.locked = true;
        let mut hidden = rect("hidden", 20.0, 0.0, 10.0, 10.0);
        hidden.hidden = true;
        let frame = Element::new("frame", 40.0, 0.0);
        let lane = Element::new("lane", 60.0, 0.0);
        let mut pin = rect("pin", 80.0, 0.0, 10.0, 10.0);
        pin.pin = true;
        let scene = Element::new("scene", 100.0, 0.0);
        let plain = rect("plain", 120.0, 0.0, 10.0, 10.0);
        for e in [&locked, &hidden, &frame, &lane, &pin, &scene] {
            assert!(!is_candidate(e, false), "{} is not a candidate", e.id);
        }
        assert!(is_candidate(&plain, false));
        assert!(
            is_candidate(&scene, true),
            "a scene is a candidate only while the Scenes layer shows it"
        );
    }

    #[test]
    fn an_old_settings_file_without_smart_snap_defaults_it_on_and_false_stays_off() {
        let old: Settings = serde_json::from_str("{}").expect("old settings load");
        assert!(old.smart_snap, "missing means on, as snapping always was");
        let off: Settings =
            serde_json::from_str("{\"smart_snap\":false}").expect("stored setting loads");
        assert!(!off.smart_snap);
        assert!(Settings::default().smart_snap);
    }

    #[test]
    fn point_snapping_respects_the_handle_axes_and_the_reach() {
        let doc = Document {
            elements: vec![rect("b", 500.0, 600.0, 160.0, 100.0)],
            ..Document::default()
        };
        let boxes = boxes_of(&doc, &[]);
        let snap_x = SnapAxis::from_boxes(&boxes, false);
        let snap_y = SnapAxis::from_boxes(&boxes, true);
        let (p, sx, sy) = snap_point([497.0, 652.0], (true, false), &snap_x, &snap_y, 6.0);
        assert_eq!(p, [500.0, 652.0]);
        assert_eq!(sx, Some(500.0));
        assert_eq!(sy, None);
        let (p, sx, sy) = snap_point([480.0, 500.0], (true, true), &snap_x, &snap_y, 6.0);
        assert_eq!(p, [480.0, 500.0]);
        assert_eq!((sx, sy), (None, None));
    }

    #[test]
    fn a_rotated_neighbour_snaps_by_its_rotated_box() {
        let mut turned = rect("t", 150.0, 190.0, 100.0, 20.0);
        turned.rotation = 90.0;
        let doc = Document {
            elements: vec![turned],
            ..Document::default()
        };
        let boxes = boxes_of(&doc, &[]);
        let snap_x = SnapAxis::from_boxes(&boxes, false);
        let hit = snap_x.nearest(193.0).expect("a target on screen");
        assert!(
            (hit.delta - -3.0).abs() < 0.01,
            "193 is 3 from the rotated left edge at 190, got delta {}",
            hit.delta
        );
    }

    #[test]
    fn equal_spacing_centres_a_box_between_two_neighbours_and_shows_both_gaps() {
        let doc = Document {
            elements: vec![
                rect("l", 100.0, 300.0, 100.0, 100.0),
                rect("r", 500.0, 300.0, 100.0, 100.0),
            ],
            ..Document::default()
        };
        let index = SpacingIndex::from_boxes(&boxes_of(&doc, &[]));
        let (adjusted, segments) = index.adjust([303.0, 300.0, 403.0, 400.0], 6.0, (true, true));
        assert_eq!(adjusted, [300.0, 300.0, 400.0, 400.0]);
        assert_eq!(
            segments,
            vec![[200.0, 350.0, 300.0, 350.0], [400.0, 350.0, 500.0, 350.0]]
        );
        let (adjusted, segments) = index.adjust([300.0, 300.0, 400.0, 400.0], 6.0, (true, true));
        assert_eq!(adjusted[0], 300.0);
        assert_eq!(segments.len(), 2);
        let (adjusted, segments) = index.adjust([320.0, 300.0, 420.0, 400.0], 6.0, (true, false));
        assert_eq!(adjusted[0], 320.0);
        assert!(segments.is_empty(), "masked axes stay quiet");
    }

    #[test]
    fn equal_spacing_ignores_neighbours_in_other_rows() {
        let doc = Document {
            elements: vec![
                rect("l", 100.0, 300.0, 100.0, 100.0),
                rect("r", 500.0, 900.0, 100.0, 100.0),
            ],
            ..Document::default()
        };
        let index = SpacingIndex::from_boxes(&boxes_of(&doc, &[]));
        let (adjusted, segments) = index.adjust([303.0, 300.0, 403.0, 400.0], 6.0, (true, true));
        assert_eq!(
            adjusted[0], 303.0,
            "no right neighbour in this row: no spacing snap"
        );
        assert!(segments.is_empty());
    }

    #[test]
    fn resizing_snaps_the_dragged_edge_to_a_neighbour_and_commits_once() {
        let mut s = state();
        s.store.document.elements.push(rect_at("a", 300.0, 300.0));
        s.store.document.elements.push(rect_at("b", 500.0, 300.0));
        s.selected = vec!["a".into()];
        let mut rt = rt_for(s);
        rt.pointer_down(460.0, 400.0);
        rt.pointer_move(503.0, 430.0);
        rt.frame(0.016);
        let a = named(&rt.state, "a");
        assert_eq!(a.x + a.w, 500.0, "the right edge lands on b");
        assert!(
            rt.state
                .snap_guides
                .iter()
                .any(|g| g[0] == 500.0 && g[2] == 500.0),
            "a vertical guide shows the alignment: {:?}",
            rt.state.snap_guides
        );
        rt.pointer_up(503.0, 430.0);
        rt.frame(0.02);
        assert!(rt.state.snap_guides.is_empty(), "guides go at release");
        assert!(rt.state.store.undo(), "the resize is one undo step");
        assert_eq!(named(&rt.state, "a").w, 160.0);
    }

    #[test]
    fn drawing_a_shape_snaps_its_dragged_corners_to_a_neighbour() {
        let mut s = state();
        s.store.document.elements.push(rect_at("b", 500.0, 260.0));
        s.tool = Tool::Rect;
        let mut rt = rt_for(s);
        rt.pointer_down(300.0, 300.0);
        rt.pointer_move(450.0, 340.0);
        rt.pointer_move(497.0, 380.0);
        rt.frame(0.016);
        let drawn_id = rt
            .state
            .store
            .document
            .elements
            .last()
            .expect("the new shape")
            .id
            .clone();
        let drawn = named(&rt.state, &drawn_id);
        assert_eq!(
            drawn.x + drawn.w,
            500.0,
            "the dragged right edge lands on b"
        );
        assert_eq!(drawn.y, 300.0);
        assert!(
            rt.state.snap_guides.iter().any(|g| g[0] == 500.0),
            "a guide shows the snap while drawing: {:?}",
            rt.state.snap_guides
        );
        rt.pointer_up(497.0, 380.0);
        rt.frame(0.02);
        assert!(rt.state.store.undo(), "the drawn shape is one undo step");
        assert!(
            rt.state
                .store
                .document
                .elements
                .iter()
                .all(|e| e.id != drawn_id),
            "undo removes the drawn shape"
        );
    }

    #[test]
    fn turning_smart_snap_off_frees_a_move_and_alt_bypasses_it_for_one_drag() {
        let mut s = state();
        s.store.document.elements.push(rect_at("a", 300.0, 300.0));
        s.store.document.elements.push(rect_at("b", 500.0, 600.0));
        s.set_smart_snap(false);
        s.selected = vec!["a".into()];
        let mut rt = rt_for(s);
        rt.pointer_down(380.0, 350.0);
        rt.pointer_move(423.0, 350.0);
        rt.frame(0.016);
        assert_eq!(named(&rt.state, "a").x, 343.0, "no snap while off");
        assert!(rt.state.snap_guides.is_empty());
        rt.pointer_up(423.0, 350.0);
        rt.frame(0.02);
        drop(rt);
        let mut s = state();
        s.store.document.elements.push(rect_at("a", 300.0, 300.0));
        s.store.document.elements.push(rect_at("b", 500.0, 600.0));
        s.selected = vec!["a".into()];
        let mut rt = rt_for(s);
        // Alt held from the press: the drag duplicates a (existing behaviour) and, with
        // Alt still held, moves free instead of snapping the duplicate's right edge
        // (503 unsnapped, 500 would be the snap) onto b. Pressing Alt only mid-drag is
        // the same bypass branch; the test runtime ends a drag on a mid-drag modifier
        // change, so this drives the branch through the duplicate drag instead.
        rt.physical_input(rune::PhysicalInput::Modifiers(Mods {
            alt: true,
            ..Mods::default()
        }));
        rt.pointer_down(380.0, 350.0);
        rt.pointer_move(423.0, 350.0);
        rt.frame(0.016);
        let duplicate = rt
            .state
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id != "a" && e.id != "b")
            .expect("the Alt press duplicated a");
        assert_eq!(
            duplicate.x, 343.0,
            "Alt held: the duplicate moves free, unsnapped"
        );
        assert_eq!(named(&rt.state, "a").x, 300.0, "the original stays put");
        assert!(rt.state.snap_guides.is_empty());
        rt.physical_input(rune::PhysicalInput::Modifiers(Mods::default()));
        rt.pointer_up(423.0, 350.0);
        rt.frame(0.02);
    }

    #[test]
    fn a_locked_neighbour_is_not_snapped_to() {
        let mut s = state();
        s.store.document.elements.push(rect_at("a", 300.0, 300.0));
        let mut b = rect_at("b", 500.0, 600.0);
        b.locked = true;
        s.store.document.elements.push(b);
        s.selected = vec!["a".into()];
        let mut rt = rt_for(s);
        rt.pointer_down(380.0, 350.0);
        rt.pointer_move(423.0, 350.0);
        rt.frame(0.016);
        assert_eq!(
            named(&rt.state, "a").x,
            343.0,
            "a locked neighbour attracts nothing"
        );
        assert!(rt.state.snap_guides.is_empty());
        rt.pointer_up(423.0, 350.0);
        rt.frame(0.02);
    }

    #[test]
    fn moving_between_two_neighbours_snaps_to_equal_gaps() {
        let mut s = state();
        // Neighbours sit 20 lower so no top/centre/bottom alignment is within reach
        // on Y: only equal spacing on X can fire.
        s.store
            .document
            .elements
            .push(rect("l", 100.0, 320.0, 100.0, 100.0));
        s.store
            .document
            .elements
            .push(rect("m", 300.0, 300.0, 100.0, 100.0));
        s.store
            .document
            .elements
            .push(rect("r", 500.0, 320.0, 100.0, 100.0));
        s.selected = vec!["m".into()];
        let mut rt = rt_for(s);
        rt.pointer_down(350.0, 350.0);
        rt.pointer_move(353.0, 350.0);
        rt.frame(0.016);
        assert_eq!(named(&rt.state, "m").x, 300.0, "the gaps are equal again");
        assert_eq!(
            rt.state.snap_guides,
            vec![[200.0, 350.0, 300.0, 350.0], [400.0, 350.0, 500.0, 350.0]],
            "both spacing segments show"
        );
        rt.pointer_up(353.0, 350.0);
        rt.frame(0.02);
        assert!(
            rt.state.snap_guides.is_empty(),
            "spacing guides go at release"
        );
    }

    #[test]
    fn the_reach_shrinks_with_zoom_so_a_far_drag_does_not_snap() {
        let mut s = state();
        s.store.document.viewport.zoom = 2.0;
        s.store.document.elements.push(rect_at("a", 300.0, 300.0));
        s.store.document.elements.push(rect_at("b", 500.0, 600.0));
        s.selected = vec!["a".into()];
        let mut rt = rt_for(s);
        rt.pointer_down(700.0, 700.0);
        rt.pointer_move(770.0, 700.0);
        rt.frame(0.016);
        assert_eq!(
            named(&rt.state, "a").x,
            335.0,
            "10 screen points away: no snap"
        );
        assert!(rt.state.snap_guides.is_empty());
        rt.pointer_up(770.0, 700.0);
        rt.frame(0.02);
    }

    #[test]
    fn alt_shift_n_toggles_smart_snap() {
        let s = state();
        assert!(s.settings.smart_snap);
        let mut rt = rt_for(s);
        rt.key(KeyEvent {
            key: Key::Text("n".into()),
            mods: Mods {
                alt: true,
                shift: true,
                ..Mods::default()
            },
        });
        rt.frame(0.02);
        assert!(!rt.state.settings.smart_snap, "Alt+Shift+N turns it off");
        assert_eq!(rt.state.status, "Smart snap off");
        rt.key(KeyEvent {
            key: Key::Text("n".into()),
            mods: Mods {
                alt: true,
                shift: true,
                ..Mods::default()
            },
        });
        rt.frame(0.02);
        assert!(rt.state.settings.smart_snap, "and back on");
    }
}
