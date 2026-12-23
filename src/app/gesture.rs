//! Pointer gestures and viewport changes: selection, drawing, resizing, erasing and panning.
use super::annotate;
use super::command::Tool;
use super::headless::fitted;
use super::selection::{self, HANDLES, Handle};
use super::smart_grid;
use super::snapping::{self, set_point_guides, snap_point};
use super::{AppState, Modal, Popover};
use crate::geometry::{self, Point};
use crate::scene::{Arrowhead, Author, Bindings, Brush, Document, Element, Viewport};
use crate::spatial::DocCache;
use rune::{Cursor, Drag, Phase, WheelEvent};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// How close, in world units, an arrow end must be to a timeline milestone to snap to it.
const MARK_SNAP: f32 = 14.0;

const MAX_PEN_POINTS: usize = 50_000;
// Even the largest validated world coordinates must fit in a small editor window.
const ZOOM: std::ops::RangeInclusive<f32> = 0.00001..=4.0;
/// Room left around content fitted into the unobstructed rect (see
/// `AppState::unobstructed_canvas_rect`), which is already clear of the panels.
const FIT_MARGIN: f32 = 16.0;
/// Automatic fit-on-open gets slightly more breathing room than an explicit Fit,
/// and never magnifies a small drawing past 100% (1 world unit per logical point).
const OPEN_FIT_MARGIN: f32 = 24.0;
const OPEN_FIT_MAX_ZOOM: f32 = 1.0;
/// Screen-point reach of a resize, rotate or connector-endpoint handle.
const HANDLE_REACH: f32 = 10.0;
/// Smart-snap reach lives in snapping.rs as a screen-point constant; every gesture
/// converts it with snapping::reach_for_zoom, so the reach tracks the zoom.
/// How far (world units, counted along each axis) a connector press may travel and still count as a click.
const CONNECTOR_DRAG: f32 = 5.0;
/// How long a pause at the end of a pen stroke asks for hold-to-snap recognition. Only
/// consulted when the persisted `hold_to_shape` opt-in is on (Settings > Drawing & input);
/// by default a held stroke stays freehand.
const HOLD_MS: u32 = 420;
/// Screen-space distance, in window points counted along each axis, a pen point must move
/// from the last recorded point to be kept. Keeping the reach on screen (like the laser
/// trail's) means a tiny mark at high zoom still records its points, while the same world
/// movement at low zoom does not pile up points the eye cannot separate.
const PEN_POINT_SCREEN_DISTANCE: f32 = 1.0;
/// How long a laser point stays visible before it has fully faded.
pub(super) const LASER_LIFETIME: std::time::Duration = std::time::Duration::from_millis(650);

/// Whether a laser point at `world` is far enough from the last trail point (`last`) to be kept:
/// more than 0.75 window points apart at `zoom`, so a slow drag does not pile points up.
pub(super) fn laser_point_is_far(last: Option<Point>, world: Point, zoom: f32) -> bool {
    last.is_none_or(|last| {
        (last[0] - world[0]).abs() * zoom + (last[1] - world[1]).abs() * zoom > 0.75
    })
}

/// Whether a pen point at `world` is far enough from the last recorded point (`last`) to be
/// kept: more than [`PEN_POINT_SCREEN_DISTANCE`] window points apart at `zoom`, counted along
/// each axis. A degenerate zoom (non-finite or not positive) falls back to zoom 1, as the
/// smart-snap reach does.
pub(super) fn pen_point_is_far(last: Option<Point>, world: Point, zoom: f32) -> bool {
    let zoom = if zoom.is_finite() && zoom > 0.0 {
        zoom
    } else {
        1.0
    };
    last.is_none_or(|last| {
        ((last[0] - world[0]).abs() + (last[1] - world[1]).abs()) * zoom > PEN_POINT_SCREEN_DISTANCE
    })
}

/// What a chart's double-click lands on (`AppState::chart_double_click_at`).
enum ChartDoubleClick {
    Title,
    AxisTitle(&'static str, [f32; 4]),
    Legend(String),
}

/// Drag-start facts that keep moving a selection cheap on a large drawing: the moving
/// elements by index, their union box, and the sorted neighbour coordinates to snap to. Built
/// once when the drag begins, so no frame scans the whole document.
pub(super) struct MoveCache {
    /// Index into `document.elements` and the element's `(x, y)` when the drag began.
    moving: Vec<(usize, f32, f32)>,
    /// Indices of moving elements, pre-sorted in `render::paint_order`.
    moving_indices: Vec<usize>,
    /// Indices of bound connectors and pins not in `moving_indices`, pre-sorted in `render::paint_order`.
    dependent_indices: Vec<usize>,
    /// The union `[left, top, right, bottom]` of the moving boxes at drag start.
    bounds: [f32; 4],
    /// The first selected id's drag-start position, which Ctrl grid snapping follows.
    anchor: Option<(f32, f32)>,
    /// Neighbour coordinates to snap the left, centre and right edges against.
    snap_x: SnapAxis,
    /// The same for the top, centre and bottom edges.
    snap_y: SnapAxis,
    /// Candidate boxes for equal-spacing feedback, from the same drag-start query.
    spacing: snapping::SpacingIndex,
    /// Whether a connector or pin is bound to a moving element (or this is an Alt-drag duplicate).
    /// Its route or mark then changes as the host moves, so a commit is needed per drag step.
    dependents: bool,
    /// Whether any currently selected element is a connector (whose selection handles move with
    /// its reshaped endpoints instead of riding a rigid screen delta).
    selected_has_connector: bool,
    /// True only for Alt-drag duplicates, whose newly inserted elements do not exist in `before`.
    alt_duplicate: bool,
    /// Unique snapshot key (with high bit set) identifying the immutable `before` document for
    /// O(1) `DocCache::cached_for_key` lookups during the drag.
    before_key: u64,
    /// Start bounds of the selected elements, by index into the document this cache was
    /// built from, for the selection outlines: reading them is O(1) per selected element
    /// instead of resolving every bound through a fresh index each frame.
    sel_bounds: HashMap<usize, [f32; 4]>,
    /// Moving and dependent indices as one set, for the same per-element membership
    /// questions in the selection outlines.
    affected_set: HashSet<usize>,
}

impl MoveCache {
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn new(document: &Document, ids: &[String], scenes_on: bool) -> Self {
        Self::new_in_view(document, ids, ids, scenes_on, None, 0)
    }

    pub(super) fn new_in_view(
        document: &Document,
        ids: &[String],
        selected: &[String],
        scenes_on: bool,
        visible_world: Option<[f32; 4]>,
        before_key: u64,
    ) -> Self {
        let moving_ids: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let selected_ids: HashSet<&str> = selected.iter().map(String::as_str).collect();
        let anchor = ids
            .first()
            .and_then(|id| document.elements.iter().find(|e| &e.id == id))
            .map(|e| (e.x, e.y));
        let mut moving = Vec::with_capacity(moving_ids.len());
        let (mut l, mut t, mut r, mut b) = (
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        );
        let mut selected_has_connector = false;
        for (index, e) in document.elements.iter().enumerate() {
            if selected_ids.contains(e.id.as_str()) && geometry::is_connector(e) {
                selected_has_connector = true;
            }
            if !moving_ids.contains(e.id.as_str()) {
                continue;
            }
            moving.push((index, e.x, e.y));
            l = l.min(e.x);
            t = t.min(e.y);
            r = r.max(e.x + e.w);
            b = b.max(e.y + e.h);
        }
        let bounds = if moving.is_empty() {
            [0.0; 4]
        } else {
            [l, t, r, b]
        };
        let mut moving_indices = Vec::with_capacity(moving.len());
        for i in crate::render::paint_order(document) {
            if moving_ids.contains(document.elements[i].id.as_str()) {
                moving_indices.push(i);
            }
        }
        let dependent_indices = dependent_indices(document, &moving_ids);
        let dependents = !dependent_indices.is_empty();
        let affected_set: HashSet<usize> = moving_indices
            .iter()
            .copied()
            .chain(dependent_indices.iter().copied())
            .collect();
        let boxes = if let Some(rect) = visible_world {
            let query_rect = if moving.is_empty() {
                rect
            } else {
                [
                    rect[0].min(bounds[0]),
                    rect[1].min(bounds[1]),
                    rect[2].max(bounds[2]),
                    rect[3].max(bounds[3]),
                ]
            };
            let mut nearby = Vec::new();
            let doc_cache =
                DocCache::cached_for_key(document, (before_key != 0).then_some(before_key));
            doc_cache.query_rect(query_rect, &mut nearby);
            snapping::candidate_boxes(document, &nearby, &moving_ids, scenes_on, &doc_cache)
        } else {
            snapping::all_candidate_boxes(document, &moving_ids, scenes_on)
        };
        let snap_x = SnapAxis::from_boxes(&boxes, false);
        let snap_y = SnapAxis::from_boxes(&boxes, true);
        let spacing = snapping::SpacingIndex::from_boxes(&boxes);
        Self {
            moving,
            moving_indices,
            dependent_indices,
            bounds,
            anchor,
            snap_x,
            snap_y,
            spacing,
            dependents,
            selected_has_connector,
            alt_duplicate: false,
            before_key,
            sel_bounds: sel_bounds_for(document, (before_key != 0).then_some(before_key), selected),
            affected_set,
        }
    }
}

/// The indices, in paint order, of the connectors and pins bound to one of 'anchor_ids'
/// that are not themselves anchors: they reshape as their host moves, so a manipulation
/// redraws them itself instead of leaving them in the frozen tiles.
fn dependent_indices(document: &Document, anchor_ids: &HashSet<&str>) -> Vec<usize> {
    let mut out = Vec::new();
    for i in crate::render::paint_order(document) {
        let e = &document.elements[i];
        if anchor_ids.contains(e.id.as_str()) {
            continue;
        }
        let bound = e.bindings.as_ref().is_some_and(|bindings| {
            bindings
                .start_id
                .as_deref()
                .is_some_and(|id| anchor_ids.contains(id))
                || bindings
                    .end_id
                    .as_deref()
                    .is_some_and(|id| anchor_ids.contains(id))
        });
        if bound && (geometry::is_connector(e) || e.pin) {
            out.push(i);
        }
    }
    out
}

/// Start bounds of 'selected' in 'document', by index: painted bounds for path elements
/// from the cached spatial index, the plain box for everything else — exactly what the
/// selection outlines draw at rest. Built once at drag start so no drag frame resolves
/// bounds for elements the gesture does not touch.
fn sel_bounds_for(
    document: &Document,
    before_key: Option<u64>,
    selected: &[String],
) -> HashMap<usize, [f32; 4]> {
    let mut out = HashMap::new();
    if selected.is_empty() {
        return out;
    }
    let chosen: HashSet<&str> = selected.iter().map(String::as_str).collect();
    let cache = DocCache::cached_for_key(document, before_key);
    for (index, e) in document.elements.iter().enumerate() {
        if !chosen.contains(e.id.as_str()) {
            continue;
        }
        let bounds = if geometry::is_path(e) {
            cache.bounds_of(index)
        } else {
            [e.x, e.y, e.x + e.w, e.y + e.h]
        };
        out.insert(index, bounds);
    }
    out
}

/// Drag-start facts for a non-Move manipulation (resize, rotate, connector-endpoint drag,
/// new-shape drag): the tiles keep the immutable 'before' document under its unique
/// snapshot key, and only 'affected' elements — the ones being edited plus the bound
/// connectors and pins that reshape with them — are redrawn each frame. Unchanged
/// background tiles therefore keep their keys across the whole drag, whichever gesture
/// is running; only the affected set is re-rendered per tick.
pub(super) struct ActiveEdit {
    /// Unique snapshot key (with high bit set) identifying 'before' for
    /// 'DocCache::cached_for_key' and the tiles' content gate.
    before_key: u64,
    /// Paint-ordered indices into the live document drawn by the active layer. Indices
    /// address 'before' and the live document alike (manipulations mutate in place),
    /// except a ShapeDrag's sole index, which addresses the appended live element.
    affected: Vec<usize>,
    /// The affected ids that exist in 'before': excluded from the frozen tiles. A
    /// ShapeDrag's new element is absent from 'before', so it never appears here.
    exclude_ids: Vec<String>,
    /// 'affected' as a set, for per-element membership questions in the selection outlines.
    affected_set: HashSet<usize>,
    /// Start bounds of the selected elements, by index (see 'sel_bounds_for').
    sel_bounds: HashMap<usize, [f32; 4]>,
}

impl ActiveEdit {
    /// The edit for elements 'edited_ids' of 'before' plus every connector or pin bound
    /// to one of them, in paint order.
    fn for_edited(
        before: &Document,
        before_key: u64,
        edited_ids: &HashSet<String>,
        selected: &[String],
    ) -> Self {
        let edited: HashSet<&str> = edited_ids.iter().map(String::as_str).collect();
        let mut affected: Vec<usize> = before
            .elements
            .iter()
            .enumerate()
            .filter(|(_, e)| edited.contains(e.id.as_str()))
            .map(|(i, _)| i)
            .collect();
        affected.extend(dependent_indices(before, &edited));
        // Descendants (a frame's children, marks over a card) are not edited, but they
        // paint above their edited ancestor: redrawn with it, in paint order, they keep
        // their place over its new box instead of staying frozen underneath it.
        let descendant_ids: HashSet<String> =
            selection::with_descendants(before, &edited_ids.iter().cloned().collect::<Vec<_>>())
                .into_iter()
                .collect();
        let taken: HashSet<usize> = affected.iter().copied().collect();
        affected.extend(
            before
                .elements
                .iter()
                .enumerate()
                .filter(|(i, e)| descendant_ids.contains(&e.id) && !taken.contains(i))
                .map(|(i, _)| i),
        );
        let rank: HashMap<usize, usize> = crate::render::paint_order(before)
            .into_iter()
            .enumerate()
            .map(|(rank, i)| (i, rank))
            .collect();
        affected.sort_unstable_by_key(|&i| rank.get(&i).copied().unwrap_or(usize::MAX));
        let exclude_ids = affected
            .iter()
            .filter_map(|&i| before.elements.get(i).map(|e| e.id.clone()))
            .collect();
        let affected_set = affected.iter().copied().collect();
        Self {
            before_key,
            affected,
            exclude_ids,
            affected_set,
            sel_bounds: sel_bounds_for(before, Some(before_key), selected),
        }
    }

    /// The edit for a shape being created: it exists only in the live document, so the
    /// frozen background needs no exclusions and the layer draws its one index.
    fn for_new_shape(
        before: &Document,
        before_key: u64,
        live_index: usize,
        selected: &[String],
    ) -> Self {
        Self {
            before_key,
            affected: vec![live_index],
            exclude_ids: Vec::new(),
            affected_set: HashSet::from([live_index]),
            sel_bounds: sel_bounds_for(before, Some(before_key), selected),
        }
    }
}
/// One axis of a move's snap targets: every neighbour's start, centre and end, sorted and
/// deduplicated. Each coordinate keeps the place of the first neighbour that supplied it, so a
/// tie between two equally close targets still picks the one the old scan over every element did.
pub(super) struct SnapAxis(Vec<(f32, u32)>);

/// A snap coordinate found for one axis.
#[derive(Clone, Copy)]
pub(super) struct SnapHit {
    pub(super) delta: f32,
    pub(super) distance: f32,
    pub(super) order: u32,
}

impl SnapAxis {
    /// Builds an axis from candidate (index, AABB) pairs, as snapping::candidate_boxes returns.
    /// The AABB is the rotated box where the element is rotated, unlike the stored box.
    pub(super) fn from_boxes(boxes: &[(usize, [f32; 4])], vertical: bool) -> Self {
        let mut at: Vec<(f32, u32)> = Vec::with_capacity(boxes.len() * 3);
        for &(index, b) in boxes {
            let (start, size) = if vertical {
                (b[1], b[3] - b[1])
            } else {
                (b[0], b[2] - b[0])
            };
            let place = (index * 3) as u32;
            at.push((start, place));
            at.push((start + size / 2.0, place + 1));
            at.push((start + size, place + 2));
        }
        at.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        at.dedup_by(|a, b| a.0.total_cmp(&b.0).is_eq());
        Self(at)
    }

    /// The closest coordinate to value. A tie picks the coordinate whose candidate comes
    /// first in the document, as the old full scan did.
    pub(super) fn nearest(&self, value: f32) -> Option<SnapHit> {
        let at = self
            .0
            .partition_point(|(target, _)| target.total_cmp(&value).is_lt());
        let lower = at.checked_sub(1).and_then(|i| self.0.get(i)).copied();
        let upper = self.0.get(at).copied();
        [lower, upper]
            .into_iter()
            .flatten()
            .map(|(target, order)| SnapHit {
                delta: target - value,
                distance: (target - value).abs(),
                order,
            })
            .reduce(|a, b| {
                if b.distance < a.distance || (b.distance == a.distance && b.order < a.order) {
                    b
                } else {
                    a
                }
            })
    }

    /// The snap for one axis: the moving box start, centre and end against the candidates.
    /// Returns how far to move, how close the match was, and which moving slot (0, 1, 2)
    /// snapped. Ties keep the earliest target, then the earliest moving edge, matching the old
    /// nested scan exactly.
    pub(super) fn best(&self, values: [f32; 3], reach: f32) -> Option<(f32, f32, usize)> {
        values
            .into_iter()
            .enumerate()
            .filter_map(|(slot, value)| self.nearest(value).map(|hit| (hit, slot)))
            .filter(|(hit, _)| hit.distance <= reach)
            .min_by(|(a, a_slot), (b, b_slot)| {
                a.distance
                    .total_cmp(&b.distance)
                    .then_with(|| a.order.cmp(&b.order))
                    .then_with(|| a_slot.cmp(b_slot))
            })
            .map(|(hit, slot)| (hit.delta, hit.distance, slot))
    }
}

pub(super) enum Gesture {
    /// Clicking a link badge or Ctrl/Cmd+clicking a linked element.
    LinkClick {
        element_id: String,
        start_screen: [f32; 2],
        moved: bool,
    },
    Move {
        before: Document,
        ids: Vec<String>,
        origin: [f32; 2],
        cache: MoveCache,
    },
    Marquee {
        start: [f32; 2],
        current: [f32; 2],
        additive: bool,
    },
    /// Marking a region for Tidy or AI with the Region tool.
    Region {
        start: [f32; 2],
        current: [f32; 2],
    },
    /// Marking a scene with the Scene tool: 16:10 unless `free` (Shift held). See scene_edit.rs.
    Scene {
        start: [f32; 2],
        current: [f32; 2],
        free: bool,
    },
    Resize {
        before: Document,
        active: ActiveEdit,
        snap_x: SnapAxis,
        snap_y: SnapAxis,
        /// The elements to rescale, by index, with the copy each frame starts from.
        moving: Vec<(usize, Element)>,
        handle: Handle,
        bounds0: [f32; 4],
        rotation0: f32,
    },
    Rotate {
        before: Document,
        active: ActiveEdit,
        /// The elements to turn, by index, with the copy each frame starts from.
        moving: Vec<(usize, Element)>,
        pivot: [f32; 2],
        start_angle: f32,
    },
    ConnectorPoint {
        before: Document,
        active: ActiveEdit,
        id: String,
        end: bool,
        /// Latest raw pointer position, for the port-dot overlay.
        current: Point,
        /// Whether Alt is held, which turns port snapping off.
        alt_held: bool,
    },
    /// Dragging a node inside a selected diagram block; writes its placed fraction on release.
    DiagramNode {
        before: Document,
        active: ActiveEdit,
        block_id: String,
        node_id: String,
        /// Pointer minus node centre when the drag began, in world units.
        grab: [f32; 2],
        start: Point,
        moved: bool,
    },
    /// Dragging a message inside a selected UML sequence reorders its source line.
    SequenceMessage {
        before: Document,
        active: ActiveEdit,
        id: String,
        message: usize,
        start: Point,
        moved: bool,
    },
    /// Dragging a smart elbow's interior segment handle to pin that segment on the grid.
    PinSegment {
        before: Document,
        active: ActiveEdit,
        id: String,
        segment: usize,
        horizontal: bool,
        /// Route vertices at drag start, in world units.
        route0: Vec<Point>,
        origin: Point,
        /// Grid step the segment snaps to (style `grid_step`, or the document grid).
        step: f32,
        /// Shift last applied to the live segment, in world units.
        shift: f32,
        /// Whether the pointer travelled past the drag threshold.
        moved: bool,
    },
    /// Dragging a curved or straight connector directly on its line or midpoint to bend it.
    BendConnector {
        before: Document,
        active: ActiveEdit,
        id: String,
        /// Route vertices at drag start in world coordinates.
        points0: Vec<Point>,
        /// Index of the vertex being dragged (already inserted if `insert` was true).
        index: usize,
        origin: Point,
        moved: bool,
    },
    Stroke(Pen),
    Connector {
        kind: &'static str,
        start: [f32; 2],
        raw_start: [f32; 2],
        current: [f32; 2],
        start_id: Option<String>,
        start_port: Option<String>,
        start_anchor: Option<crate::scene::Anchor>,
        alt_held: bool,
    },
    ShapeDrag {
        before: Document,
        active: ActiveEdit,
        id: String,
        start: [f32; 2],
        snap_x: SnapAxis,
        snap_y: SnapAxis,
    },
    Erase {
        source: StrokeSource,
        started: Instant,
        start_screen: [f32; 2],
        before: Document,
        partial: bool,
        path: Vec<Point>,
        removed: std::collections::HashSet<String>,
    },
    /// A drag with the Laser pointer: it only records the fading trail. It never pans the view,
    /// which is why it does not use `Pan` (that gesture moves the paper like the hand tool).
    Laser,
    Pan {
        last: [f32; 2],
    },
    /// A press with the Pin tool. A release close to it places a pin there.
    Pin {
        start: Point,
    },
    /// A press with the Callout tool. A release that moved places a callout from the press to it.
    Callout {
        start: Point,
    },
    /// A drag with the image tool over the selected picture.
    Image {
        mode: super::annotate::Mode,
        image: String,
        start: Point,
        current: Point,
    },
    /// Dragging a Shapes panel tile towards the canvas: inserts that stencil at `at` (world)
    /// when released, or cancels when Esc is pressed.
    ShapeDrop {
        pack: String,
        id: String,
        at: Point,
    },
}

/// One end of a connector being placed: where it sits and what it is bound to.
#[derive(Clone, Debug, Default)]
pub(super) struct ConnectorAttach {
    pub at: Point,
    pub id: Option<String>,
    pub port: Option<String>,
    pub anchor: Option<crate::scene::Anchor>,
}

/// A connector whose first click has been made. Its second click ends it; Esc or a tool change cancels it.
#[derive(Clone)]
pub(super) struct PendingConnector {
    kind: &'static str,
    start: Point,
    raw_start: Point,
    start_id: Option<String>,
    start_port: Option<String>,
    start_anchor: Option<crate::scene::Anchor>,
    alt_held: bool,
}

/// A connector being placed, for its preview: a waiting click's line to the pointer, and the
/// shapes it would bind to at either end.
pub struct ConnectorDraft {
    /// Whether this is a waiting click's connector, drawn to the pointer, rather than a drag's.
    pub pending: bool,
    pub start: Point,
    pub end: Point,
    /// The raw pointer world point, before port snapping moved the drawn end.
    pub pointer: Point,
    pub start_id: Option<String>,
    pub end_id: Option<String>,
    pub start_port: Option<String>,
    pub end_port: Option<String>,
    /// Whether Alt is held, so port snapping is off.
    pub alt: bool,
}

/// Which input stream owns an active freehand stroke or erase gesture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StrokeSource {
    Pointer,
    Stylus { device_id: u16 },
}

/// The shape a held pen stroke would become on release, when hold-to-shape is opted in
/// (or when Shift is held at release): the recognised kind, its world bounds `[left, top,
/// right, bottom]`, for `"line"` its exact `[start, end]` endpoints, and for `"triangle"` /
/// `"freeform"` its world-space outline preview vertices.
pub struct HoldShapeCandidate {
    pub kind: &'static str,
    pub bounds: [f32; 4],
    pub line: Option<[Point; 2]>,
    pub polygon: Option<Vec<Point>>,
    pub closed: bool,
}

/// A pen stroke as it happened.
pub(super) struct Pen {
    source: StrokeSource,
    started: Instant,
    start_x_time_ms: Option<u32>,
    start_screen: [f32; 2],
    points: Vec<Point>,
    time_ms: Vec<u32>,
    /// Pressure per point, from 0 to 1, when the device reports it.
    pressure: Vec<f32>,
    /// Pen tilt per point, each axis from -1 to 1, when the device reports it.
    tilt: Vec<[f32; 2]>,
    last_pressure: Option<f32>,
    last_tilt: Option<[f32; 2]>,
    highlighter: bool,
    smooth: bool,
    shift_held: bool,
    alt_held: bool,
}

impl Pen {
    fn start(
        at: Point,
        screen: [f32; 2],
        highlighter: bool,
        smooth: bool,
        mods: rune::Mods,
    ) -> Self {
        Self {
            source: StrokeSource::Pointer,
            started: Instant::now(),
            start_x_time_ms: None,
            start_screen: screen,
            points: vec![at],
            time_ms: vec![0],
            pressure: Vec::new(),
            tilt: Vec::new(),
            last_pressure: None,
            last_tilt: None,
            highlighter,
            smooth,
            shift_held: mods.shift,
            alt_held: mods.alt,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn start_stylus(
        at: Point,
        screen: [f32; 2],
        device_id: u16,
        time_ms: u32,
        pressure: Option<f32>,
        tilt: Option<[f32; 2]>,
        highlighter: bool,
        smooth: bool,
        mods: rune::Mods,
    ) -> Self {
        let mut p = Self {
            source: StrokeSource::Stylus { device_id },
            started: Instant::now(),
            start_x_time_ms: Some(time_ms),
            start_screen: screen,
            points: vec![at],
            time_ms: vec![0],
            pressure: Vec::new(),
            tilt: Vec::new(),
            last_pressure: None,
            last_tilt: None,
            highlighter,
            smooth,
            shift_held: mods.shift,
            alt_held: mods.alt,
        };
        if let Some(val) = pressure.filter(|v| v.is_finite()) {
            let val = val.clamp(0.0, 1.0);
            p.last_pressure = Some(val);
            p.pressure.push(val);
        }
        if let Some(t) = tilt.filter(|t| t[0].is_finite() && t[1].is_finite()) {
            let t = [t[0].clamp(-1.0, 1.0), t[1].clamp(-1.0, 1.0)];
            p.last_tilt = Some(t);
            p.tilt.push(t);
        }
        p
    }

    fn move_to(&mut self, at: Point, zoom: f32, mods: rune::Mods) -> bool {
        self.shift_held = mods.shift;
        self.alt_held = mods.alt;
        let far = pen_point_is_far(self.points.last().copied(), at, zoom);
        if far && self.points.len() < MAX_PEN_POINTS {
            self.points.push(at);
            let ms = self.started.elapsed().as_millis();
            self.time_ms.push(u32::try_from(ms).unwrap_or(u32::MAX));
            return true;
        }
        false
    }

    fn move_stylus(
        &mut self,
        at: Point,
        zoom: f32,
        time_ms: u32,
        pressure: Option<f32>,
        tilt: Option<[f32; 2]>,
        mods: rune::Mods,
    ) -> bool {
        self.shift_held = mods.shift;
        self.alt_held = mods.alt;
        if let Some(val) = pressure.filter(|v| v.is_finite()) {
            let val = val.clamp(0.0, 1.0);
            self.last_pressure = Some(val);
            if self.pressure.is_empty() && !self.points.is_empty() {
                self.pressure.resize(self.points.len(), val);
            }
        }
        if let Some(t) = tilt.filter(|t| t[0].is_finite() && t[1].is_finite()) {
            let t = [t[0].clamp(-1.0, 1.0), t[1].clamp(-1.0, 1.0)];
            self.last_tilt = Some(t);
            if self.tilt.is_empty() && !self.points.is_empty() {
                self.tilt.resize(self.points.len(), t);
            }
        }
        let far = pen_point_is_far(self.points.last().copied(), at, zoom);
        if far && self.points.len() < MAX_PEN_POINTS {
            self.points.push(at);
            let base = self.start_x_time_ms.get_or_insert(time_ms);
            let rel = time_ms.wrapping_sub(*base);
            let last_t = self.time_ms.last().copied().unwrap_or(0);
            self.time_ms.push(rel.max(last_t));
            if let Some(val) = self.last_pressure {
                if self.pressure.len() + 1 == self.points.len() {
                    self.pressure.push(val);
                } else {
                    self.pressure.resize(self.points.len(), val);
                }
            }
            if let Some(t) = self.last_tilt {
                if self.tilt.len() + 1 == self.points.len() {
                    self.tilt.push(t);
                } else {
                    self.tilt.resize(self.points.len(), t);
                }
            }
            return true;
        }
        false
    }

    /// Whether the pointer stayed still long enough before release to ask for hold-to-snap.
    fn held_at_end(&self) -> bool {
        let elapsed = u32::try_from(self.started.elapsed().as_millis()).unwrap_or(u32::MAX);
        self.time_ms
            .last()
            .is_some_and(|last| elapsed.saturating_sub(*last) >= HOLD_MS)
    }

    /// The finished stroke, exactly as recorded.
    fn element(self, defaults: &super::command::Defaults) -> Element {
        let low = |k: usize| {
            self.points
                .iter()
                .map(|p| p[k])
                .fold(f32::INFINITY, f32::min)
        };
        let high = |k: usize| {
            self.points
                .iter()
                .map(|p| p[k])
                .fold(f32::NEG_INFINITY, f32::max)
        };
        let (x, y) = (low(0), low(1));
        let mut e = Element::new("freehand", x, y);
        (e.x, e.y, e.w, e.h) = (x, y, high(0) - x, high(1) - y);
        // A tap is a one-point stroke: keep that single point, but give it a non-degenerate
        // 1-unit box so selection, bounds and hit tests have something to hold.
        if self.points.len() == 1 {
            e.w = e.w.max(1.0);
            e.h = e.h.max(1.0);
        }
        e.points = self.points.iter().map(|p| [p[0] - x, p[1] - y]).collect();
        if self.pressure.len() == e.points.len() {
            e.pressure = self.pressure;
        }
        if self.tilt.len() == e.points.len() {
            e.tilt = self.tilt;
        }
        e.time_ms = self.time_ms;
        e.author = Some(Author::User);
        // The colour and width seen during the live preview are the ones the committed stroke
        // keeps. The highlighter has its own colour and width; `auto` means its default yellow.
        let (colour, width) = defaults.freehand_look(self.highlighter);
        e.style.stroke = colour;
        e.style.stroke_width = width;
        e.style.opacity = defaults.opacity;
        e.brush = Some(if self.highlighter {
            Brush::Highlighter
        } else {
            defaults.brush
        });
        e.hand = (defaults.hand != crate::scene::Hand::Clean).then_some(defaults.hand);
        e.smooth = (!self.smooth).then_some(false);
        e
    }
}

/// Result of recognising a hand-drawn pen stroke for hold-to-shape.
struct RecognizedShape {
    kind: &'static str,
    bounds: [f32; 4],
    rotation: f32,
    line: Option<[Point; 2]>,
    polygon: Option<Vec<Point>>,
    svg_d: Option<String>,
    closed: bool,
}

/// Shortest Euclidean distance from `p` to the line segment `[a, b]`.
fn dist_to_segment(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let abx = b[0] - a[0];
    let aby = b[1] - a[1];
    let len2 = abx * abx + aby * aby;
    let t = if len2 < 1e-6 {
        0.0
    } else {
        (((p[0] - a[0]) * abx + (p[1] - a[1]) * aby) / len2).clamp(0.0, 1.0)
    };
    let px = a[0] + t * abx;
    let py = a[1] + t * aby;
    (p[0] - px).hypot(p[1] - py)
}

/// Resamples a closed loop to `n` evenly spaced points by arc length.
fn resample_closed(pts: &[[f32; 2]], n: usize) -> Vec<[f32; 2]> {
    if pts.len() < 2 || n == 0 {
        return pts.to_vec();
    }
    let mut loop_pts = Vec::with_capacity(pts.len() + 1);
    loop_pts.extend_from_slice(pts);
    let first = pts[0];
    let last = pts[pts.len() - 1];
    if (first[0] - last[0]).hypot(first[1] - last[1]) > 1e-5 {
        loop_pts.push(first);
    }
    let mut dists = Vec::with_capacity(loop_pts.len());
    dists.push(0.0_f32);
    for w in loop_pts.windows(2) {
        let prev = *dists.last().unwrap_or(&0.0);
        dists.push(prev + (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]));
    }
    let total = *dists.last().unwrap_or(&0.0);
    if total < 1e-5 {
        return pts.iter().copied().take(n).collect();
    }
    let mut out = Vec::with_capacity(n);
    let mut j = 0usize;
    let last_seg = dists.len().saturating_sub(2);
    for k in 0..n {
        let target = total * (k as f32) / (n as f32);
        while j < last_seg && dists[j + 1] < target {
            j += 1;
        }
        let seg = dists[j + 1] - dists[j];
        let t = if seg > 1e-6 {
            ((target - dists[j]) / seg).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let a = loop_pts[j];
        let b = loop_pts[j + 1];
        out.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
    }
    out
}

/// Mean and 95th-percentile normalized distances from `pts` to the nearest edge of a closed polygon.
fn poly_fit_errors(pts: &[[f32; 2]], verts: &[[f32; 2]], scale: f32) -> (f32, f32) {
    if pts.is_empty() || verts.len() < 3 {
        return (f32::INFINITY, f32::INFINITY);
    }
    let m = verts.len();
    let inv = 1.0 / scale.max(1e-4);
    let mut ds: Vec<f32> = pts
        .iter()
        .map(|&p| {
            (0..m)
                .map(|i| dist_to_segment(p, verts[i], verts[(i + 1) % m]))
                .fold(f32::INFINITY, f32::min)
                * inv
        })
        .collect();
    let mean = ds.iter().sum::<f32>() / ds.len() as f32;
    ds.sort_by(f32::total_cmp);
    let p95 = ds[((ds.len() - 1) * 95) / 100];
    (mean, p95)
}

fn median_f32(values: &mut [f32], fallback: f32) -> f32 {
    if values.is_empty() {
        return fallback;
    }
    values.sort_by(f32::total_cmp);
    values[values.len() / 2]
}

/// Fits an axis-aligned rectangle `[x0, y0, x1, y1]` to `pts` via iterative nearest-side medians,
/// so edge wobble, rounded corners or overshoot hooks do not inflate its error relative to an ellipse.
fn fit_axis_rect(pts: &[[f32; 2]]) -> [f32; 4] {
    let (mut x0, mut y0, mut x1, mut y1) = bounds_of(pts);
    let (mut left, mut right, mut top, mut bot) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for _ in 0..6 {
        left.clear();
        right.clear();
        top.clear();
        bot.clear();
        for &[x, y] in pts {
            let dl = (x - x0).abs();
            let dr = (x - x1).abs();
            let dt = (y - y0).abs();
            let db = (y - y1).abs();
            let m = dl.min(dr).min(dt).min(db);
            if (m - dl).abs() < 1e-6 {
                left.push(x);
            } else if (m - dr).abs() < 1e-6 {
                right.push(x);
            } else if (m - dt).abs() < 1e-6 {
                top.push(y);
            } else {
                bot.push(y);
            }
        }
        let nx0 = median_f32(&mut left, x0);
        let nx1 = median_f32(&mut right, x1);
        let ny0 = median_f32(&mut top, y0);
        let ny1 = median_f32(&mut bot, y1);
        if nx1 - nx0 > 0.2 {
            x0 = nx0;
            x1 = nx1;
        }
        if ny1 - ny0 > 0.2 {
            y0 = ny0;
            y1 = ny1;
        }
    }
    [x0, y0, x1, y1]
}

/// Fits an axis-aligned ellipse `(cx, cy, rx, ry)` to normalized closed stroke points and returns
/// `(mean_err, p95_err, [cx, cy, rx, ry])`.
fn fit_ellipse_norm(pts: &[[f32; 2]], stroke_area: f32) -> (f32, f32, [f32; 4]) {
    let n = pts.len() as f32;
    let cx = pts.iter().map(|p| p[0]).sum::<f32>() / n;
    let cy = pts.iter().map(|p| p[1]).sum::<f32>() / n;
    let mut rx = (2.0 * pts.iter().map(|p| (p[0] - cx).powi(2)).sum::<f32>() / n)
        .sqrt()
        .max(0.1);
    let mut ry = (2.0 * pts.iter().map(|p| (p[1] - cy).powi(2)).sum::<f32>() / n)
        .sqrt()
        .max(0.1);
    let mut rs = Vec::with_capacity(pts.len());
    for _ in 0..3 {
        rs.clear();
        rs.extend(pts.iter().map(|p| ((p[0] - cx) / rx).hypot((p[1] - cy) / ry)));
        let med_r = median_f32(&mut rs, 1.0);
        if med_r > 0.1 {
            rx *= med_r;
            ry *= med_r;
        }
    }
    let area = std::f32::consts::PI * rx * ry;
    let ratio = stroke_area / area.max(1e-4);
    if !(0.76..=1.22).contains(&ratio) {
        return (f32::INFINITY, f32::INFINITY, [cx, cy, rx, ry]);
    }
    let mut ds: Vec<f32> = pts
        .iter()
        .map(|p| (((p[0] - cx) / rx).hypot((p[1] - cy) / ry) - 1.0).abs())
        .collect();
    let mean = ds.iter().sum::<f32>() / n;
    ds.sort_by(f32::total_cmp);
    let p95 = ds[((ds.len() - 1) * 95) / 100];
    (mean, p95, [cx, cy, rx, ry])
}

/// Find the 3 extreme corner indices of a closed stroke (farthest from centroid, farthest from
/// that corner, and maximizing triangle area with the first two).
fn triangle_corner_indices(pts: &[[f32; 2]]) -> [usize; 3] {
    let cx = pts.iter().map(|p| p[0]).sum::<f32>() / pts.len() as f32;
    let cy = pts.iter().map(|p| p[1]).sum::<f32>() / pts.len() as f32;
    let a = pts
        .iter()
        .enumerate()
        .max_by(|(_, p), (_, q)| {
            (p[0] - cx)
                .hypot(p[1] - cy)
                .total_cmp(&(q[0] - cx).hypot(q[1] - cy))
        })
        .map(|(i, _)| i)
        .unwrap_or(0);
    let pa = pts[a];
    let b = pts
        .iter()
        .enumerate()
        .max_by(|(_, p), (_, q)| {
            (p[0] - pa[0])
                .hypot(p[1] - pa[1])
                .total_cmp(&(q[0] - pa[0]).hypot(q[1] - pa[1]))
        })
        .map(|(i, _)| i)
        .unwrap_or(0);
    let pb = pts[b];
    let abx = pb[0] - pa[0];
    let aby = pb[1] - pa[1];
    let c = pts
        .iter()
        .enumerate()
        .max_by(|(_, p), (_, q)| {
            let ap = (abx * (p[1] - pa[1]) - aby * (p[0] - pa[0])).abs();
            let aq = (abx * (q[1] - pa[1]) - aby * (q[0] - pa[0])).abs();
            ap.total_cmp(&aq)
        })
        .map(|(i, _)| i)
        .unwrap_or(0);
    [a, b, c]
}

/// Converts 3 world-space triangle corners into a native `"triangle"` element's `[x0, y0, x1, y1]`
/// unrotated box, clockwise rotation in degrees, and exact 3 preview vertices.
fn triangle_box_and_rotation(verts: [Point; 3], raw_bounds: [f32; 4]) -> ([f32; 4], f32, Vec<Point>) {
    // Pick the apex whose two adjacent edges are closest in length (most isosceles).
    let apex_idx = (0..3)
        .min_by(|&i, &j| {
            let diff = |idx: usize| {
                let p = verts[idx];
                let a = verts[(idx + 1) % 3];
                let b = verts[(idx + 2) % 3];
                let l1 = (p[0] - a[0]).hypot(p[1] - a[1]);
                let l2 = (p[0] - b[0]).hypot(p[1] - b[1]);
                (l1 - l2).abs() / (l1 + l2).max(1.0)
            };
            diff(i).total_cmp(&diff(j))
        })
        .unwrap_or(0);
    let apex = verts[apex_idx];
    let ba = verts[(apex_idx + 1) % 3];
    let bb = verts[(apex_idx + 2) % 3];
    let mid = [(ba[0] + bb[0]) * 0.5, (ba[1] + bb[1]) * 0.5];
    let vx = apex[0] - mid[0];
    let vy = apex[1] - mid[1];
    let raw_deg = vx.atan2(-vy).to_degrees();
    let snapped = (raw_deg / 90.0).round() * 90.0;
    let deg = if (raw_deg - snapped).abs() <= 15.0 {
        if (snapped - -180.0).abs() < 0.01 {
            180.0
        } else {
            snapped
        }
    } else {
        raw_deg
    };
    let bounds = if deg.abs() < 0.01 || (deg.abs() - 180.0).abs() < 0.01 {
        raw_bounds
    } else {
        let pivot = [
            (raw_bounds[0] + raw_bounds[2]) * 0.5,
            (raw_bounds[1] + raw_bounds[3]) * 0.5,
        ];
        let local: Vec<Point> = verts
            .iter()
            .map(|&p| geometry::rotate(p, pivot, -deg))
            .collect();
        let (lx0, ly0, lx1, ly1) = bounds_of(&local);
        let lc = [(lx0 + lx1) * 0.5, (ly0 + ly1) * 0.5];
        let wc = geometry::rotate(lc, pivot, deg);
        let tw = (lx1 - lx0).max(12.0);
        let th = (ly1 - ly0).max(12.0);
        [
            wc[0] - tw * 0.5,
            wc[1] - th * 0.5,
            wc[0] + tw * 0.5,
            wc[1] + th * 0.5,
        ]
    };
    let [x0, y0, x1, y1] = bounds;
    let x1 = x1.max(x0 + 12.0);
    let y1 = y1.max(y0 + 12.0);
    let c = [(x0 + x1) * 0.5, (y0 + y1) * 0.5];
    let preview = vec![
        geometry::rotate([c[0], y0], c, deg),
        geometry::rotate([x1, y1], c, deg),
        geometry::rotate([x0, y1], c, deg),
    ];
    (bounds, deg, preview)
}

fn turn_angle_deg(a: Point, b: Point, c: Point) -> f32 {
    let v1x = b[0] - a[0];
    let v1y = b[1] - a[1];
    let v2x = c[0] - b[0];
    let v2y = c[1] - b[1];
    let l1 = v1x.hypot(v1y);
    let l2 = v2x.hypot(v2y);
    if l1 < 1e-5 || l2 < 1e-5 {
        return 0.0;
    }
    ((v1x * v2x + v1y * v2y) / (l1 * l2))
        .clamp(-1.0, 1.0)
        .acos()
        .to_degrees()
}

fn sample_quad(a: Point, ctrl: Point, b: Point, steps: usize, out: &mut Vec<Point>) {
    for k in 1..=steps {
        let t = k as f32 / steps as f32;
        let u = 1.0 - t;
        out.push([
            u * u * a[0] + 2.0 * u * t * ctrl[0] + t * t * b[0],
            u * u * a[1] + 2.0 * u * t * ctrl[1] + t * t * b[1],
        ]);
    }
}

/// Slightly fixes a hand-drawn closed freeform stroke: closes the loop cleanly, removes hand
/// tremor via Douglas-Peucker simplification, preserves sharp polygon corners with straight
/// segments and smooths gentle curved runs with quadratic Beziers.
fn tidy_freeform_closed(points: &[Point], diag: f32) -> Option<RecognizedShape> {
    let tol = (0.025 * diag).clamp(2.5, 14.0);
    let mut ring = points.to_vec();
    if ring.len() > 3 {
        let first = ring[0];
        let last = ring[ring.len() - 1];
        if (first[0] - last[0]).hypot(first[1] - last[1]) < tol {
            ring.pop();
        }
    }
    let mut verts = crate::ink::brush::simplify_ring(&ring, tol);
    let min_dist = (0.035 * diag).clamp(3.0, 18.0);
    let mut changed = true;
    while changed && verts.len() > 3 {
        changed = false;
        let m = verts.len();
        for i in 0..m {
            let a = verts[(i + m - 1) % m];
            let b = verts[i];
            let c = verts[(i + 1) % m];
            if (b[0] - a[0]).hypot(b[1] - a[1]) < min_dist || dist_to_segment(b, a, c) < 0.7 * tol {
                verts.remove(i);
                changed = true;
                break;
            }
        }
    }
    if verts.len() < 3 {
        return None;
    }
    let m = verts.len();
    let sharp: Vec<bool> = if m <= 6 {
        vec![true; m]
    } else {
        (0..m)
            .map(|i| turn_angle_deg(verts[(i + m - 1) % m], verts[i], verts[(i + 1) % m]) >= 38.0)
            .collect()
    };
    let mid = |i: usize| -> Point {
        let a = verts[i % m];
        let b = verts[(i + 1) % m];
        [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5]
    };

    // Build sampled preview points first so bounds enclose any curved sections too.
    let start = if sharp[0] { verts[0] } else { mid(m - 1) };
    let mut preview = vec![start];
    let mut cur = start;
    for i in 0..m {
        if sharp[i] {
            if i > 0 {
                preview.push(verts[i]);
                cur = verts[i];
            }
            if !sharp[(i + 1) % m] {
                let mi = mid(i);
                preview.push(mi);
                cur = mi;
            }
        } else {
            let mi = mid(i);
            sample_quad(cur, verts[i], mi, 6, &mut preview);
            cur = mi;
        }
    }
    let (x0, y0, x1, y1) = bounds_of(&preview);
    let mut d = format!("M{:.2} {:.2}", start[0] - x0, start[1] - y0);
    for i in 0..m {
        if sharp[i] {
            if i > 0 {
                d.push_str(&format!(" L{:.2} {:.2}", verts[i][0] - x0, verts[i][1] - y0));
            }
            if !sharp[(i + 1) % m] {
                let mi = mid(i);
                d.push_str(&format!(" L{:.2} {:.2}", mi[0] - x0, mi[1] - y0));
            }
        } else {
            let mi = mid(i);
            d.push_str(&format!(
                " Q{:.2} {:.2} {:.2} {:.2}",
                verts[i][0] - x0,
                verts[i][1] - y0,
                mi[0] - x0,
                mi[1] - y0,
            ));
        }
    }
    d.push_str(" Z");
    Some(RecognizedShape {
        kind: "freeform",
        bounds: [x0, y0, x1, y1],
        rotation: 0.0,
        line: None,
        polygon: Some(preview),
        svg_d: Some(d),
        closed: true,
    })
}

/// Slightly fixes an open non-line freeform stroke by removing tremor and smoothing gentle bends
/// while keeping crisp corners intact.
fn tidy_freeform_open(points: &[Point], diag: f32) -> Option<RecognizedShape> {
    let tol = (0.022 * diag).clamp(2.0, 12.0);
    let mut verts = crate::ink::brush::simplify_open(points, tol);
    let min_dist = (0.03 * diag).clamp(2.5, 16.0);
    let mut i = 1;
    while i + 1 < verts.len() {
        let a = verts[i - 1];
        let b = verts[i];
        let c = verts[i + 1];
        if (b[0] - a[0]).hypot(b[1] - a[1]) < min_dist || dist_to_segment(b, a, c) < 0.7 * tol {
            verts.remove(i);
        } else {
            i += 1;
        }
    }
    if verts.len() < 2 {
        return None;
    }
    let m = verts.len();
    let mut sharp = vec![true; m];
    for idx in 1..m - 1 {
        sharp[idx] = turn_angle_deg(verts[idx - 1], verts[idx], verts[idx + 1]) >= 38.0;
    }
    let mid = |idx: usize| -> Point {
        let a = verts[idx];
        let b = verts[idx + 1];
        [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5]
    };

    let start = verts[0];
    let mut preview = vec![start];
    let mut cur = start;
    if m > 2 && !sharp[1] {
        let m0 = mid(0);
        preview.push(m0);
        cur = m0;
    }
    for idx in 1..m - 1 {
        if sharp[idx] {
            preview.push(verts[idx]);
            cur = verts[idx];
            if idx + 1 < m - 1 && !sharp[idx + 1] {
                let mi = mid(idx);
                preview.push(mi);
                cur = mi;
            }
        } else {
            let end = if idx + 1 == m - 1 {
                verts[m - 1]
            } else {
                mid(idx)
            };
            sample_quad(cur, verts[idx], end, 6, &mut preview);
            cur = end;
        }
    }
    if preview.last().copied() != Some(verts[m - 1]) {
        preview.push(verts[m - 1]);
    }
    let (x0, y0, x1, y1) = bounds_of(&preview);
    let mut d = format!("M{:.2} {:.2}", start[0] - x0, start[1] - y0);
    if m > 2 && !sharp[1] {
        let m0 = mid(0);
        d.push_str(&format!(" L{:.2} {:.2}", m0[0] - x0, m0[1] - y0));
    }
    let mut reached_end = false;
    for idx in 1..m - 1 {
        if sharp[idx] {
            d.push_str(&format!(
                " L{:.2} {:.2}",
                verts[idx][0] - x0,
                verts[idx][1] - y0
            ));
            if idx + 1 < m - 1 && !sharp[idx + 1] {
                let mi = mid(idx);
                d.push_str(&format!(" L{:.2} {:.2}", mi[0] - x0, mi[1] - y0));
            }
        } else {
            let end = if idx + 1 == m - 1 {
                reached_end = true;
                verts[m - 1]
            } else {
                mid(idx)
            };
            d.push_str(&format!(
                " Q{:.2} {:.2} {:.2} {:.2}",
                verts[idx][0] - x0,
                verts[idx][1] - y0,
                end[0] - x0,
                end[1] - y0,
            ));
        }
    }
    if !reached_end {
        d.push_str(&format!(
            " L{:.2} {:.2}",
            verts[m - 1][0] - x0,
            verts[m - 1][1] - y0
        ));
    }
    Some(RecognizedShape {
        kind: "freeform",
        bounds: [x0, y0, x1, y1],
        rotation: 0.0,
        line: None,
        polygon: Some(preview),
        svg_d: Some(d),
        closed: false,
    })
}

/// A geometric read of a hand-drawn open or closed stroke, for hold-to-shape.
/// Recognises lines, rectangles, ellipses (snapping near-square ellipses to circles),
/// diamonds, and native triangles, and gently cleans up unrecognised freeform shapes.
fn recognize_shape(points: &[Point]) -> Option<RecognizedShape> {
    if points.len() < 6 {
        return None;
    }
    let (left, top, right, bottom) = bounds_of(points);
    let (w, h) = (right - left, bottom - top);
    let diag = w.hypot(h);
    if diag < 12.0 {
        return None;
    }
    let first = points[0];
    let last = points[points.len() - 1];
    let closed = (first[0] - last[0]).hypot(first[1] - last[1]) < 0.25 * diag
        && w.min(h) >= 0.12 * diag;
    if !closed {
        let len = geometry::path_length(points);
        if len < 1.0 {
            return None;
        }
        let line_len = (last[0] - first[0]).hypot(last[1] - first[1]);
        let max_dev = points
            .iter()
            .map(|&p| dist_to_segment(p, first, last))
            .fold(0.0_f32, f32::max);
        if max_dev / len < 0.08 && line_len / len > 0.90 {
            return Some(RecognizedShape {
                kind: "line",
                bounds: [left, top, right, bottom],
                rotation: 0.0,
                line: Some([first, last]),
                polygon: None,
                svg_d: None,
                closed: false,
            });
        }
        return tidy_freeform_open(points, diag);
    }

    let cx = (left + right) * 0.5;
    let cy = (top + bottom) * 0.5;
    let rx = (w * 0.5).max(1.0);
    let ry = (h * 0.5).max(1.0);
    // Normalise into [-1, 1]^2 first, then arc-length resample evenly so elongated ovals and
    // uneven hand speed have zero sampling bias.
    let norm_raw: Vec<[f32; 2]> = points
        .iter()
        .map(|p| [(p[0] - cx) / rx, (p[1] - cy) / ry])
        .collect();
    let norm = resample_closed(&norm_raw, 64);
    let stroke_area = shoelace(&norm).abs();
    if stroke_area < 0.20 {
        return None;
    }

    // 1. Fitted axis-aligned rectangle.
    let rect_box = fit_axis_rect(&norm);
    let rect_w = rect_box[2] - rect_box[0];
    let rect_h = rect_box[3] - rect_box[1];
    let rect_ratio = stroke_area / (rect_w * rect_h).max(1e-4);
    let (rect_err, rect_p95) = if (0.76..=1.22).contains(&rect_ratio) {
        let verts = [
            [rect_box[0], rect_box[1]],
            [rect_box[2], rect_box[1]],
            [rect_box[2], rect_box[3]],
            [rect_box[0], rect_box[3]],
        ];
        poly_fit_errors(&norm, &verts, (rect_w + rect_h) * 0.25)
    } else {
        (f32::INFINITY, f32::INFINITY)
    };

    // 2. Fitted axis-aligned ellipse.
    let (ellipse_err, ellipse_p95, ell_fit) = fit_ellipse_norm(&norm, stroke_area);

    // 3. Fitted axis-aligned diamond (axis-aligned square in u = x+y, v = x-y space).
    let uv: Vec<[f32; 2]> = norm.iter().map(|p| [p[0] + p[1], p[0] - p[1]]).collect();
    let uv_box = fit_axis_rect(&uv);
    let u_span = uv_box[2] - uv_box[0];
    let v_span = uv_box[3] - uv_box[1];
    let uv_asp = u_span.max(v_span) / u_span.min(v_span).max(1e-4);
    let dia_ratio = stroke_area / (0.5 * u_span * v_span).max(1e-4);
    let (diamond_err, diamond_p95) = if uv_asp <= 1.55 && (0.76..=1.22).contains(&dia_ratio) {
        let uv_verts = [
            [uv_box[0], uv_box[1]],
            [uv_box[2], uv_box[1]],
            [uv_box[2], uv_box[3]],
            [uv_box[0], uv_box[3]],
        ];
        poly_fit_errors(&uv, &uv_verts, (u_span + v_span) * 0.25)
    } else {
        (f32::INFINITY, f32::INFINITY)
    };

    // 4. Fitted triangle (bounded both below and above on area so concave L/T shapes do not match).
    let [ia, ib, ic] = triangle_corner_indices(&norm);
    let tri_norm = [norm[ia], norm[ib], norm[ic]];
    let tri_area = shoelace(&tri_norm).abs();
    let tri_ratio = tri_area / stroke_area.max(1e-4);
    let (tri_err, tri_p95) = if (0.75..=1.22).contains(&tri_ratio) {
        let (tx0, ty0, tx1, ty1) = bounds_of(&tri_norm);
        poly_fit_errors(&norm, &tri_norm, ((tx1 - tx0) + (ty1 - ty0)) * 0.25)
    } else {
        (f32::INFINITY, f32::INFINITY)
    };

    let best = [
        ("rect", rect_err, rect_p95),
        ("ellipse", ellipse_err, ellipse_p95),
        ("diamond", diamond_err, diamond_p95),
        ("triangle", tri_err, tri_p95),
    ]
    .into_iter()
    .filter(|&(_, mean, p95)| mean <= 0.145 && p95 <= 0.32)
    .min_by(|a, b| a.1.total_cmp(&b.1));

    let Some((kind, _, _)) = best else {
        return tidy_freeform_closed(points, diag);
    };

    match kind {
        "rect" => {
            let bounds = [
                (cx + rect_box[0] * rx).clamp(left, right),
                (cy + rect_box[1] * ry).clamp(top, bottom),
                (cx + rect_box[2] * rx).clamp(left, right),
                (cy + rect_box[3] * ry).clamp(top, bottom),
            ];
            Some(RecognizedShape {
                kind: "rect",
                bounds,
                rotation: 0.0,
                line: None,
                polygon: None,
                svg_d: None,
                closed: true,
            })
        }
        "ellipse" => {
            let [ecx, ecy, erx, ery] = ell_fit;
            let world_cx = (cx + ecx * rx).clamp(left, right);
            let world_cy = (cy + ecy * ry).clamp(top, bottom);
            let world_rx = (erx * rx).clamp(6.0, w * 0.55);
            let world_ry = (ery * ry).clamp(6.0, h * 0.55);
            let bounds = if world_rx.max(world_ry) / world_rx.min(world_ry).max(1.0) <= 1.25 {
                // Near-square ellipse snaps to a true circle.
                let half = (world_rx + world_ry) * 0.5;
                [
                    world_cx - half,
                    world_cy - half,
                    world_cx + half,
                    world_cy + half,
                ]
            } else {
                [
                    world_cx - world_rx,
                    world_cy - world_ry,
                    world_cx + world_rx,
                    world_cy + world_ry,
                ]
            };
            Some(RecognizedShape {
                kind: "ellipse",
                bounds,
                rotation: 0.0,
                line: None,
                polygon: None,
                svg_d: None,
                closed: true,
            })
        }
        "diamond" => Some(RecognizedShape {
            kind: "diamond",
            bounds: [left, top, right, bottom],
            rotation: 0.0,
            line: None,
            polygon: None,
            svg_d: None,
            closed: true,
        }),
        "triangle" => {
            let world_verts = [
                [cx + tri_norm[0][0] * rx, cy + tri_norm[0][1] * ry],
                [cx + tri_norm[1][0] * rx, cy + tri_norm[1][1] * ry],
                [cx + tri_norm[2][0] * rx, cy + tri_norm[2][1] * ry],
            ];
            let (bounds, rotation, preview) =
                triangle_box_and_rotation(world_verts, [left, top, right, bottom]);
            Some(RecognizedShape {
                kind: "triangle",
                bounds,
                rotation,
                line: None,
                polygon: Some(preview),
                svg_d: None,
                closed: true,
            })
        }
        _ => tidy_freeform_closed(points, diag),
    }
}

fn shoelace(points: &[Point]) -> f32 {
    let n = points.len();
    (0..n)
        .map(|i| {
            let (a, b) = (points[i], points[(i + 1) % n]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum::<f32>()
        / 2.0
}

/// What the canvas view needs to draw a Move drag without scanning the document.
/// What the canvas needs to draw and outline a running manipulation without scanning
/// the document (see 'AppState::active_manipulation').
pub struct ActiveManipulation<'a> {
    pub affected_set: &'a HashSet<usize>,
    pub sel_bounds: &'a HashMap<usize, [f32; 4]>,
    pub rigid_from_before: bool,
}

/// What the canvas needs to freeze the tiles and redraw the affected elements of a
/// running non-Move manipulation (see 'AppState::active_edit').
pub struct ActiveEditView<'a> {
    pub before: &'a Document,
    pub before_key: u64,
    pub affected: &'a [usize],
    pub exclude_ids: &'a [String],
}
pub struct ActiveMove<'a> {
    pub before: &'a Document,
    pub before_key: u64,
    pub moving_indices: &'a [usize],
    pub dependent_indices: &'a [usize],
    pub alt_duplicate: bool,
    pub selected_has_connector: bool,
}

/// The largest-area rectangle of the window not covered by any panel in `chrome`.
///
/// Horizontal edges come from the panels and the window sides; for each strip between a
/// pair of edges, the largest vertical gap between the panels crossing that strip is a
/// candidate. Panels are clipped to the window, and degenerate or non-finite (stale)
/// measurements are ignored. When panels cover everything, the full window is returned,
/// so fitting still centres sensibly instead of collapsing to nothing.
fn unobstructed_rect(size: [f32; 2], chrome: &[[f32; 4]]) -> [f32; 4] {
    let w = size[0].max(1.0);
    let h = size[1].max(1.0);
    let panels: Vec<[f32; 4]> = chrome
        .iter()
        .filter_map(|r| {
            if !r.iter().all(|n| n.is_finite()) {
                return None;
            }
            let r = [
                r[0].clamp(0.0, w),
                r[1].clamp(0.0, h),
                r[2].clamp(0.0, w),
                r[3].clamp(0.0, h),
            ];
            (r[2] > r[0] && r[3] > r[1]).then_some(r)
        })
        .collect();
    let mut xs = vec![0.0, w];
    for r in &panels {
        xs.extend([r[0], r[2]]);
    }
    xs.sort_by(f32::total_cmp);
    xs.dedup();
    let mut best = [0.0, 0.0, w, h];
    let mut best_area = 0.0;
    for (i, &left) in xs.iter().enumerate() {
        for &right in &xs[i + 1..] {
            let mut intervals: Vec<(f32, f32)> = panels
                .iter()
                .filter(|r| r[0] < right && r[2] > left)
                .map(|r| (r[1], r[3]))
                .collect();
            intervals.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut top: f32 = 0.0;
            for (start, end) in intervals.into_iter().chain(std::iter::once((h, h))) {
                let area = (right - left) * (start - top).max(0.0);
                if area > best_area {
                    best_area = area;
                    best = [left, top, right, start];
                }
                top = top.max(end);
            }
        }
    }
    best
}

impl AppState {
    fn point_over_chrome(&self, x: f32, y: f32) -> bool {
        self.chrome
            .borrow()
            .iter()
            .any(|r| x >= r[0] && x <= r[2] && y >= r[1] && y <= r[3])
    }

    /// The pointer left the canvas: forget its last canvas position, so Live Share presence
    /// clears instead of freezing at the edge. Commands fall back to the canvas centre, as
    /// they do before the pointer first moves.
    pub fn clear_canvas_cursor(&mut self) {
        self.cursor = None;
    }

    pub fn track_canvas_cursor(&mut self, x: f32, y: f32) {
        self.note_flow_activity();
        if self.modal != Modal::None || self.popover.is_some() {
            return;
        }
        if self.point_over_chrome(x, y) {
            return;
        }
        self.cursor = Some([x, y]);
        self.prune_laser();
        if matches!(self.gesture, Some(Gesture::Laser)) {
            self.add_laser_point(x, y);
        }
    }

    /// One laser point at a window position, ignoring points too close to the last one so a
    /// slow drag does not pile them up.
    fn add_laser_point(&mut self, x: f32, y: f32) {
        self.push_laser_point(self.screen_to_world(x, y));
    }

    fn push_laser_point(&mut self, world: Point) {
        let zoom = self.store.document.viewport.zoom;
        if laser_point_is_far(self.laser_trail.last().map(|(last, _)| *last), world, zoom) {
            self.laser_trail.push((world, Instant::now()));
        }
    }

    pub(super) fn prune_laser(&mut self) {
        let now = Instant::now();
        self.laser_trail
            .retain(|(_, at)| now.saturating_duration_since(*at) < LASER_LIFETIME);
    }

    /// The element locked elements and a group-aware click resolve to: the whole group when the
    /// hit element belongs to one and the current selection is not already just that element.
    fn resolve_click(&self, id: String) -> Vec<String> {
        let Some(e) = self.store.document.elements.iter().find(|e| e.id == id) else {
            return vec![id];
        };
        match &e.group {
            Some(group) if self.selected != [id.clone()] => {
                selection::group_members(&self.store.document, group)
            }
            _ => vec![id],
        }
    }

    /// What a chart's double-click lands on: its title band, an axis title, or a legend entry
    /// naming a series.
    fn chart_double_click_at(&self, id: &str, point: Point) -> Option<ChartDoubleClick> {
        let e = self
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == id && e.kind == "chart")?;
        if crate::chart::in_title_band(e, point) {
            return Some(ChartDoubleClick::Title);
        }
        if let Some((key, rect)) = crate::chart::axis_title_hit(e, point) {
            return Some(ChartDoubleClick::AxisTitle(key, rect));
        }
        let find = |fid: &str| self.store.document.elements.iter().find(|x| x.id == fid);
        crate::chart::legend_hit_linked(e, &find, point).map(ChartDoubleClick::Legend)
    }

    /// Frees any of these pins from the mark it is bound to, drawn where it was found, so a
    /// direct drag of a pin (not one simply carried along as its host moves) actually moves it.
    fn detach_selected_pins(&mut self, ids: &[String]) {
        let index = geometry::Index::new(&self.store.document);
        let detaching: Vec<Element> = ids
            .iter()
            .filter_map(|id| {
                self.store
                    .document
                    .elements
                    .iter()
                    .find(|e| &e.id == id)
                    .and_then(|e| geometry::detach_pin(&index, e))
            })
            .collect();
        drop(index);
        for e in detaching {
            if let Some(slot) = self
                .store
                .document
                .elements
                .iter_mut()
                .find(|el| el.id == e.id)
            {
                *slot = e;
            }
        }
    }

    fn unlocked_hit(&self, x: f32, y: f32) -> Option<String> {
        let scenes_on = self.scenes_layer;
        crate::geometry::hit_where(&self.store.document, x, y, |e| {
            super::scene_edit::can_pick_with(scenes_on, e)
        })
        .filter(|id| {
            self.store
                .document
                .elements
                .iter()
                .find(|e| &e.id == id)
                .is_none_or(|e| !e.locked)
        })
    }

    /// The handle under a screen point, in world units, for the current selection.
    fn handle_at(&self, point: Point) -> Option<Handle> {
        let set = selection::handles_for(&self.store.document, &self.selected)?;
        let reach = HANDLE_REACH / self.store.document.viewport.zoom;
        HANDLES.into_iter().find(|h| {
            let p = set.point(*h);
            (p[0] - point[0]).hypot(p[1] - point[1]) <= reach
        })
    }

    /// When exactly one line or arrow is selected: which endpoint, if any, is under point.
    fn connector_endpoint_at(&self, point: Point) -> Option<bool> {
        let [ref id] = self.selected[..] else {
            return None;
        };
        let e = self.store.document.elements.iter().find(|e| &e.id == id)?;
        if !geometry::is_connector(e) || e.locked {
            return None;
        }
        let path = geometry::arrow_points(&self.store.document, e);
        let reach = HANDLE_REACH / self.store.document.viewport.zoom;
        let near = |p: Point| (p[0] - point[0]).hypot(p[1] - point[1]) <= reach;
        if near(*path.first()?) {
            Some(false)
        } else if near(*path.last()?) {
            Some(true)
        } else {
            None
        }
    }

    /// A drag event from the window, with the `Tx` its live frames report through.
    pub fn drag_tx(&mut self, drag: &mut Drag, tx: &mut rune::Tx) {
        self.note_flow_activity();
        let mods = tx.mods();
        self.drag_with(drag, mods, tx);
    }

    /// A drag event with the modifiers the caller already has. Kept for the tests and the
    /// calibration view, which drive the state directly.
    pub fn drag(&mut self, drag: &mut Drag, mods: rune::Mods) {
        let mut tx = rune::Tx::default();
        self.drag_with(drag, mods, &mut tx);
    }

    fn drag_with(&mut self, drag: &mut Drag, mods: rune::Mods, tx: &mut rune::Tx) {
        // Drain queued XI2 stylus events first so coherent pen input claims the contact before
        // Rune's emulated pointer Drag for the same stylus can start a duplicate stroke.
        self.drain_stylus_events(tx);
        if self.suppress_pointer_drag {
            if matches!(drag.phase, Phase::Up) {
                self.suppress_pointer_drag = false;
            }
            return;
        }
        if matches!(
            self.gesture,
            Some(Gesture::Stroke(Pen {
                source: StrokeSource::Stylus { .. },
                ..
            })) | Some(Gesture::Erase {
                source: StrokeSource::Stylus { .. },
                ..
            })
        ) {
            return;
        }
        if self.modal == Modal::Calibrate {
            self.calibrate_drag(drag);
            return;
        }
        if self.modal != Modal::None {
            return;
        }
        if self.present_drag(drag, mods, tx) {
            return;
        }
        self.cursor = Some([drag.x, drag.y]);
        let point = self.screen_to_world(drag.x, drag.y);
        match drag.phase {
            Phase::Down => self.drag_down(drag, mods, point, tx),
            Phase::Move => {
                let live = self.drag_move(mods, point, tx);
                // A pan or a rigid move is a live frame: the camera moves the mounted tiles and
                // the overlays (including live snap guides) follow by live offsets, so nothing
                // re-runs the view. Crossing a tile boundary lets Rune remount entering tiles
                // via `CommitKind::Remount` without re-running `view()`.
                if live && (self.can_live_only_pan() || self.can_live_only_move()) {
                    tx.live_only();
                }
            }
            Phase::Up => self.drag_up(drag, mods, point, tx),
        }
    }

    /// Starts an erase at a point. Shift keeps the erase partial, splitting strokes, not removing them.
    fn begin_erase(&mut self, mods: rune::Mods, point: Point, screen: [f32; 2]) {
        self.gesture = Some(Gesture::Erase {
            source: StrokeSource::Pointer,
            started: Instant::now(),
            start_screen: screen,
            before: self.store.document.clone(),
            partial: mods.shift,
            path: vec![point],
            removed: std::collections::HashSet::new(),
        });
    }

    fn drag_down(&mut self, drag: &Drag, mods: rune::Mods, point: Point, tx: &mut rune::Tx) {
        self.space_pan = None;
        let had_inner = self.diagram_inner_node().is_some();
        // A new press leaves any inner-node selection unless it lands on that node below.
        self.diagram.inner = None;
        // A new gesture starts with the active layer on its elements, never on a stale offset.
        self.camera.clear_drag_offset();
        // Space held: a drag pans the view whatever the tool. Panning is not an edit.
        if self.space_held {
            self.gesture = Some(Gesture::Pan {
                last: [drag.x, drag.y],
            });
            return;
        }
        // The sequence bar's + Message picker consumes lifeline clicks until both ends are picked.
        if self.uml.sequence_add.is_some() && self.tool == Tool::Select {
            let sequence_id = self
                .uml
                .sequence_add
                .as_ref()
                .map(|pending| pending.sequence_id.clone())
                .unwrap_or_default();
            let picked = self
                .store
                .document
                .elements
                .iter()
                .find(|e| e.id == sequence_id && crate::app::uml::is_editable_sequence(e))
                .and_then(|e| {
                    if e.locked {
                        None
                    } else {
                        let proxy = crate::app::uml::sequence_proxy(e)?;
                        crate::uml::sequence::participant_at(&proxy, point)
                            .map(|pid| (pid, e.locked))
                    }
                });
            match picked {
                Some((pid, _)) => self.uml_sequence_pick_participant(pid, point),
                None => {
                    self.error = Some(
                        "Click a participant box or lifeline to choose the message end.".into(),
                    );
                }
            }
            return;
        }
        if self.image_tool_down(point, mods.alt) {
            return;
        }
        if self.layout_pick_root_at(point) {
            return;
        }
        // A change may not start on what an AI job owns or is working on (design §4). Panning, the
        // hand, the laser, selecting and the eyedropper change nothing, so they still start there.
        if drag_edits(self.tool, crate::tablet::eraser_down()) {
            // A workspace may have taken a lease since the last read: look before a change starts on its area.
            self.refresh_workspace_leases();
            if let Some(message) = self.claim_message_at(point) {
                self.error = Some(message);
                return;
            }
        }
        // The eraser end of a pen erases whatever tool is selected. The tool is not changed, so it is
        // the selected tool again once the eraser end lifts. Without a pen's eraser this is never true.
        if crate::tablet::eraser_down() {
            self.begin_erase(mods, point, [drag.x, drag.y]);
            return;
        }
        if self.tool == Tool::Select {
            if let Some(id) = self.badge_at_screen([drag.x, drag.y]) {
                self.gesture = Some(Gesture::LinkClick {
                    element_id: id,
                    start_screen: [drag.x, drag.y],
                    moved: false,
                });
                return;
            }
            if (mods.ctrl || mods.cmd) && !mods.shift && !mods.alt {
                if let Some(el) = self.linked_element_at(point) {
                    let id = el.id.clone();
                    self.gesture = Some(Gesture::LinkClick {
                        element_id: id,
                        start_screen: [drag.x, drag.y],
                        moved: false,
                    });
                    return;
                }
            }
        }
        if self.tool == Tool::Laser {
            self.add_laser_point(drag.x, drag.y);
            self.gesture = Some(Gesture::Laser);
            return;
        }
        if self.tool == Tool::Eyedropper {
            let scenes_on = self.scenes_layer;
            if let Some(id) =
                crate::geometry::hit_where(&self.store.document, point[0], point[1], |e| {
                    super::scene_edit::can_pick_with(scenes_on, e)
                })
                && let Some(e) = self.store.document.elements.iter().find(|e| e.id == id)
            {
                self.defaults.stroke = e.style.stroke.clone();
            }
            self.tool = Tool::Select;
            return;
        }
        if self.tool == Tool::Hand {
            self.gesture = Some(Gesture::Pan {
                last: [drag.x, drag.y],
            });
            return;
        }
        if self.tool == Tool::Region {
            self.gesture = Some(Gesture::Region {
                start: point,
                current: point,
            });
            return;
        }
        if self.tool == Tool::Scene {
            self.gesture = Some(Gesture::Scene {
                start: point,
                current: point,
                free: mods.shift,
            });
            return;
        }
        if self.tool == Tool::Eraser {
            self.begin_erase(mods, point, [drag.x, drag.y]);
            return;
        }
        if self.tool.is_pen() {
            self.gesture = Some(Gesture::Stroke(Pen::start(
                point,
                [drag.x, drag.y],
                self.tool == Tool::Highlighter,
                self.stroke_smoothing(),
                mods,
            )));
            if self.hold_to_shape() && !mods.alt {
                tx.wake_after(Duration::from_millis(u64::from(HOLD_MS) + 10));
            }
            return;
        }
        if self.tool.is_connector() {
            let kind = if self.tool == Tool::Line {
                "line"
            } else {
                "arrow"
            };
            let zoom = self.store.document.viewport.zoom;
            let attach = attached_end(&self.store.document, point, None, zoom, mods.alt);
            self.gesture = Some(Gesture::Connector {
                kind,
                start: attach.at,
                raw_start: point,
                current: point,
                start_id: attach.id,
                start_port: attach.port,
                start_anchor: attach.anchor,
                alt_held: mods.alt,
            });
            return;
        }
        if self.tool == Tool::Pin {
            self.gesture = Some(Gesture::Pin { start: point });
            return;
        }
        if let Some(armed) = self.armed_stencil.clone() {
            // Place at the clicked point and stay armed until Esc (or right-click / Select tool).
            self.insert_stencil_at(&armed.pack, &armed.id, point);
            self.armed_stencil = Some(armed.clone());
            self.status = format!("Click on canvas to place {} · Esc to stop", armed.name);
            return;
        }
        if self.tool == Tool::Callout {
            self.gesture = Some(Gesture::Callout { start: point });
            return;
        }
        if let Some(kind) = self.tool.shape_kind() {
            let before = self.store.document.clone();
            let excluded: HashSet<&str> = HashSet::new();
            let boxes = self.snap_boxes_for(
                &before,
                Some([point[0], point[1], point[0], point[1]]),
                &excluded,
            );
            let snap_x = SnapAxis::from_boxes(&boxes, false);
            let snap_y = SnapAxis::from_boxes(&boxes, true);
            let mut element = self.defaults.element(kind, point[0], point[1]);
            element.author = Some(Author::User);
            let id = element.id.clone();
            self.store.document.elements.push(element);
            let before_key = self.alloc_snapshot_key();
            let active = ActiveEdit::for_new_shape(
                &before,
                before_key,
                self.store.document.elements.len() - 1,
                &self.selected,
            );
            self.gesture = Some(Gesture::ShapeDrag {
                before,
                active,
                id,
                start: point,
                snap_x,
                snap_y,
            });
            return;
        }
        // Select tool: handles first, then an existing element, then a marquee.
        if let Some(handle) = self.handle_at(point) {
            let Some(set) = selection::handles_for(&self.store.document, &self.selected) else {
                return;
            };
            if handle == Handle::Rotate {
                let ids = selection::with_descendants(
                    &self.store.document,
                    &crate::architecture::with_lane_members(&self.store.document, &self.selected),
                );
                let pivot = set.centre();
                let start_angle = angle(pivot, point);
                let before = self.store.document.clone();
                let moving = moving_elements(&before, &ids);
                let edited_ids: HashSet<String> =
                    moving.iter().map(|(_, e)| e.id.clone()).collect();
                let before_key = self.alloc_snapshot_key();
                let active =
                    ActiveEdit::for_edited(&before, before_key, &edited_ids, &self.selected);
                self.gesture = Some(Gesture::Rotate {
                    moving,
                    before,
                    active,
                    pivot,
                    start_angle,
                });
            } else {
                let ids = annotate::with_marks(&self.store.document, &self.selected);
                let before = self.store.document.clone();
                let excluded: HashSet<&str> = ids.iter().map(String::as_str).collect();
                let boxes = self.snap_boxes_for(&before, Some(set.bounds), &excluded);
                let snap_x = SnapAxis::from_boxes(&boxes, false);
                let snap_y = SnapAxis::from_boxes(&boxes, true);
                let moving = moving_elements(&before, &ids);
                let edited_ids: HashSet<String> =
                    moving.iter().map(|(_, e)| e.id.clone()).collect();
                let before_key = self.alloc_snapshot_key();
                let active =
                    ActiveEdit::for_edited(&before, before_key, &edited_ids, &self.selected);
                self.gesture = Some(Gesture::Resize {
                    moving,
                    before,
                    active,
                    snap_x,
                    snap_y,
                    handle,
                    bounds0: set.bounds,
                    rotation0: set.rotation,
                });
            }
            return;
        }
        // With a diagram block selected, a press on one of its nodes selects that node and
        // starts dragging it; a double-click still falls through to the source editor.
        if (drag.clicks < 2 || had_inner)
            && self.selected.len() == 1
            && self.tool == Tool::Select
            && let Some(block_id) = self.selected.first().cloned()
            && self
                .store
                .document
                .elements
                .iter()
                .any(|e| e.id == block_id && e.kind == "diagram")
            && self.unlocked_hit(point[0], point[1]).as_deref() == Some(block_id.as_str())
            && let Some(node_id) = super::diagram::node_at(&self.store.document, &block_id, point)
        {
            self.begin_diagram_node_drag(block_id, node_id, point);
            return;
        }
        // With a UML sequence selected, a press on one of its messages starts a reorder drag; a
        // double-click still falls through to edit that message's label or the whole source.
        if drag.clicks < 2
            && self.selected.len() == 1
            && self.tool == Tool::Select
            && let Some(seq_id) = self.selected.first().cloned()
            && self
                .store
                .document
                .elements
                .iter()
                .any(|e| {
                    e.id == seq_id && crate::app::uml::is_editable_sequence(e) && !e.locked
                })
            && self.unlocked_hit(point[0], point[1]).as_deref() == Some(seq_id.as_str())
        {
            let zoom = self.store.document.viewport.zoom.max(0.01);
            let hit = self
                .store
                .document
                .elements
                .iter()
                .find(|e| e.id == seq_id && crate::app::uml::is_editable_sequence(e))
                .and_then(crate::app::uml::sequence_proxy)
                .and_then(|proxy| {
                    crate::uml::sequence::message_hit(&proxy, point, 8.0 / zoom).or_else(|| {
                        crate::uml::sequence::message_label_hit(&proxy, point, 2.0 / zoom)
                    })
                });
            if let Some(message) = hit {
                let before = self.store.document.clone();
                let before_key = self.alloc_snapshot_key();
                let edited_ids: HashSet<String> = HashSet::from([seq_id.clone()]);
                let active =
                    ActiveEdit::for_edited(&before, before_key, &edited_ids, &self.selected);
                self.gesture = Some(Gesture::SequenceMessage {
                    before,
                    active,
                    id: seq_id,
                    message,
                    start: point,
                    moved: false,
                });
                return;
            }
        }
        // Smart elbow segment handles: double-clicking the pinned segment releases it; dragging
        // a handle pins that segment on the grid.
        if drag.clicks >= 2
            && let Some(id) = self.pinned_segment_double_click_at(point)
        {
            self.release_pinned_segment(&id);
            return;
        }
        let zoom = self.store.document.viewport.zoom;
        if let Some((id, handle)) =
            smart_grid::hit_selected_handle(&self.store.document, &self.selected, point, zoom)
        {
            self.begin_pin_segment(id, handle, point);
            return;
        }
        if let Some(end) = self.connector_endpoint_at(point) {
            let before = self.store.document.clone();
            let id = self.selected[0].clone();
            let edited_ids: HashSet<String> = HashSet::from([id.clone()]);
            let before_key = self.alloc_snapshot_key();
            let active = ActiveEdit::for_edited(&before, before_key, &edited_ids, &self.selected);
            self.gesture = Some(Gesture::ConnectorPoint {
                before,
                active,
                id,
                end,
                current: point,
                alt_held: mods.alt,
            });
            return;
        }
        // Direct drag-on-line bending for a single selected connector:
        // grabbing a bound connector's line body (or Alt-dragging an unbound connector)
        // bends it directly in Elbow, Curved, or Straight mode.
        if drag.clicks < 2
            && !mods.shift
            && let [sel_id] = self.selected.as_slice()
            && let Some(conn) = self
                .store
                .document
                .elements
                .iter()
                .find(|e| e.id == *sel_id && !e.locked && geometry::is_connector(e))
            && {
                let is_bound = conn
                    .bindings
                    .as_ref()
                    .is_some_and(|b| b.start_id.is_some() || b.end_id.is_some());
                is_bound || mods.alt
            }
            && self.unlocked_hit(point[0], point[1]).as_deref() == Some(sel_id.as_str())
        {
            let id = sel_id.clone();
            match conn.style.route {
                crate::scene::Route::Elbow if conn.rotation == 0.0 => {
                    let route = geometry::connector_vertices(&self.store.document, conn);
                    if route.len() >= 2 {
                        let range = if route.len() >= 4 {
                            1..route.len() - 2
                        } else {
                            0..route.len() - 1
                        };
                        if let Some((index, _)) = range
                            .map(|i| {
                                (
                                    i,
                                    smart_grid::distance_to_segment(
                                        point,
                                        route[i],
                                        route[i + 1],
                                    ),
                                )
                            })
                            .min_by(|a, b| a.1.total_cmp(&b.1))
                        {
                            let (a, b) = (route[index], route[index + 1]);
                            let horizontal = smart_grid::segment_orientation(a, b)
                                .unwrap_or_else(|| (b[0] - a[0]).abs() >= (b[1] - a[1]).abs());
                            let handle = smart_grid::SegmentHandle {
                                index,
                                start: a,
                                end: b,
                                midpoint: [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0],
                                horizontal,
                                pinned: false,
                            };
                            self.begin_pin_segment(id, handle, point);
                            return;
                        }
                    }
                }
                crate::scene::Route::Curved | crate::scene::Route::Straight => {
                    let mut pts: Vec<Point> = conn
                        .points
                        .iter()
                        .map(|p| [conn.x + p[0], conn.y + p[1]])
                        .collect();
                    if pts.len() < 2 {
                        let drawn = geometry::arrow_points(&self.store.document, conn);
                        if drawn.len() >= 2 {
                            pts = vec![drawn[0], drawn[drawn.len() - 1]];
                        }
                    }
                    if pts.len() >= 2 {
                        // Reuse existing interior bend vertex if close, else insert a new one.
                        let existing = (1..pts.len() - 1).find(|&i| {
                            (pts[i][0] - point[0]).hypot(pts[i][1] - point[1]) * zoom <= 14.0
                        });
                        let index = if let Some(i) = existing {
                            i
                        } else {
                            let seg = (0..pts.len() - 1)
                                .min_by(|&a, &b| {
                                    let da = smart_grid::distance_to_segment(point, pts[a], pts[a + 1]);
                                    let db = smart_grid::distance_to_segment(point, pts[b], pts[b + 1]);
                                    da.total_cmp(&db)
                                })
                                .unwrap_or(0);
                            pts.insert(seg + 1, point);
                            seg + 1
                        };
                        let before = self.store.document.clone();
                        let edited_ids: HashSet<String> = HashSet::from([id.clone()]);
                        let before_key = self.alloc_snapshot_key();
                        let active =
                            ActiveEdit::for_edited(&before, before_key, &edited_ids, &self.selected);
                        self.gesture = Some(Gesture::BendConnector {
                            before,
                            active,
                            id,
                            points0: pts,
                            index,
                            origin: point,
                            moved: false,
                        });
                        return;
                    }
                }
                _ => {}
            }
        }
        if let Some(id) = self.unlocked_hit(point[0], point[1]) {
            if mods.shift {
                let group = self.resolve_click(id.clone());
                if group.iter().all(|m| self.selected.contains(m)) {
                    self.selected.retain(|s| !group.contains(s));
                } else {
                    for m in group {
                        if !self.selected.contains(&m) {
                            self.selected.push(m);
                        }
                    }
                }
                return;
            }
            if drag.clicks >= 2 {
                if let Some(member) = self
                    .store
                    .document
                    .elements
                    .iter()
                    .find(|e| e.id == id && e.kind == "uml_class")
                    .and_then(|e| crate::uml::class::member_at(e, point))
                {
                    self.begin_uml_member_edit(&id, &member);
                    return;
                }
                let zoom = self.store.document.viewport.zoom.max(0.01);
                let message_label = self
                    .store
                    .document
                    .elements
                    .iter()
                    .find(|e| e.id == id && crate::app::uml::is_editable_sequence(e))
                    .and_then(crate::app::uml::sequence_proxy)
                    .and_then(|proxy| {
                        crate::uml::sequence::message_label_hit(&proxy, point, 3.0 / zoom)
                    });
                if let Some(index) = message_label {
                    self.begin_uml_message_edit(&id, index);
                    return;
                }
                // A double-click on a chart's title or an axis title edits it inline; on a
                // legend entry, it opens the series the entry names in the Series panel.
                match self.chart_double_click_at(&id, point) {
                    Some(ChartDoubleClick::Title) => {
                        self.edit_chart_title(&id);
                        return;
                    }
                    Some(ChartDoubleClick::AxisTitle(key, rect)) => {
                        self.edit_axis_title(&id, key, rect);
                        return;
                    }
                    Some(ChartDoubleClick::Legend(name)) => {
                        self.chart_open_series(&id, &name);
                        return;
                    }
                    None => {}
                }
                let entered = self.selected == [id.clone()];
                let has_group = self
                    .store
                    .document
                    .elements
                    .iter()
                    .find(|e| e.id == id)
                    .is_some_and(|e| e.group.is_some());
                if has_group && !entered {
                    self.selected = vec![id];
                    return;
                }
                if let Some(table) =
                    self.store.document.elements.iter().find(|e| {
                        e.id == id && e.table.as_ref().is_some_and(|t| t.row_ids.is_empty())
                    })
                {
                    let (row, column) = Self::table_cell_at(table, point);
                    self.open_table_cell(&id, row, column);
                    return;
                }
                if let Some(target) = self
                    .store
                    .document
                    .elements
                    .iter()
                    .find(|e| e.id == id && geometry::is_connector(e))
                {
                    let index = geometry::Index::new(&self.store.document);
                    let path = geometry::arrow_points(&self.store.document, target);
                    let slack = 3.0_f32.max(4.0 / self.store.document.viewport.zoom);
                    for (end, _, placed) in
                        geometry::connector_end_labels(target, Some(&index), &path)
                    {
                        if point[0] >= placed.at[0] - slack
                            && point[0] <= placed.at[0] + placed.width + slack
                            && point[1] >= placed.at[1] - slack
                            && point[1] <= placed.at[1] + placed.height() + slack
                        {
                            let text = if end == 0 {
                                target
                                    .connector
                                    .as_ref()
                                    .and_then(|x| x.start_label.clone())
                                    .unwrap_or_default()
                            } else {
                                target
                                    .connector
                                    .as_ref()
                                    .and_then(|x| x.end_label.clone())
                                    .unwrap_or_default()
                            };
                            let label_end = if end == 0 {
                                super::ConnectorLabelEnd::Start
                            } else {
                                super::ConnectorLabelEnd::End
                            };
                            self.begin_connector_label_edit(id, label_end, text);
                            return;
                        }
                    }
                }
                let target = self
                    .store
                    .document
                    .elements
                    .iter()
                    .find(|e| e.id == id);
                let Some(target) = target else {
                    return;
                };
                if matches!(target.kind.as_str(), "image" | "scene")
                    || (target.kind == "freehand" && !target.closed)
                {
                    return;
                }
                if target.kind == "shape"
                    && let Some(shape) = target.shape.as_ref()
                    && shape.label_at == crate::packs::format::LabelAt::None
                {
                    if let Some(ir) = crate::geometry::interior_rect(target) {
                        let box_frac = [
                            (ir[0] / target.w.max(1.0)).clamp(0.0, 1.0),
                            (ir[1] / target.h.max(1.0)).clamp(0.0, 1.0),
                            (ir[2] / target.w.max(1.0)).clamp(0.05, 1.0),
                            (ir[3] / target.h.max(1.0)).clamp(0.05, 1.0),
                        ];
                        let mut next = self.store.document.clone();
                        if let Some(el) = next.elements.iter_mut().find(|e| e.id == id)
                            && let Some(s) = el.shape.as_mut()
                        {
                            s.label_at = crate::packs::format::LabelAt::Inside;
                            s.label_box = Some(box_frac);
                        }
                        self.commit(next);
                    } else {
                        return;
                    }
                }
                let value = self
                    .store
                    .document
                    .elements
                    .iter()
                    .find(|e| e.id == id)
                    .and_then(|e| super::edit::source_of(e).or_else(|| e.label.clone()))
                    .unwrap_or_default();
                self.begin_source_edit(id, value);
                return;
            }
            if !self.selected.contains(&id) {
                self.selected = self.resolve_click(id);
                self.drop_claimed_selection();
            }
            self.begin_move(mods, point);
            return;
        }
        if !mods.shift
            && selection::handles_for(&self.store.document, &self.selected)
                .is_some_and(|set| set.contains(point))
        {
            self.begin_move(mods, point);
            return;
        }
        self.gesture = Some(Gesture::Marquee {
            start: point,
            current: point,
            additive: mods.shift,
        });
        if !mods.shift {
            self.selected.clear();
        }
    }

    /// The selected connector's id when `point` lands on its pinned smart-grid segment, for
    /// double-click release.
    fn pinned_segment_double_click_at(&self, point: Point) -> Option<String> {
        smart_grid::pinned_at(
            &self.store.document,
            &self.selected,
            point,
            self.store.document.viewport.zoom,
        )
    }

    /// Starts a segment-pin drag for the smart elbow `handle` under the pointer.
    fn begin_pin_segment(&mut self, id: String, handle: smart_grid::SegmentHandle, origin: Point) {
        let before = self.store.document.clone();
        let Some(e) = before.elements.iter().find(|e| e.id == id) else {
            return;
        };
        let route0 = geometry::connector_vertices(&before, e);
        if handle.index + 1 >= route0.len() {
            return;
        }
        let step = smart_grid::grid_step(&before, e);
        let before_key = self.alloc_snapshot_key();
        let edited_ids: HashSet<String> = HashSet::from([id.clone()]);
        let active = ActiveEdit::for_edited(&before, before_key, &edited_ids, &self.selected);
        self.gesture = Some(Gesture::PinSegment {
            before,
            active,
            id,
            segment: handle.index,
            horizontal: handle.horizontal,
            route0,
            origin,
            step,
            shift: 0.0,
            moved: false,
        });
    }

    fn begin_diagram_node_drag(&mut self, block_id: String, node_id: String, point: Point) {
        let Some(centre) = super::diagram::node_center(&self.store.document, &block_id, &node_id)
        else {
            return;
        };
        let grab = [point[0] - centre[0], point[1] - centre[1]];
        let before = self.store.document.clone();
        let before_key = self.alloc_snapshot_key();
        let edited_ids: HashSet<String> = HashSet::from([block_id.clone()]);
        let active = ActiveEdit::for_edited(&before, before_key, &edited_ids, &self.selected);
        self.diagram.inner = Some((block_id.clone(), node_id.clone()));
        self.gesture = Some(Gesture::DiagramNode {
            before,
            active,
            block_id,
            node_id,
            grab,
            start: point,
            moved: false,
        });
    }

    fn begin_move(&mut self, mods: rune::Mods, point: Point) {
        let ids = selection::with_descendants(&self.store.document, &self.selected);
        // A pin picked directly (not just carried along as a mark's host moves) comes free
        // of its mark here, the same way a dragged connector end re-resolves its binding.
        let selected = self.selected.clone();
        self.detach_selected_pins(&selected);
        let [w, h] = self.canvas_size;
        let top_left = self.screen_to_world(0.0, 0.0);
        let bottom_right = self.screen_to_world(w, h);
        let view_w = (bottom_right[0] - top_left[0]).abs();
        let view_h = (bottom_right[1] - top_left[1]).abs();
        let pad = view_w.max(view_h);
        let padded_view = [
            top_left[0].min(bottom_right[0]) - pad,
            top_left[1].min(bottom_right[1]) - pad,
            top_left[0].max(bottom_right[0]) + pad,
            top_left[1].max(bottom_right[1]) + pad,
        ];
        if mods.alt {
            let before = self.store.document.clone();
            let selected: Vec<Element> = before
                .elements
                .iter()
                .filter(|e| ids.contains(&e.id))
                .cloned()
                .collect();
            // A chart copied without its table keeps the table's rows, as copy and duplicate do.
            let originals = match self.detach_copies(selected) {
                Ok(elements) => elements,
                Err(error) => {
                    self.error = Some(error);
                    return;
                }
            };
            // Inserted live, uncommitted: the Move gesture below commits once at release,
            // so an Alt-drag duplicate is one undo step, not an insert plus a move.
            let duplicates = Self::remap_elements(&originals, [0.0, 0.0]);
            let new_ids: Vec<String> = duplicates.iter().map(|e| e.id.clone()).collect();
            self.store.document.elements.extend(duplicates);
            annotate::continue_pins(&mut self.store.document, &new_ids);
            self.selected = new_ids.clone();
            self.drop_claimed_selection();
            let mut cache = MoveCache::new_in_view(
                &self.store.document,
                &new_ids,
                &self.selected,
                self.scenes_layer,
                Some(padded_view),
                0,
            );
            // The duplicates exist only in the working document, not in `before`, so the
            // active layer must draw them from the live document.
            cache.dependents = true;
            cache.alt_duplicate = true;
            cache.before_key = self.alloc_snapshot_key();
            self.gesture = Some(Gesture::Move {
                before,
                ids: new_ids,
                origin: point,
                cache,
            });
        } else {
            let before = self.store.document.clone();
            let before_key = self.alloc_snapshot_key();
            let cache = MoveCache::new_in_view(
                &before,
                &ids,
                &self.selected,
                self.scenes_layer,
                Some(padded_view),
                before_key,
            );
            self.gesture = Some(Gesture::Move {
                before,
                ids,
                origin: point,
                cache,
            });
        }
    }

    /// One move of the active gesture. Returns whether the frame can be drawn by the camera's
    /// live values alone: a pan or a rigid move.
    fn drag_move(&mut self, mods: rune::Mods, point: Point, tx: &mut rune::Tx) -> bool {
        self.snap_guides.clear();
        let scenes_on = self.scenes_layer;
        let smart_snap = self.smart_snap();
        let mut live = false;
        match &mut self.gesture {
            Some(Gesture::Move { cache, origin, .. }) => {
                let grid = self.store.document.meta.grid_size;
                let zoom = self.store.document.viewport.zoom;
                let (mut dx, mut dy) = (point[0] - origin[0], point[1] - origin[1]);
                let mut snap_axes = (None, None);
                let mut spacing_segments: Vec<([f32; 2], [f32; 2])> = Vec::new();
                // The primary modifier (Ctrl, or Command on macOS) snaps the move to the grid.
                if mods.cmd || mods.ctrl {
                    if let Some((x0, y0)) = cache.anchor {
                        dx = ((x0 + dx) / grid).round() * grid - x0;
                        dy = ((y0 + dy) / grid).round() * grid - y0;
                    }
                } else if !smart_snap || mods.alt {
                    // Smart snap off, or Alt pressed mid-drag: a free move. Alt at press
                    // duplicates instead (see drag_down); pressed during the drag it only
                    // bypasses the snap until released.
                } else {
                    let reach = snapping::reach_for_zoom(zoom);
                    let (sx, sy, guides, snap_x, snap_y) =
                        snap_delta_with_axes(cache, dx, dy, reach);
                    dx = sx;
                    dy = sy;
                    self.snap_guides = guides;
                    snap_axes = (snap_x, snap_y);
                    // Equal spacing fills in on whichever axis did not align: the moving
                    // box between two neighbours snaps to equal gaps, and the gap
                    // segments show while it does.
                    let moving_box = [
                        cache.bounds[0] + dx,
                        cache.bounds[1] + dy,
                        cache.bounds[2] + dx,
                        cache.bounds[3] + dy,
                    ];
                    let (adjusted, segments) = cache.spacing.adjust(
                        moving_box,
                        reach,
                        (snap_axes.0.is_none(), snap_axes.1.is_none()),
                    );
                    dx += adjusted[0] - moving_box[0];
                    dy += adjusted[1] - moving_box[1];
                    for seg in &segments {
                        self.snap_guides.push(*seg);
                    }
                    let pan_origin = self.camera.pan_origin();
                    spacing_segments = segments
                        .iter()
                        .map(|s| {
                            (
                                [s[0] * zoom + pan_origin[0], s[1] * zoom + pan_origin[1]],
                                [s[2] * zoom + pan_origin[0], s[3] * zoom + pan_origin[1]],
                            )
                        })
                        .collect();
                }
                // Direct indexing, |selected| writes: no scan of the document or of its history.
                for &(index, x0, y0) in &cache.moving {
                    if let Some(e) = self.store.document.elements.get_mut(index) {
                        e.x = x0 + dx;
                        e.y = y0 + dy;
                    }
                }
                // The rigid active layer is built from the drag-start document, so it rides this
                // one live offset even when bound connectors reshape alongside it. Only an
                // Alt-drag duplicate (whose elements do not exist in `before`) clears the offset.
                if cache.alt_duplicate {
                    self.camera.clear_drag_offset();
                } else {
                    self.camera.set_drag_offset(dx, dy);
                }
                if mods.cmd || mods.ctrl {
                    self.camera.clear_snap_guides();
                } else {
                    let pan_origin = self.camera.pan_origin();
                    self.camera.set_snap_guides(
                        snap_axes.0.map(|wx| wx * zoom + pan_origin[0]),
                        snap_axes.1.map(|wy| wy * zoom + pan_origin[1]),
                    );
                    self.camera.set_snap_spacing(&spacing_segments);
                }
                // A rigid move needs no commit even when snap guides fire: the tiles keep the
                // drag-start document, the active layer holds the moving elements, snap guides
                // ride live bindings, and the selection rides the live offset.
                live = !cache.dependents && !cache.alt_duplicate;
            }
            Some(Gesture::Marquee { current, .. }) => *current = point,
            Some(Gesture::Region { current, .. }) => *current = point,
            Some(Gesture::Scene { current, free, .. }) => {
                *current = point;
                *free = mods.shift;
            }
            Some(Gesture::Image { current, .. }) => *current = point,
            Some(Gesture::Pin { .. }) => {}
            Some(Gesture::Callout { .. }) => {}
            Some(Gesture::Resize {
                moving,
                handle,
                bounds0,
                rotation0,
                snap_x,
                snap_y,
                ..
            }) => {
                // A rotated or constrained resize does not have world-axis-aligned handles.
                // Do not claim an alignment that the constraint subsequently moves away from.
                let zoom = self.store.document.viewport.zoom;
                let axes = handle.axes();
                let (point, sx, sy) = if smart_snap
                    && *rotation0 == 0.0
                    && !mods.shift
                    && !mods.alt
                    && !mods.ctrl
                    && !mods.cmd
                {
                    snap_point(point, axes, snap_x, snap_y, snapping::reach_for_zoom(zoom))
                } else {
                    (point, None, None)
                };
                set_point_guides(&mut self.snap_guides, &self.camera, zoom, *bounds0, sx, sy);
                resize_selection(
                    &mut self.store.document,
                    moving,
                    *handle,
                    *bounds0,
                    *rotation0,
                    point,
                    mods,
                );
            }
            Some(Gesture::Rotate {
                moving,
                pivot,
                start_angle,
                ..
            }) => {
                let delta = angle(*pivot, point) - *start_angle;
                let step = if mods.shift {
                    15.0_f32.to_radians()
                } else {
                    0.0
                };
                let delta = if step > 0.0 {
                    (delta / step).round() * step
                } else {
                    delta
                };
                let degrees = delta.to_degrees();
                // Direct indexing, |selected| writes: no scan of the document for each element.
                for (index, e0) in moving.iter() {
                    let centre = geometry::centre(e0);
                    let moved = geometry::rotate(centre, *pivot, degrees);
                    let (w0, h0, rot0) = (e0.w, e0.h, e0.rotation);
                    if let Some(e) = self.store.document.elements.get_mut(*index) {
                        e.x = moved[0] - w0 / 2.0;
                        e.y = moved[1] - h0 / 2.0;
                        e.rotation = (rot0 + degrees).rem_euclid(360.0);
                    }
                }
            }
            Some(Gesture::ConnectorPoint {
                id,
                end,
                current,
                alt_held,
                ..
            }) => {
                *current = point;
                *alt_held = mods.alt;
                apply_connector_end(&mut self.store.document, id, *end, point, mods.alt);
            }
            Some(Gesture::DiagramNode {
                block_id,
                node_id,
                grab,
                start,
                moved,
                ..
            }) => {
                let zoom = self.store.document.viewport.zoom;
                if (point[0] - start[0]).abs() + (point[1] - start[1]).abs() > 3.0 / zoom {
                    let centre = [point[0] - grab[0], point[1] - grab[1]];
                    if super::diagram::set_node_center(
                        &mut self.store.document,
                        block_id,
                        node_id,
                        centre,
                    ) {
                        *moved = true;
                    }
                }
            }
            Some(Gesture::SequenceMessage {
                before,
                id,
                message,
                start,
                moved,
                ..
            }) => {
                let zoom = self.store.document.viewport.zoom.max(0.01);
                if travel(point, *start) * zoom > 3.0 {
                    *moved = true;
                    self.store.document =
                        crate::app::uml::sequence_reorder_for_point(before, id, *message, point)
                            .unwrap_or_else(|| before.clone());
                }
            }
            Some(Gesture::PinSegment {
                id,
                segment,
                horizontal,
                route0,
                origin,
                step,
                shift,
                moved,
                ..
            }) => {
                let zoom = self.store.document.viewport.zoom;
                if (point[0] - origin[0]).hypot(point[1] - origin[1]) * zoom
                    > smart_grid::DRAG_SCREEN_THRESHOLD
                {
                    *moved = true;
                }
                let eff_step = if mods.alt { 0.0 } else { *step };
                if let Some(route) =
                    smart_grid::dragged_route(route0, *segment, *horizontal, *origin, point, eff_step)
                {
                    let axis = usize::from(*horizontal);
                    let shifted_idx = if route0.len() >= 4 && *segment >= 1 && *segment + 2 < route0.len() {
                        *segment
                    } else {
                        *segment + 1
                    };
                    *shift = route[shifted_idx][axis] - route0[*segment][axis];
                    if let Some(e) = self
                        .store
                        .document
                        .elements
                        .iter_mut()
                        .find(|e| &e.id == id)
                    {
                        smart_grid::write_route(e, &route);
                    }
                }
            }
            Some(Gesture::BendConnector {
                id,
                points0,
                index,
                origin,
                moved,
                ..
            }) => {
                let zoom = self.store.document.viewport.zoom;
                if (point[0] - origin[0]).hypot(point[1] - origin[1]) * zoom > 2.0 {
                    *moved = true;
                }
                if *moved && *index < points0.len() {
                    let mut pts = points0.clone();
                    pts[*index] = point;
                    if let Some(e) = self
                        .store
                        .document
                        .elements
                        .iter_mut()
                        .find(|e| &e.id == id)
                    {
                        smart_grid::write_route(e, &pts);
                    }
                }
            }
            Some(Gesture::Stroke(pen)) => {
                if pen.move_to(point, self.store.document.viewport.zoom, mods)
                    && self.hold_to_shape()
                    && !mods.alt
                {
                    tx.wake_after(Duration::from_millis(u64::from(HOLD_MS) + 10));
                }
            }
            Some(Gesture::Connector {
                current, alt_held, ..
            }) => {
                *current = point;
                *alt_held = mods.alt;
            }
            Some(Gesture::ShapeDrag {
                id,
                start,
                snap_x,
                snap_y,
                ..
            }) => {
                let moved = (point[0] - start[0]).abs() + (point[1] - start[1]).abs();
                let zoom = self.store.document.viewport.zoom;
                let (point, sx, sy) =
                    if smart_snap && !mods.alt && !mods.ctrl && !mods.cmd && moved > 3.0 / zoom {
                        snap_point(
                            point,
                            (true, true),
                            snap_x,
                            snap_y,
                            snapping::reach_for_zoom(zoom),
                        )
                    } else {
                        (point, None, None)
                    };
                let span = [
                    start[0].min(point[0]),
                    start[1].min(point[1]),
                    start[0].max(point[0]),
                    start[1].max(point[1]),
                ];
                set_point_guides(&mut self.snap_guides, &self.camera, zoom, span, sx, sy);
                if moved > 3.0 / zoom
                    && let Some(e) = self
                        .store
                        .document
                        .elements
                        .iter_mut()
                        .find(|e| &e.id == id)
                {
                    let (x0, y0) = (start[0].min(point[0]), start[1].min(point[1]));
                    let (w, h) = ((start[0] - point[0]).abs(), (start[1] - point[1]).abs());
                    e.x = x0;
                    e.y = y0;
                    e.w = w.max(12.0);
                    e.h = h.max(12.0);
                }
            }
            Some(Gesture::Erase {
                partial,
                path,
                removed,
                ..
            }) => {
                erase_step(
                    &self.store.document,
                    scenes_on,
                    *partial,
                    point,
                    path,
                    removed,
                );
            }
            Some(Gesture::Pan { last }) => {
                let current = self.cursor.unwrap_or(*last);
                let (dx, dy) = (current[0] - last[0], current[1] - last[1]);
                self.store.document.viewport.pan_x += dx;
                self.store.document.viewport.pan_y += dy;
                *last = current;
                self.sync_pan_live(Instant::now(), false, tx);
                live = true;
            }
            Some(Gesture::Laser) => self.push_laser_point(point),
            Some(Gesture::LinkClick {
                start_screen,
                moved,
                ..
            }) => {
                if let Some(cur) = self.cursor {
                    let dx = cur[0] - start_screen[0];
                    let dy = cur[1] - start_screen[1];
                    if (dx * dx + dy * dy).sqrt() > 5.0 {
                        *moved = true;
                    }
                }
            }
            Some(Gesture::ShapeDrop { .. }) => {}
            None => {}
        }
        live
    }

    fn drag_up(&mut self, drag: &mut Drag, mods: rune::Mods, point: Point, tx: &mut rune::Tx) {
        self.drag_up_gesture(drag, mods, point, tx);
        self.apply_pending_commits();
    }

    fn drag_up_gesture(
        &mut self,
        drag: &mut Drag,
        mods: rune::Mods,
        point: Point,
        tx: &mut rune::Tx,
    ) {
        self.snap_guides.clear();
        self.camera.clear_snap_guides();
        self.camera.clear_drag_offset();
        let gesture = self.gesture.take();
        // Rune ends a held drag early when a key repeats on a native window, and holding Space
        // repeats it. A Space pan that ends that way goes on from pointer moves instead.
        if let Some(Gesture::Pan { last }) = &gesture
            && drag.cancelled()
            && self.space_held
        {
            self.space_pan = Some(*last);
        }
        if matches!(gesture, Some(Gesture::Pan { .. })) && self.space_pan.is_none() {
            self.tiles.set_panning(false);
            self.overview_tiles.set_panning(false);
            if self.camera.end_pan_draft() {
                self.overview_tiles.clear();
            }
        }
        match gesture {
            Some(Gesture::LinkClick {
                element_id, moved, ..
            }) => {
                if !drag.cancelled() && !moved {
                    self.trigger_element_link(&element_id, tx);
                }
            }
            Some(Gesture::Move { before, ids, .. }) => {
                let mut after = std::mem::replace(&mut self.store.document, before);
                if !drag.cancelled() {
                    crate::architecture::adopt(&mut after, &ids);
                    self.commit(after);
                } else {
                    self.selected.clear();
                }
            }
            Some(Gesture::ConnectorPoint {
                before, id, end, ..
            }) => {
                if !drag.cancelled() {
                    apply_connector_end(&mut self.store.document, &id, end, point, mods.alt);
                    let after = std::mem::replace(&mut self.store.document, before);
                    self.commit(after);
                } else {
                    self.store.document = before;
                    self.selected.clear();
                }
            }
            Some(Gesture::Resize { before, .. } | Gesture::Rotate { before, .. }) => {
                let after = std::mem::replace(&mut self.store.document, before);
                if !drag.cancelled() {
                    self.commit(after);
                } else {
                    self.selected.clear();
                }
            }
            Some(Gesture::DiagramNode { before, moved, .. }) => {
                let after = std::mem::replace(&mut self.store.document, before);
                if !drag.cancelled() && moved {
                    self.commit(after);
                }
            }
            Some(Gesture::SequenceMessage {
                before,
                id,
                message,
                moved,
                ..
            }) => {
                let _live = std::mem::replace(&mut self.store.document, before);
                if !drag.cancelled() && moved {
                    let base = self.store.document.clone();
                    let after =
                        crate::app::uml::sequence_reorder_for_point(&base, &id, message, point)
                            .unwrap_or_else(|| base.clone());
                    if after != base {
                        self.commit(after);
                    }
                }
            }
            Some(Gesture::PinSegment {
                before,
                id,
                segment,
                horizontal,
                route0,
                origin,
                step,
                shift,
                moved,
                ..
            }) => {
                if drag.cancelled() || !moved {
                    self.store.document = before;
                } else {
                    let route = smart_grid::dragged_route(
                        &route0, segment, horizontal, origin, point, step,
                    )
                    .or_else(|| smart_grid::segment_shifted_route(&route0, segment, shift))
                    .unwrap_or_else(|| route0.clone());
                    let pin_index = if route0.len() >= 4 && segment >= 1 && segment + 2 < route0.len() {
                        segment
                    } else {
                        segment + 1
                    };
                    let mut after = std::mem::replace(&mut self.store.document, before);
                    if pin_index + 1 < route.len()
                        && let Some(e) = after.elements.iter_mut().find(|e| e.id == id.as_str())
                    {
                        smart_grid::write_route(e, &route);
                        if e.style.smart_grid {
                            e.style.pinned_segment = Some([route[pin_index], route[pin_index + 1]]);
                        }
                    }
                    let is_smart = after
                        .elements
                        .iter()
                        .find(|e| e.id == id.as_str())
                        .is_some_and(|e| e.style.smart_grid);
                    if self.commit(after) {
                        self.status = if is_smart {
                            "Segment pinned to grid · Ctrl+Z undo".into()
                        } else {
                            "Elbow adjusted · Ctrl+Z undo".into()
                        };
                    }
                }
            }
            Some(Gesture::BendConnector {
                before,
                id,
                points0,
                index,
                moved,
                ..
            }) => {
                if drag.cancelled() || !moved {
                    self.store.document = before;
                } else {
                    let mut after = std::mem::replace(&mut self.store.document, before);
                    if index < points0.len()
                        && let Some(e) = after.elements.iter_mut().find(|e| e.id == id.as_str())
                    {
                        let mut pts = points0;
                        pts[index] = point;
                        // Collapse redundant vertex if dragged back onto straight line between neighbors.
                        if index >= 1 && index + 1 < pts.len() {
                            let d = smart_grid::distance_to_segment(
                                pts[index],
                                pts[index - 1],
                                pts[index + 1],
                            );
                            if d * after.viewport.zoom < 4.0 && pts.len() > 2 {
                                pts.remove(index);
                            }
                        }
                        smart_grid::write_route(e, &pts);
                    }
                    if self.commit(after) {
                        self.status = "Arrow bent · Ctrl+Z undo".into();
                    }
                }
            }
            Some(Gesture::ShapeDrag { before, id, .. }) => {
                let mut after = std::mem::replace(&mut self.store.document, before);
                if !drag.cancelled() {
                    annotate::adopt(&mut after, std::slice::from_ref(&id));
                    crate::architecture::adopt(&mut after, std::slice::from_ref(&id));
                    if after
                        .elements
                        .iter()
                        .any(|e| e.id == id && e.kind == "frame")
                    {
                        crate::architecture::adopt_children_into_frame(&mut after, &id);
                    }
                    self.commit(after);
                    self.selected = vec![id];
                    self.tool = Tool::Select;
                }
            }
            Some(Gesture::Erase {
                before,
                partial,
                path,
                removed,
                ..
            }) if !drag.cancelled() => {
                self.finish_erase(before, partial, &path, removed);
            }
            Some(Gesture::Erase { before, .. }) => self.store.document = before,
            Some(Gesture::Marquee {
                start,
                current,
                additive,
            }) if !drag.cancelled() => {
                self.finish_marquee(start, current, additive);
            }
            Some(Gesture::Marquee { .. }) => {}
            Some(Gesture::Laser) => {}
            Some(Gesture::Region { start, .. }) if !drag.cancelled() => {
                self.finish_region(start, point);
            }
            Some(Gesture::Region { .. }) => {}
            Some(Gesture::Scene { start, free, .. }) if !drag.cancelled() => {
                self.finish_scene(start, point, free)
            }
            Some(Gesture::Scene { .. }) => {}
            Some(Gesture::Image {
                mode, image, start, ..
            }) if !drag.cancelled() => {
                self.finish_image_gesture(mode, image, start, point);
            }
            Some(Gesture::Pin { start }) if !drag.cancelled() => self.finish_pin(start, point),
            Some(Gesture::Callout { start }) if !drag.cancelled() => {
                self.finish_callout(start, point)
            }
            Some(Gesture::Stroke(mut pen)) if !drag.cancelled() => {
                // A release can be the first event at its final position.
                pen.move_to(point, self.store.document.viewport.zoom, mods);
                self.finish_stroke(pen, mods);
            }
            Some(Gesture::Connector {
                kind,
                start,
                raw_start,
                current,
                start_id,
                start_port,
                start_anchor,
                alt_held,
                ..
            }) if !drag.cancelled() && travel(raw_start, current) > CONNECTOR_DRAG => {
                // A drag places its own connector, so a connector a click started is dropped.
                self.pending_connector = None;
                let zoom = self.store.document.viewport.zoom;
                let end = attached_end(
                    &self.store.document,
                    current,
                    start_id.as_deref(),
                    zoom,
                    alt_held || mods.alt,
                );
                let start = ConnectorAttach {
                    at: start,
                    id: start_id,
                    port: start_port,
                    anchor: start_anchor,
                };
                let element = self.connector_element(kind, &start, &end);
                self.commit_connector(element);
            }
            Some(Gesture::Connector {
                kind,
                start,
                raw_start,
                current,
                start_id,
                start_port,
                start_anchor,
                ..
            }) if !drag.cancelled() => {
                let start = ConnectorAttach {
                    at: start,
                    id: start_id,
                    port: start_port,
                    anchor: start_anchor,
                };
                self.click_connector(kind, start, raw_start, current, mods.alt);
            }
            _ => {}
        }
    }

    fn finish_erase(
        &mut self,
        before: Document,
        partial: bool,
        path: &[Point],
        removed: std::collections::HashSet<String>,
    ) {
        let zoom = before.viewport.zoom;
        let reach = 10.0 / zoom;
        let mut next = before.clone();
        next.elements.retain(|e| !removed.contains(&e.id));
        // Ids a partial erase replaces with fragments: they no longer exist afterwards,
        // so they must leave the selection too, not only wholly removed ids.
        let mut split: HashSet<String> = HashSet::new();
        if partial {
            let mut kept = Vec::new();
            next.elements.retain(|e| {
                if e.kind != "freehand" || e.d.is_some() {
                    return true;
                }
                let world: Vec<Point> = e.points.iter().map(|p| [e.x + p[0], e.y + p[1]]).collect();
                let hit: Vec<bool> = world
                    .iter()
                    .map(|p| {
                        path.iter()
                            .any(|q| (p[0] - q[0]).hypot(p[1] - q[1]) <= reach)
                    })
                    .collect();
                if !hit.iter().any(|h| *h) {
                    return true;
                }
                split.insert(e.id.clone());
                // A run keeps the original indices of its points, so its pressure, times
                // and tilts stay aligned with its points. A one-point run is a dot, which
                // a tap can now commit, so it is kept rather than dropped.
                let mut run_indices: Vec<usize> = Vec::new();
                let mut run: Vec<Point> = Vec::new();
                for (index, (p, h)) in world.iter().zip(&hit).enumerate() {
                    if *h {
                        if !run_indices.is_empty() {
                            kept.push(run_to_element(e, &run_indices, &run));
                        }
                        run_indices.clear();
                        run.clear();
                    } else {
                        run_indices.push(index);
                        run.push(*p);
                    }
                }
                if !run_indices.is_empty() {
                    kept.push(run_to_element(e, &run_indices, &run));
                }
                false
            });
            next.elements.extend(kept);
        }
        // Both wholly removed ids and split originals no longer exist afterwards
        // (split ones were replaced by fragments), so connectors bound to either
        // must detach rather than dangle.
        let mut gone: std::collections::HashSet<&str> =
            removed.iter().map(String::as_str).collect();
        for id in &split {
            gone.insert(id.as_str());
        }
        for e in &mut next.elements {
            if let Err(error) = crate::scene::detach_deleted(&before, e, &gone) {
                self.error = Some(error);
                return;
            }
        }
        self.commit(next);
        self.selected
            .retain(|id| !removed.contains(id) && !split.contains(id));
    }

    fn finish_marquee(&mut self, start: Point, current: Point, additive: bool) {
        let rect = [
            start[0].min(current[0]),
            start[1].min(current[1]),
            start[0].max(current[0]),
            start[1].max(current[1]),
        ];
        let enclosed = current[0] < start[0];
        let index = geometry::Index::new(&self.store.document);
        let scenes_on = self.scenes_layer;
        let mut hit: Vec<String> = self
            .store
            .document
            .elements
            .iter()
            .filter(|e| !e.hidden && !e.locked && super::scene_edit::can_pick_with(scenes_on, e))
            .filter(|e| {
                let b = geometry::bounds(&index, e);
                if enclosed {
                    b[0] >= rect[0] && b[1] >= rect[1] && b[2] <= rect[2] && b[3] <= rect[3]
                } else {
                    b[0] <= rect[2] && b[2] >= rect[0] && b[1] <= rect[3] && b[3] >= rect[1]
                }
            })
            .map(|e| e.id.clone())
            .collect();
        drop(index);
        // Membership in what the marquee found is asked once per element, not once per hit.
        let hits: HashSet<&str> = hit.iter().map(String::as_str).collect();
        let groups: HashSet<&str> = self
            .store
            .document
            .elements
            .iter()
            .filter(|e| hits.contains(e.id.as_str()))
            .filter_map(|e| e.group.as_deref())
            .collect();
        let members: Vec<String> = if groups.is_empty() {
            Vec::new()
        } else {
            self.store
                .document
                .elements
                .iter()
                .filter(|e| e.group.as_deref().is_some_and(|g| groups.contains(g)))
                .filter(|e| !hits.contains(e.id.as_str()))
                .map(|e| e.id.clone())
                .collect()
        };
        drop(hits);
        hit.extend(members);
        drop(groups);
        if additive {
            let known: HashSet<&str> = self.selected.iter().map(String::as_str).collect();
            let added: Vec<String> = hit
                .into_iter()
                .filter(|id| !known.contains(id.as_str()))
                .collect();
            self.selected.extend(added);
        } else {
            self.selected = hit;
        }
        self.drop_claimed_selection();
    }

    /// Shows or hides the outlines of what the last AI run changed.
    pub fn toggle_changes(&mut self) {
        self.changes.shown = !self.changes.shown;
    }

    /// Update live camera bindings and tile sources during a pan step.
    ///
    /// Crossing into overview draft mode follows crate::camera::pan_draft_reason — the
    /// two established static triggers only (zoomed in on a big drawing, or a window
    /// covering very many crisp tiles). Measured work and pressure never draft a pan:
    /// the adaptive entry kept a dense low-zoom pan on half-resolution overview tiles
    /// for the whole gesture. The tile syncs below still record their work for the
    /// zoom quality policy (see record_nav_work). Crisp tiles return on release or
    /// after PAN_SETTLE. Under sustained motion the tiles just past the leading edge
    /// are also prepared ahead (prefetch_ahead), bounded and never mounted early.
    fn sync_pan_live(&mut self, now: Instant, schedule_settle: bool, tx: &mut rune::Tx) {
        self.camera.sync_live(&self.store.document.viewport, now);
        let tile_px = self.tiles.tile_px().max(1.0);
        let evidence = crate::camera::PanDraftEvidence {
            tile_zoom: self.camera.tile_zoom(),
            element_count: self.tiles.element_count(),
            crisp_visible_tiles: (self.canvas_size[0] / tile_px).ceil()
                * (self.canvas_size[1] / tile_px).ceil(),
        };
        let want_draft = crate::camera::pan_draft_reason(&evidence);
        if self.camera.is_pan_draft() {
            self.camera
                .touch_pan_draft(&self.store.document.viewport, now);
            let started = Instant::now();
            self.overview_tiles
                .sync_viewport_only(&self.store.document.viewport, self.canvas_size);
            self.camera.record_nav_work(
                self.overview_tiles.last_entering_elements(),
                started.elapsed(),
                now,
            );
            self.prefetch_ahead(true);
            if schedule_settle {
                tx.wake_after(crate::camera::PAN_SETTLE);
            }
        } else if want_draft
            && self
                .tiles
                .would_cross_range(&self.store.document.viewport, self.canvas_size)
        {
            let oz = self
                .camera
                .enter_pan_draft(&self.store.document.viewport, now);
            self.overview_tiles.set_panning(true);
            let started = Instant::now();
            self.overview_tiles.sync_overview_from(
                &self.tiles,
                oz,
                &self.store.document.viewport,
                self.canvas_size,
            );
            let built = self.overview_tiles.mounted_element_count();
            self.camera.record_nav_work(built, started.elapsed(), now);
            self.camera
                .touch_pan_draft(&self.store.document.viewport, Instant::now());
            if schedule_settle {
                tx.wake_after(crate::camera::PAN_SETTLE);
            }
        } else {
            self.tiles.set_panning(true);
            let started = Instant::now();
            self.tiles
                .sync_viewport_only(&self.store.document.viewport, self.canvas_size);
            self.camera.record_nav_work(
                self.tiles.last_entering_elements(),
                started.elapsed(),
                now,
            );
            self.prefetch_ahead(false);
        }
    }

    /// Warm the prepared elements of the tiles past the leading edge while the pan is
    /// genuinely travelling (a substantial step this event, or a real measured speed),
    /// on whichever source is showing. Bounded and mount-free (see
    /// TileSource::prefetch_direction): at most four tiles and a soft element budget per
    /// event, and coords already prepared or proven empty are skipped, so a light scene's
    /// repeat calls resolve to a handful of memo hits.
    fn prefetch_ahead(&mut self, overview: bool) {
        let step = self.camera.last_pan_step();
        let step_px = (step[0] * step[0] + step[1] * step[1]).sqrt();
        if step_px < 48.0 && self.camera.pan_speed() < 300.0 {
            return;
        }
        if step == [0.0, 0.0] {
            return;
        }
        // The window centre travels opposite the pan delta, in world units.
        let zoom = self.store.document.viewport.zoom.max(1e-4);
        let direction = [-step[0] / zoom, -step[1] / zoom];
        let budget = if self.camera.nav_pressure_high() {
            400
        } else {
            800
        };
        let source = if overview {
            &self.overview_tiles
        } else {
            &self.tiles
        };
        source.prefetch_direction(
            &self.store.document.viewport,
            self.canvas_size,
            direction,
            4,
            budget,
        );
    }

    /// A wheel event from the window, with the `Tx` its live frame reports through.
    pub fn wheel_tx(&mut self, e: WheelEvent, tx: &mut rune::Tx) -> bool {
        self.note_flow_activity();
        // Never serialize the uncommitted geometry of a drag; a presentation has its own camera.
        if self.gesture.is_some() || self.presenting() {
            return true;
        }
        // A wheel left unhandled is what lets rune's own scroll views turn. An open dialog and
        // the panels over the canvas scroll that way, so the canvas must leave their wheel alone.
        if self.modal != Modal::None
            || self.popover == Some(Popover::PresentationSettings)
            || self.wheel_over_chrome(e.x, e.y)
        {
            return false;
        }
        if e.mods.cmd || e.mods.ctrl {
            let zoom = self.store.document.viewport.zoom * (1.0 + e.dy * 0.003);
            self.zoom_about([e.x, e.y], zoom);
            let now = Instant::now();
            let snapped = self.camera.sync_live(&self.store.document.viewport, now);
            if snapped {
                self.tiles.set_panning(false);
                self.overview_tiles.set_panning(false);
                self.overview_tiles.clear();
            }
            // When the zoom snapped, the commit this forces re-rasterizes at the new tile
            // zoom anyway: building entering tiles at the old zoom first would be pure
            // waste (and on a dense drawing, the costly part). Under measured pressure
            // sync_live does not snap until the wide pressured ratio, so the live scale
            // carries the gesture and no remount happens mid-gesture at all.
            let mut remounted = false;
            if !snapped {
                let version = self.tiles.version();
                let started = Instant::now();
                self.tiles
                    .sync_viewport_only(&self.store.document.viewport, self.canvas_size);
                remounted = self.tiles.version() != version;
                self.camera.record_nav_work(
                    self.tiles.last_entering_elements(),
                    started.elapsed(),
                    now,
                );
            }
            if self.camera.is_zoom_settling() {
                tx.wake_after(self.camera.zoom_settle_delay());
            }
            // A zoom inside the cached range only scales the tiles. Stretching past the rebuild
            // ratio or mounting a slice that carries content commits.
            if !snapped && !remounted && self.can_live_only_zoom() {
                tx.live_only();
            }
        } else {
            // A card with more text than it shows takes the wheel before the canvas pans.
            if self.scroll_markdown_card(e.x, e.y, e.dy) {
                return true;
            }
            self.store.document.viewport.pan_x += e.dx;
            self.store.document.viewport.pan_y += e.dy;
            self.sync_pan_live(Instant::now(), true, tx);
            if self.can_live_only_pan() {
                tx.live_only();
            }
        }
        true
    }

    /// A wheel event with no window behind it. Kept for the tests, which drive the state directly.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn wheel(&mut self, e: WheelEvent) -> bool {
        let mut tx = rune::Tx::default();
        self.wheel_tx(e, &mut tx)
    }

    /// Whether a window point lies over one of the chrome panels drawn above the canvas.
    fn wheel_over_chrome(&self, x: f32, y: f32) -> bool {
        self.chrome
            .borrow()
            .iter()
            .any(|&[x0, y0, x1, y1]| (x0..=x1).contains(&x) && (y0..=y1).contains(&y))
    }

    /// Centre the main canvas viewport on a world coordinate without changing zoom.
    /// The world point lands at the centre of the unobstructed rect, so it stays clear
    /// of the floating panels (used by the minimap and scene jumps).
    pub fn center_on_world(&mut self, world: [f32; 2]) {
        let zoom = self.store.document.viewport.zoom;
        let [left, top, right, bottom] = self.unobstructed_canvas_rect();
        self.store.document.viewport.pan_x = (left + right) * 0.5 - world[0] * zoom;
        self.store.document.viewport.pan_y = (top + bottom) * 0.5 - world[1] * zoom;
    }

    /// Click, drag, or double-click inside the minimap interior (`[0..w, 0..h]`).
    ///
    /// - Single click: centre the camera on the clicked world point.
    /// - Drag: smoothly live-pan the canvas via `tx.live_only()`, settling tiles on release.
    /// - Double-click: fit all content into the viewport.
    pub fn minimap_drag_tx(&mut self, drag: &mut Drag, tx: &mut rune::Tx) {
        self.note_flow_activity();
        if self.modal != Modal::None || self.presenting() || self.gesture.is_some() {
            return;
        }
        let Some(tf) = self.camera.minimap_transform() else {
            return;
        };
        let clamp_map =
            |x: f32, y: f32| [x.clamp(0.0, tf.map_size[0]), y.clamp(0.0, tf.map_size[1])];
        match drag.phase {
            Phase::Down => {
                if drag.clicks >= 2 {
                    self.minimap_dragging = false;
                    self.run(super::command::Command::Fit { selection: false }, tx);
                    return;
                }
                self.minimap_dragging = true;
                let [mx, my] = clamp_map(drag.x, drag.y);
                let world = tf.map_to_world([mx, my]);
                self.center_on_world(world);
                self.sync_pan_live(Instant::now(), false, tx);
            }
            Phase::Move => {
                if !self.minimap_dragging {
                    return;
                }
                let [mx, my] = clamp_map(drag.x, drag.y);
                let world = tf.map_to_world([mx, my]);
                self.center_on_world(world);
                self.sync_pan_live(Instant::now(), false, tx);
                if self.can_live_only_pan() {
                    tx.live_only();
                }
            }
            Phase::Up => {
                if !self.minimap_dragging {
                    return;
                }
                self.minimap_dragging = false;
                if !drag.cancelled() {
                    let [mx, my] = clamp_map(drag.x, drag.y);
                    let world = tf.map_to_world([mx, my]);
                    self.center_on_world(world);
                }
                self.tiles.set_panning(false);
                self.overview_tiles.set_panning(false);
                if self.camera.end_pan_draft() {
                    self.overview_tiles.clear();
                }
                self.camera
                    .sync_live(&self.store.document.viewport, Instant::now());
                self.tiles
                    .sync_viewport_only(&self.store.document.viewport, self.canvas_size);
            }
        }
    }

    /// Scroll wheel over the minimap interior: zoom around the mapped world point, keeping that
    /// world coordinate fixed under its screen projection so zooming in converges on it.
    pub fn minimap_wheel_tx(&mut self, e: WheelEvent, tx: &mut rune::Tx) -> bool {
        self.note_flow_activity();
        if self.modal != Modal::None || self.gesture.is_some() || self.presenting() {
            return true;
        }
        if e.dy.abs() <= f32::EPSILON {
            return true;
        }
        let Some(tf) = self.camera.minimap_transform() else {
            return true;
        };
        let mx = e.x.clamp(0.0, tf.map_size[0]);
        let my = e.y.clamp(0.0, tf.map_size[1]);
        let world = tf.map_to_world([mx, my]);
        let old_zoom = self.store.document.viewport.zoom;
        let factor = (1.0 + e.dy * 0.003).clamp(0.5, 2.0);
        let new_zoom = (old_zoom * factor).clamp(*ZOOM.start(), *ZOOM.end());
        let screen = self.world_to_screen(world[0], world[1]);
        self.store.document.viewport.zoom = new_zoom;
        self.store.document.viewport.pan_x = screen[0] - world[0] * new_zoom;
        self.store.document.viewport.pan_y = screen[1] - world[1] * new_zoom;
        let now = Instant::now();
        let snapped = self.camera.sync_live(&self.store.document.viewport, now);
        if snapped {
            self.tiles.set_panning(false);
            self.overview_tiles.set_panning(false);
            self.overview_tiles.clear();
        }
        // As in wheel_tx: a snap commits and re-rasterizes at the new zoom, so building
        // entering tiles at the old zoom first would be wasted work.
        let mut remounted = false;
        if !snapped {
            let version = self.tiles.version();
            let started = Instant::now();
            self.tiles
                .sync_viewport_only(&self.store.document.viewport, self.canvas_size);
            remounted = self.tiles.version() != version;
            self.camera.record_nav_work(
                self.tiles.last_entering_elements(),
                started.elapsed(),
                now,
            );
        }
        if self.camera.is_zoom_settling() {
            tx.wake_after(self.camera.zoom_settle_delay());
        }
        if !snapped && !remounted && self.can_live_only_zoom() {
            tx.live_only();
        }
        true
    }

    /// Scrolls the Markdown card under a screen point by a wheel movement, if the card has more text
    /// than it shows and can still move that way. Returns whether it moved. The position is window
    /// state: nothing is saved or undone.
    fn scroll_markdown_card(&mut self, x: f32, y: f32, dy: f32) -> bool {
        if !self.scrolls_markdown() {
            return false;
        }
        let [wx, wy] = self.screen_to_world(x, y);
        let scenes_on = self.scenes_layer;
        // Almost every wheel movement is over a drawing with no Markdown card under the
        // pointer. One pass over the cards' own boxes answers that before the scroll map is
        // pruned and a hit index is built over the whole document.
        if !markdown_under(&self.store.document, [wx, wy], scenes_on) {
            return false;
        }
        self.forget_stale_scrolls();
        let Some(id) = crate::geometry::hit_where(&self.store.document, wx, wy, |e| {
            super::scene_edit::can_pick_with(scenes_on, e)
        }) else {
            return false;
        };
        let zoom = self.store.document.viewport.zoom;
        let Some(card) = self.store.document.elements.iter().find(|e| e.id == id) else {
            return false;
        };
        if card.kind != "markdown" {
            return false;
        }
        let stored = self.md_scroll.get(&id).copied().unwrap_or(0.0);
        let old = geometry::clamp_markdown_scroll(card, stored);
        // Content moves with the wheel, as the canvas and the lists do: a negative dy shows what
        // lies lower in the card.
        let new = geometry::clamp_markdown_scroll(card, old - dy / zoom);
        if new == old {
            return false;
        }
        self.md_scroll.insert(id, new);
        true
    }

    /// Drops the scroll of cards that no longer exist, so the map cannot keep deleted cards.
    fn forget_stale_scrolls(&mut self) {
        let live: HashSet<&str> = self
            .store
            .document
            .elements
            .iter()
            .map(|e| e.id.as_str())
            .collect();
        self.md_scroll.retain(|id, _| live.contains(id.as_str()));
    }

    /// Change the zoom, keeping what is under a screen point where it is.
    fn zoom_about(&mut self, at: Point, zoom: f32) {
        let world = self.screen_to_world(at[0], at[1]);
        let zoom = zoom.clamp(*ZOOM.start(), *ZOOM.end());
        let viewport = &mut self.store.document.viewport;
        viewport.zoom = zoom;
        viewport.pan_x = at[0] - world[0] * zoom;
        viewport.pan_y = at[1] - world[1] * zoom;
    }

    /// Zoom around the middle of the unobstructed rect, so the visible centre stays
    /// where the person is looking instead of drifting under a side panel.
    pub fn zoom_to(&mut self, zoom: f32) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let [left, top, right, bottom] = self.unobstructed_canvas_rect();
        let middle = [(left + right) * 0.5, (top + bottom) * 0.5];
        self.zoom_about(middle, zoom);
        // A programmatic zoom has no gesture to scale the cache: the tiles move with it now.
        self.tiles.set_panning(false);
        self.overview_tiles.set_panning(false);
        self.overview_tiles.clear();
        self.camera.snap_tile_zoom(&self.store.document.viewport);
    }

    pub fn zoom_by(&mut self, factor: f32) {
        self.zoom_to(self.store.document.viewport.zoom * factor);
    }

    /// The largest rectangular area of the window not covered by any measured editor
    /// panel, as window points '[left, top, right, bottom]'.
    ///
    /// The panels are the ones the view measures each frame (view::CHROME_KEYS): the
    /// floating toolbar, navigation, brand and settings pills, the AI panel, the layers
    /// panel (with its scenes section), the history panel, the minimap, the style
    /// inspector, the region/selection and chart/table/timeline/image context bars, the
    /// status, error, recovery and lease banners, the update pills, the context menu
    /// and the popovers. Measurements come from the last committed view, so a panel that
    /// has just opened is accounted for from the next fit on; before the first layout
    /// (and in tests that set no panels) the full canvas is used.
    ///
    /// This is the shared target for every viewport move that should keep its subject
    /// visible: fit all, fit/zoom to the selection, fitting a drawing on open,
    /// 'zoom_to', 'center_on_world', and the 'focus_world'/'focus_world_rect' navigation
    /// helpers below, which later search and inspector features should call instead of
    /// centring on the whole window.
    pub fn unobstructed_canvas_rect(&self) -> [f32; 4] {
        unobstructed_rect(self.canvas_size, &self.chrome.borrow())
    }

    /// Settles the tile caches after a programmatic viewport change (fit, focus, open).
    fn settle_viewport(&mut self) {
        self.tiles.set_panning(false);
        self.overview_tiles.set_panning(false);
        self.overview_tiles.clear();
        self.camera.snap_tile_zoom(&self.store.document.viewport);
    }

    /// Show everything, or only the selection, as large as fits in the unobstructed rect.
    pub fn fit(&mut self, selection: bool) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        if let Some(world) = self.content_world(selection) {
            self.focus_world_rect(world);
        }
    }

    /// Bring a world point into view, without disturbing the person if it already is:
    /// when the point already falls inside the unobstructed rect nothing moves,
    /// otherwise the view centres on it (in the unobstructed rect) at the current zoom.
    /// This is the navigation entry point for search results, inspector jumps and the
    /// like; it does nothing while a gesture or a modal dialog is active. The command
    /// palette is the exception: its Find mode jumps to hits while the palette itself
    /// is the open modal, aiming the view at where the hit will sit once it closes.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn focus_world(&mut self, world: [f32; 2]) {
        if self.gesture.is_some()
            || (self.modal != Modal::None && self.modal != Modal::CommandPalette)
        {
            return;
        }
        if !world.iter().all(|n| n.is_finite()) {
            return;
        }
        let [left, top, right, bottom] = self.unobstructed_canvas_rect();
        let [sx, sy] = self.world_to_screen(world[0], world[1]);
        if sx >= left && sx <= right && sy >= top && sy <= bottom {
            return;
        }
        self.center_on_world(world);
        self.settle_viewport();
    }

    /// Fit a world rect ('[left, top, right, bottom]') into the unobstructed rect, as
    /// large as fits — the rect form of 'focus_world', for a search hit's element, a
    /// scene, or a selection. A degenerate rect centres on its point at maximum zoom.
    /// Does nothing while a gesture or a modal dialog is active, except the command
    /// palette (see 'focus_world'), whose Find jump is its caller.
    pub fn focus_world_rect(&mut self, world: [f32; 4]) {
        if self.gesture.is_some()
            || (self.modal != Modal::None && self.modal != Modal::CommandPalette)
        {
            return;
        }
        if !world.iter().all(|n| n.is_finite()) {
            return;
        }
        self.store.document.viewport = self.view_fitting(world);
        self.settle_viewport();
    }

    /// The world bounds fit and fit-selection show: everything, or only the selection.
    fn content_world(&self, selection: bool) -> Option<[f32; 4]> {
        let selected = &self.selected;
        geometry::content_bounds(self.drawn_document(), |e| {
            !selection || selected.contains(&e.id)
        })
    }

    /// The viewport showing a world rect centred in the unobstructed rect, as large as fits.
    fn view_fitting(&self, world: [f32; 4]) -> Viewport {
        self.view_fitting_within(world, FIT_MARGIN, *ZOOM.end())
    }

    /// As `view_fitting`, with the caller's margin and zoom cap. The pan is recomputed
    /// from the capped zoom, so the rect stays centred in the unobstructed rect.
    fn view_fitting_within(&self, world: [f32; 4], margin: f32, most_zoom: f32) -> Viewport {
        let [left, top, right, bottom] = self.unobstructed_canvas_rect();
        let w = (right - left).max(1.0);
        let h = (bottom - top).max(1.0);
        let margin = margin.min(w / 4.0).min(h / 4.0);
        let mut next = fitted(world, [w - margin * 2.0, h - margin * 2.0], most_zoom);
        next.zoom = next.zoom.max(*ZOOM.start());
        next.pan_x = (left + right) / 2.0 - (world[0] + world[2]) / 2.0 * next.zoom;
        next.pan_y = (top + bottom) / 2.0 - (world[1] + world[3]) / 2.0 * next.zoom;
        next
    }

    /// Fits a drawing that was just opened, once the window has measured its size: the first layout
    /// calls this. An empty drawing takes the default view. It happens once per open.
    ///
    /// Automatic fit-on-open only: the fitted zoom is capped at 100% with a 24-point
    /// margin, so a small drawing opens at its natural size, centred, instead of
    /// magnified. Explicit Fit and fit-selection keep their larger margin-free cap.
    pub fn apply_pending_fit(&mut self) {
        let [w, h] = self.canvas_size;
        if !self.fit_pending || w <= 0.0 || h <= 0.0 {
            return;
        }
        self.fit_pending = false;
        let opened = self
            .content_world(false)
            .map(|world| self.view_fitting_within(world, OPEN_FIT_MARGIN, OPEN_FIT_MAX_ZOOM));
        self.store.document.viewport = opened.unwrap_or_default();
        self.settle_viewport();
    }

    pub(super) fn cancel_gesture(&mut self) {
        self.minimap_dragging = false;
        self.camera.clear_drag_offset();
        self.tiles.set_panning(false);
        self.overview_tiles.set_panning(false);
        self.camera.end_pan_draft();
        self.overview_tiles.clear();
        if let Some(
            Gesture::Move { before, .. }
            | Gesture::Resize { before, .. }
            | Gesture::Rotate { before, .. }
            | Gesture::PinSegment { before, .. }
            | Gesture::BendConnector { before, .. }
            | Gesture::ConnectorPoint { before, .. }
            | Gesture::DiagramNode { before, .. }
            | Gesture::SequenceMessage { before, .. }
            | Gesture::ShapeDrag { before, .. }
            | Gesture::Erase { before, .. },
        ) = self.gesture.take()
        {
            self.store.document = before;
        }
        self.snap_guides.clear();
        self.camera.clear_snap_guides();
    }

    pub fn gesture_points(&self) -> Option<Vec<[f32; 2]>> {
        match &self.gesture {
            Some(Gesture::Stroke(pen)) => Some(pen.points.clone()),
            Some(Gesture::Connector { start, current, .. }) => Some(vec![*start, *current]),
            _ => None,
        }
    }

    /// The points, timing, pressure and tilt of a pen stroke in progress, for the live ink-based preview.
    #[allow(clippy::type_complexity)]
    pub fn gesture_pen(&self) -> Option<(&[Point], &[u32], &[f32], &[[f32; 2]])> {
        match &self.gesture {
            Some(Gesture::Stroke(pen)) => {
                Some((&pen.points, &pen.time_ms, &pen.pressure, &pen.tilt))
            }
            _ => None,
        }
    }

    /// Whether the stroke in progress is a highlighter stroke, drawn with the highlighter's own
    /// colour and width.
    pub fn gesture_highlighter(&self) -> bool {
        matches!(&self.gesture, Some(Gesture::Stroke(pen)) if pen.highlighter)
    }

    fn update_setting(
        &mut self,
        apply: impl FnOnce(&mut crate::ai::Settings),
        status: impl Into<String>,
    ) {
        if self.snapshot_only || self.canvas_only {
            apply(&mut self.settings);
        } else {
            match crate::ai::Settings::update(apply) {
                Ok(next) => self.settings = next,
                Err(error) => {
                    self.error = Some(format!("Settings: {error}"));
                    return;
                }
            }
        }
        self.status = status.into();
    }

    /// Whether hold-to-shape is on. This is the persisted `hold_to_shape` setting, off by
    /// default; smart snap is a separate setting and is not conflated with it.
    pub(super) fn hold_to_shape(&self) -> bool {
        self.settings.hold_to_shape
    }

    /// Turns hold-to-shape on or off and persists it (in a snapshot/headless run it only
    /// changes this window). Off is the default, so a held stroke stays freehand.
    pub fn set_hold_to_shape(&mut self, on: bool) {
        if self.settings.hold_to_shape == on {
            return;
        }
        self.update_setting(
            |s| s.hold_to_shape = on,
            if on {
                "Hold to shape on"
            } else {
                "Hold to shape off"
            },
        );
    }

    /// Toggles hold-to-shape. Bound to the Settings > Drawing & input switch and `Alt+Shift+G`.
    pub fn toggle_hold_to_shape(&mut self) {
        let on = !self.settings.hold_to_shape;
        self.set_hold_to_shape(on);
    }

    /// Whether stylus pressure & tilt recording is on. Default is `true`.
    pub fn pen_pressure(&self) -> bool {
        self.settings.pen_pressure
    }

    /// Turns stylus pressure & tilt recording on or off and persists it.
    pub fn set_pen_pressure(&mut self, on: bool) {
        if self.settings.pen_pressure == on {
            return;
        }
        self.update_setting(
            |s| s.pen_pressure = on,
            if on {
                "Pen pressure on"
            } else {
                "Pen pressure off"
            },
        );
    }

    /// Toggles stylus pressure & tilt recording.
    pub fn toggle_pen_pressure(&mut self) {
        let on = !self.settings.pen_pressure;
        self.set_pen_pressure(on);
    }

    /// Whether recorded freehand strokes are path-smoothed by default. Default is `true`.
    pub fn stroke_smoothing(&self) -> bool {
        self.settings.stroke_smoothing
    }

    /// Turns recorded freehand stroke smoothing on or off and persists it.
    pub fn set_stroke_smoothing(&mut self, on: bool) {
        if self.settings.stroke_smoothing == on {
            return;
        }
        self.update_setting(
            |s| s.stroke_smoothing = on,
            if on {
                "Stroke smoothing on"
            } else {
                "Stroke smoothing off"
            },
        );
    }

    /// Toggles recorded freehand stroke smoothing.
    pub fn toggle_stroke_smoothing(&mut self) {
        let on = !self.settings.stroke_smoothing;
        self.set_stroke_smoothing(on);
    }

    /// Updates live modifier flags on an active stroke so Shift/Alt immediately affect the
    /// before-release shape preview.
    pub(super) fn update_gesture_mods(&mut self, mods: rune::Mods) {
        if let Some(Gesture::Stroke(pen)) = &mut self.gesture {
            pen.shift_held = mods.shift;
            pen.alt_held = mods.alt;
        }
        if let Some(
            Gesture::Connector { alt_held, .. } | Gesture::ConnectorPoint { alt_held, .. },
        ) = &mut self.gesture
        {
            *alt_held = mods.alt;
        }
        if let Some(pending) = &mut self.pending_connector {
            pending.alt_held = mods.alt;
        }
    }

    /// Ends an active stylus stroke/erase if the window loses focus so nothing stays stuck down.
    pub(super) fn end_stylus_on_focus_loss(&mut self) {
        self.suppress_pointer_drag = false;
        let is_stylus = matches!(
            self.gesture,
            Some(Gesture::Stroke(Pen {
                source: StrokeSource::Stylus { .. },
                ..
            })) | Some(Gesture::Erase {
                source: StrokeSource::Stylus { .. },
                ..
            })
        );
        if !is_stylus {
            return;
        }
        match self.gesture.take() {
            Some(Gesture::Stroke(pen)) => {
                self.finish_stroke(pen, rune::Mods::default());
                self.apply_pending_commits();
            }
            Some(Gesture::Erase {
                before,
                partial,
                path,
                removed,
                ..
            }) => {
                self.finish_erase(before, partial, &path, removed);
                self.apply_pending_commits();
            }
            _ => {}
        }
    }

    fn finish_stroke(&mut self, pen: Pen, mods: rune::Mods) {
        let was_highlighter = pen.highlighter;
        if pen.points.is_empty() {
            return;
        }
        let shift_snap = mods.shift && !mods.alt;
        let hold_snap = self.hold_to_shape() && !mods.alt && pen.held_at_end();
        let recognized = (shift_snap || hold_snap)
            .then(|| recognize_shape(&pen.points))
            .flatten();
        let mut next = self.store.document.clone();
        let id = match &recognized {
            Some(shape) if shape.kind == "freeform" => {
                let [x0, y0, x1, y1] = shape.bounds;
                let mut e = self
                    .defaults
                    .element("freehand", (x0 + x1) * 0.5, (y0 + y1) * 0.5);
                e.x = x0;
                e.y = y0;
                e.w = (x1 - x0).max(if shape.closed { 12.0 } else { 1.0 });
                e.h = (y1 - y0).max(if shape.closed { 12.0 } else { 1.0 });
                e.closed = shape.closed;
                e.d = shape.svg_d.clone();
                e.points.clear();
                if shape.closed {
                    e.brush = None;
                    e.hand = (self.defaults.shape.hand != crate::scene::Hand::Clean)
                        .then_some(self.defaults.shape.hand);
                    e.style.fill = self.defaults.fill.clone();
                    e.style.stroke_width = self.defaults.shape.width;
                } else {
                    let (colour, width) = self.defaults.freehand_look(was_highlighter);
                    e.style.stroke = colour;
                    e.style.stroke_width = width;
                    e.style.opacity = self.defaults.opacity;
                    e.brush = Some(if was_highlighter {
                        Brush::Highlighter
                    } else {
                        self.defaults.brush
                    });
                    e.hand = (self.defaults.hand != crate::scene::Hand::Clean)
                        .then_some(self.defaults.hand);
                }
                e.author = Some(Author::User);
                let id = e.id.clone();
                next.elements.push(e);
                id
            }
            Some(shape) => {
                let [x0, y0, x1, y1] = shape.bounds;
                let mut e = self
                    .defaults
                    .element(shape.kind, (x0 + x1) / 2.0, (y0 + y1) / 2.0);
                e.x = x0;
                e.y = y0;
                e.w = (x1 - x0).max(12.0);
                e.h = (y1 - y0).max(12.0);
                e.rotation = shape.rotation;
                if shape.kind == "line" {
                    let [a, b] = shape
                        .line
                        .unwrap_or([pen.points[0], pen.points[pen.points.len() - 1]]);
                    e.points = vec![[a[0] - x0, a[1] - y0], [b[0] - x0, b[1] - y0]];
                    // A snapped pen stroke is always a plain straight line, never inheriting
                    // arrowheads, elbow routing, smart grid, or a UML relation from arrow defaults.
                    e.style.route = crate::scene::Route::Straight;
                    e.style.smart_grid = false;
                    e.style.avoid_crossings = false;
                    e.style.arrow_start = None;
                    e.style.arrow_end = None;
                    e.connector = None;
                    e.label = None;
                }
                e.author = Some(Author::User);
                let id = e.id.clone();
                next.elements.push(e);
                id
            }
            None => {
                let e = pen.element(&self.defaults);
                let id = e.id.clone();
                next.elements.push(e);
                id
            }
        };
        annotate::adopt(&mut next, std::slice::from_ref(&id));
        self.commit(next);
        if recognized.is_some() {
            self.selected = vec![id];
            // Conversion must not strand the person on Select: the pen (or the
            // highlighter, for a highlighter stroke) is ready for the next mark.
            self.tool = if was_highlighter {
                Tool::Highlighter
            } else {
                Tool::Pen
            };
        }
    }

    /// Drains coherent XInput2 stylus events and routes pen/eraser strokes directly.
    /// Returns whether any UI state changed.
    pub(super) fn drain_stylus_events(&mut self, tx: &mut rune::Tx) -> bool {
        use crate::tablet::{StylusKind, ToolKind};

        let events = crate::tablet::take_events();
        if events.is_empty() {
            return false;
        }
        let scale = self.display_scale.get();
        let scale = if scale.is_finite() && scale > 0.01 {
            scale
        } else {
            1.0
        };
        let mut changed = false;
        for ev in events {
            let screen = [(ev.x as f32) / scale, (ev.y as f32) / scale];
            let mods = x11_mods(ev.mods);
            let pressure = self.pen_pressure().then_some(ev.pressure).flatten();
            let tilt = self.pen_pressure().then_some(ev.tilt).flatten();

            if self.modal == Modal::Calibrate {
                match ev.kind {
                    StylusKind::Press { button: 1 } => {
                        self.calibration.begin_with_pressure(screen, pressure);
                        self.suppress_pointer_drag = true;
                        changed = true;
                    }
                    StylusKind::Motion if ev.contact => {
                        self.calibration.extend_with_pressure(screen, pressure);
                        changed = true;
                    }
                    StylusKind::Release { button: 1 } | StylusKind::Leave => {
                        if matches!(ev.kind, StylusKind::Release { button: 1 }) {
                            self.calibration.extend_with_pressure(screen, pressure);
                        }
                        if self.calibration.end() {
                            changed = true;
                        }
                    }
                    _ => {}
                }
                continue;
            }
            if self.modal != Modal::None || self.presenting() {
                continue;
            }

            let point = self.screen_to_world(screen[0], screen[1]);
            match ev.kind {
                StylusKind::Press { button: 1 } => {
                    if self.space_held
                        || self.popover.is_some()
                        || self.point_over_chrome(screen[0], screen[1])
                    {
                        continue;
                    }
                    let is_eraser = ev.tool == ToolKind::Eraser || self.tool == Tool::Eraser;
                    if !is_eraser && !self.tool.is_pen() {
                        continue;
                    }
                    self.cursor = Some(screen);
                    if drag_edits(self.tool, ev.tool == ToolKind::Eraser)
                        && self.claim_message_at(point).is_some()
                    {
                        self.error = Some(super::jobs::GUARD_MESSAGE.to_owned());
                        self.suppress_pointer_drag = true;
                        changed = true;
                        continue;
                    }
                    let smooth = self.stroke_smoothing();
                    // Case B: Rune's emulated pointer Drag(Down) arrived just before XI2 Press.
                    // Promote it in place to the coherent Stylus stream if it matches closely.
                    let near = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).hypot(a[1] - b[1]) <= 12.0;
                    let promoted = match &mut self.gesture {
                        Some(Gesture::Stroke(pen))
                            if pen.source == StrokeSource::Pointer
                                && !is_eraser
                                && pen.started.elapsed() <= Duration::from_millis(50)
                                && near(pen.start_screen, screen) =>
                        {
                            *pen = Pen::start_stylus(
                                point,
                                screen,
                                ev.device_id,
                                ev.time_ms,
                                pressure,
                                tilt,
                                self.tool == Tool::Highlighter,
                                smooth,
                                mods,
                            );
                            true
                        }
                        Some(Gesture::Erase {
                            source,
                            started,
                            start_screen,
                            partial,
                            path,
                            ..
                        }) if *source == StrokeSource::Pointer
                            && is_eraser
                            && started.elapsed() <= Duration::from_millis(50)
                            && near(*start_screen, screen) =>
                        {
                            *source = StrokeSource::Stylus {
                                device_id: ev.device_id,
                            };
                            *partial = mods.shift;
                            *path = vec![point];
                            true
                        }
                        _ => false,
                    };
                    if !promoted {
                        self.space_pan = None;
                        self.camera.clear_drag_offset();
                        if is_eraser {
                            self.gesture = Some(Gesture::Erase {
                                source: StrokeSource::Stylus {
                                    device_id: ev.device_id,
                                },
                                started: Instant::now(),
                                start_screen: screen,
                                before: self.store.document.clone(),
                                partial: mods.shift,
                                path: vec![point],
                                removed: std::collections::HashSet::new(),
                            });
                        } else {
                            self.gesture = Some(Gesture::Stroke(Pen::start_stylus(
                                point,
                                screen,
                                ev.device_id,
                                ev.time_ms,
                                pressure,
                                tilt,
                                self.tool == Tool::Highlighter,
                                self.stroke_smoothing(),
                                mods,
                            )));
                            if self.hold_to_shape() && !mods.alt {
                                tx.wake_after(Duration::from_millis(u64::from(HOLD_MS) + 10));
                            }
                        }
                    }
                    self.suppress_pointer_drag = true;
                    changed = true;
                }
                StylusKind::Motion if ev.contact => {
                    self.cursor = Some(screen);
                    match &mut self.gesture {
                        Some(Gesture::Stroke(pen))
                            if pen.source
                                == StrokeSource::Stylus {
                                    device_id: ev.device_id,
                                } =>
                        {
                            if pen.move_stylus(
                                point,
                                self.store.document.viewport.zoom,
                                ev.time_ms,
                                pressure,
                                tilt,
                                mods,
                            ) && self.hold_to_shape()
                                && !mods.alt
                            {
                                tx.wake_after(Duration::from_millis(u64::from(HOLD_MS) + 10));
                            }
                            changed = true;
                        }
                        Some(Gesture::Erase {
                            source,
                            partial,
                            path,
                            removed,
                            ..
                        }) if *source
                            == StrokeSource::Stylus {
                                device_id: ev.device_id,
                            } =>
                        {
                            erase_step(
                                &self.store.document,
                                self.scenes_layer,
                                *partial,
                                point,
                                path,
                                removed,
                            );
                            changed = true;
                        }
                        _ => {}
                    }
                }
                StylusKind::Release { button: 1 } | StylusKind::Leave => {
                    let matching = match &self.gesture {
                        Some(Gesture::Stroke(pen)) => {
                            pen.source
                                == StrokeSource::Stylus {
                                    device_id: ev.device_id,
                                }
                        }
                        Some(Gesture::Erase { source, .. }) => {
                            *source
                                == StrokeSource::Stylus {
                                    device_id: ev.device_id,
                                }
                        }
                        _ => false,
                    };
                    if !matching {
                        continue;
                    }
                    let is_release = matches!(ev.kind, StylusKind::Release { button: 1 });
                    match self.gesture.take() {
                        Some(Gesture::Stroke(mut pen)) => {
                            if is_release {
                                pen.move_stylus(
                                    point,
                                    self.store.document.viewport.zoom,
                                    ev.time_ms,
                                    pressure,
                                    tilt,
                                    mods,
                                );
                            }
                            self.finish_stroke(pen, mods);
                            self.apply_pending_commits();
                            changed = true;
                        }
                        Some(Gesture::Erase {
                            before,
                            partial,
                            mut path,
                            removed,
                            ..
                        }) => {
                            if is_release {
                                path.push(point);
                            }
                            self.finish_erase(before, partial, &path, removed);
                            self.apply_pending_commits();
                            changed = true;
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        changed
    }

    /// The shape the pen stroke in progress would become on release, for the canvas to
    /// preview before the pointer lifts. `None` unless Shift is held (without Alt) or
    /// hold-to-shape is opted in (without Alt) and the pointer has been held still for
    /// [`HOLD_MS`], and the stroke recognises as a line, rectangle, ellipse, diamond or triangle.
    pub fn hold_shape_candidate(&self) -> Option<HoldShapeCandidate> {
        let Some(Gesture::Stroke(pen)) = &self.gesture else {
            return None;
        };
        let active = (pen.shift_held && !pen.alt_held)
            || (self.hold_to_shape() && !pen.alt_held && pen.held_at_end());
        if !active {
            return None;
        }
        let shape = recognize_shape(&pen.points)?;
        Some(HoldShapeCandidate {
            kind: shape.kind,
            bounds: shape.bounds,
            line: shape.line,
            polygon: shape.polygon,
            closed: shape.closed,
        })
    }

    pub fn gesture_brush(&self) -> Option<crate::scene::Brush> {
        match &self.gesture {
            Some(Gesture::Stroke(pen)) if pen.highlighter => Some(Brush::Highlighter),
            Some(Gesture::Stroke(_)) => Some(self.defaults.brush),
            _ => None,
        }
    }

    /// The region being dragged out right now, in world units.
    pub fn region_draft(&self) -> Option<[f32; 4]> {
        match &self.gesture {
            Some(Gesture::Region { start, current }) => Some([
                start[0].min(current[0]),
                start[1].min(current[1]),
                start[0].max(current[0]),
                start[1].max(current[1]),
            ]),
            _ => None,
        }
    }

    /// The scene being marked with the Scene tool, as a rectangle `[left, top, right, bottom]`.
    pub fn scene_draft(&self) -> Option<[f32; 4]> {
        match &self.gesture {
            Some(Gesture::Scene {
                start,
                current,
                free,
            }) => Some(super::scene_edit::scene_rect(*start, *current, *free)),
            _ => None,
        }
    }

    pub fn marquee_world(&self) -> Option<[f32; 4]> {
        match &self.gesture {
            Some(Gesture::Marquee { start, current, .. }) => Some([
                start[0].min(current[0]),
                start[1].min(current[1]),
                start[0].max(current[0]),
                start[1].max(current[1]),
            ]),
            _ => None,
        }
    }

    /// The document a Move drag started from, its immutable snapshot key, the paint-ordered
    /// moving and dependent indices, whether this is an Alt-drag duplicate, and whether the
    /// selection includes a connector. `None` when the gesture is not a Move.
    pub fn active_move_indices(&self) -> Option<ActiveMove<'_>> {
        match &self.gesture {
            Some(Gesture::Move { before, cache, .. }) => Some(ActiveMove {
                before,
                before_key: cache.before_key,
                moving_indices: &cache.moving_indices,
                dependent_indices: &cache.dependent_indices,
                alt_duplicate: cache.alt_duplicate,
                selected_has_connector: cache.selected_has_connector,
            }),
            _ => None,
        }
    }

    /// The document a Move drag started from, the ids it moves, and the live offset so far in
    /// camera points. `None` when the gesture is not a Move.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn active_move_layer(&self) -> Option<(&Document, &[String], [f32; 2])> {
        match &self.gesture {
            Some(Gesture::Move { before, ids, .. }) => {
                Some((before, ids, self.camera.drag_offset().get()))
            }
            _ => None,
        }
    }

    /// The ids a Move drag draws itself rather than leaving in the cached tiles: the moving
    /// elements, every connector bound to one of them, and every pin sitting on one. Empty when
    /// no Move drag is active.
    pub fn active_move_excludes(&self) -> HashSet<String> {
        let Some(Gesture::Move {
            before, ids, cache, ..
        }) = &self.gesture
        else {
            return HashSet::new();
        };
        if cache.alt_duplicate {
            return ids.iter().cloned().collect();
        }
        let mut out =
            HashSet::with_capacity(cache.moving_indices.len() + cache.dependent_indices.len());
        for &i in &cache.moving_indices {
            if let Some(e) = before.elements.get(i) {
                out.insert(e.id.clone());
            }
        }
        for &i in &cache.dependent_indices {
            if let Some(e) = before.elements.get(i) {
                out.insert(e.id.clone());
            }
        }
        out
    }

    /// Whether a connector or pin bound to the moving elements reshapes with them, so the active
    /// layer must be drawn from the live document instead of a rigid live offset.
    pub fn active_move_has_dependents(&self) -> bool {
        match &self.gesture {
            Some(Gesture::Move { cache, .. }) => cache.dependents,
            _ => false,
        }
    }

    /// What the canvas needs to draw the running manipulation (Move, Resize, Rotate,
    /// ConnectorPoint or ShapeDrag) without scanning the document: the frozen drag-start
    /// document and its unique snapshot key, the affected indices, and the selection's
    /// start bounds. 'rigid_from_before' is the Move case whose selection rides the drag
    /// offset from 'before', so its start bounds are exact for every selected element.
    pub fn active_manipulation(&self) -> Option<ActiveManipulation<'_>> {
        match &self.gesture {
            Some(Gesture::Move { cache, .. }) => Some(ActiveManipulation {
                affected_set: &cache.affected_set,
                sel_bounds: &cache.sel_bounds,
                rigid_from_before: !cache.alt_duplicate && !cache.selected_has_connector,
            }),
            Some(Gesture::Resize { active, .. })
            | Some(Gesture::Rotate { active, .. })
            | Some(Gesture::ConnectorPoint { active, .. })
            | Some(Gesture::DiagramNode { active, .. })
            | Some(Gesture::SequenceMessage { active, .. })
            | Some(Gesture::PinSegment { active, .. })
            | Some(Gesture::BendConnector { active, .. })
            | Some(Gesture::ShapeDrag { active, .. }) => Some(ActiveManipulation {
                affected_set: &active.affected_set,
                sel_bounds: &active.sel_bounds,
                rigid_from_before: false,
            }),
            _ => None,
        }
    }

    /// The connector id and segment index whose handle is being dragged right now, for the
    /// selection overlay to keep that handle highlighted while the pointer moves away from it.
    pub fn pinning_segment(&self) -> Option<(&str, usize)> {
        match &self.gesture {
            Some(Gesture::PinSegment { id, segment, .. }) => Some((id.as_str(), *segment)),
            _ => None,
        }
    }

    /// The non-Move manipulation in flight (Resize, Rotate, ConnectorPoint, PinSegment or
    /// ShapeDrag), for freezing the tiles on its drag-start document and redrawing only its
    /// affected elements. 'None' during a Move (see 'active_move_indices') and when idle.
    pub fn active_edit(&self) -> Option<ActiveEditView<'_>> {
        match &self.gesture {
            Some(Gesture::Resize { before, active, .. })
            | Some(Gesture::Rotate { before, active, .. })
            | Some(Gesture::ConnectorPoint { before, active, .. })
            | Some(Gesture::DiagramNode { before, active, .. })
            | Some(Gesture::SequenceMessage { before, active, .. })
            | Some(Gesture::PinSegment { before, active, .. })
            | Some(Gesture::BendConnector { before, active, .. })
            | Some(Gesture::ShapeDrag { before, active, .. }) => Some(ActiveEditView {
                before,
                before_key: active.before_key,
                affected: &active.affected,
                exclude_ids: &active.exclude_ids,
            }),
            _ => None,
        }
    }
    /// Moves a Space pan whose drag ended early to the pointer at window point (x, y), while Space
    /// and a mouse button (`pressing`) are still down; otherwise ends it. Returns whether the view
    /// moved.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn continue_space_pan(&mut self, x: f32, y: f32, pressing: bool) -> bool {
        let mut tx = rune::Tx::default();
        self.continue_space_pan_tx(x, y, pressing, &mut tx)
    }

    /// The same, reporting a live frame through `tx` so the window does not re-run the view.
    pub fn continue_space_pan_tx(
        &mut self,
        x: f32,
        y: f32,
        pressing: bool,
        tx: &mut rune::Tx,
    ) -> bool {
        self.note_flow_activity();
        let Some(last) = self.space_pan else {
            return false;
        };
        if !(self.space_held && pressing) {
            self.space_pan = None;
            self.tiles.set_panning(false);
            self.overview_tiles.set_panning(false);
            if self.camera.end_pan_draft() {
                self.overview_tiles.clear();
            }
            return false;
        }
        self.store.document.viewport.pan_x += x - last[0];
        self.store.document.viewport.pan_y += y - last[1];
        self.space_pan = Some([x, y]);
        self.sync_pan_live(Instant::now(), false, tx);
        if self.can_live_only_pan() {
            tx.live_only();
        }
        true
    }

    /// Whether a connector's first click is waiting for its second.
    pub fn connector_pending(&self) -> bool {
        self.pending_connector.is_some()
    }

    /// Ends a connector that a click started and is still waiting for its second click. Returns
    /// whether there was one.
    pub(super) fn cancel_connector(&mut self) -> bool {
        self.pending_connector.take().is_some()
    }

    /// The pointer shape while Space is held: an open hand, closed while a pan drag holds it.
    pub fn pan_cursor(&self) -> Option<Cursor> {
        if self.space_held {
            let panning = matches!(self.gesture, Some(Gesture::Pan { .. })) || self.space_pan.is_some();
            return Some(if panning {
                Cursor::Grabbing
            } else {
                Cursor::Grab
            });
        }
        if self.link_ui.link_hover_active() {
            return Some(Cursor::Pointer);
        }
        None
    }

    /// The connector a drag or a waiting click is placing, as its preview shows it.
    pub fn connector_draft(&self) -> Option<ConnectorDraft> {
        if !self.tool.is_connector() {
            return None;
        }
        let zoom = self.store.document.viewport.zoom;
        match &self.gesture {
            Some(Gesture::Connector {
                start,
                current,
                start_id,
                start_port,
                alt_held,
                ..
            }) => {
                let end = attached_end(
                    &self.store.document,
                    *current,
                    start_id.as_deref(),
                    zoom,
                    *alt_held,
                );
                Some(ConnectorDraft {
                    pending: false,
                    start: *start,
                    end: end.at,
                    pointer: *current,
                    start_id: start_id.clone(),
                    end_id: end.id,
                    start_port: start_port.clone(),
                    end_port: end.port,
                    alt: *alt_held,
                })
            }
            Some(Gesture::ConnectorPoint {
                id,
                end,
                current,
                alt_held,
                ..
            }) => {
                let other = connector_other_end(&self.store.document, id, *end);
                let snapped = attached_end(
                    &self.store.document,
                    *current,
                    other.as_deref(),
                    zoom,
                    *alt_held,
                );
                Some(ConnectorDraft {
                    pending: false,
                    start: snapped.at,
                    end: snapped.at,
                    pointer: *current,
                    start_id: snapped.id.clone(),
                    end_id: snapped.id,
                    start_port: snapped.port.clone(),
                    end_port: snapped.port,
                    alt: *alt_held,
                })
            }
            Some(_) => None,
            None => {
                let pending = self.pending_connector.as_ref()?;
                let pointer = self.cursor?;
                let raw = self.screen_to_world(pointer[0], pointer[1]);
                let end = attached_end(
                    &self.store.document,
                    raw,
                    pending.start_id.as_deref(),
                    zoom,
                    pending.alt_held,
                );
                Some(ConnectorDraft {
                    pending: true,
                    start: pending.start,
                    end: end.at,
                    pointer: raw,
                    start_id: pending.start_id.clone(),
                    end_id: end.id,
                    start_port: pending.start_port.clone(),
                    end_port: end.port,
                    alt: pending.alt_held,
                })
            }
        }
    }

    /// The world pointer and Alt state while a connector end is being dragged, for port dots.
    pub fn connector_end_drag(&self) -> Option<([f32; 2], bool)> {
        match &self.gesture {
            Some(Gesture::ConnectorPoint {
                current, alt_held, ..
            }) => Some((*current, *alt_held)),
            _ => None,
        }
    }

    /// A connector between two points, bound to the shapes under its ends and styled as the
    /// defaults say.
    fn connector_element(
        &self,
        kind: &'static str,
        from: &ConnectorAttach,
        to: &ConnectorAttach,
    ) -> Element {
        let (start, end) = (from.at, to.at);
        let mut e = Element::new(kind, start[0], start[1]);
        e.x = start[0].min(end[0]);
        e.y = start[1].min(end[1]);
        e.w = (start[0] - end[0]).abs();
        e.h = (start[1] - end[1]).abs();
        e.points = vec![
            [start[0] - e.x, start[1] - e.y],
            [end[0] - e.x, end[1] - e.y],
        ];
        e.bindings = Some(Bindings {
            start_anchor: from.anchor.clone(),
            end_anchor: to.anchor.clone(),
            start_id: from.id.clone(),
            end_id: to.id.clone(),
            start_port: from.port.clone(),
            end_port: to.port.clone(),
        });
        e.author = Some(Author::User);
        let (colour, width) = self.defaults.connector_look();
        e.style.stroke = colour;
        e.style.stroke_width = width;
        e.style.opacity = self.defaults.opacity;
        e.style.dash = self.defaults.dash;
        e.style.route = self.defaults.route;
        e.style.corner_radius = self.defaults.corner_radius;
        e.style.smart_grid = self.defaults.smart_grid;
        e.style.grid_step = self.defaults.grid_step;
        e.style.line_spacing = self.defaults.line_spacing;
        e.style.clearance = self.defaults.clearance;
        e.style.avoid_crossings = self.defaults.avoid_crossings;
        e.style.line_jump = self.defaults.line_jump;
        e.style.flow = self.defaults.flow.clone();
        if kind == "line" {
            e.style.arrow_start = self.defaults.line_arrow_start;
            e.style.arrow_end = self.defaults.line_arrow_end;
        } else {
            e.style.arrow_start = self.defaults.arrow_start;
            e.style.arrow_end = self.defaults.arrow_end;
        }
        // An explicit relationship choice wins; otherwise a connector started on a placed pack
        // shape takes that shape's default relationship (a state → transition, an actor →
        // association, a note → dependency).
        let shape_relation = self.defaults.relation.or_else(|| {
            let start_id = from.id.as_deref()?;
            let start = self
                .store
                .document
                .elements
                .iter()
                .find(|e| e.id == start_id)?;
            let stencil = start.stencil.as_ref()?;
            crate::packs::default_relation(&stencil.pack, &stencil.id)
        });
        if let Some(relation) = shape_relation {
            if self.defaults.relation.is_none() {
                let (dash, tail, head, label) = crate::uml::relation::preset(relation);
                e.style.dash = dash;
                e.style.arrow_start = Some(tail.unwrap_or(Arrowhead::None));
                e.style.arrow_end = Some(head.unwrap_or(Arrowhead::None));
                if let Some(label) = label {
                    e.label = Some(label.to_owned());
                }
            } else {
                let replace = e.label.as_deref().is_none_or(|text| {
                    text.is_empty()
                        || crate::scene::Relation::ALL
                            .iter()
                            .any(|r| crate::uml::relation::preset_label(*r) == Some(text))
                });
                if replace && let Some(label) = crate::uml::relation::preset_label(relation) {
                    e.label = Some(label.to_owned());
                }
            }
            e.connector = Some(crate::scene::ConnectorExtras {
                relation: Some(relation),
                start_label: None,
                end_label: None,
            });
        }
        e
    }

    /// Adds a connector as one undo step and selects it. The connector tool stays active, so the
    /// next line or arrow needs no tool pick; Escape or the Select tool ends it.
    fn commit_connector(&mut self, element: Element) {
        let id = element.id.clone();
        let mut next = self.store.document.clone();
        next.elements.push(element);
        annotate::adopt(&mut next, std::slice::from_ref(&id));
        self.commit(next);
        self.selected = vec![id];
    }

    /// A click with a connector tool. The first click starts a connector and commits nothing; the
    /// second ends it, as one undo step. Two clicks on one point make no connector.
    fn click_connector(
        &mut self,
        kind: &'static str,
        start: ConnectorAttach,
        raw_start: Point,
        raw: Point,
        alt: bool,
    ) {
        let Some(pending) = self.pending_connector.take() else {
            self.pending_connector = Some(PendingConnector {
                kind,
                start: start.at,
                raw_start,
                start_id: start.id,
                start_port: start.port,
                start_anchor: start.anchor,
                alt_held: alt,
            });
            return;
        };
        if travel(pending.raw_start, raw) <= CONNECTOR_DRAG {
            return;
        }
        // The start shape may have been deleted or undone since its click.
        let start_id = pending
            .start_id
            .filter(|id| self.store.document.elements.iter().any(|e| &e.id == id));
        let zoom = self.store.document.viewport.zoom;
        let end = attached_end(&self.store.document, raw, start_id.as_deref(), zoom, alt);
        let start = ConnectorAttach {
            at: pending.start,
            id: start_id,
            port: pending.start_port,
            anchor: pending.start_anchor,
        };
        let element = self.connector_element(pending.kind, &start, &end);
        self.commit_connector(element);
    }
}

/// How far apart two points are, counted along each axis, in world units.
fn travel(a: Point, b: Point) -> f32 {
    (a[0] - b[0]).abs() + (a[1] - b[1]).abs()
}

/// Whether a Markdown card's own box, turned with it, holds a world point. The wheel usually
/// moves over drawings with no card at all; this cheap check keeps those from building a hit
/// index. When a card does hold the point, the caller still hit-tests, so a shape above the card
/// blocks its scrolling.
fn markdown_under(document: &Document, point: Point, scenes_on: bool) -> bool {
    document.elements.iter().any(|e| {
        e.kind == "markdown" && !e.hidden && super::scene_edit::can_pick_with(scenes_on, e) && {
            let local = geometry::rotate(point, geometry::centre(e), -e.rotation);
            local[0] >= e.x && local[0] <= e.x + e.w && local[1] >= e.y && local[1] <= e.y + e.h
        }
    })
}

/// The anchor a connector end takes when it lands on an element at a point: a named port
/// within 12 units, a timeline/chart milestone within 14, a table row, or none (the edge).
fn anchor_at_impl(
    document: &Document,
    id: &str,
    point: Point,
    allow_ports: bool,
) -> Option<crate::scene::Anchor> {
    let e = document.elements.iter().find(|e| e.id == id)?;
    if let Some(kind) = crate::source_element::of(e) {
        let find = |name: &str| document.elements.iter().find(|d| d.id == name);
        let ctx = crate::source_element::Ctx::with_find(&find);
        if let Some(mark) = kind.nearest_mark(e, &ctx, point, MARK_SNAP) {
            return Some(crate::scene::Anchor::Mark(mark));
        }
    }
    if allow_ports && let Some(hit) = crate::ports::nearest_on(document, id, point, 12.0) {
        return Some(crate::scene::Anchor::At(hit.at));
    }
    table_row_at(document, id, point)
}

#[cfg(test)]
fn anchor_at(document: &Document, id: &str, point: Point) -> Option<crate::scene::Anchor> {
    anchor_at_impl(document, id, point, true)
}

/// The connector end's other target, to avoid binding an end to the shape the other end sits on.
fn connector_other_end(document: &Document, connector_id: &str, end: bool) -> Option<String> {
    let connector = document.elements.iter().find(|e| e.id == connector_id)?;
    let b = connector.bindings.as_ref()?;
    let slot = if end { &b.start_id } else { &b.end_id };
    let other = slot.as_deref()?;
    (other != connector_id).then(|| other.to_owned())
}

/// The end attachment of a connector at a raw pointer point: a port within 12 screen pixels wins
/// unless Alt is held, otherwise the nearest bindable element's mark/row/edge.
fn attached_end(
    document: &Document,
    raw: Point,
    other: Option<&str>,
    zoom: f32,
    alt: bool,
) -> ConnectorAttach {
    let zoom = if zoom.is_finite() && zoom > 0.0 {
        zoom
    } else {
        1.0
    };
    let radius = 12.0 / zoom;
    if !alt && let Some((hit, is_explicit)) = crate::ports::nearest_effective(document, raw, radius, other) {
        return ConnectorAttach {
            at: hit.point,
            id: Some(hit.target),
            port: is_explicit.then_some(hit.name),
            anchor: Some(crate::scene::Anchor::At(hit.at)),
        };
    }
    let id = document
        .bindable_near(raw[0], raw[1], radius)
        .filter(|id| Some(id.as_str()) != other);
    if let Some(ref tid) = id
        && let Some(target) = document.elements.iter().find(|e| e.id == *tid)
    {
        if let Some(special) = anchor_at_impl(document, tid, raw, false) {
            return ConnectorAttach {
                at: raw,
                id,
                port: None,
                anchor: Some(special),
            };
        }
        // Alt-drag or border drop projects smoothly onto the exact perimeter as an explicit anchor;
        // dropping deep inside the core leaves anchor=None ("Auto" dynamic side selection).
        let (frac, world) = crate::ports::project_perimeter_anchor(target, raw);
        let dist_to_edge = (raw[0] - world[0]).hypot(raw[1] - world[1]);
        if alt || dist_to_edge <= radius.max(14.0 / zoom) {
            return ConnectorAttach {
                at: world,
                id,
                port: None,
                anchor: Some(crate::scene::Anchor::At(frac)),
            };
        }
    }
    ConnectorAttach {
        at: raw,
        id,
        port: None,
        anchor: None,
    }
}

/// Applies a connector endpoint drag to the live document, snapping to a port unless Alt is held.
fn apply_connector_end(document: &mut Document, id: &str, end: bool, raw: Point, alt: bool) {
    let zoom = document.viewport.zoom;
    let other = connector_other_end(document, id, end);
    let attach = attached_end(document, raw, other.as_deref(), zoom, alt);
    if let Some(e) = document.elements.iter_mut().find(|e| e.id == id) {
        let local = geometry::rotate(attach.at, geometry::centre(e), -e.rotation);
        let at = if end {
            e.points.len().saturating_sub(1)
        } else {
            0
        };
        if let Some(p) = e.points.get_mut(at) {
            *p = [local[0] - e.x, local[1] - e.y];
        }
        let bindings = e.bindings.get_or_insert_with(Bindings::default);
        if end {
            bindings.end_id = attach.id;
            bindings.end_anchor = attach.anchor;
            bindings.end_port = attach.port;
        } else {
            bindings.start_id = attach.id;
            bindings.start_anchor = attach.anchor;
            bindings.start_port = attach.port;
        }
        e.style.pinned_segment = None;
    }
}

fn table_row_at(document: &Document, id: &str, point: Point) -> Option<crate::scene::Anchor> {
    let e = document
        .elements
        .iter()
        .find(|e| e.id == id && e.table.is_some())?;
    let p = geometry::rotate(point, geometry::centre(e), -e.rotation);
    let layout = geometry::table_layout(e)?;
    layout
        .rows
        .windows(2)
        .position(|r| p[1] >= r[0] && p[1] <= r[1])
        .map(|r| crate::scene::Anchor::Row(r as u32))
}

fn angle(about: Point, p: Point) -> f32 {
    (p[1] - about[1]).atan2(p[0] - about[0])
}

fn erase_step(
    document: &Document,
    scenes_on: bool,
    partial: bool,
    point: Point,
    path: &mut Vec<Point>,
    removed: &mut std::collections::HashSet<String>,
) {
    path.push(point);
    if !partial {
        let zoom = document.viewport.zoom;
        let index = geometry::Index::new(document);
        if let Some(id) = geometry::draw_order(document)
            .into_iter()
            .rev()
            .map(|i| &document.elements[i])
            .find(|e| {
                !e.hidden
                    && !e.locked
                    && super::scene_edit::can_pick_with(scenes_on, e)
                    && !removed.contains(&e.id)
                    && geometry::touches(&index, e, point, 10.0 / zoom)
            })
            .map(|e| e.id.clone())
        {
            removed.insert(id);
        }
    }
}

fn x11_mods(mask: u32) -> rune::Mods {
    rune::Mods {
        shift: mask & 1 != 0,
        ctrl: mask & 4 != 0,
        alt: mask & 8 != 0,
        cmd: mask & 64 != 0,
        ..Default::default()
    }
}

fn bounds_of(points: &[Point]) -> (f32, f32, f32, f32) {
    let (mut x0, mut y0, mut x1, mut y1) = (
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    );
    for p in points {
        x0 = x0.min(p[0]);
        y0 = y0.min(p[1]);
        x1 = x1.max(p[0]);
        y1 = y1.max(p[1]);
    }
    (x0, y0, x1, y1)
}

/// The values at `indices` of a per-point array (`pressure`, `time_ms` or `tilt`), or none
/// when the array does not line up with the original points at all: a mismatched array is
/// dropped whole rather than sliced into a length that disagrees with the fragment's points.
fn indexed<T: Clone>(values: &[T], points_len: usize, indices: &[usize]) -> Vec<T> {
    if values.len() != points_len {
        return Vec::new();
    }
    indices.iter().map(|&index| values[index].clone()).collect()
}

/// One surviving run of a partially erased stroke, with the original indices of its points.
/// Its pressure, times and tilts are the originals at exactly those indices, so every
/// per-point array stays the same length as the fragment's points and in the same order.
fn run_to_element(original: &Element, indices: &[usize], world: &[Point]) -> Element {
    let (x0, y0, x1, y1) = bounds_of(world);
    let mut e = original.clone();
    e.id = format!("el_{}", uuid::Uuid::new_v4().simple());
    e.x = x0;
    e.y = y0;
    e.w = (x1 - x0).max(1.0);
    e.h = (y1 - y0).max(1.0);
    e.points = world.iter().map(|p| [p[0] - x0, p[1] - y0]).collect();
    e.pressure = indexed(&original.pressure, original.points.len(), indices);
    e.time_ms = indexed(&original.time_ms, original.points.len(), indices);
    e.tilt = indexed(&original.tilt, original.points.len(), indices);
    e.d = None;
    e
}

/// The delta that lines a moving selection's bounding box up with a neighbour's edge or centre
/// within reach, plus the guide lines to draw for whichever axis snapped and the snapped world X/Y
/// alignment coordinates for live guide lines.
fn snap_delta_with_axes(
    cache: &MoveCache,
    dx: f32,
    dy: f32,
    reach: f32,
) -> (f32, f32, Vec<[f32; 4]>, Option<f32>, Option<f32>) {
    if cache.moving.is_empty() {
        return (dx, dy, Vec::new(), None, None);
    }
    let [left, top, right, bottom] = cache.bounds;
    let (l, t, r, b) = (left + dx, top + dy, right + dx, bottom + dy);
    let cx = (l + r) / 2.0;
    let cy = (t + b) / 2.0;
    let x_values = [l, cx, r];
    let y_values = [t, cy, b];
    let best_x = cache.snap_x.best(x_values, reach);
    let best_y = cache.snap_y.best(y_values, reach);
    let mut guides = Vec::with_capacity(2);
    let snapped_dx = dx + best_x.map_or(0.0, |(delta, _, _)| delta);
    let snapped_dy = dy + best_y.map_or(0.0, |(delta, _, _)| delta);
    let snap_x = best_x.map(|(delta, _, slot)| {
        guides.push([l + delta, (t + dy).min(t), r + delta, (b + dy).max(b)]);
        x_values[slot] + delta
    });
    let snap_y = best_y.map(|(delta, _, slot)| {
        guides.push([(l + dx).min(l), t + delta, (r + dx).max(r), b + delta]);
        y_values[slot] + delta
    });
    (snapped_dx, snapped_dy, guides, snap_x, snap_y)
}

/// The delta that lines a moving selection's bounding box up with a neighbour's edge or centre
/// within reach, plus the guide lines to draw for whichever axis snapped. The neighbours' edges
/// were sorted when the drag began, so each axis costs six binary searches, not a scan of the
/// document per moving element.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn snap_delta(
    cache: &MoveCache,
    dx: f32,
    dy: f32,
    reach: f32,
) -> (f32, f32, Vec<[f32; 4]>) {
    let (dx, dy, guides, _, _) = snap_delta_with_axes(cache, dx, dy, reach);
    (dx, dy, guides)
}

/// The elements these ids name, by index, with the copy a resize or rotate frame starts from.
fn moving_elements(document: &Document, ids: &[String]) -> Vec<(usize, Element)> {
    let wanted: HashSet<&str> = ids.iter().map(String::as_str).collect();
    document
        .elements
        .iter()
        .enumerate()
        .filter(|(_, e)| wanted.contains(e.id.as_str()))
        .map(|(index, e)| (index, e.clone()))
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn resize_selection(
    document: &mut Document,
    moving: &[(usize, Element)],
    handle: Handle,
    bounds0: [f32; 4],
    rotation0: f32,
    point: Point,
    mods: rune::Mods,
) {
    let centre0 = [
        (bounds0[0] + bounds0[2]) / 2.0,
        (bounds0[1] + bounds0[3]) / 2.0,
    ];
    let local = geometry::rotate(point, centre0, -rotation0);
    let (affects_w, affects_h) = handle.axes();
    let west = matches!(handle, Handle::Nw | Handle::W | Handle::Sw);
    let east = matches!(handle, Handle::Ne | Handle::E | Handle::Se);
    let north = matches!(handle, Handle::Nw | Handle::N | Handle::Ne);
    let south = matches!(handle, Handle::Sw | Handle::S | Handle::Se);
    let (mut left, mut top, mut right, mut bottom) =
        (bounds0[0], bounds0[1], bounds0[2], bounds0[3]);
    if mods.alt {
        if affects_w {
            let half = (local[0] - centre0[0]).abs().max(6.0);
            left = centre0[0] - half;
            right = centre0[0] + half;
        }
        if affects_h {
            let half = (local[1] - centre0[1]).abs().max(6.0);
            top = centre0[1] - half;
            bottom = centre0[1] + half;
        }
    } else {
        if west {
            left = local[0].min(right - 12.0);
        }
        if east {
            right = local[0].max(left + 12.0);
        }
        if north {
            top = local[1].min(bottom - 12.0);
        }
        if south {
            bottom = local[1].max(top + 12.0);
        }
    }
    if mods.shift && affects_w && affects_h {
        let ratio = (bounds0[2] - bounds0[0]).max(1.0) / (bounds0[3] - bounds0[1]).max(1.0);
        let (w, h) = (right - left, bottom - top);
        if w / h.max(0.001) > ratio {
            if north {
                top = bottom - w / ratio;
            } else {
                bottom = top + w / ratio;
            }
        } else if west {
            left = right - h * ratio;
        } else {
            right = left + h * ratio;
        }
    }
    let (bw, bh) = (
        (bounds0[2] - bounds0[0]).max(0.001),
        (bounds0[3] - bounds0[1]).max(0.001),
    );
    let (nw, nh) = (right - left, bottom - top);
    for (index, e0) in moving {
        let rx = (e0.x - bounds0[0]) / bw;
        let ry = (e0.y - bounds0[1]) / bh;
        let rw = e0.w / bw;
        let rh = e0.h / bh;
        if let Some(e) = document.elements.get_mut(*index) {
            selection::place_scaled(e, e0, left + rx * nw, top + ry * nh, rw * nw, rh * nh);
        }
    }
}

#[cfg(test)]
mod milestone_snap_tests {
    use super::*;
    use crate::scene::{Anchor, TimelineData};

    fn document() -> Document {
        let mut tl = Element::new("timeline", 100.0, 50.0);
        tl.id = "life".into();
        tl.x = 100.0;
        tl.y = 50.0;
        tl.w = 700.0;
        tl.h = 600.0;
        tl.timeline = Some(TimelineData {
            text: crate::timeline::MILESTONE_EXAMPLE.into(),
            until: None,
        });
        Document {
            elements: vec![tl],
            ..Document::default()
        }
    }

    #[test]
    fn an_end_dropped_near_a_milestone_snaps_to_it_and_elsewhere_binds_the_timeline_as_before() {
        let doc = document();
        let job = crate::timeline::mark_point(&doc.elements[0], "job").expect("shown");
        assert_eq!(
            anchor_at(&doc, "life", [job[0] + 5.0, job[1]]),
            Some(Anchor::Mark("job".into()))
        );
        assert_eq!(
            anchor_at(&doc, "life", [job[0] - 60.0, job[1] - 200.0]),
            None
        );
    }
}

#[cfg(test)]
mod stroke_default_tests {
    use crate::app::command::Defaults;
    use crate::app::tests::state;

    use super::*;

    fn pen(highlighter: bool) -> Pen {
        let mut p = Pen::start(
            [0.0, 0.0],
            [0.0, 0.0],
            highlighter,
            true,
            rune::Mods::default(),
        );
        p.move_to([10.0, 5.0], 1.0, rune::Mods::default());
        p.move_to([20.0, 10.0], 1.0, rune::Mods::default());
        p
    }

    #[test]
    fn pen_strokes_keep_the_chosen_stroke_colour() {
        let d = Defaults {
            stroke: "#123456".into(),
            ..Defaults::default()
        };

        let drawn = pen(false).element(&d);
        assert_eq!(drawn.style.stroke, "#123456");

        // The highlighter keeps its own colour, so the pen's colour does not reach it.
        let highlighted = pen(true).element(&d);
        assert_eq!(highlighted.style.stroke, "#f2c94c");
        assert_eq!(highlighted.brush, Some(Brush::Highlighter));
    }

    #[test]
    fn connectors_keep_the_chosen_stroke_colour() {
        let mut s = state();
        s.defaults.stroke = "#123456".into();
        let e = s.connector_element(
            "line",
            &ConnectorAttach {
                at: [0.0, 0.0],
                ..ConnectorAttach::default()
            },
            &ConnectorAttach {
                at: [50.0, 50.0],
                ..ConnectorAttach::default()
            },
        );
        assert_eq!(e.style.stroke, "#123456");
    }
}

#[cfg(test)]
mod stylus_gesture_tests {
    use super::*;
    use crate::app::tests::{rt_for, state};
    use crate::scene::Element;
    use rune::Runtime;

    /// Backdates the stroke in progress by a second, so its end counts as held (`HOLD_MS`)
    /// without the test having to wait in real time.
    fn backdate_pen(s: &mut AppState) {
        if let Some(Gesture::Stroke(pen)) = &mut s.gesture {
            // A full second after the last recorded point, not after the stroke's start: drawing
            // the line on a loaded machine can itself take longer than the hold time.
            let last = u64::from(pen.time_ms.last().copied().unwrap_or(0));
            pen.started = Instant::now() - Duration::from_millis(last + 1000);
        }
    }

    /// Presses and draws a straight horizontal pen line across the canvas, still down.
    /// A frame follows every event, as the Runtime only delivers queued pointer events
    /// on a frame and would otherwise coalesce the moves into the last one.
    fn line_down(rt: &mut Runtime<AppState>) {
        rt.pointer_down(300.0, 300.0);
        rt.frame(0.02);
        for x in [330.0, 360.0, 390.0, 420.0, 450.0, 480.0, 510.0, 540.0] {
            rt.pointer_move(x, 300.0);
            rt.frame(0.02);
        }
    }

    /// Draws a straight horizontal pen line across the canvas, backdating it first when
    /// `held` so release counts as a pause at the end of the stroke.
    fn draw_line(rt: &mut Runtime<AppState>, held: bool) {
        line_down(rt);
        if held {
            backdate_pen(&mut rt.state);
        }
        rt.pointer_up(540.0, 300.0);
        rt.frame(0.02);
    }

    fn pen_state(tool: Tool) -> AppState {
        let mut s = state();
        s.tool = tool;
        s.quick_start_dismissed = true;
        s
    }

    #[test]
    fn a_tap_commits_a_one_point_freehand_and_one_undo_removes_it() {
        let mut rt = rt_for(pen_state(Tool::Pen));
        rt.pointer_down(400.0, 400.0);
        rt.pointer_up(400.0, 400.0);
        rt.frame(0.02);
        assert_eq!(
            rt.state.store.document.elements.len(),
            1,
            "a tap is a dot, not nothing"
        );
        let dot = &rt.state.store.document.elements[0];
        assert_eq!(dot.kind, "freehand");
        assert_eq!(dot.points, vec![[0.0, 0.0]], "exactly one point");
        assert_eq!(
            dot.time_ms.len(),
            1,
            "its one time lines up with its one point"
        );
        assert!(
            dot.w >= 1.0 && dot.h >= 1.0,
            "the dot keeps a non-degenerate box: {}x{}",
            dot.w,
            dot.h
        );
        assert!(
            rt.state.store.document.validate().is_ok(),
            "the committed dot is a valid document"
        );
        assert!(rt.state.store.undo(), "the dot is one undo step");
        assert!(rt.state.store.document.elements.is_empty());
    }

    #[test]
    fn pen_point_filter_is_screen_space_not_world_space() {
        // At zoom 4 a 0.4-world-unit step is 1.6 screen points: kept, where the old
        // one-world-unit filter dropped it and lost tiny marks.
        let mut zoomed = Pen::start([0.0, 0.0], [0.0, 0.0], false, true, rune::Mods::default());
        zoomed.move_to([0.4, 0.0], 4.0, rune::Mods::default());
        zoomed.move_to([0.8, 0.0], 4.0, rune::Mods::default());
        assert_eq!(zoomed.points.len(), 3);
        assert_eq!(zoomed.time_ms.len(), 3, "times stay aligned with points");

        // At zoom 1 the same steps are sub-screen and drop until they add up against the
        // last recorded point.
        let mut plain = Pen::start([0.0, 0.0], [0.0, 0.0], false, true, rune::Mods::default());
        plain.move_to([0.4, 0.0], 1.0, rune::Mods::default());
        assert_eq!(plain.points.len(), 1);
        plain.move_to([1.2, 0.0], 1.0, rune::Mods::default());
        assert_eq!(plain.points.len(), 2);

        // A degenerate zoom falls back to zoom 1 instead of keeping or dropping everything.
        plain.move_to([2.0, 0.0], 0.0, rune::Mods::default());
        assert_eq!(
            plain.points.len(),
            2,
            "0.8 screen points at the fallback zoom"
        );
        plain.move_to([2.4, 0.0], f32::NAN, rune::Mods::default());
        assert_eq!(
            plain.points.len(),
            3,
            "1.2 screen points at the fallback zoom"
        );
        assert!(pen_point_is_far(None, [9.0, 9.0], 1.0));
    }

    #[test]
    fn a_tiny_stroke_at_high_zoom_keeps_its_second_point() {
        let mut s = pen_state(Tool::Pen);
        s.store.document.viewport.zoom = 4.0;
        let mut rt = rt_for(s);
        // Two screen points apart: half a world unit at zoom 4.
        rt.pointer_down(400.0, 400.0);
        rt.pointer_move(402.0, 400.0);
        rt.pointer_up(402.0, 400.0);
        rt.frame(0.02);
        assert_eq!(rt.state.store.document.elements.len(), 1);
        let stroke = &rt.state.store.document.elements[0];
        assert_eq!(stroke.kind, "freehand");
        assert_eq!(stroke.points.len(), 2, "the tiny mark kept both points");
        assert!(
            (stroke.points[1][0] - 0.5).abs() < 0.01 && stroke.points[1][1].abs() < 0.01,
            "second point is half a world unit on: {:?}",
            stroke.points
        );
    }

    #[test]
    fn a_cancelled_stroke_commits_nothing_and_leaves_no_undo_step() {
        let mut rt = rt_for(pen_state(Tool::Pen));
        rt.pointer_down(400.0, 400.0);
        rt.frame(0.02);
        rt.pointer_move(450.0, 430.0);
        rt.frame(0.02);
        rt.state.cancel_gesture();
        rt.pointer_up(450.0, 430.0);
        rt.frame(0.02);
        assert!(
            rt.state.store.document.elements.is_empty(),
            "a cancelled stroke draws nothing"
        );
        assert!(
            !rt.state.store.undo(),
            "a cancelled stroke leaves no undo step"
        );
    }

    #[test]
    fn hold_to_shape_defaults_off_in_stored_settings() {
        assert!(
            !crate::ai::Settings::default().hold_to_shape,
            "the default is off"
        );
        let old: crate::ai::Settings =
            serde_json::from_str("{}").expect("a settings file without the key loads");
        assert!(!old.hold_to_shape, "a missing key means off");
        let on: crate::ai::Settings =
            serde_json::from_str("{\"hold_to_shape\":true}").expect("stored on loads");
        assert!(on.hold_to_shape, "a stored opt-in survives");
        let off: crate::ai::Settings =
            serde_json::from_str("{\"hold_to_shape\":false}").expect("stored off loads");
        assert!(!off.hold_to_shape);
    }

    #[test]
    fn a_held_stroke_stays_freehand_by_default_and_promises_no_candidate() {
        let mut rt = rt_for(pen_state(Tool::Pen));
        assert!(!rt.state.hold_to_shape(), "off unless opted in");
        line_down(&mut rt);
        backdate_pen(&mut rt.state);
        assert!(
            rt.state.hold_shape_candidate().is_none(),
            "no shape is promised while the opt-in is off"
        );
        rt.pointer_up(540.0, 300.0);
        rt.frame(0.02);
        assert_eq!(rt.state.store.document.elements.len(), 1);
        assert_eq!(
            rt.state.store.document.elements[0].kind, "freehand",
            "a held stroke stays freehand by default"
        );
        assert_eq!(rt.state.tool, Tool::Pen);
    }

    #[test]
    fn a_held_stroke_converts_when_opted_in_and_the_pen_tool_comes_back() {
        let mut s = pen_state(Tool::Pen);
        s.set_hold_to_shape(true);
        assert!(s.hold_to_shape());
        let mut rt = rt_for(s);
        line_down(&mut rt);
        backdate_pen(&mut rt.state);
        let candidate = rt
            .state
            .hold_shape_candidate()
            .expect("a held straight stroke is a candidate while still down");
        assert_eq!(candidate.kind, "line");
        assert!(
            (candidate.bounds[0] - 300.0).abs() < 0.01
                && (candidate.bounds[2] - 540.0).abs() < 0.01
                && (candidate.bounds[1] - 300.0).abs() < 0.01
                && (candidate.bounds[3] - 300.0).abs() < 0.01,
            "the candidate bounds are the stroke's: {:?}",
            candidate.bounds
        );
        rt.pointer_up(540.0, 300.0);
        rt.frame(0.02);
        assert_eq!(rt.state.store.document.elements.len(), 1);
        let line = &rt.state.store.document.elements[0];
        assert_eq!(line.kind, "line", "release converts the candidate");
        assert_eq!(
            rt.state.tool,
            Tool::Pen,
            "conversion returns to Pen instead of stranding the person on Select"
        );
        assert_eq!(rt.state.selected, vec![line.id.clone()]);
        assert!(rt.state.store.undo(), "the conversion is one undo step");
        assert!(rt.state.store.document.elements.is_empty());
    }

    #[test]
    fn an_unheld_stroke_stays_freehand_even_when_opted_in() {
        let mut s = pen_state(Tool::Pen);
        s.set_hold_to_shape(true);
        let mut rt = rt_for(s);
        draw_line(&mut rt, false);
        assert_eq!(rt.state.store.document.elements.len(), 1);
        assert_eq!(rt.state.store.document.elements[0].kind, "freehand");
        assert_eq!(rt.state.tool, Tool::Pen);
    }

    #[test]
    fn a_highlighter_conversion_returns_to_the_highlighter() {
        let mut s = pen_state(Tool::Highlighter);
        s.set_hold_to_shape(true);
        let mut rt = rt_for(s);
        draw_line(&mut rt, true);
        assert_eq!(rt.state.store.document.elements.len(), 1);
        assert_eq!(rt.state.store.document.elements[0].kind, "line");
        assert_eq!(rt.state.tool, Tool::Highlighter);
    }

    fn recorded_stroke() -> Element {
        let mut e = Element::new("freehand", 0.0, 0.0);
        e.id = "a".into();
        e.x = 0.0;
        e.y = 0.0;
        e.w = 200.0;
        e.h = 0.0;
        e.points = (0..=10).map(|i| [i as f32 * 20.0, 0.0]).collect();
        e.pressure = (0..=10).map(|i| 0.05 * (i as f32 + 1.0)).collect();
        e.time_ms = (0..=10).map(|i| i as u32 * 16).collect();
        e.tilt = (0..=10)
            .map(|i| [i as f32 * 0.01, -(i as f32) * 0.01])
            .collect();
        e
    }

    #[test]
    fn a_partial_erase_keeps_each_fragments_recorded_arrays_aligned() {
        let original = recorded_stroke();
        let mut s = state();
        s.store.document.elements.push(original.clone());
        s.selected = vec!["a".into()];
        let before = s.store.document.clone();
        // Erase the middle point (world x=100) only.
        s.finish_erase(before, true, &[[100.0, 0.0]], HashSet::new());
        let mut fragments = s.store.document.elements.clone();
        fragments.sort_by(|a, b| a.x.total_cmp(&b.x));
        assert_eq!(fragments.len(), 2, "the stroke splits in two");
        let (left, right) = (&fragments[0], &fragments[1]);
        assert_ne!(left.id, "a");
        assert_ne!(right.id, "a");
        assert_eq!(left.points.len(), 5);
        assert_eq!(right.points.len(), 5);
        // Each fragment's arrays are the original's at its own points' indices (0..=4, 6..=10).
        assert_eq!(left.pressure, original.pressure[..5]);
        assert_eq!(right.pressure, original.pressure[6..]);
        assert_eq!(left.time_ms, original.time_ms[..5]);
        assert_eq!(right.time_ms, original.time_ms[6..]);
        assert_eq!(left.tilt, original.tilt[..5]);
        assert_eq!(right.tilt, original.tilt[6..]);
        for fragment in [&left, &right] {
            assert_eq!(fragment.pressure.len(), fragment.points.len());
            assert_eq!(fragment.time_ms.len(), fragment.points.len());
            assert_eq!(fragment.tilt.len(), fragment.points.len());
        }
        assert!(
            s.selected.is_empty(),
            "the split original leaves the selection instead of naming a deleted id"
        );
        assert!(s.store.undo(), "the split is one undo step");
        assert_eq!(s.store.document.elements, vec![original]);
    }

    #[test]
    fn run_to_element_slices_matching_arrays_and_drops_mismatched_ones_whole() {
        let mut e = Element::new("freehand", 0.0, 0.0);
        e.x = 0.0;
        e.y = 0.0;
        e.points = vec![[0.0, 0.0], [10.0, 0.0], [20.0, 0.0]];
        e.pressure = vec![0.1, 0.2]; // does not line up with three points
        e.time_ms = vec![0, 16, 32];
        e.tilt = vec![[0.0, 0.0], [0.1, 0.0], [0.2, 0.0]];
        let run = run_to_element(&e, &[1, 2], &[[10.0, 0.0], [20.0, 0.0]]);
        assert_eq!(run.points, vec![[0.0, 0.0], [10.0, 0.0]]);
        assert!(
            run.pressure.is_empty(),
            "a mismatched pressure array is dropped, not sliced into a wrong length"
        );
        assert_eq!(run.time_ms, vec![16, 32]);
        assert_eq!(run.tilt, vec![[0.1, 0.0], [0.2, 0.0]]);

        e.pressure = vec![0.1, 0.2, 0.3];
        let run = run_to_element(&e, &[1, 2], &[[10.0, 0.0], [20.0, 0.0]]);
        assert_eq!(run.pressure, vec![0.2, 0.3]);
    }
}

#[cfg(test)]
mod family_default_tests {
    use super::*;
    use crate::app::command::{Command, Defaults, Tool};
    use crate::app::tests::{rect_at, rt_for, state};
    use crate::scene::{Brush, Element, Hand};
    use rune::{Key, KeyEvent, Mods, Runtime};

    fn key(key: Key) -> KeyEvent {
        KeyEvent {
            key,
            mods: Mods::default(),
        }
    }

    fn rect_of(rt: &Runtime<AppState>, key: &str) -> [f32; 4] {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} is not on screen"))
            .rect
    }

    /// A press, a move and a release on the canvas, as a drag with the active tool.
    fn drag(rt: &mut Runtime<AppState>, from: [f32; 2], to: [f32; 2]) {
        rt.pointer_down(from[0], from[1]);
        rt.pointer_move((from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0);
        rt.pointer_move(to[0], to[1]);
        rt.pointer_up(to[0], to[1]);
        rt.frame(0.02);
    }

    /// A press and a release on the canvas, as two clicks with the active tool.
    fn click(rt: &mut Runtime<AppState>, at: [f32; 2]) {
        rt.pointer_down(at[0], at[1]);
        rt.pointer_up(at[0], at[1]);
        rt.frame(0.02);
    }

    /// Drags the width slider to a fraction of its track, as the person does in the panel.
    fn drag_width_slider(rt: &mut Runtime<AppState>, frac: f32) {
        let [x, y, w, h] = rect_of(rt, "width-slider");
        let at = [x + w * frac, y + h / 2.0];
        rt.pointer_down(at[0], at[1]);
        rt.pointer_up(at[0], at[1]);
        rt.frame(0.02);
    }

    fn last_element(rt: &Runtime<AppState>) -> Element {
        rt.state
            .store
            .document
            .elements
            .last()
            .expect("an element was drawn")
            .clone()
    }

    #[test]
    fn pen_width_and_hand_do_not_reach_the_next_box_or_arrow() {
        let mut s = state();
        s.tool = Tool::Pen;
        s.set_hand(Hand::Loose);
        let mut rt = rt_for(s);
        drag_width_slider(&mut rt, 0.4);
        assert!(
            (rt.state.defaults.width - 16.0).abs() < 0.5,
            "the pen's width is what the slider set"
        );
        assert_eq!(rt.state.defaults.hand, Hand::Loose);

        // Toolbar click, toolbar drag and Insert: each box comes out exact and 1.5 wide, however
        // the pen is set, because a new shape is Clean unless a hand is picked for shapes.
        for kind in [Tool::Rect, Tool::Ellipse, Tool::Diamond] {
            rt.state.tool = kind;
            rt.update(|s, tx| s.run(Command::Insert, tx));
            let clicked = last_element(&rt);
            assert_eq!(clicked.hand, None, "{:?}", clicked.kind);
            assert_eq!(clicked.style.stroke_width, 1.5);
            assert_eq!(clicked.style.fill_style, crate::scene::FillStyle::None);

            rt.state.tool = kind;
            drag(&mut rt, [500.0, 420.0], [580.0, 480.0]);
            let dragged = last_element(&rt);
            assert_eq!(dragged.hand, None, "{:?}", dragged.kind);
            assert_eq!(dragged.style.stroke_width, 1.5);
            assert_eq!(dragged.style.fill_style, crate::scene::FillStyle::None);

            let kind_name = match kind {
                Tool::Rect => "rect",
                Tool::Ellipse => "ellipse",
                _ => "diamond",
            };
            rt.state.insert(kind_name);
            let inserted = last_element(&rt);
            assert_eq!(inserted.hand, None, "{kind_name} from Insert");
            assert_eq!(inserted.style.stroke_width, 1.5);
            assert_eq!(inserted.style.fill_style, crate::scene::FillStyle::None);
        }

        // An arrow is 1.5 wide whatever the pen is set to.
        rt.state.tool = Tool::Arrow;
        drag(&mut rt, [500.0, 600.0], [800.0, 600.0]);
        let arrow = last_element(&rt);
        assert_eq!(arrow.kind, "arrow");
        assert_eq!(arrow.style.stroke_width, 1.5);

        // A hand picked for boxes reaches the next box and leaves the pen's own alone.
        rt.state.tool = Tool::Rect;
        rt.update(|s, _| {
            s.selected.clear();
            s.set_hand(Hand::Sketch);
        });
        assert_eq!(rt.state.defaults.shape.hand, Hand::Sketch);
        assert_eq!(
            rt.state.defaults.hand,
            Hand::Loose,
            "the pen keeps its hand"
        );
        drag(&mut rt, [500.0, 700.0], [580.0, 760.0]);
        assert_eq!(last_element(&rt).hand, Some(Hand::Sketch));
    }

    #[test]
    fn two_arrows_can_be_drawn_in_a_row_without_picking_the_tool_again() {
        let mut rt = rt_for(state());
        // Drawing at the centre of a blank canvas first dismisses the quick-start card,
        // whose buttons sit there.
        rt.state.quick_start_dismissed = true;
        rt.frame(0.02);
        rt.state.tool = Tool::Arrow;
        drag(&mut rt, [450.0, 450.0], [650.0, 450.0]);
        drag(&mut rt, [450.0, 550.0], [650.0, 550.0]);
        let arrows = rt
            .state
            .store
            .document
            .elements
            .iter()
            .filter(|e| e.kind == "arrow")
            .count();
        assert_eq!(arrows, 2);
        assert_eq!(rt.state.tool, Tool::Arrow);
        assert_eq!(rt.state.selected.len(), 1, "the newest arrow is selected");
    }

    #[test]
    fn a_panel_edit_after_an_arrow_changes_it_and_the_next_one() {
        let mut rt = rt_for(state());
        rt.state.quick_start_dismissed = true;
        rt.frame(0.02);
        rt.state.tool = Tool::Arrow;
        drag(&mut rt, [450.0, 450.0], [650.0, 450.0]);
        drag_width_slider(&mut rt, 0.25);
        let edited = last_element(&rt);
        assert!((edited.style.stroke_width - 10.0).abs() < 0.5);
        assert!((rt.state.defaults.connector.width - 10.0).abs() < 0.5);

        drag(&mut rt, [450.0, 550.0], [650.0, 550.0]);
        let next = last_element(&rt);
        assert!(
            (next.style.stroke_width - 10.0).abs() < 0.5,
            "the next arrow matches: {}",
            next.style.stroke_width
        );
    }

    #[test]
    fn escape_ends_a_pending_connector_then_deselects_then_leaves_the_tool() {
        let mut rt = rt_for(rect_at_pair());
        rt.state.tool = Tool::Arrow;
        let before = rt.state.store.document.clone();
        // The first click starts a connector; Escape ends it and nothing is drawn.
        click(&mut rt, [380.0, 350.0]);
        assert!(rt.state.connector_pending());
        rt.key(key(Key::Escape));
        rt.frame(0.02);
        assert!(!rt.state.connector_pending());
        assert_eq!(rt.state.store.document, before);
        assert_eq!(rt.state.tool, Tool::Arrow);

        // A drawn arrow is selected; the first Escape deselects and keeps the tool.
        drag(&mut rt, [380.0, 350.0], [780.0, 350.0]);
        assert_eq!(rt.state.selected.len(), 1);
        rt.key(key(Key::Escape));
        rt.frame(0.02);
        assert!(rt.state.selected.is_empty());
        assert_eq!(rt.state.tool, Tool::Arrow);

        // With nothing selected, the next Escape returns to the Select tool.
        rt.key(key(Key::Escape));
        rt.frame(0.02);
        assert_eq!(rt.state.tool, Tool::Select);
    }

    #[test]
    fn a_press_on_the_selected_arrows_end_starts_a_new_arrow() {
        let mut rt = rt_for(state());
        rt.state.quick_start_dismissed = true;
        rt.frame(0.02);
        rt.state.tool = Tool::Arrow;
        drag(&mut rt, [450.0, 450.0], [650.0, 450.0]);
        let first = last_element(&rt);
        let count = rt.state.store.document.elements.len();
        // Press on the end handle of the selected arrow and drag on: a new arrow starts there.
        drag(&mut rt, [650.0, 450.0], [650.0, 650.0]);
        assert_eq!(rt.state.store.document.elements.len(), count + 1);
        let end = rt.state.store.document.elements.last().unwrap();
        assert_eq!(end.kind, "arrow");
        assert_ne!(end.id, first.id);
        let first_after = rt
            .state
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == first.id)
            .unwrap();
        assert_eq!(
            first_after.points, first.points,
            "the first arrow did not move"
        );
    }

    #[test]
    fn a_highlighter_stroke_commits_its_own_colour_and_width() {
        let d = Defaults {
            stroke: "auto".into(),
            ..Defaults::default()
        };
        let mut p = Pen::start([0.0, 0.0], [0.0, 0.0], true, true, rune::Mods::default());
        p.move_to([10.0, 5.0], 1.0, rune::Mods::default());
        p.move_to([20.0, 10.0], 1.0, rune::Mods::default());
        let drawn = p.element(&d);
        assert_eq!(drawn.style.stroke, "#f2c94c");
        assert_eq!(drawn.style.stroke_width, 18.0);
        assert_eq!(drawn.brush, Some(Brush::Highlighter));
        assert_eq!(
            drawn.style.opacity, 1.0,
            "the highlighter is no longer capped"
        );
    }

    #[test]
    fn picking_a_swatch_with_the_highlighter_leaves_the_pen_colour_alone() {
        let mut s = state();
        s.tool = Tool::Highlighter;
        s.set_stroke("#e03131");
        assert_eq!(s.defaults.stroke, "auto", "the pen keeps its colour");
        assert_eq!(s.defaults.highlight.stroke, "#e03131");
        s.tool = Tool::Pen;
        assert_eq!(s.defaults.stroke_for(Tool::Pen), "auto");
    }

    fn rect_at_pair() -> AppState {
        let mut s = state();
        s.store.document.elements.push(rect_at("a", 300.0, 300.0));
        s.store.document.elements.push(rect_at("b", 700.0, 300.0));
        s
    }
}

/// Whether a drag with this tool, or the pen's eraser end, changes the drawing.
fn drag_edits(tool: Tool, eraser: bool) -> bool {
    eraser
        || !matches!(
            tool,
            Tool::Select | Tool::Hand | Tool::Laser | Tool::Eyedropper | Tool::Region
        )
}

#[cfg(test)]
mod viewport_tests {
    use super::*;
    use crate::app::tests::{rect_at, state};
    use crate::scene::Store;

    /// The 920x640 window of the reproduced bug, with the AI panel open on the right
    /// and the usual top and bottom chrome around it, as the view measures them.
    fn checkout_state() -> AppState {
        let mut s = state();
        s.canvas_size = [920.0, 640.0];
        s.chrome.borrow_mut().extend([
            [16.0, 16.0, 140.0, 62.0],
            [270.0, 12.0, 650.0, 56.0],
            [838.0, 24.0, 904.0, 60.0],
            [16.0, 596.0, 300.0, 632.0],
            [852.0, 598.0, 904.0, 630.0],
            [672.0, 72.0, 904.0, 304.0],
        ]);
        let mut doc = Document::default();
        doc.elements.push(rect_at("browser", 0.0, 0.0));
        doc.elements.push(rect_at("payments", 720.0, 0.0));
        s.store = Store::new(doc).unwrap();
        s
    }

    fn assert_inside(s: &AppState, rect: [f32; 4], world: [f32; 4]) {
        for (x, y) in [
            (world[0], world[1]),
            (world[2], world[1]),
            (world[0], world[3]),
            (world[2], world[3]),
        ] {
            let [sx, sy] = s.world_to_screen(x, y);
            assert!(
                sx >= rect[0] && sx <= rect[2] && sy >= rect[1] && sy <= rect[3],
                "world corner ({x}, {y}) landed at ({sx}, {sy}), outside the unobstructed rect {rect:?}"
            );
        }
    }

    #[test]
    fn no_panels_means_the_full_window_is_unobstructed() {
        assert_eq!(
            unobstructed_rect([920.0, 640.0], &[]),
            [0.0, 0.0, 920.0, 640.0]
        );
        let s = state();
        assert_eq!(s.unobstructed_canvas_rect(), [0.0, 0.0, 1200.0, 800.0]);
    }

    #[test]
    fn degenerate_and_stale_panels_are_ignored_and_full_cover_falls_back() {
        let junk = [
            [f32::NAN, 0.0, 10.0, 10.0],
            [50.0, 50.0, 40.0, 40.0],
            [10.0, 10.0, 10.0, 20.0],
            [f32::INFINITY, 0.0, 5.0, 5.0],
        ];
        assert_eq!(
            unobstructed_rect([100.0, 80.0], &junk),
            [0.0, 0.0, 100.0, 80.0]
        );
        assert_eq!(
            unobstructed_rect([100.0, 80.0], &[[0.0, 0.0, 100.0, 80.0]]),
            [0.0, 0.0, 100.0, 80.0],
            "a fully covered window falls back to the full rect instead of collapsing"
        );
    }

    #[test]
    fn the_ai_panel_shrinks_the_rect_on_the_right() {
        let s = checkout_state();
        let rect = s.unobstructed_canvas_rect();
        assert!(rect[2] <= 672.0, "rect {rect:?} reaches under the AI panel");
        assert!(
            rect[2] - rect[0] > 400.0 && rect[3] - rect[1] > 300.0,
            "rect {rect:?} is usefully large"
        );
    }

    #[test]
    fn fit_all_keeps_payments_clear_of_the_open_ai_panel() {
        // The reproduced bug: 920x640, open-ai, then fit hid the Payments box.
        let mut s = checkout_state();
        let rect = s.unobstructed_canvas_rect();
        s.fit(false);
        for e in s.store.document.elements.clone() {
            assert_inside(&s, rect, [e.x, e.y, e.x + e.w, e.y + e.h]);
        }
        let payments = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "payments")
            .unwrap();
        let [right, _] = s.world_to_screen(payments.x + payments.w, payments.y);
        assert!(
            right < 672.0,
            "Payments ends at {right}, under the AI panel at 672"
        );
    }

    #[test]
    fn fit_selection_centres_on_the_unobstructed_rect() {
        let mut s = checkout_state();
        let rect = s.unobstructed_canvas_rect();
        s.selected = vec!["payments".into()];
        s.fit(true);
        let e = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "payments")
            .unwrap()
            .clone();
        let [x, y] = s.world_to_screen(e.x + e.w / 2.0, e.y + e.h / 2.0);
        assert!(
            (x - (rect[0] + rect[2]) / 2.0).abs() < 1.0,
            "selection centre x {x} in {rect:?}"
        );
        assert!(
            (y - (rect[1] + rect[3]) / 2.0).abs() < 1.0,
            "selection centre y {y} in {rect:?}"
        );
    }

    #[test]
    fn zoom_and_centre_use_the_unobstructed_centre() {
        let mut s = checkout_state();
        let rect = s.unobstructed_canvas_rect();
        let centre = [(rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0];
        let world = s.screen_to_world(centre[0], centre[1]);
        s.zoom_to(2.0);
        let after = s.world_to_screen(world[0], world[1]);
        assert!(
            (after[0] - centre[0]).abs() < 0.01 && (after[1] - centre[1]).abs() < 0.01,
            "zoom moved the centre {centre:?} to {after:?}"
        );
        s.center_on_world(world);
        let centred = s.world_to_screen(world[0], world[1]);
        assert!((centred[0] - centre[0]).abs() < 0.01 && (centred[1] - centre[1]).abs() < 0.01);
    }

    #[test]
    fn focus_world_leaves_a_visible_point_alone_and_fetches_a_hidden_one() {
        let mut s = checkout_state();
        let rect = s.unobstructed_canvas_rect();
        s.center_on_world([100.0, 50.0]);
        let settled = s.store.document.viewport.clone();
        s.focus_world([100.0, 50.0]);
        assert_eq!(
            s.store.document.viewport, settled,
            "an already visible point must not move the view"
        );
        // A point that would land under the AI panel is fetched into the open rect.
        let hidden = s.screen_to_world(800.0, 200.0);
        s.focus_world(hidden);
        let [sx, sy] = s.world_to_screen(hidden[0], hidden[1]);
        assert!(
            sx >= rect[0] && sx <= rect[2] && sy >= rect[1] && sy <= rect[3],
            "focused point at ({sx}, {sy}) outside {rect:?}"
        );
        assert_ne!(s.store.document.viewport, settled);
    }

    #[test]
    fn focus_world_rect_fits_the_given_rect_into_the_open_area() {
        let mut s = checkout_state();
        let rect = s.unobstructed_canvas_rect();
        s.focus_world_rect([720.0, 0.0, 880.0, 100.0]);
        assert_inside(&s, rect, [720.0, 0.0, 880.0, 100.0]);
    }

    #[test]
    fn fitting_on_open_uses_the_unobstructed_rect() {
        let mut s = checkout_state();
        let rect = s.unobstructed_canvas_rect();
        s.fit_pending = true;
        s.apply_pending_fit();
        assert!(!s.fit_pending);
        for e in s.store.document.elements.clone() {
            assert_inside(&s, rect, [e.x, e.y, e.x + e.w, e.y + e.h]);
        }
    }

    #[test]
    fn fitting_on_open_caps_a_small_drawing_at_100_percent_and_recentres_it() {
        let mut s = state();
        s.canvas_size = [1200.0, 800.0];
        let mut doc = Document::default();
        doc.elements.push(rect_at("small", 100.0, 100.0));
        // rect_at makes a 160x100 box; small next to a 1200x800 window.
        s.store = Store::new(doc).unwrap();
        let rect = s.unobstructed_canvas_rect();
        s.fit_pending = true;
        s.apply_pending_fit();
        assert_eq!(
            s.store.document.viewport.zoom, 1.0,
            "automatic fit-on-open never magnifies past 100%"
        );
        assert_inside(&s, rect, [100.0, 100.0, 260.0, 200.0]);
        let [cx, cy] = s.world_to_screen(180.0, 150.0);
        assert!(
            (cx - (rect[0] + rect[2]) / 2.0).abs() < 1.0
                && (cy - (rect[1] + rect[3]) / 2.0).abs() < 1.0,
            "the capped view recentres on the unobstructed rect: centre ({cx}, {cy}) in {rect:?}"
        );
        assert!(!s.fit_pending, "the automatic fit happens once per open");
    }

    #[test]
    fn fitting_on_open_still_fits_a_large_drawing_below_the_cap() {
        let mut s = checkout_state();
        let rect = s.unobstructed_canvas_rect();
        s.fit_pending = true;
        s.apply_pending_fit();
        assert!(
            s.store.document.viewport.zoom < 1.0,
            "a large drawing fits at the lower required zoom: {}",
            s.store.document.viewport.zoom
        );
        for e in s.store.document.elements.clone() {
            assert_inside(&s, rect, [e.x, e.y, e.x + e.w, e.y + e.h]);
        }
    }

    #[test]
    fn explicit_fit_and_fit_selection_are_not_capped_at_100_percent() {
        let mut s = state();
        s.canvas_size = [1200.0, 800.0];
        let mut doc = Document::default();
        doc.elements.push(rect_at("small", 100.0, 100.0));
        s.store = Store::new(doc).unwrap();
        s.fit(false);
        assert!(
            s.store.document.viewport.zoom > 1.0,
            "explicit Fit still magnifies a small drawing: {}",
            s.store.document.viewport.zoom
        );
        s.selected = vec!["small".into()];
        s.fit(true);
        assert!(
            s.store.document.viewport.zoom > 1.0,
            "fit-selection still magnifies a small selection: {}",
            s.store.document.viewport.zoom
        );
        // And 100% remains one world unit per logical point, reset on demand.
        s.zoom_to(1.0);
        assert_eq!(s.store.document.viewport.zoom, 1.0);
    }

    #[test]
    fn fit_and_focus_do_nothing_under_a_modal() {
        let mut s = checkout_state();
        s.modal = Modal::Settings;
        let before = s.store.document.viewport.clone();
        s.fit(false);
        s.focus_world([5000.0, 5000.0]);
        s.focus_world_rect([0.0, 0.0, 10.0, 10.0]);
        assert_eq!(s.store.document.viewport, before);
    }
}

#[cfg(test)]
mod stylus_and_modifier_tests {
    use super::*;
    use crate::app::tests::{rt_for, state};
    use crate::tablet::{StylusEvent, StylusKind, ToolKind, push_event_for_test, take_events};
    use rune::{Key, KeyEvent, Mods};

    #[allow(clippy::too_many_arguments)]
    fn ev(
        seq: u64,
        time_ms: u32,
        tool: ToolKind,
        kind: StylusKind,
        x: f64,
        y: f64,
        pressure: Option<f32>,
        tilt: Option<[f32; 2]>,
        contact: bool,
        mods: u32,
    ) -> StylusEvent {
        StylusEvent {
            seq,
            time_ms,
            device_id: 7,
            tool,
            kind,
            x,
            y,
            pressure,
            tilt,
            contact,
            mods,
        }
    }

    #[test]
    fn stylus_stream_records_sparse_pressure_and_ignores_duplicate_pointer_drag() {
        let _ = take_events();
        let mut s = state();
        s.tool = Tool::Pen;
        let mut rt = rt_for(s);
        let mut tx = rune::Tx::default();

        // Press with None pressure; first Motion brings pressure 0.35 -> backfills point 0.
        push_event_for_test(ev(
            1,
            100,
            ToolKind::Tip,
            StylusKind::Press { button: 1 },
            100.0,
            100.0,
            None,
            None,
            true,
            0,
        ));
        push_event_for_test(ev(
            2,
            116,
            ToolKind::Tip,
            StylusKind::Motion,
            120.0,
            100.0,
            Some(0.35),
            Some([0.1, -0.2]),
            true,
            0,
        ));
        // Sparse Motion with None pressure carries forward 0.35.
        push_event_for_test(ev(
            3,
            132,
            ToolKind::Tip,
            StylusKind::Motion,
            140.0,
            100.0,
            None,
            None,
            true,
            0,
        ));
        assert!(rt.state.drain_stylus_events(&mut tx));

        // Emulated Rune pointer Drag arriving after XI2 Press must not start a duplicate stroke.
        rt.pointer_down(100.0, 100.0);
        rt.frame(0.02);
        rt.pointer_up(140.0, 100.0);
        rt.frame(0.02);
        assert_eq!(rt.state.store.document.elements.len(), 0);

        push_event_for_test(ev(
            4,
            148,
            ToolKind::Tip,
            StylusKind::Release { button: 1 },
            160.0,
            100.0,
            Some(0.8),
            None,
            false,
            0,
        ));
        assert!(rt.state.drain_stylus_events(&mut tx));
        assert_eq!(rt.state.store.document.elements.len(), 1);
        let el = &rt.state.store.document.elements[0];
        assert_eq!(el.points.len(), 4);
        assert_eq!(el.pressure, vec![0.35, 0.35, 0.35, 0.8]);
        assert_eq!(el.tilt.len(), 4);
        assert_eq!(el.time_ms, vec![0, 16, 32, 48]);
    }

    #[test]
    fn stylus_press_promotes_pointer_drag_if_pointer_arrived_first() {
        let _ = take_events();
        let mut s = state();
        s.tool = Tool::Pen;
        let mut rt = rt_for(s);
        let mut tx = rune::Tx::default();

        rt.pointer_down(400.0, 400.0);
        rt.frame(0.02);

        push_event_for_test(ev(
            1,
            500,
            ToolKind::Tip,
            StylusKind::Press { button: 1 },
            401.0,
            401.0,
            Some(0.6),
            None,
            true,
            0,
        ));
        push_event_for_test(ev(
            2,
            520,
            ToolKind::Tip,
            StylusKind::Motion,
            430.0,
            400.0,
            Some(0.9),
            None,
            true,
            0,
        ));
        push_event_for_test(ev(
            3,
            540,
            ToolKind::Tip,
            StylusKind::Release { button: 1 },
            450.0,
            400.0,
            Some(0.9),
            None,
            false,
            0,
        ));
        assert!(rt.state.drain_stylus_events(&mut tx));
        assert_eq!(rt.state.store.document.elements.len(), 1);
        assert_eq!(
            rt.state.store.document.elements[0].pressure,
            vec![0.6, 0.9, 0.9]
        );
    }

    #[test]
    fn stylus_press_over_chrome_and_pen_pressure_off_behave_correctly() {
        let _ = take_events();
        let mut s = state();
        s.tool = Tool::Pen;
        s.chrome.replace(vec![[0.0, 0.0, 200.0, 80.0]]);
        let mut tx = rune::Tx::default();

        // Over chrome: ignored by stylus canvas handler.
        push_event_for_test(ev(
            1,
            10,
            ToolKind::Tip,
            StylusKind::Press { button: 1 },
            50.0,
            40.0,
            Some(0.5),
            None,
            true,
            0,
        ));
        assert!(!s.drain_stylus_events(&mut tx));
        assert!(s.gesture.is_none());

        // With pen_pressure = false: stroke records empty pressure & tilt.
        s.set_pen_pressure(false);
        push_event_for_test(ev(
            2,
            20,
            ToolKind::Tip,
            StylusKind::Press { button: 1 },
            300.0,
            300.0,
            Some(0.5),
            Some([0.2, 0.2]),
            true,
            0,
        ));
        push_event_for_test(ev(
            3,
            40,
            ToolKind::Tip,
            StylusKind::Release { button: 1 },
            340.0,
            300.0,
            Some(0.9),
            Some([0.2, 0.2]),
            false,
            0,
        ));
        assert!(s.drain_stylus_events(&mut tx));
        assert_eq!(s.store.document.elements.len(), 1);
        assert!(s.store.document.elements[0].pressure.is_empty());
        assert!(s.store.document.elements[0].tilt.is_empty());
    }

    #[test]
    fn stylus_eraser_end_erases_without_changing_selected_tool() {
        let _ = take_events();
        let mut s = state();
        let mut stroke = Element::new("freehand", 300.0, 400.0);
        stroke.id = "a".into();
        stroke.x = 300.0;
        stroke.y = 400.0;
        stroke.w = 120.0;
        stroke.h = 40.0;
        stroke.points = vec![[0.0, 0.0], [60.0, 0.0], [120.0, 0.0]];
        s.store.document.elements.push(stroke);
        s.tool = Tool::Pen;
        let mut tx = rune::Tx::default();

        push_event_for_test(ev(
            1,
            100,
            ToolKind::Eraser,
            StylusKind::Press { button: 1 },
            350.0,
            400.0,
            Some(0.5),
            None,
            true,
            0,
        ));
        push_event_for_test(ev(
            2,
            120,
            ToolKind::Eraser,
            StylusKind::Motion,
            380.0,
            400.0,
            Some(0.5),
            None,
            true,
            0,
        ));
        push_event_for_test(ev(
            3,
            140,
            ToolKind::Eraser,
            StylusKind::Release { button: 1 },
            400.0,
            400.0,
            Some(0.0),
            None,
            false,
            0,
        ));
        assert!(s.drain_stylus_events(&mut tx));
        assert!(s.store.document.elements.is_empty());
        assert_eq!(s.tool, Tool::Pen);
    }

    #[test]
    fn shift_snaps_on_release_even_when_hold_to_shape_is_off_and_alt_suppresses_when_on() {
        let _ = take_events();
        // Off + Shift at release (X11 mask 1) -> immediate line conversion without waiting HOLD_MS.
        let mut s = state();
        s.tool = Tool::Pen;
        assert!(!s.hold_to_shape());
        let mut tx = rune::Tx::default();

        push_event_for_test(ev(
            1,
            100,
            ToolKind::Tip,
            StylusKind::Press { button: 1 },
            300.0,
            300.0,
            Some(0.5),
            None,
            true,
            1,
        ));
        for (i, x) in [330.0, 360.0, 390.0, 420.0, 450.0, 480.0]
            .into_iter()
            .enumerate()
        {
            push_event_for_test(ev(
                2 + i as u64,
                110 + i as u32 * 10,
                ToolKind::Tip,
                StylusKind::Motion,
                x,
                300.0,
                Some(0.5),
                None,
                true,
                1,
            ));
        }
        assert!(s.drain_stylus_events(&mut tx));
        let cand = s.hold_shape_candidate().expect("shift shows candidate");
        assert_eq!(cand.kind, "line");
        assert!(cand.line.is_some());
        push_event_for_test(ev(
            9,
            180,
            ToolKind::Tip,
            StylusKind::Release { button: 1 },
            510.0,
            300.0,
            Some(0.5),
            None,
            false,
            1,
        ));
        assert!(s.drain_stylus_events(&mut tx));
        assert_eq!(s.store.document.elements[0].kind, "line");
        assert_eq!(s.tool, Tool::Pen);

        // On + Alt held at release (X11 mask 8) -> stays freehand even when held.
        s.set_hold_to_shape(true);
        push_event_for_test(ev(
            10,
            200,
            ToolKind::Tip,
            StylusKind::Press { button: 1 },
            300.0,
            400.0,
            Some(0.5),
            None,
            true,
            8,
        ));
        for (i, x) in [330.0, 360.0, 390.0, 420.0, 450.0, 480.0]
            .into_iter()
            .enumerate()
        {
            push_event_for_test(ev(
                11 + i as u64,
                210 + i as u32 * 10,
                ToolKind::Tip,
                StylusKind::Motion,
                x,
                400.0,
                Some(0.5),
                None,
                true,
                8,
            ));
        }
        assert!(s.drain_stylus_events(&mut tx));
        if let Some(Gesture::Stroke(pen)) = &mut s.gesture {
            pen.started = Instant::now() - Duration::from_millis(1000);
        }
        assert!(s.hold_shape_candidate().is_none(), "Alt hides preview");
        push_event_for_test(ev(
            18,
            280,
            ToolKind::Tip,
            StylusKind::Release { button: 1 },
            510.0,
            400.0,
            Some(0.5),
            None,
            false,
            8,
        ));
        assert!(s.drain_stylus_events(&mut tx));
        assert_eq!(s.store.document.elements[1].kind, "freehand");
    }

    fn sample_polyline(corners: &[[f32; 2]], per_edge: usize) -> Vec<Point> {
        let mut pts = Vec::new();
        for i in 0..corners.len() {
            let a = corners[i];
            let b = corners[(i + 1) % corners.len()];
            for k in 0..per_edge {
                let t = k as f32 / per_edge as f32;
                pts.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
            }
        }
        pts.push(corners[0]);
        pts
    }

    #[test]
    fn recognize_shape_handles_line_rect_triangle_circle_oval_and_diamond() {
        // Line
        let line: Vec<Point> = (0..10).map(|i| [10.0 + i as f32 * 20.0, 50.0 + i as f32 * 5.0]).collect();
        let r = recognize_shape(&line).expect("line recognized");
        assert_eq!(r.kind, "line");
        assert!(r.line.is_some());

        // Rectangle (wide)
        let rect = sample_polyline(&[[0.0, 0.0], [200.0, 0.0], [200.0, 100.0], [0.0, 100.0]], 10);
        assert_eq!(recognize_shape(&rect).expect("rect recognized").kind, "rect");

        // Triangle (upright)
        let tri = sample_polyline(&[[100.0, 0.0], [200.0, 160.0], [0.0, 160.0]], 12);
        let r = recognize_shape(&tri).expect("triangle recognized");
        assert_eq!(r.kind, "triangle");
        assert_eq!(r.polygon.as_ref().map(Vec::len), Some(3));

        // Triangle (right-angled)
        let right_tri = sample_polyline(&[[0.0, 0.0], [180.0, 0.0], [0.0, 120.0]], 12);
        assert_eq!(
            recognize_shape(&right_tri).expect("right triangle recognized").kind,
            "triangle"
        );

        // Circle (slightly imperfect aspect ratio snaps to square bounds)
        let circle: Vec<Point> = (0..=40)
            .map(|i| {
                let a = i as f32 / 40.0 * std::f32::consts::TAU;
                [100.0 + 55.0 * a.cos(), 100.0 + 48.0 * a.sin()]
            })
            .collect();
        let r = recognize_shape(&circle).expect("circle recognized");
        assert_eq!(r.kind, "ellipse");
        let [x0, y0, x1, y1] = r.bounds;
        assert!(((x1 - x0) - (y1 - y0)).abs() < 0.01, "circle should snap to square bounds");

        // Oval (2.5:1 elongated ellipse must be ellipse, not rect)
        let oval: Vec<Point> = (0..=40)
            .map(|i| {
                let a = i as f32 / 40.0 * std::f32::consts::TAU;
                [200.0 + 125.0 * a.cos(), 100.0 + 50.0 * a.sin()]
            })
            .collect();
        let r = recognize_shape(&oval).expect("oval recognized");
        assert_eq!(r.kind, "ellipse");
        let [x0, y0, x1, y1] = r.bounds;
        assert!((x1 - x0) > (y1 - y0) * 2.0, "oval should keep elongated bounds");

        // Diamond
        let diamond = sample_polyline(&[[100.0, 0.0], [180.0, 80.0], [100.0, 160.0], [20.0, 80.0]], 10);
        assert_eq!(
            recognize_shape(&diamond).expect("diamond recognized").kind,
            "diamond"
        );
    }

    #[test]
    fn hold_to_shape_line_ignores_arrow_and_relation_defaults() {
        let mut s = state();
        s.defaults.route = crate::scene::Route::Elbow;
        s.defaults.smart_grid = true;
        s.defaults.avoid_crossings = true;
        s.defaults.arrow_start = Some(Arrowhead::DiamondOpen);
        s.defaults.arrow_end = Some(Arrowhead::OneOrMany);
        s.defaults.line_arrow_start = Some(Arrowhead::Arrow);
        s.defaults.line_arrow_end = Some(Arrowhead::Triangle);
        s.defaults.relation = Some(crate::scene::Relation::Aggregation);

        let pen = Pen {
            source: StrokeSource::Pointer,
            started: Instant::now(),
            start_x_time_ms: None,
            start_screen: [0.0, 0.0],
            points: (0..10).map(|i| [i as f32 * 20.0, i as f32 * 5.0]).collect(),
            time_ms: (0..10).map(|i| i as u32 * 10).collect(),
            pressure: Vec::new(),
            tilt: Vec::new(),
            last_pressure: None,
            last_tilt: None,
            highlighter: false,
            smooth: true,
            shift_held: true,
            alt_held: false,
        };
        let shift = Mods {
            shift: true,
            ..Default::default()
        };
        s.finish_stroke(pen, shift);
        let e = &s.store.document.elements[0];
        assert_eq!(e.kind, "line");
        assert_eq!(e.style.route, crate::scene::Route::Straight);
        assert!(!e.style.smart_grid);
        assert!(!e.style.avoid_crossings);
        assert_eq!(e.style.arrow_start, None);
        assert_eq!(e.style.arrow_end, None);
        assert!(e.connector.is_none());
        assert!(e.label.is_none());
    }

    #[test]
    fn hold_to_shape_commits_native_triangle_shape_with_orientation() {
        let mut s = state();
        let shift = Mods {
            shift: true,
            ..Default::default()
        };
        let make_pen = |pts: Vec<Point>| {
            let n = pts.len();
            Pen {
                source: StrokeSource::Pointer,
                started: Instant::now(),
                start_x_time_ms: None,
                start_screen: [0.0, 0.0],
                points: pts,
                time_ms: (0..n).map(|i| i as u32 * 10).collect(),
                pressure: Vec::new(),
                tilt: Vec::new(),
                last_pressure: None,
                last_tilt: None,
                highlighter: false,
                smooth: true,
                shift_held: true,
                alt_held: false,
            }
        };

        // Upright triangle -> native "triangle" at 0 degrees.
        let up = sample_polyline(&[[100.0, 0.0], [200.0, 160.0], [0.0, 160.0]], 10);
        s.finish_stroke(make_pen(up), shift);
        let e = &s.store.document.elements[0];
        assert_eq!(e.kind, "triangle");
        assert!(e.rotation.abs() < 0.01);
        assert!(crate::boolean_ops::is_operand(e));

        // Upside-down triangle -> native "triangle" rotated 180 degrees.
        let down = sample_polyline(&[[0.0, 0.0], [200.0, 0.0], [100.0, 160.0]], 10);
        s.finish_stroke(make_pen(down), shift);
        let e2 = &s.store.document.elements[1];
        assert_eq!(e2.kind, "triangle");
        assert!((e2.rotation.abs() - 180.0).abs() < 0.01);
    }

    #[test]
    fn hand_drawn_messy_rectangles_recognize_as_rect_not_ellipse() {
        // Wobbly rectangle with ~10% hand tremor on each edge.
        let mut wobbly = Vec::new();
        let corners = [[0.0_f32, 0.0], [200.0, 0.0], [200.0, 100.0], [0.0, 100.0]];
        for i in 0..4 {
            let a = corners[i];
            let b = corners[(i + 1) % 4];
            let nx = -(b[1] - a[1]);
            let ny = b[0] - a[0];
            let l = nx.hypot(ny).max(1.0);
            for k in 0..16 {
                let t = k as f32 / 16.0;
                let w = 10.0 * (t * std::f32::consts::PI * 2.5 + i as f32 * 1.7).sin();
                wobbly.push([
                    a[0] + (b[0] - a[0]) * t + w * nx / l,
                    a[1] + (b[1] - a[1]) * t + w * ny / l,
                ]);
            }
        }
        wobbly.push(wobbly[0]);
        assert_eq!(
            recognize_shape(&wobbly).expect("wobbly rect").kind,
            "rect"
        );

        // Rectangle with overshoot hook at closing corner.
        let mut overshoot = sample_polyline(&corners, 12);
        overshoot.push([0.0, -18.0]);
        overshoot.push([15.0, -12.0]);
        assert_eq!(
            recognize_shape(&overshoot).expect("overshoot rect").kind,
            "rect"
        );

        // Slightly tilted (8 deg) hand-drawn rectangle.
        let rad = 8.0_f32.to_radians();
        let (s, c) = rad.sin_cos();
        let tilted: Vec<Point> = sample_polyline(
            &[[-100.0, -50.0], [100.0, -50.0], [100.0, 50.0], [-100.0, 50.0]],
            12,
        )
        .into_iter()
        .map(|[x, y]| [x * c - y * s, x * s + y * c])
        .collect();
        assert_eq!(
            recognize_shape(&tilted).expect("tilted rect").kind,
            "rect"
        );

        // Slightly imperfect trapezoid/box drawn by hand.
        let rough = vec![
            [10.0, 5.0],
            [6.0, 35.0],
            [2.0, 65.0],
            [8.0, 92.0],
            [50.0, 95.0],
            [110.0, 98.0],
            [165.0, 94.0],
            [172.0, 70.0],
            [160.0, 35.0],
            [152.0, 8.0],
            [100.0, 4.0],
            [50.0, 6.0],
            [12.0, 5.0],
        ];
        assert_eq!(recognize_shape(&rough).expect("rough rect").kind, "rect");
    }

    #[test]
    fn hold_to_shape_slightly_fixes_closed_and_open_freeform_shapes() {
        let mut s = state();
        let shift = Mods {
            shift: true,
            ..Default::default()
        };
        let make_pen = |pts: Vec<Point>| {
            let n = pts.len();
            Pen {
                source: StrokeSource::Pointer,
                started: Instant::now(),
                start_x_time_ms: None,
                start_screen: [0.0, 0.0],
                points: pts,
                time_ms: (0..n).map(|i| i as u32 * 10).collect(),
                pressure: Vec::new(),
                tilt: Vec::new(),
                last_pressure: None,
                last_tilt: None,
                highlighter: false,
                smooth: true,
                shift_held: true,
                alt_held: false,
            }
        };

        // Closed T-shaped concave freeform polygon with hand wobble.
        let t_corners = [
            [0.0, 0.0],
            [200.0, 0.0],
            [200.0, 70.0],
            [130.0, 75.0],
            [110.0, 150.0],
            [70.0, 150.0],
            [60.0, 80.0],
            [0.0, 70.0],
        ];
        let mut t_pts = sample_polyline(&t_corners, 10);
        for (i, p) in t_pts.iter_mut().enumerate() {
            p[0] += 2.5 * (i as f32 * 0.9).sin();
            p[1] += 2.5 * (i as f32 * 1.1).cos();
        }
        let rec = recognize_shape(&t_pts).expect("freeform T should be slightly fixed");
        assert_eq!(rec.kind, "freeform");
        assert!(rec.closed);
        assert!(rec.svg_d.as_deref().is_some_and(|d| d.starts_with('M') && d.ends_with('Z')));
        s.finish_stroke(make_pen(t_pts), shift);
        let e = &s.store.document.elements[0];
        assert_eq!(e.kind, "freehand");
        assert!(e.closed);
        assert!(e.d.as_deref().is_some_and(|d| d.starts_with('M') && d.ends_with('Z')));
        assert!(crate::boolean_ops::is_operand(e));

        // Open curved wave -> slightly fixed open freeform stroke.
        let wave: Vec<Point> = (0..40)
            .map(|i| {
                let x = i as f32 * 6.0;
                let y = 50.0 * (i as f32 * 0.25).sin() + 1.5 * (i as f32 * 1.7).cos();
                [x, y]
            })
            .collect();
        let rec_open = recognize_shape(&wave).expect("open freeform curve should be slightly fixed");
        assert_eq!(rec_open.kind, "freeform");
        assert!(!rec_open.closed);
        s.finish_stroke(make_pen(wave), shift);
        let e_open = &s.store.document.elements[1];
        assert_eq!(e_open.kind, "freehand");
        assert!(!e_open.closed);
        assert!(e_open.d.as_deref().is_some_and(|d| d.starts_with('M') && !d.ends_with('Z')));
    }

    #[test]
    fn alt_shift_g_toggles_hold_to_shape() {
        let mut s = state();
        assert!(!s.hold_to_shape());
        let mut tx = rune::Tx::default();
        let ev = KeyEvent {
            key: Key::Text("G".into()),
            mods: Mods {
                alt: true,
                shift: true,
                ..Default::default()
            },
        };
        assert!(crate::app::on_key(&mut s, &ev, &mut tx));
        assert!(s.hold_to_shape());
        assert!(crate::app::on_key(&mut s, &ev, &mut tx));
        assert!(!s.hold_to_shape());
    }

    #[test]
    fn stroke_smoothing_off_is_stored_on_the_stroke_and_on_stays_out_of_the_file() {
        let mut s = state();
        s.tool = Tool::Pen;
        s.set_stroke_smoothing(false);
        let mut rt = rt_for(s);
        rt.pointer_down(100.0, 100.0);
        rt.frame(0.02);
        rt.pointer_move(200.0, 100.0);
        rt.frame(0.02);
        rt.pointer_up(200.0, 100.0);
        rt.frame(0.02);
        assert_eq!(rt.state.store.document.elements.len(), 1);
        assert_eq!(
            rt.state.store.document.elements[0].smooth,
            Some(false),
            "a stroke drawn with smoothing off says so"
        );

        // With the default on, the stroke keeps the legacy shape: no `smooth` key in the file.
        rt.state.set_stroke_smoothing(true);
        rt.pointer_down(100.0, 300.0);
        rt.frame(0.02);
        rt.pointer_move(200.0, 300.0);
        rt.frame(0.02);
        rt.pointer_up(200.0, 300.0);
        rt.frame(0.02);
        let second = &rt.state.store.document.elements[1];
        assert_eq!(second.smooth, None);
        let json = serde_json::to_string(second).expect("an element serialises");
        assert!(!json.contains("\"smooth\""), "{json}");
    }

    #[test]
    fn the_smoothing_choice_changes_selected_strokes_in_one_undoable_step() {
        let mut s = state();
        let mut stroke = Element::new("freehand", 0.0, 0.0);
        stroke.id = "a".into();
        stroke.points = vec![[0.0, 0.0], [60.0, 0.0], [120.0, 40.0]];
        stroke.w = 120.0;
        stroke.h = 40.0;
        s.store.document.elements.push(stroke);
        s.selected = vec!["a".into()];
        s.set_smooth(false);
        assert_eq!(s.store.document.elements[0].smooth, Some(false));
        s.undo(false);
        assert_eq!(
            s.store.document.elements[0].smooth, None,
            "one undo step restores the stroke's own smoothing"
        );
    }
}

/// Active manipulation: resize, rotate, connector-endpoint and new-shape drags freeze
/// the tiles on their drag-start document and redraw only the affected elements, the
/// same contract a Move drag already had. A manipulation must not take a new tile
/// snapshot or change a background tile key on any tick, and release/cancel are exact.
#[cfg(test)]
mod active_manipulation_tests {
    use super::*;
    use crate::app::command::{Command, Tool};
    use crate::app::tests::{rect_at, rt_for, state};
    use crate::scene::{Bindings, Document, Element, Store};
    use rune::Runtime;

    fn settle(rt: &mut Runtime<AppState>) {
        for _ in 0..600 {
            if !rt.frame(1.0 / 120.0) && !rt.has_pending_input() {
                return;
            }
        }
        panic!("the window never settled");
    }

    fn editor(mut s: AppState) -> Runtime<AppState> {
        s.snapshot_only = false;
        let mut rt = rt_for(s);
        rt.poll = Some(crate::app::poll);
        settle(&mut rt);
        rt
    }

    fn on_screen(rt: &Runtime<AppState>, key: &str) -> bool {
        rt.elements().iter().any(|e| e.key.as_deref() == Some(key))
    }

    fn elem(rt: &Runtime<AppState>, id: &str) -> Element {
        rt.state
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == id)
            .unwrap_or_else(|| panic!("{id} is in the document"))
            .clone()
    }

    /// A target and a mate with a bound arrow, over five hundred background boxes kept
    /// clear of the target, so the tiles span several tiles and snapping stays away.
    fn crowded() -> AppState {
        let mut s = state();
        let mut doc = Document::default();
        doc.elements.push(rect_at("target", 300.0, 300.0));
        doc.elements.push(rect_at("mate", 900.0, 300.0));
        let mut arrow = Element::new("arrow", 460.0, 350.0);
        arrow.id = "arrow".into();
        (arrow.w, arrow.h) = (440.0, 0.0);
        arrow.points = vec![[0.0, 0.0], [440.0, 0.0]];
        arrow.bindings = Some(Bindings {
            start_id: Some("target".into()),
            end_id: Some("mate".into()),
            ..Default::default()
        });
        doc.elements.push(arrow);
        for n in 0..500usize {
            let mut e = Element::new(
                "rect",
                600.0 + (n % 25) as f32 * 60.0,
                500.0 + ((n / 25) % 12) as f32 * 60.0,
            );
            e.id = format!("bg{n}");
            (e.w, e.h) = (22.0, 16.0);
            doc.elements.push(e);
        }
        s.store = Store::new(doc).unwrap();
        s.selected = vec!["target".into()];
        s
    }

    /// The frozen-background contract every manipulation owes, checked per tick:
    /// no new tile snapshot, no background tile key changed, the edited element and
    /// its bound connector drawn by the active layer.
    fn assert_frozen(rt: &Runtime<AppState>, snap: u64, keys: &[String]) {
        assert_eq!(
            rt.state.tiles.content_gen(),
            snap,
            "a manipulation tick took a new tile snapshot"
        );
        assert_eq!(
            rt.state.tiles.slice_keys(),
            keys,
            "a manipulation tick rebuilt background tiles"
        );
        assert!(
            on_screen(rt, "active-edit-layer"),
            "the edited elements are drawn by the active layer"
        );
        assert!(on_screen(rt, "element-target"), "the target is drawn");
        assert!(
            on_screen(rt, "element-arrow"),
            "the bound connector reshapes in the active layer"
        );
    }

    #[test]
    fn resizing_freezes_the_background_and_commits_exactly_once() {
        let mut rt = editor(crowded());
        // The south-east handle of the 160x100 target at (300, 300).
        rt.pointer_down(460.0, 400.0);
        settle(&mut rt);
        let snap = rt.state.tiles.content_gen();
        let keys = rt.state.tiles.slice_keys();
        assert!(!keys.is_empty(), "the background tiles are mounted");
        for step in 1..=4 {
            rt.pointer_move(460.0 + step as f32 * 15.0, 400.0 + step as f32 * 10.0);
            rt.frame(1.0 / 120.0);
            assert_frozen(&rt, snap, &keys);
            assert!(
                (elem(&rt, "target").w - 160.0).abs() > 1.0,
                "the resize is live on step {step}"
            );
        }
        let frozen_mounted = rt.state.tiles.mounted_element_count();
        rt.pointer_up(520.0, 440.0);
        settle(&mut rt);
        let target = elem(&rt, "target");
        assert!(
            (target.x - 300.0).abs() < 0.5 && (target.y - 300.0).abs() < 0.5,
            "the box stayed put: {:?}",
            (target.x, target.y)
        );
        assert!(
            (target.w - 220.0).abs() < 0.5 && (target.h - 140.0).abs() < 0.5,
            "the box took the pointer's size: {}x{}",
            target.w,
            target.h
        );
        assert!(
            !on_screen(&rt, "active-edit-layer"),
            "the active layer is gone after release"
        );
        // The bound connector rejoins the tiles: it paints batched into the tile canvas
        // (no element-arrow key at rest), so its return is the mounted instances coming
        // back -- the arrow in tiles 0 and 1, and the resized target now crossing into
        // tile 1 (300 + 220 > 508), four instances the frozen background did not have.
        assert_eq!(
            rt.state.tiles.mounted_element_count(),
            frozen_mounted + 4,
            "the bound connector rejoins the tiles"
        );
        assert!(
            on_screen(&rt, "element-target"),
            "the target is drawn by the tiles"
        );
        rt.update(|s, tx| s.run(Command::Undo, tx));
        settle(&mut rt);
        let target = elem(&rt, "target");
        assert!(
            (target.x, target.y, target.w, target.h) == (300.0, 300.0, 160.0, 100.0),
            "one undo restores the exact pre-drag box: {:?}",
            (target.x, target.y, target.w, target.h)
        );
    }

    #[test]
    fn rotating_freezes_the_background_and_commits_exactly_once() {
        let mut rt = editor(crowded());
        // The rotate handle above the target: centre x, 26pt above its top edge.
        rt.pointer_down(380.0, 274.0);
        settle(&mut rt);
        let snap = rt.state.tiles.content_gen();
        let keys = rt.state.tiles.slice_keys();
        for step in 1..=3 {
            rt.pointer_move(
                380.0 + step as f32 * 25.0,
                350.0 - (76.0 - step as f32 * 25.0).max(1.0),
            );
            rt.frame(1.0 / 120.0);
            assert_frozen(&rt, snap, &keys);
            assert!(
                elem(&rt, "target").rotation.abs() > 0.5,
                "the rotation is live on step {step}"
            );
        }
        rt.pointer_up(456.0, 350.0);
        settle(&mut rt);
        let target = elem(&rt, "target");
        assert!(
            (target.rotation - 90.0).abs() < 0.5,
            "a quarter turn east of north is 90 degrees: {}",
            target.rotation
        );
        rt.update(|s, tx| s.run(Command::Undo, tx));
        settle(&mut rt);
        let target = elem(&rt, "target");
        assert_eq!(
            target.rotation, 0.0,
            "one undo restores the exact pre-drag rotation"
        );
        assert!(
            (target.x, target.y) == (300.0, 300.0),
            "one undo restores the exact pre-drag position"
        );
    }

    #[test]
    fn dragging_a_connector_end_freezes_the_background_and_cancels_exactly() {
        let mut s = state();
        s.store.document.elements.push(rect_at("a", 300.0, 300.0));
        s.store.document.elements.push(rect_at("b", 800.0, 300.0));
        let mut arrow = Element::new("arrow", 460.0, 350.0);
        arrow.id = "arrow".into();
        (arrow.w, arrow.h) = (340.0, 0.0);
        arrow.points = vec![[0.0, 0.0], [340.0, 0.0]];
        arrow.bindings = Some(Bindings {
            start_id: Some("a".into()),
            end_id: Some("b".into()),
            ..Default::default()
        });
        let original = arrow.clone();
        s.store.document.elements.push(arrow);
        s.selected = vec!["arrow".into()];
        let mut rt = editor(s);
        // The arrow's start end, on the right edge centre of 'a'.
        rt.pointer_down(460.0, 350.0);
        settle(&mut rt);
        let snap = rt.state.tiles.content_gen();
        let keys = rt.state.tiles.slice_keys();
        for step in 1..=3 {
            rt.pointer_move(460.0 - step as f32 * 20.0, 350.0 + step as f32 * 15.0);
            rt.frame(1.0 / 120.0);
            assert_eq!(
                rt.state.tiles.content_gen(),
                snap,
                "step {step}: the background kept its snapshot"
            );
            assert_eq!(
                rt.state.tiles.slice_keys(),
                keys,
                "step {step}: no background tile changed"
            );
            assert!(
                on_screen(&rt, "active-edit-layer"),
                "step {step}: the connector is drawn by the active layer"
            );
            assert!(
                on_screen(&rt, "element-arrow"),
                "step {step}: the connector is drawn"
            );
        }
        rt.update(|s, _tx| s.cancel_gesture());
        settle(&mut rt);
        let arrow = elem(&rt, "arrow");
        assert_eq!(
            arrow.points, original.points,
            "cancel restores the exact points"
        );
        assert_eq!(
            arrow.bindings, original.bindings,
            "cancel restores the exact bindings"
        );
        assert!(
            (arrow.x, arrow.y, arrow.w, arrow.h)
                == (original.x, original.y, original.w, original.h),
            "cancel restores the exact box"
        );
        assert!(
            !on_screen(&rt, "active-edit-layer"),
            "cancel drops the active layer"
        );
    }

    #[test]
    fn drawing_a_shape_freezes_the_background_and_commits_the_exact_box() {
        let mut s = crowded();
        s.selected.clear();
        s.tool = Tool::Rect;
        let mut rt = editor(s);
        rt.state.quick_start_dismissed = true;
        settle(&mut rt);
        rt.pointer_down(500.0, 300.0);
        settle(&mut rt);
        let snap = rt.state.tiles.content_gen();
        let keys = rt.state.tiles.slice_keys();
        rt.pointer_move(580.0, 360.0);
        rt.frame(1.0 / 120.0);
        assert_eq!(
            rt.state.tiles.content_gen(),
            snap,
            "drawing took a new tile snapshot"
        );
        assert_eq!(
            rt.state.tiles.slice_keys(),
            keys,
            "drawing rebuilt background tiles"
        );
        assert!(
            on_screen(&rt, "active-edit-layer"),
            "the new shape is drawn by the active layer"
        );
        rt.pointer_up(580.0, 360.0);
        settle(&mut rt);
        let shape = rt
            .state
            .store
            .document
            .elements
            .last()
            .expect("the shape was committed")
            .clone();
        assert_eq!(shape.kind, "rect");
        assert!(
            (shape.x - 500.0).abs() < 0.5 && (shape.y - 300.0).abs() < 0.5,
            "the shape starts at the press: {:?}",
            (shape.x, shape.y)
        );
        assert!(
            (shape.w - 80.0).abs() < 0.5 && (shape.h - 60.0).abs() < 0.5,
            "the shape takes the drag's size: {}x{}",
            shape.w,
            shape.h
        );
        assert!(
            !on_screen(&rt, "active-edit-layer"),
            "the active layer is gone after release"
        );
    }

    #[test]
    fn a_bound_move_keeps_its_background_frozen_and_undoes_exactly() {
        let mut rt = editor(crowded());
        rt.pointer_down(380.0, 350.0);
        settle(&mut rt);
        let snap = rt.state.tiles.content_gen();
        let keys = rt.state.tiles.slice_keys();
        for step in 1..=3 {
            rt.pointer_move(380.0 + step as f32 * 20.0, 350.0 + step as f32 * 12.0);
            rt.frame(1.0 / 120.0);
            assert_eq!(
                rt.state.tiles.content_gen(),
                snap,
                "step {step}: the background kept its snapshot"
            );
            assert_eq!(
                rt.state.tiles.slice_keys(),
                keys,
                "step {step}: no background tile changed"
            );
            assert!(
                on_screen(&rt, "element-target"),
                "step {step}: the target is drawn"
            );
            assert!(
                on_screen(&rt, "element-arrow"),
                "step {step}: the connector follows"
            );
        }
        rt.pointer_up(440.0, 386.0);
        settle(&mut rt);
        let target = elem(&rt, "target");
        assert!(
            target.x > 340.0 && target.y > 320.0,
            "the target followed the pointer: {:?}",
            (target.x, target.y)
        );
        rt.update(|s, tx| s.run(Command::Undo, tx));
        settle(&mut rt);
        let target = elem(&rt, "target");
        assert!(
            (target.x, target.y) == (300.0, 300.0),
            "one undo restores the exact pre-drag position: {:?}",
            (target.x, target.y)
        );
    }
}

#[cfg(test)]
mod port_snap_tests {
    use super::*;
    use crate::app::command::Tool;
    use crate::app::tests::{rt_for, state};
    use crate::components::End;
    use crate::scene::{Port, ShapeData};
    use rune::Mods;

    fn ported_rect(id: &str, x: f32, y: f32, w: f32, h: f32, ports: Vec<Port>) -> Element {
        let mut e = Element::new("rect", x + w / 2.0, y + h / 2.0);
        e.id = id.into();
        e.x = x;
        e.y = y;
        e.w = w;
        e.h = h;
        e.ports = ports;
        e
    }

    fn target_ports() -> Vec<Port> {
        vec![
            Port {
                name: "n".into(),
                at: [0.5, 0.0],
            },
            Port {
                name: "e".into(),
                at: [1.0, 0.5],
            },
            Port {
                name: "s".into(),
                at: [0.5, 1.0],
            },
            Port {
                name: "w".into(),
                at: [0.0, 0.5],
            },
        ]
    }

    fn two_boxes() -> AppState {
        let mut s = state();
        s.quick_start_dismissed = true;
        s.tool = Tool::Arrow;
        let mut gateway = Element::new("shape", 0.0, 0.0);
        gateway.id = "gateway".into();
        gateway.x = 300.0;
        gateway.y = 300.0;
        gateway.w = 100.0;
        gateway.h = 100.0;
        gateway.label = Some("Gateway".into());
        gateway.style.fill = "#ffffff".into();
        gateway.shape = Some(ShapeData {
            parts: crate::shape::rect_parts(),
            ..ShapeData::default()
        });
        gateway.ports = target_ports();
        let worker = ported_rect("worker", 600.0, 300.0, 100.0, 100.0, target_ports());
        s.store.document.elements = vec![gateway, worker];
        s
    }

    #[test]
    fn dragging_an_arrow_near_a_port_snaps_both_ends_and_stores_the_ports() {
        let s = two_boxes();
        let mut rt = rt_for(s);
        rt.pointer_down(405.0, 350.0);
        rt.frame(0.016);
        rt.pointer_move(595.0, 350.0);
        rt.frame(0.016);
        let draft = rt
            .state
            .connector_draft()
            .expect("a connector drag has a draft");
        assert_eq!(draft.start_id.as_deref(), Some("gateway"));
        assert_eq!(draft.start_port.as_deref(), Some("e"));
        assert_eq!(draft.end_id.as_deref(), Some("worker"));
        assert_eq!(draft.end_port.as_deref(), Some("w"));
        assert_eq!(draft.end, [600.0, 350.0]);
        rt.pointer_up(595.0, 350.0);
        rt.frame(0.02);
        let arrow = rt
            .state
            .store
            .document
            .elements
            .iter()
            .find(|e| e.kind == "arrow")
            .expect("an arrow was placed");
        let b = arrow.bindings.as_ref().unwrap();
        assert_eq!(b.start_id.as_deref(), Some("gateway"));
        assert_eq!(b.start_port.as_deref(), Some("e"));
        assert_eq!(b.start_anchor, Some(crate::scene::Anchor::At([1.0, 0.5])));
        assert_eq!(b.end_id.as_deref(), Some("worker"));
        assert_eq!(b.end_port.as_deref(), Some("w"));
        assert_eq!(b.end_anchor, Some(crate::scene::Anchor::At([0.0, 0.5])));
        assert_eq!(arrow.points, vec![[0.0, 0.0], [200.0, 0.0]]);
        rt.state.store.document.validate().unwrap();
    }

    #[test]
    fn alt_keeps_plain_edge_binding_instead_of_port_snapping() {
        let s = two_boxes();
        let mut rt = rt_for(s);
        rt.physical_input(rune::PhysicalInput::Modifiers(Mods {
            alt: true,
            ..Mods::default()
        }));
        rt.pointer_down(405.0, 350.0);
        rt.frame(0.016);
        rt.pointer_move(595.0, 350.0);
        rt.frame(0.016);
        rt.pointer_up(595.0, 350.0);
        rt.frame(0.02);
        rt.physical_input(rune::PhysicalInput::Modifiers(Mods::default()));
        let arrow = rt
            .state
            .store
            .document
            .elements
            .iter()
            .find(|e| e.kind == "arrow")
            .expect("an arrow was placed");
        let b = arrow.bindings.as_ref().unwrap();
        assert_eq!(b.start_id.as_deref(), Some("gateway"));
        assert_eq!(b.end_id.as_deref(), Some("worker"));
        assert!(b.start_port.is_none(), "{:?}", b.start_port);
        assert!(b.end_port.is_none(), "{:?}", b.end_port);
        assert_eq!(arrow.points, vec![[0.0, 0.0], [190.0, 0.0]]);
    }

    #[test]
    fn moving_a_connector_end_snaps_to_a_port_and_resize_keeps_it() {
        let gateway = ported_rect("gateway", 100.0, 100.0, 100.0, 100.0, target_ports());
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "arr".into();
        arrow.x = 200.0;
        arrow.y = 150.0;
        arrow.w = 100.0;
        arrow.h = 0.0;
        arrow.points = vec![[0.0, 0.0], [100.0, 0.0]];
        arrow.bindings = Some(Bindings {
            end_id: None,
            end_anchor: None,
            end_port: None,
            ..Bindings::default()
        });
        let mut doc = Document {
            elements: vec![gateway, arrow],
            ..Document::default()
        };
        // Moving the end to 5 px from the right-hand port writes port e and snaps to it.
        apply_connector_end(&mut doc, "arr", true, [205.0, 152.0], false);
        let b = doc.elements[1].bindings.as_ref().unwrap();
        assert_eq!(b.end_id.as_deref(), Some("gateway"));
        assert_eq!(b.end_port.as_deref(), Some("e"));
        assert_eq!(b.end_anchor, Some(crate::scene::Anchor::At([1.0, 0.5])));
        let points = crate::geometry::arrow_points(&doc, &doc.elements[1]);
        assert!((points[1][0] - 200.0).abs() < 0.01 && (points[1][1] - 150.0).abs() < 0.01);
        // The anchor is a fraction, so resizing the target carries the arrow end with it.
        doc.elements[0].w = 200.0;
        let points = crate::geometry::arrow_points(&doc, &doc.elements[1]);
        assert!((points[1][0] - 300.0).abs() < 0.01 && (points[1][1] - 150.0).abs() < 0.01);
        // Alt disables port snapping: the raw point is kept and the port name clears.
        apply_connector_end(&mut doc, "arr", true, [303.0, 152.0], true);
        let b = doc.elements[1].bindings.as_ref().unwrap();
        assert!(b.end_port.is_none());
        assert!(b.end_anchor.is_none());
    }

    #[test]
    fn binding_through_ports_preserves_connector_access() {
        let mut doc = Document {
            elements: vec![
                ported_rect("a", 100.0, 100.0, 100.0, 100.0, target_ports()),
                ported_rect("b", 300.0, 100.0, 100.0, 100.0, target_ports()),
            ],
            ..Document::default()
        };
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "rel".into();
        arrow.points = vec![[0.0, 0.0], [100.0, 0.0]];
        doc.elements.push(arrow);
        crate::ports::bind(&mut doc, "rel", End::Start, "a", Some("e")).unwrap();
        crate::ports::bind(&mut doc, "rel", End::End, "b", Some("w")).unwrap();
        doc.validate().unwrap();
        let anchor = geometry::anchor_point(
            &doc.elements[0],
            Some(crate::scene::Anchor::At([1.0, 0.5])),
            None,
        );
        assert_eq!(anchor, Some([200.0, 150.0]));
    }
}

#[cfg(test)]
mod uml_default_relation_tests {
    use super::*;
    use crate::app::tests::state;
    use crate::scene::{ConnectorExtras, Dash, Relation, StencilRef};

    fn placed_shape(id: &str, stencil: &str) -> Element {
        let mut e = Element::new("shape", 0.0, 0.0);
        e.id = id.into();
        e.x = 0.0;
        e.y = 0.0;
        e.w = 80.0;
        e.h = 60.0;
        e.stencil = Some(StencilRef {
            pack: "uml".into(),
            id: stencil.into(),
            version: "1.0.0".into(),
        });
        e
    }

    fn connector_from(s: &AppState, id: &str) -> Element {
        s.connector_element(
            "arrow",
            &ConnectorAttach {
                at: [80.0, 30.0],
                id: Some(id.into()),
                ..ConnectorAttach::default()
            },
            &ConnectorAttach {
                at: [200.0, 30.0],
                ..ConnectorAttach::default()
            },
        )
    }

    #[test]
    fn a_connector_started_on_a_uml_shape_takes_its_default_relation() {
        let mut s = state();
        s.store.document.elements = vec![
            placed_shape("st", "state"),
            placed_shape("act", "actor"),
            placed_shape("note", "note"),
            placed_shape("comp", "component"),
        ];

        let transition = connector_from(&s, "st");
        assert_eq!(
            transition.connector,
            Some(ConnectorExtras {
                relation: Some(Relation::Transition),
                start_label: None,
                end_label: None,
            })
        );
        assert_eq!(transition.style.dash, Dash::Solid);
        assert_eq!(transition.style.arrow_start, Some(Arrowhead::None));
        assert_eq!(transition.style.arrow_end, Some(Arrowhead::Arrow));

        let association = connector_from(&s, "act");
        assert_eq!(
            association.connector.as_ref().and_then(|c| c.relation),
            Some(Relation::Association)
        );
        assert_eq!(association.style.dash, Dash::Solid);
        assert_eq!(association.style.arrow_start, Some(Arrowhead::None));
        assert_eq!(association.style.arrow_end, Some(Arrowhead::None));

        let dependency = connector_from(&s, "note");
        assert_eq!(
            dependency.connector.as_ref().and_then(|c| c.relation),
            Some(Relation::Dependency)
        );
        assert_eq!(dependency.style.dash, Dash::Dashed);
        assert_eq!(dependency.style.arrow_end, Some(Arrowhead::Arrow));

        let comp_assoc = connector_from(&s, "comp");
        assert_eq!(
            comp_assoc.connector.as_ref().and_then(|c| c.relation),
            Some(Relation::Association)
        );
        assert_eq!(comp_assoc.style.dash, Dash::Solid);
        assert_eq!(comp_assoc.style.arrow_end, Some(Arrowhead::None));
    }

    #[test]
    fn an_explicit_relationship_choice_wins_over_the_shape_default() {
        let mut s = state();
        s.store.document.elements = vec![placed_shape("st", "state")];
        s.defaults.relation = Some(Relation::Include);
        let e = connector_from(&s, "st");
        assert_eq!(
            e.connector,
            Some(ConnectorExtras {
                relation: Some(Relation::Include),
                start_label: None,
                end_label: None,
            })
        );
        assert_eq!(e.label.as_deref(), Some("«include»"));

        s.defaults.relation = None;
        let plain = connector_from(&s, "st");
        assert_eq!(
            plain.connector.as_ref().and_then(|c| c.relation),
            Some(Relation::Transition)
        );
    }
}
