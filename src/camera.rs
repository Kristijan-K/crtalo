//! The camera shared by presentation, the replay and export. World rectangles are
//! `[left, top, right, bottom]`; a viewport maps world points to window points.
use crate::scene::Viewport;
use rune::{Color, LineCap, Live, LiveShape, LiveText, Shape};
use std::cell::Cell;
use std::f32::consts::PI;
use std::time::{Duration, Instant};

/// Affine mapping between world coordinates and minimap-local coordinates (`[0..map_w, 0..map_h]`).
///
/// Built from the document's padded content bounds rather than the live viewport so clusters stay
/// anchored while the user pans and zooms.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MinimapTransform {
    /// World centre mapped to the minimap's centre.
    pub cx: f32,
    pub cy: f32,
    /// Uniform scale in minimap points per world unit (`> 0`).
    pub scale: f32,
    /// Minimap interior size `[width, height]` in points.
    pub map_size: [f32; 2],
}

impl MinimapTransform {
    /// Fit world `bounds` (`[left, top, right, bottom]`) into `map_size` with `margin_frac`
    /// fractional padding on each side (e.g. `0.12` for 12%). Degenerate bounds are expanded to a
    /// sensible minimum span so scale stays finite and well-behaved.
    pub fn from_bounds(bounds: [f32; 4], map_size: [f32; 2], margin_frac: f32) -> Self {
        let map_w = map_size[0].max(1.0);
        let map_h = map_size[1].max(1.0);
        let cx = (bounds[0] + bounds[2]) * 0.5;
        let cy = (bounds[1] + bounds[3]) * 0.5;
        let raw_w = (bounds[2] - bounds[0]).abs().max(100.0);
        let raw_h = (bounds[3] - bounds[1]).abs().max(100.0);
        let pad = 1.0 + 2.0 * margin_frac.max(0.0);
        let span_w = raw_w * pad;
        let span_h = raw_h * pad;
        let scale = (map_w / span_w).min(map_h / span_h).max(1e-6);
        Self {
            cx,
            cy,
            scale,
            map_size: [map_w, map_h],
        }
    }

    #[inline]
    pub fn world_to_map(&self, world: [f32; 2]) -> [f32; 2] {
        [
            self.map_size[0] * 0.5 + (world[0] - self.cx) * self.scale,
            self.map_size[1] * 0.5 + (world[1] - self.cy) * self.scale,
        ]
    }

    #[inline]
    pub fn map_to_world(&self, map: [f32; 2]) -> [f32; 2] {
        [
            self.cx + (map[0] - self.map_size[0] * 0.5) / self.scale,
            self.cy + (map[1] - self.map_size[1] * 0.5) / self.scale,
        ]
    }

    /// Map the visible canvas viewport into a clamped `[left, top, width, height]` indicator box
    /// inside the minimap, plus a boolean indicating whether the viewport centre drifted outside
    /// the minimap's mapped region.
    pub fn viewport_indicator(
        &self,
        viewport: &Viewport,
        canvas_size: [f32; 2],
    ) -> ([f32; 4], bool) {
        let zoom = sane_zoom(viewport.zoom);
        let cw = canvas_size[0].max(1.0);
        let ch = canvas_size[1].max(1.0);
        let world_left = -viewport.pan_x / zoom;
        let world_top = -viewport.pan_y / zoom;
        let world_right = (cw - viewport.pan_x) / zoom;
        let world_bottom = (ch - viewport.pan_y) / zoom;
        let [x0, y0] = self.world_to_map([world_left, world_top]);
        let [x1, y1] = self.world_to_map([world_right, world_bottom]);
        let [map_w, map_h] = self.map_size;
        const INSET: f32 = 1.0;
        const MIN_BOX: f32 = 8.0;
        let max_w = (map_w - 2.0 * INSET).max(MIN_BOX);
        let max_h = (map_h - 2.0 * INSET).max(MIN_BOX);
        let cx = (x0 + x1) * 0.5;
        let cy = (y0 + y1) * 0.5;
        let off_board = cx < 0.0 || cx > map_w || cy < 0.0 || cy > map_h;
        let w = (x1 - x0).abs().clamp(MIN_BOX, max_w);
        let h = (y1 - y0).abs().clamp(MIN_BOX, max_h);
        let left = (cx - w * 0.5).clamp(INSET, (map_w - INSET - w).max(INSET));
        let top = (cy - h * 0.5).clamp(INSET, (map_h - INSET - h).max(INSET));
        ([left, top, w, h], off_board)
    }
}

fn build_viewport_indicator_shape(
    mut shape: Shape,
    tf: MinimapTransform,
    viewport: &Viewport,
    canvas_size: [f32; 2],
    accent: Color,
) -> Shape {
    let ([left, top, w, h], off_board) = tf.viewport_indicator(viewport, canvas_size);
    let fill = accent.alpha(if off_board { 0.22 } else { 0.14 });
    let stroke = accent.alpha(if off_board { 1.0 } else { 0.85 });
    let b = 1.5_f32.min(w * 0.5).min(h * 0.5);
    shape = shape
        .view_box(tf.map_size[0], tf.map_size[1])
        .rect([left, top, w, h], fill)
        .rect([left, top, w, b], stroke)
        .rect([left, top + h - b, w, b], stroke)
        .rect([left, top + b, b, (h - 2.0 * b).max(0.0)], stroke)
        .rect([left + w - b, top + b, b, (h - 2.0 * b).max(0.0)], stroke);
    shape
}

/// Empty space kept around a fitted slide, in window points. Presentation now uses its own
/// proportional margin, so this is kept for replay and export callers.
#[allow(dead_code)]
pub const MARGIN: f32 = 48.0;

/// The viewport that shows `rect` in the middle of a window of `size` with a margin.
#[allow(dead_code)]
pub fn fit(rect: [f32; 4], size: [f32; 2]) -> Viewport {
    let w = (rect[2] - rect[0]).max(1.0);
    let h = (rect[3] - rect[1]).max(1.0);
    let zoom = ((size[0] - 2.0 * MARGIN).max(1.0) / w)
        .min((size[1] - 2.0 * MARGIN).max(1.0) / h)
        .clamp(0.05, 16.0);
    Viewport {
        pan_x: size[0] / 2.0 - (rect[0] + w / 2.0) * zoom,
        pan_y: size[1] / 2.0 - (rect[1] + h / 2.0) * zoom,
        zoom,
    }
}

/// The viewport that shows exactly `rect` in a window of `size`, with no extra margin.
pub fn viewport_for(rect: [f32; 4], size: [f32; 2]) -> Viewport {
    let w = (rect[2] - rect[0]).max(1.0);
    let h = (rect[3] - rect[1]).max(1.0);
    let zoom = (size[0] / w).min(size[1] / h);
    let (cx, cy) = centre(rect);
    Viewport {
        pan_x: size[0] / 2.0 - cx * zoom,
        pan_y: size[1] / 2.0 - cy * zoom,
        zoom,
    }
}

/// Cubic ease in and out of `t`, from 0 to 1.
pub fn ease(t: f32) -> f32 {
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

/// Linear interpolation between two viewports.
#[allow(dead_code)]
pub fn lerp(a: &Viewport, b: &Viewport, t: f32) -> Viewport {
    Viewport {
        pan_x: a.pan_x + (b.pan_x - a.pan_x) * t,
        pan_y: a.pan_y + (b.pan_y - a.pan_y) * t,
        zoom: a.zoom + (b.zoom - a.zoom) * t,
    }
}

/// The rectangle to show a scene in: `rect` grown by `margin` of its width and height on each side,
/// then widened or heightened to `aspect` (the output's width over height) around the same centre.
/// If the output would be magnified more than `max_zoom` times, the rectangle grows around its
/// centre until the magnification is `max_zoom`. Pass `f32::INFINITY` to lift the cap.
pub fn frame_rect(
    rect: [f32; 4],
    aspect: f32,
    margin: f32,
    max_zoom: f32,
    out_width: f32,
) -> [f32; 4] {
    let (cx, cy) = centre(rect);
    let (w0, h0) = size(rect);
    let mut w = w0 * (1.0 + 2.0 * margin);
    let mut h = h0 * (1.0 + 2.0 * margin);
    if aspect > 0.0 && aspect.is_finite() {
        if w / h < aspect {
            w = h * aspect;
        } else {
            h = w / aspect;
        }
    }
    if max_zoom > 0.0 && out_width / w > max_zoom {
        let scale = (out_width / max_zoom) / w;
        w *= scale;
        h *= scale;
    }
    [cx - w / 2.0, cy - h / 2.0, cx + w / 2.0, cy + h / 2.0]
}

/// The camera part way through a move from `from` to `to` at `t` in 0..=1. The centre eases
/// across and the size changes on a log scale. A move much wider than the frames it crosses zooms
/// out at its middle, so the viewer sees where it is going. `t` at 0 is `from` and at 1 is `to`.
pub fn glide(from: [f32; 4], to: [f32; 4], t: f32) -> [f32; 4] {
    if t <= 0.0 {
        return from;
    }
    if t >= 1.0 {
        return to;
    }
    let e = ease(t);
    let (x0, y0) = centre(from);
    let (x1, y1) = centre(to);
    let (w0, h0) = size(from);
    let (w1, h1) = size(to);
    let mut w = log_lerp(w0, w1, e);
    let mut h = log_lerp(h0, h1, e);
    let distance = (x1 - x0).hypot(y1 - y0);
    let max_width = w0.max(w1);
    if distance > 1.5 * max_width {
        let k = (distance / max_width / 1.5 - 0.5).min(2.0);
        let bump = 1.0 + k * (PI * t).sin();
        w *= bump;
        h *= bump;
    }
    let cx = x0 + (x1 - x0) * e;
    let cy = y0 + (y1 - y0) * e;
    [cx - w / 2.0, cy - h / 2.0, cx + w / 2.0, cy + h / 2.0]
}

fn centre(rect: [f32; 4]) -> (f32, f32) {
    ((rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0)
}

fn size(rect: [f32; 4]) -> (f32, f32) {
    ((rect[2] - rect[0]).max(1.0), (rect[3] - rect[1]).max(1.0))
}

fn log_lerp(a: f32, b: f32, t: f32) -> f32 {
    (a.ln() + (b.ln() - a.ln()) * t).exp()
}

/// How long the live zoom may rest before the cached tiles are rebuilt crisply at it. A wheel
/// burst or a pinch scales the cache only; once the fingers rest for this long, `app::poll`
/// re-rasterizes the tiles at the new zoom and the live scale returns to 1.
pub const ZOOM_SETTLE: Duration = Duration::from_millis(150);

/// How long a pan may rest in overview draft mode before the camera hands back to the crisp tile
/// layer. During a fast pan the overview layer carries the view at half resolution; once motion
/// stops for this long, crisp tiles fade straight back in.
pub const PAN_SETTLE: Duration = Duration::from_millis(150);

/// Overview tiles are rasterized at half the crisp tile zoom, covering 4x the world area per
/// tile so long pans traverse far fewer cache misses.
pub const OVERVIEW_RATIO: f32 = 0.5;

/// The most the live zoom may stretch a cached tile before it is rebuilt at once, without
/// waiting out [`ZOOM_SETTLE`]. A tile is rasterized at its tile zoom and shown scaled by the
/// live zoom, so at 1.8 it is displayed at 180% of its raster size and starts to read soft; the
/// same limit applies when zooming out. Zooming out also widens the visible tile ring, and a
/// larger ratio would let it grow to fifty tiles or more before the tile zoom snapped, so this is
/// deliberately tight: an ordinary wheel step or two still never rebuilds mid-gesture, and a long
/// zoom-out snaps to a new tile zoom before the cache is flooded.
pub const ZOOM_REBUILD_RATIO: f32 = 1.8;

/// How long a pressured zoom may rest before its crisp rebuild, instead of ZOOM_SETTLE.
/// Zooming a heavy drawing rebuilds every visible tile at the new zoom — on a 10k-element
/// drawing that one settle frame dwarfs the whole gesture — so when measured navigation work
/// is high the rest period stretches a little (still inside the ~150-250 ms crisp-settle
/// window): a wheel burst that resumes inside it never pays for the rebuild it skipped, and
/// the stretch is latched per gesture (see InteractiveCamera::record_nav_work), so it
/// cannot flap between the two values mid-gesture.
pub const ZOOM_SETTLE_PRESSURE: Duration = Duration::from_millis(220);

/// The most the live zoom may stretch a cached tile before it is rebuilt at once while
/// measured navigation pressure is high, instead of ZOOM_REBUILD_RATIO. Stretching the
/// cached tiles further is soft but free; snapping mid-gesture re-rasterizes every visible
/// tile and remounts every texture (the p95 zoom spike on dense drawings). The bound still
/// applies so a long pressured zoom cannot stretch a tile to absurdity — at the settle the
/// crisp rebuild lands anyway, and zooming out stays inside the live tile cap meanwhile.
pub const ZOOM_REBUILD_RATIO_PRESSURE: f32 = 3.2;

/// Measured per-event tile work (element-instances built by one pan/zoom sync) at which
/// navigation counts as pressured. Hysteresis: pressure turns on at this EMA level and off
/// only below half of it, so a borderline scene cannot oscillate the quality policy.
const NAV_WORK_ENTER: f32 = 1200.0;
/// EMA level below which measured pressure turns back off (half of NAV_WORK_ENTER).
const NAV_WORK_EXIT: f32 = 600.0;
/// Measured per-event sync time, in milliseconds, that also counts as pressure on its own
/// (few but expensive elements: images, charts). Same 2:1 hysteresis as the work counts.
const NAV_TIME_ENTER_MS: f32 = 32.0;
const NAV_TIME_EXIT_MS: f32 = 16.0;
/// How long measured pressure may idle before it is forgotten at the next live event, so a
/// heavy scene left alone does not pin the policy to the pressured branch forever.
const NAV_PRESSURE_IDLE: Duration = Duration::from_secs(3);
/// How long after leaving pan-draft mode a measured (non-legacy) reason may not re-enter
/// it for a small move. Re-entering rebuilds the overview set and leaving it rebuilds the
/// crisp set; a creep-pause-creep pan must not pay both on every pause.
const PAN_DRAFT_REENTRY_QUIET: Duration = Duration::from_millis(400);

/// What a pan step measured about the scene it is crossing, fed to pan_draft_reason.
/// Every field is a measurement from the tile sources or the camera, never a guess from the
/// zoom alone: zoom enters only through the two legacy triggers, kept so the established
/// zoomed-in behaviour (and its tests) is unchanged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanDraftEvidence {
    /// The zoom the crisp tiles are rasterized at.
    pub tile_zoom: f32,
    /// Elements in the tile snapshot.
    pub element_count: usize,
    /// Crisp tiles the window covers (the legacy canvas / tile_px estimate).
    pub crisp_visible_tiles: f32,
    /// Element-instances in the currently mounted crisp slices.
    pub mounted_elements: usize,
    /// Element-instances the last crisp sync built for entering tiles.
    pub last_entering_elements: usize,
    /// Measured navigation pressure is currently high.
    pub pressure_high: bool,
    /// Window points the pan moved since the previous pan step.
    pub pan_step_px: f32,
}

/// Why a pan should use overview draft tiles, if it should.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanDraftReason {
    /// The established static triggers: zoomed in on a big drawing, or a window covering
    /// very many crisp tiles. These are never cooldown-blocked.
    Legacy,
    /// Measured work: one entering tile column built hundreds of element-instances, or the
    /// mounted crisp set already holds thousands — the 33%-zoom case the static triggers
    /// miss, where each world tile is huge and dense even though the zoom is low.
    Measured,
    /// Measured pressure is high and the pan is actually moving this step.
    Pressure,
}

/// Decide whether a pan step belongs in overview draft mode from measured evidence. Light
/// scenes never draft: below 50 elements nothing here fires, exactly as before.
pub fn pan_draft_reason(ev: &PanDraftEvidence) -> Option<PanDraftReason> {
    if ev.element_count < 50 {
        return None;
    }
    if (ev.tile_zoom >= 2.0 && ev.element_count >= 500)
        || (ev.crisp_visible_tiles >= 32.0 && ev.element_count >= 50)
    {
        return Some(PanDraftReason::Legacy);
    }
    if ev.element_count >= 500 && (ev.last_entering_elements >= 500 || ev.mounted_elements >= 3000)
    {
        return Some(PanDraftReason::Measured);
    }
    if ev.pressure_high && ev.element_count >= 500 && ev.pan_step_px >= 24.0 {
        return Some(PanDraftReason::Pressure);
    }
    None
}

/// The spacing, in world points, of the tiled dot grid at `zoom`. The floor keeps the dots
/// apart when the drawing is zoomed far out.
pub fn grid_spacing(zoom: f32) -> f32 {
    (24.0 * zoom).max(10.0)
}

/// Where a tiled dot grid anchored to a camera panned by `pan_x, pan_y` starts: the pan wrapped
/// into one spacing tile and moved back a whole tile, so the first dot always sits just past the
/// window's top-left corner and the grid scrolls exactly with the world.
pub fn grid_offset_for(pan_x: f32, pan_y: f32, spacing: f32) -> [f32; 2] {
    [
        pan_x.rem_euclid(spacing) - spacing,
        pan_y.rem_euclid(spacing) - spacing,
    ]
}

/// A zoom the camera can use: finite and positive, or 1.0.
fn sane_zoom(zoom: f32) -> f32 {
    if zoom.is_finite() && zoom > 0.0 {
        zoom
    } else {
        1.0
    }
}

/// The camera the interactive editor drives, split between the zoom its cached tiles were built
/// for and the zoom shown on screen now.
///
/// A `view()` run lays out the whole drawing and rebuilds every command, so a pan drag or a
/// wheel zoom must not go through it. Instead the window binds Rune [`Live`] values that move
/// nodes it already has: [`Self::pan`] and [`Self::scale`] on the world camera container,
/// [`Self::grid_offset`] on the tiled dot grid, [`Self::pan_delta`] on screen-space overlays,
/// [`Self::drag_offset`] on the active drag, and [`Self::zoom_label`] on the zoom readout. A
/// gesture then costs `tx.live_only()`, a few atomic stores and at most one formatted string,
/// never a layout or a command rebuild.
///
/// Tiles are cached at [`Self::tile_zoom`] and the live zoom is shown by scaling the cache
/// (`scale = zoom / tile_zoom`), so a gesture stays smooth while the tiles age. When the zoom
/// rests for [`ZOOM_SETTLE`], or stretches past [`ZOOM_REBUILD_RATIO`], the caller re-rasterizes
/// the tiles at the new zoom and [`Self::scale`] returns to 1.
///
/// The camera container is offset by [`Self::pan`] and scaled about its origin, so a world point
/// `world` lands at `pan + world * tile_zoom * scale`. [`Self::drag_offset`] is published in
/// that same camera-local space: a world drag of `[dx, dy]` multiplied by `tile_zoom` moves the
/// dragged elements by exactly `[dx * zoom, dy * zoom]` on screen under the live scale.
/// [`Self::pan_delta`] is in window points, which is what overlays laid out in screen space at
/// the last committed view need in order to follow a pan without a new layout.
pub struct InteractiveCamera {
    /// Live `[pan_x, pan_y]` of the world camera container, in window points.
    pan: Live<[f32; 2]>,
    /// Live `zoom / tile_zoom`: how far the cached tiles are scaled.
    scale: Live<f32>,
    inv_scale: Live<f32>,
    /// Live offset of the tiled dot grid inside the window.
    grid_offset: Live<[f32; 2]>,
    /// Live offset of the active-drag overlay, in camera-local points.
    drag_offset: Live<[f32; 2]>,
    /// The same drag, in window points, for overlays laid out in window space: a selection's
    /// outlines and handles ride it during a rigid move.
    drag_screen: Live<[f32; 2]>,
    /// Live pan since the last committed view, for overlays laid out in window points.
    pan_delta: Live<[f32; 2]>,
    /// Live zoom readout, such as `"100%"`.
    zoom_label: LiveText,
    /// The zoom the cached tiles were rasterized at.
    tile_zoom: Cell<f32>,
    /// The latest viewport zoom.
    live_zoom: Cell<f32>,
    /// When the live zoom last moved away from the tile zoom; cleared once they meet.
    zoom_changed_at: Cell<Option<Instant>>,
    /// `[pan_x, pan_y]` at the last committed view.
    pan_origin: Cell<[f32; 2]>,
    /// The pan the last view was built at, so a view that runs between live frames (Rune's debug
    /// check) keeps the overlays where the previous view laid them out.
    last_view_pan: Cell<[f32; 2]>,
    /// The zoom [`Self::zoom_label`] was last formatted for, so a pan never formats a string.
    label_zoom: Cell<f32>,
    /// Live opacity of the crisp tile layer (`1.0` normally, `0.0` while in pan draft mode).
    crisp_opacity: Live<f32>,
    /// Live opacity of the overview tile layer (`0.0` normally, `1.0` while in pan draft mode).
    overview_opacity: Live<f32>,
    /// Live `zoom / overview_zoom` applied to the overview tile layer while panning in draft mode.
    overview_scale: Live<f32>,
    /// The zoom the overview tiles were rasterized at.
    overview_zoom: Cell<f32>,
    /// Whether the camera is currently showing overview tiles for a pan gesture.
    pan_draft: Cell<bool>,
    /// When the pan last moved while in draft mode; cleared once crisp tiles take back over.
    pan_moved_at: Cell<Option<Instant>>,
    /// How long a draft pan rests before it settles: [`PAN_SETTLE`], except where a test holds
    /// it open so wall-clock delays on a busy machine cannot settle a pan mid-gesture.
    pan_settle: Cell<Duration>,
    /// EMA of element-instances built per tile-building navigation event. The measured
    /// work signal behind the adaptive quality policy; see record_nav_work.
    nav_work_ema: Cell<f32>,
    /// EMA of the wall time those builds took, in milliseconds (few-but-expensive work).
    nav_time_ema_ms: Cell<f32>,
    /// When the last nav work sample was recorded; pressure idles out from here.
    nav_work_at: Cell<Option<Instant>>,
    /// Measured pressure is high (hysteresis in record_nav_work).
    nav_pressure_high: Cell<bool>,
    /// A zoom gesture that departed the tile zoom while pressure was high. Latched until
    /// the tiles align again, so the rebuild ratio and settle cannot flap mid-gesture.
    zoom_pressured: Cell<bool>,
    /// Pan at the previous live sync, for step/speed measurement.
    last_live_pan: Cell<[f32; 2]>,
    /// When the previous live sync ran; None right after a snap (no honest dt yet).
    last_live_at: Cell<Option<Instant>>,
    /// Window points moved by the most recent live sync step.
    last_pan_step: Cell<[f32; 2]>,
    /// EMA of pan speed in window points per second over honest (>=2 ms) intervals.
    pan_speed_ema: Cell<f32>,
    /// When pan-draft mode last ended and where the pan was then (re-entry cooldown).
    draft_exit_at: Cell<Option<Instant>>,
    draft_exit_pan: Cell<[f32; 2]>,
    /// Live window-space offset `[x, 0.0]` of the vertical snap guide line.
    snap_v_offset: Live<[f32; 2]>,
    /// Live opacity of the vertical snap guide line (`1.0` when active, `0.0` when hidden).
    snap_v_opacity: Live<f32>,
    /// Live window-space offset `[0.0, y]` of the horizontal snap guide line.
    snap_h_offset: Live<[f32; 2]>,
    /// Live opacity of the horizontal snap guide line (`1.0` when active, `0.0` when hidden).
    snap_h_opacity: Live<f32>,
    /// Live equal-spacing segments in window points, rebuilt in place per move frame.
    snap_spacing: LiveShape,
    /// Live viewport indicator rectangle drawn over the minimap's cached schematic without a view
    /// rebuild on pan/zoom.
    minimap_viewport: LiveShape,
    /// Current world-to-minimap mapping (`None` while the minimap is hidden or empty).
    minimap_transform: Cell<Option<MinimapTransform>>,
    /// Main canvas size used to compute the minimap's viewport indicator.
    minimap_canvas_size: Cell<[f32; 2]>,
    /// Accent colour for the minimap's viewport indicator.
    minimap_accent: Cell<Color>,
}

impl Default for InteractiveCamera {
    fn default() -> Self {
        Self::new()
    }
}

impl InteractiveCamera {
    /// A camera showing `(0, 0)` at 100%, with its tiles built at 1.0 and no gesture in flight.
    pub fn new() -> Self {
        let tile_zoom = 1.0;
        Self {
            pan: Live::new([0.0, 0.0]),
            scale: Live::new(1.0),
            inv_scale: Live::new(1.0),
            grid_offset: Live::new(grid_offset_for(0.0, 0.0, grid_spacing(tile_zoom))),
            drag_offset: Live::new([0.0, 0.0]),
            drag_screen: Live::new([0.0, 0.0]),
            pan_delta: Live::new([0.0, 0.0]),
            zoom_label: LiveText::new("100%"),
            tile_zoom: Cell::new(tile_zoom),
            live_zoom: Cell::new(tile_zoom),
            zoom_changed_at: Cell::new(None),
            pan_origin: Cell::new([0.0, 0.0]),
            last_view_pan: Cell::new([0.0, 0.0]),
            label_zoom: Cell::new(tile_zoom),
            crisp_opacity: Live::new(1.0),
            overview_opacity: Live::new(0.0),
            overview_scale: Live::new(1.0),
            overview_zoom: Cell::new(1.0),
            pan_draft: Cell::new(false),
            pan_moved_at: Cell::new(None),
            pan_settle: Cell::new(PAN_SETTLE),
            nav_work_ema: Cell::new(0.0),
            nav_time_ema_ms: Cell::new(0.0),
            nav_work_at: Cell::new(None),
            nav_pressure_high: Cell::new(false),
            zoom_pressured: Cell::new(false),
            last_live_pan: Cell::new([0.0, 0.0]),
            last_live_at: Cell::new(None),
            last_pan_step: Cell::new([0.0, 0.0]),
            pan_speed_ema: Cell::new(0.0),
            draft_exit_at: Cell::new(None),
            draft_exit_pan: Cell::new([0.0, 0.0]),
            snap_v_offset: Live::new([0.0, 0.0]),
            snap_v_opacity: Live::new(0.0),
            snap_h_offset: Live::new([0.0, 0.0]),
            snap_h_opacity: Live::new(0.0),
            snap_spacing: LiveShape::default(),
            minimap_viewport: LiveShape::default(),
            minimap_transform: Cell::new(None),
            minimap_canvas_size: Cell::new([1200.0, 800.0]),
            minimap_accent: Cell::new(Color::TRANSPARENT),
        }
    }

    /// The live pan of the world camera container, in window points.
    pub fn pan(&self) -> &Live<[f32; 2]> {
        &self.pan
    }

    /// The live `zoom / tile_zoom` applied to the world camera container.
    pub fn scale(&self) -> &Live<f32> {
        &self.scale
    }

    /// The live reciprocal of scale: tile_zoom / zoom. An overlay nested inside a scaled
    /// camera container counter-scales by this to keep a constant screen size while its
    /// anchor follows the camera (Live Share cursors and typing badges).
    pub fn inv_scale(&self) -> &Live<f32> {
        &self.inv_scale
    }

    fn set_scale(&self, scale: f32) {
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        self.scale.set(scale);
        self.inv_scale.set(1.0 / scale);
    }

    /// The live offset of the tiled dot grid inside the window.
    pub fn grid_offset(&self) -> &Live<[f32; 2]> {
        &self.grid_offset
    }

    /// The live offset of the active-drag overlay, in camera-local points.
    pub fn drag_offset(&self) -> &Live<[f32; 2]> {
        &self.drag_offset
    }

    /// The active drag's world delta in window points, for overlays laid out in window space.
    /// During a rigid move the selection outlines and handles ride it, so they stay on the
    /// moving shapes without a view commit.
    pub fn drag_screen_offset(&self) -> &Live<[f32; 2]> {
        &self.drag_screen
    }

    /// The live pan since the last committed view, for overlays laid out in window points.
    pub fn pan_delta(&self) -> &Live<[f32; 2]> {
        &self.pan_delta
    }

    /// The pan the overlays laid out in window points were built at. They are drawn at this pan
    /// plus [`Self::pan_delta`], so a view that runs between live frames can rebuild them in the
    /// same place and leave the live offset to move them.
    pub fn pan_origin(&self) -> [f32; 2] {
        self.pan_origin.get()
    }

    /// The live zoom readout, such as `"100%"`.
    pub fn zoom_label(&self) -> &LiveText {
        &self.zoom_label
    }

    /// The zoom the cached tiles were rasterized at.
    pub fn tile_zoom(&self) -> f32 {
        self.tile_zoom.get()
    }

    /// Live opacity of the crisp tile layer (`1.0` normally, `0.0` during pan draft mode).
    pub fn crisp_opacity(&self) -> &Live<f32> {
        &self.crisp_opacity
    }

    /// Live opacity of the overview tile layer (`0.0` normally, `1.0` during pan draft mode).
    pub fn overview_opacity(&self) -> &Live<f32> {
        &self.overview_opacity
    }

    /// Live `zoom / overview_zoom` applied to the overview tile layer during pan draft mode.
    pub fn overview_scale(&self) -> &Live<f32> {
        &self.overview_scale
    }

    /// The zoom the overview tiles were rasterized at.
    pub fn overview_zoom(&self) -> f32 {
        self.overview_zoom.get()
    }

    /// Whether the camera is currently showing overview tiles for a pan gesture.
    pub fn is_pan_draft(&self) -> bool {
        self.pan_draft.get()
    }

    /// Live window-space offset `[x, 0.0]` of the vertical snap guide line.
    pub fn snap_v_offset(&self) -> &Live<[f32; 2]> {
        &self.snap_v_offset
    }

    /// Live opacity of the vertical snap guide line.
    pub fn snap_v_opacity(&self) -> &Live<f32> {
        &self.snap_v_opacity
    }

    /// Live window-space offset `[0.0, y]` of the horizontal snap guide line.
    pub fn snap_h_offset(&self) -> &Live<[f32; 2]> {
        &self.snap_h_offset
    }

    /// Live opacity of the horizontal snap guide line.
    pub fn snap_h_opacity(&self) -> &Live<f32> {
        &self.snap_h_opacity
    }

    /// Live equal-spacing segments in window points.
    pub fn snap_spacing(&self) -> &LiveShape {
        &self.snap_spacing
    }

    /// Live viewport indicator shape painted over the minimap's cached schematic.
    pub fn minimap_viewport(&self) -> &LiveShape {
        &self.minimap_viewport
    }

    /// The world-to-minimap transform published by the most recent view (`None` when hidden).
    pub fn minimap_transform(&self) -> Option<MinimapTransform> {
        self.minimap_transform.get()
    }

    /// Publish the minimap's world-to-map transform, window canvas size and accent colour, and
    /// immediately synchronize the live viewport indicator to `viewport`.
    pub fn set_minimap_context(
        &self,
        transform: Option<MinimapTransform>,
        canvas_size: [f32; 2],
        accent: Color,
        viewport: &Viewport,
    ) {
        self.minimap_transform.set(transform);
        self.minimap_canvas_size.set(canvas_size);
        self.minimap_accent.set(accent);
        self.update_minimap_viewport(viewport);
    }

    /// Rebuild the minimap's live viewport indicator in-place (zero allocation after warmup).
    fn update_minimap_viewport(&self, viewport: &Viewport) {
        let Some(tf) = self.minimap_transform.get() else {
            return;
        };
        let canvas_size = self.minimap_canvas_size.get();
        let accent = self.minimap_accent.get();
        self.minimap_viewport.update(|shape| {
            build_viewport_indicator_shape(shape, tf, viewport, canvas_size, accent)
        });
    }

    /// Whether the live zoom has moved away from the zoom the tiles were built for, so a crisp
    /// rebuild is still owed.
    pub fn is_zoom_settling(&self) -> bool {
        (self.live_zoom.get() - self.tile_zoom.get()).abs() > 1e-5
    }

    /// Record one measured navigation-work sample: element-instances a tile sync built and
    /// how long it took. The gesture paths feed this after every pan/zoom tile sync, so the
    /// quality policy below follows the scene that is actually being crossed (a dense 33% view
    /// whose world tiles are huge) instead of the zoom or the element count alone. Samples
    /// rise fast and decay slowly, and pressure itself uses 2:1 hysteresis, so a scene near a
    /// threshold cannot oscillate the policy between branches.
    pub fn record_nav_work(&self, built_elements: usize, elapsed: Duration, now: Instant) {
        let built = built_elements as f32;
        let ms = elapsed.as_secs_f32() * 1000.0;
        let first = self.nav_work_at.get().is_none();
        // A sample that built something (or took real time) is news; an empty sync between
        // tile crossings is only weak evidence the scene got cheaper.
        let alpha = if first || built > 0.0 || ms >= 1.0 {
            0.45
        } else {
            0.08
        };
        let work = if first {
            built
        } else {
            self.nav_work_ema.get() + (built - self.nav_work_ema.get()) * alpha
        };
        let time = if first {
            ms
        } else {
            self.nav_time_ema_ms.get() + (ms - self.nav_time_ema_ms.get()) * alpha
        };
        self.nav_work_ema.set(work);
        self.nav_time_ema_ms.set(time);
        self.nav_work_at.set(Some(now));
        let high = self.nav_pressure_high.get();
        let next = if high {
            work >= NAV_WORK_EXIT || time >= NAV_TIME_EXIT_MS
        } else {
            work >= NAV_WORK_ENTER || time >= NAV_TIME_ENTER_MS
        };
        self.nav_pressure_high.set(next);
    }

    /// Forget measured pressure that has idled past NAV_PRESSURE_IDLE, so returning to a
    /// heavy scene does not start from a stale verdict. Called from sync_live, which has an
    /// honest clock; a no-op in between.
    fn refresh_nav_pressure(&self, now: Instant) {
        let Some(at) = self.nav_work_at.get() else {
            return;
        };
        if now.duration_since(at) >= NAV_PRESSURE_IDLE {
            self.nav_pressure_high.set(false);
            self.nav_work_ema.set(self.nav_work_ema.get() * 0.25);
            self.nav_time_ema_ms.set(self.nav_time_ema_ms.get() * 0.25);
        }
    }

    /// Whether measured navigation pressure is currently high.
    pub fn nav_pressure_high(&self) -> bool {
        self.nav_pressure_high.get()
    }

    /// Normalized measured pressure (1.0 at the enter threshold), for diagnostics/tests.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn nav_pressure(&self) -> f32 {
        (self.nav_work_ema.get() / NAV_WORK_ENTER)
            .max(self.nav_time_ema_ms.get() / NAV_TIME_ENTER_MS)
    }

    /// Pan speed in window points per second, EMA over honest intervals (0.0 before any).
    pub fn pan_speed(&self) -> f32 {
        self.pan_speed_ema.get()
    }

    /// Window-point pan delta of the most recent live sync step (direction of travel).
    pub fn last_pan_step(&self) -> [f32; 2] {
        self.last_pan_step.get()
    }

    /// How long a zoom must rest before its crisp settle: ZOOM_SETTLE normally,
    /// ZOOM_SETTLE_PRESSURE for a pressured (latched) gesture. Callers wake at this delay.
    pub fn zoom_settle_delay(&self) -> Duration {
        if self.zoom_pressured.get() || self.nav_pressure_high.get() {
            ZOOM_SETTLE_PRESSURE
        } else {
            ZOOM_SETTLE
        }
    }

    /// How long until the zoom settle in force comes due at `now`, or None when no settle
    /// is owed. Poll wakes at this remaining time, so a settle that began without a gesture
    /// handler's wake (a programmatic zoom seen by a committed view) and a pressured settle
    /// (220 ms, not the legacy 150 ms a wake armed from the constant would fire at, finding
    /// nothing due and stranding the crisp rebuild until the next event) both land on time.
    pub fn zoom_settle_remaining(&self, now: Instant) -> Option<Duration> {
        let changed_at = self.zoom_changed_at.get()?;
        if !self.is_zoom_settling() {
            return None;
        }
        Some(
            self.zoom_settle_delay()
                .saturating_sub(now.duration_since(changed_at)),
        )
    }

    /// The rebuild ratio in force: the wide pressured bound while a pressured zoom is
    /// latched (or pressure is high), the tight legacy bound otherwise.
    fn zoom_rebuild_ratio(&self) -> f32 {
        if self.zoom_pressured.get() || self.nav_pressure_high.get() {
            ZOOM_REBUILD_RATIO_PRESSURE
        } else {
            ZOOM_REBUILD_RATIO
        }
    }

    /// Whether a measured (non-legacy) draft reason is cooldown-blocked right now: within
    /// PAN_DRAFT_REENTRY_QUIET of the last draft exit, moved less than one tile screen-side
    /// since, and not flinging (a >=128 px step overrides). Legacy reasons never call this.
    pub fn pan_draft_cooldown_blocks(
        &self,
        viewport: &Viewport,
        now: Instant,
        tile_screen_px: f32,
        pan_step_px: f32,
    ) -> bool {
        let Some(at) = self.draft_exit_at.get() else {
            return false;
        };
        if now.duration_since(at) >= PAN_DRAFT_REENTRY_QUIET || pan_step_px >= 128.0 {
            return false;
        }
        let exit = self.draft_exit_pan.get();
        let dx = viewport.pan_x - exit[0];
        let dy = viewport.pan_y - exit[1];
        (dx * dx + dy * dy).sqrt() < tile_screen_px.max(1.0)
    }

    /// Track pan step and speed for one live sync. Intervals under 2 ms (burst events and
    /// test loops calling with a fresh clock) carry no honest speed and are skipped; the
    /// step distance itself is always exact and is what directional prefetch keys on.
    fn track_live_motion(&self, pan: [f32; 2], now: Instant) {
        let prev = self.last_live_pan.get();
        let step = [pan[0] - prev[0], pan[1] - prev[1]];
        self.last_pan_step.set(step);
        if let Some(at) = self.last_live_at.get() {
            let dt = now.duration_since(at);
            if dt >= Duration::from_millis(2) && dt <= Duration::from_secs(2) {
                let dist = (step[0] * step[0] + step[1] * step[1]).sqrt();
                let speed = (dist / dt.as_secs_f32()).min(20_000.0);
                let ema = self.pan_speed_ema.get();
                self.pan_speed_ema.set(ema + (speed - ema) * 0.35);
            } else if dt > Duration::from_secs(2) {
                self.pan_speed_ema.set(0.0);
            }
        }
        self.last_live_pan.set(pan);
        self.last_live_at.set(Some(now));
    }

    /// Switch to the lower-resolution overview tile layer while panning, returning the overview
    /// tile zoom. If already in pan draft mode, keeps the current overview zoom so repeated pan
    /// steps do not halve it again, and refreshes the scale and settle deadline.
    pub fn enter_pan_draft(&self, viewport: &Viewport, now: Instant) -> f32 {
        let oz = if self.pan_draft.get() {
            self.overview_zoom.get().clamp(1e-4, 64.0)
        } else {
            (self.tile_zoom.get() * OVERVIEW_RATIO).clamp(1e-4, 64.0)
        };
        self.overview_zoom.set(oz);
        self.overview_scale.set(sane_zoom(viewport.zoom) / oz);
        self.crisp_opacity.set(0.0);
        self.overview_opacity.set(1.0);
        self.pan_draft.set(true);
        self.pan_moved_at.set(Some(now));
        oz
    }

    /// Refresh the pan settle deadline and overview scale while pan draft mode is active.
    pub fn touch_pan_draft(&self, viewport: &Viewport, now: Instant) {
        if self.pan_draft.get() {
            self.pan_moved_at.set(Some(now));
            self.overview_scale
                .set(sane_zoom(viewport.zoom) / self.overview_zoom.get().max(1e-4));
        }
    }

    /// Leave pan draft mode and restore the crisp tile layer. Returns `true` if pan draft mode
    /// was active, or `false` if already in crisp mode.
    pub fn end_pan_draft(&self) -> bool {
        if !self.pan_draft.get() {
            return false;
        }
        self.pan_draft.set(false);
        // Stamp the exit for the measured-reason re-entry cooldown. The live pan is the
        // pan the draft was showing, whatever path ended it (release, settle, snap).
        self.draft_exit_at.set(Some(Instant::now()));
        self.draft_exit_pan.set(self.pan.get());
        self.pan_moved_at.set(None);
        self.crisp_opacity.set(1.0);
        self.overview_opacity.set(0.0);
        true
    }

    /// Hand back to the crisp tile layer once a draft pan has rested for [`PAN_SETTLE`]. Returns
    /// `true` when the transition happens so the caller can ensure crisp tiles are ready.
    /// Overrides how long a draft pan rests before it settles. Tests use it to keep a pan in
    /// draft mode regardless of how slowly the machine runs them.
    #[cfg(test)]
    pub fn set_pan_settle(&self, settle: Duration) {
        self.pan_settle.set(settle);
    }

    pub fn settle_pan_if_due(&self, now: Instant) -> bool {
        if !self.pan_draft.get() {
            return false;
        }
        let Some(moved_at) = self.pan_moved_at.get() else {
            return false;
        };
        if now.duration_since(moved_at) >= self.pan_settle.get() {
            self.end_pan_draft();
            true
        } else {
            false
        }
    }

    /// Publish `viewport` to the live bindings and say whether the tiles must be rebuilt.
    ///
    /// This is the whole per-event work of a pan drag, a wheel zoom or a pinch: atomic stores on
    /// [`Self::pan`], [`Self::pan_delta`], [`Self::scale`] and [`Self::grid_offset`], no
    /// allocation at all while the zoom is unchanged, and nothing else. `true` means the live zoom
    /// stretched past [`ZOOM_REBUILD_RATIO`]: [`Self::tile_zoom`] has already snapped to it and
    /// the caller should re-rasterize the tiles. `false` means the cached tiles still carry the
    /// view, scaled by [`Self::scale`].
    pub fn sync_live(&self, viewport: &Viewport, now: Instant) -> bool {
        let zoom = sane_zoom(viewport.zoom);
        let pan = [viewport.pan_x, viewport.pan_y];
        self.refresh_nav_pressure(now);
        self.track_live_motion(pan, now);
        let was_settling = self.is_zoom_settling();
        let origin = self.pan_origin.get();
        self.pan.set(pan);
        self.pan_delta.set([pan[0] - origin[0], pan[1] - origin[1]]);
        self.publish_label(zoom);
        let tile_zoom = self.tile_zoom.get();
        self.grid_offset
            .set(grid_offset_for(pan[0], pan[1], grid_spacing(tile_zoom)));
        self.update_minimap_viewport(viewport);
        if zoom != self.live_zoom.get() {
            self.live_zoom.set(zoom);
            self.zoom_changed_at.set(Some(now));
            // Latch pressure at the moment the zoom departs the tile zoom. From here the
            // wide rebuild ratio and the longer settle hold for the whole gesture, even
            // if individual frames between tile crossings sample cheap and the EMA decays.
            if !was_settling && self.nav_pressure_high.get() {
                self.zoom_pressured.set(true);
            }
        }
        let ratio = self.zoom_rebuild_ratio();
        if zoom > tile_zoom * ratio || zoom < tile_zoom / ratio {
            // Too far to keep stretching the cache: the tiles move to the new zoom at once.
            self.align_tiles(zoom, pan);
            return true;
        }
        self.set_scale(zoom / tile_zoom);
        if self.pan_draft.get() {
            self.overview_scale
                .set(zoom / self.overview_zoom.get().max(1e-4));
        }
        if (zoom - tile_zoom).abs() <= 1e-5 {
            // Back on the tile zoom: there is nothing left to settle.
            self.zoom_changed_at.set(None);
            self.zoom_pressured.set(false);
            self.set_scale(1.0);
        }
        false
    }

    /// Rebuild owed? Called from `app::poll`. Once the zoom has rested for [`ZOOM_SETTLE`], the
    /// tiles snap to it and this says `true` so the caller rasterizes them crisply; before that,
    /// or with no zoom in flight, it says `false` and the gesture keeps scaling the cache.
    pub fn settle_if_due(&self, viewport: &Viewport, now: Instant) -> bool {
        let Some(changed_at) = self.zoom_changed_at.get() else {
            return false;
        };
        if !self.is_zoom_settling() || now.duration_since(changed_at) < self.zoom_settle_delay() {
            return false;
        }
        let pan = [viewport.pan_x, viewport.pan_y];
        self.align_tiles(self.live_zoom.get(), pan);
        true
    }

    /// Make the tiles agree with `viewport` now, with no gesture in flight. Used when a document
    /// opens or the camera jumps (Fit, Reset Zoom, a programmatic move), so a stale cache never
    /// shows through.
    pub fn snap_tile_zoom(&self, viewport: &Viewport) {
        let zoom = sane_zoom(viewport.zoom);
        let pan = [viewport.pan_x, viewport.pan_y];
        self.pan.set(pan);
        self.pan_origin.set(pan);
        self.pan_delta.set([0.0, 0.0]);
        self.last_live_pan.set(pan);
        self.last_live_at.set(None);
        self.last_pan_step.set([0.0, 0.0]);
        self.publish_label(zoom);
        self.end_pan_draft();
        self.align_tiles(zoom, pan);
        self.update_minimap_viewport(viewport);
    }

    /// Take note of a committed `view()`. Overlays positioned in window points at this viewport
    /// (selection outlines, handles, the marquee) translate from here, so [`Self::pan_delta`]
    /// restarts at zero. A zoom in flight is left alone: its cached tiles stay authoritative
    /// until [`Self::settle_if_due`] (or the ratio snap) rebuilds them.
    pub fn on_view(&self, viewport: &Viewport) {
        let zoom = sane_zoom(viewport.zoom);
        let pan = [viewport.pan_x, viewport.pan_y];
        // Overlays are laid out at `pan_origin` and moved by `pan_delta`. A view that runs
        // between live frames (Rune's debug check) must rebuild them at the same origin, or the
        // check would see a layout difference the live offset already accounts for. Only a view
        // at the pan the last one was built at is a real commit, and can rebase.
        if pan == self.last_view_pan.get() {
            self.pan_origin.set(pan);
        }
        self.last_view_pan.set(pan);
        self.pan_delta.set([
            pan[0] - self.pan_origin.get()[0],
            pan[1] - self.pan_origin.get()[1],
        ]);
        self.pan.set(pan);
        // A committed view re-bases motion measurement at its pan, with no honest dt yet.
        self.last_live_pan.set(pan);
        self.last_live_at.set(None);
        self.publish_label(zoom);
        let tile_zoom = self.tile_zoom.get();
        self.grid_offset
            .set(grid_offset_for(pan[0], pan[1], grid_spacing(tile_zoom)));
        self.update_minimap_viewport(viewport);
        if zoom != self.live_zoom.get() {
            // A view that changed the zoom without a live gesture (a programmatic move that did
            // not call `snap_tile_zoom`) still owes a crisp rebuild once it rests.
            self.live_zoom.set(zoom);
            self.zoom_changed_at.set(Some(Instant::now()));
        }
        let ratio = self.zoom_rebuild_ratio();
        if zoom > tile_zoom * ratio || zoom < tile_zoom / ratio {
            self.align_tiles(zoom, pan);
        } else {
            self.set_scale(zoom / tile_zoom);
            if self.pan_draft.get() {
                self.overview_scale
                    .set(zoom / self.overview_zoom.get().max(1e-4));
            }
        }
    }

    /// Move the active-drag overlay by a world `[dx, dy]`. The overlay sits inside the camera
    /// container, which the live scale already multiplies, so the world delta is cached-tile
    /// scaled here: `dx * tile_zoom * scale` is exactly `dx * zoom` on screen.
    ///
    /// The same delta is published in window points for the selection overlay, whose outlines and
    /// handles are laid out at the last committed pan and must stay on the moving shapes.
    pub fn set_drag_offset(&self, world_dx: f32, world_dy: f32) {
        let tile_zoom = self.tile_zoom.get();
        self.drag_offset
            .set([world_dx * tile_zoom, world_dy * tile_zoom]);
        let zoom = self.live_zoom.get();
        self.drag_screen.set([world_dx * zoom, world_dy * zoom]);
    }

    /// Put the active-drag overlay back on the elements themselves and hide any snap guides.
    pub fn clear_drag_offset(&self) {
        self.drag_offset.set([0.0, 0.0]);
        self.drag_screen.set([0.0, 0.0]);
        self.clear_snap_guides();
    }

    /// Position and show or hide the live vertical and horizontal alignment snap guides in window
    /// points, without triggering a view rebuild.
    pub fn set_snap_guides(
        &self,
        vertical_screen_x: Option<f32>,
        horizontal_screen_y: Option<f32>,
    ) {
        match vertical_screen_x {
            Some(x) => {
                self.snap_v_offset.set([x, 0.0]);
                self.snap_v_opacity.set(1.0);
            }
            None => {
                self.snap_v_opacity.set(0.0);
            }
        }
        match horizontal_screen_y {
            Some(y) => {
                self.snap_h_offset.set([0.0, y]);
                self.snap_h_opacity.set(1.0);
            }
            None => {
                self.snap_h_opacity.set(0.0);
            }
        }
    }

    /// Hide both live alignment snap guides.
    pub fn clear_snap_guides(&self) {
        self.snap_v_opacity.set(0.0);
        self.snap_h_opacity.set(0.0);
        self.clear_snap_spacing();
    }

    /// Rebuilds the live equal-spacing segments from window-space point pairs, with a
    /// short tick at each end. Pink, to tell spacing feedback from the accent alignment
    /// guides. An empty slice draws nothing.
    pub fn set_snap_spacing(&self, segments: &[([f32; 2], [f32; 2])]) {
        let colour = rune::color::hex("#d6336c").unwrap_or(Color::WHITE);
        self.snap_spacing.update(|_| {
            let mut shape = Shape::new();
            for &(a, b) in segments {
                shape = shape.line(a, b, 1.5, LineCap::Round, colour);
                let tick = if (b[0] - a[0]).abs() >= (b[1] - a[1]).abs() {
                    [0.0, 5.0]
                } else {
                    [5.0, 0.0]
                };
                for p in [a, b] {
                    shape = shape.line(
                        [p[0] - tick[0], p[1] - tick[1]],
                        [p[0] + tick[0], p[1] + tick[1]],
                        1.5,
                        LineCap::Round,
                        colour,
                    );
                }
            }
            shape
        });
    }

    /// Hides the live equal-spacing segments.
    pub fn clear_snap_spacing(&self) {
        self.snap_spacing.update(|_| Shape::new());
    }

    /// Where `world` lands on screen through the live bindings alone. `pan + world *
    /// tile_zoom * scale` is exactly what the camera container and [`Self::pan`] do to a world
    /// point, so a test can compare it with the viewport's own `world * zoom + pan` and prove
    /// the live path never drifts from a full view.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn world_to_screen_via_camera(&self, world: [f32; 2]) -> [f32; 2] {
        let pan = self.pan.get();
        let tile_zoom = self.tile_zoom.get();
        let scale = self.scale.get();
        [
            pan[0] + (world[0] * tile_zoom) * scale,
            pan[1] + (world[1] * tile_zoom) * scale,
        ]
    }

    /// Publish the zoom percentage, formatting it only when the zoom moved. `LiveText::set`
    /// compares strings itself, so sub-percent changes format but never wake the readout unless
    /// the rounded text changes too.
    fn publish_label(&self, zoom: f32) {
        if self.label_zoom.get() == zoom {
            return;
        }
        self.label_zoom.set(zoom);
        self.zoom_label.set(format!("{:.0}%", zoom * 100.0));
    }

    /// Move the tile cache to `zoom` and hand the whole transform to the tiles: the live scale
    /// becomes exactly 1, the grid respaces, pan draft ends, and no settle is owed.
    fn align_tiles(&self, zoom: f32, pan: [f32; 2]) {
        self.end_pan_draft();
        self.tile_zoom.set(zoom);
        self.live_zoom.set(zoom);
        self.zoom_changed_at.set(None);
        self.zoom_pressured.set(false);
        self.set_scale(1.0);
        self.grid_offset
            .set(grid_offset_for(pan[0], pan[1], grid_spacing(zoom)));
    }
}

/// Breathing room around a slide, as a fraction of its width and height on each side. Presentation
/// mode and the one-page-per-scene PDF both frame a scene this way.
pub const PRESENT_MARGIN: f32 = 0.03;

/// `rect` grown by PRESENT_MARGIN of its size on every side: the frame a slide is shown in.
pub fn breathing(rect: [f32; 4]) -> [f32; 4] {
    let dx = (rect[2] - rect[0]).abs() * PRESENT_MARGIN;
    let dy = (rect[3] - rect[1]).abs() * PRESENT_MARGIN;
    [rect[0] - dx, rect[1] - dy, rect[2] + dx, rect[3] + dy]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3 * b.abs().max(1.0)
    }

    #[test]
    fn fit_centres_the_rectangle_and_keeps_the_margin() {
        let v = fit([100.0, 100.0, 500.0, 300.0], [1000.0, 600.0]);
        let centre = (300.0 * v.zoom + v.pan_x, 200.0 * v.zoom + v.pan_y);
        assert!(close(centre.0, 500.0) && close(centre.1, 300.0));
        assert!(400.0 * v.zoom <= 1000.0 - 2.0 * MARGIN + 0.5);
    }

    #[test]
    fn viewport_for_shows_exactly_the_rectangle_with_no_margin() {
        let rect = [100.0, 50.0, 300.0, 150.0];
        let v = viewport_for(rect, [800.0, 500.0]);
        // Width is the limiting side: the rectangle's left and right edges sit on the window's.
        assert!(close(v.zoom, 4.0));
        assert!(close(rect[0] * v.zoom + v.pan_x, 0.0));
        assert!(close(rect[2] * v.zoom + v.pan_x, 800.0));
        // Its centre is the window's centre.
        assert!(close(200.0 * v.zoom + v.pan_x, 400.0));
        assert!(close(100.0 * v.zoom + v.pan_y, 250.0));
    }

    #[test]
    fn frame_rect_matches_the_aspect_and_keeps_the_centre() {
        let rect = [0.0, 0.0, 400.0, 100.0];
        let f = frame_rect(rect, 1.6, 0.06, f32::INFINITY, 1.0);
        assert!(close((f[2] - f[0]) / (f[3] - f[1]), 1.6));
        assert!(close((f[0] + f[2]) / 2.0, 200.0));
        assert!(close((f[1] + f[3]) / 2.0, 50.0));
        // Grown by the margin: wide enough for 400 plus 6% on each side.
        assert!(f[2] - f[0] >= 400.0 * 1.12 - 1e-3);
    }

    #[test]
    fn frame_rect_grows_a_tiny_scene_so_its_zoom_is_capped() {
        let rect = [0.0, 0.0, 10.0, 10.0];
        let f = frame_rect(rect, 1.6, 0.06, 2.0, 1280.0);
        // The output is at most twice as large as the world: 1280 / width is 2.
        assert!(close(1280.0 / (f[2] - f[0]), 2.0));
        assert!(close((f[2] - f[0]) / (f[3] - f[1]), 1.6));
        let uncapped = frame_rect(rect, 1.6, 0.06, f32::INFINITY, 1280.0);
        assert!(uncapped[2] - uncapped[0] < f[2] - f[0]);
    }

    #[test]
    fn glide_returns_its_endpoints_exactly() {
        let from = [0.0, 0.0, 300.0, 200.0];
        let to = [900.0, 400.0, 1500.0, 900.0];
        assert_eq!(glide(from, to, 0.0), from);
        assert_eq!(glide(from, to, 1.0), to);
    }

    #[test]
    fn glide_moves_the_centre_eased_and_the_width_on_a_log_scale() {
        let from = [0.0, 0.0, 100.0, 100.0];
        let to = [200.0, 0.0, 400.0, 200.0];
        let mid = glide(from, to, 0.5);
        // Halfway through an eased move the centre is halfway between the two centres, (50 + 300) / 2.
        assert!(close((mid[0] + mid[2]) / 2.0, 175.0));
        // The width is the geometric mean of 100 and 200 (no far-move bump here).
        assert!(close(mid[2] - mid[0], (100.0f32 * 200.0).sqrt()));
    }

    #[test]
    fn glide_zooms_out_only_on_a_far_move() {
        let frame = [0.0, 0.0, 300.0, 200.0];
        let near = [330.0, 0.0, 630.0, 200.0];
        let far = [3000.0, 0.0, 3300.0, 200.0];
        let mid_width = |to: [f32; 4]| {
            let m = glide(frame, to, 0.5);
            m[2] - m[0]
        };
        // Near: the centre moves 330 units, under 1.5 frame widths, so no bump: the width stays 300.
        assert!(close(mid_width(near), 300.0));
        // Far: the bump zooms out, so the mid-move frame is wider than the frames it joins.
        assert!(mid_width(far) > 300.0 * 1.5);
        // The zoom out is capped at three times the frame width.
        assert!(mid_width(far) <= 300.0 * 3.0 + 1e-3);
    }

    fn camera_viewport(pan_x: f32, pan_y: f32, zoom: f32) -> Viewport {
        Viewport { pan_x, pan_y, zoom }
    }

    /// Tighter than close(): the live transform may differ from a viewport multiply only by
    /// float rounding, about one part in a hundred thousand.
    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() <= 1e-5 * b.abs().max(1.0)
    }

    #[test]
    fn the_live_camera_reproduces_the_viewport_at_a_committed_zoom() {
        let cam = InteractiveCamera::default();
        let cases = [
            (0.0, 0.0, 1.0),
            (137.5, -412.25, 1.0),
            (-0.5, 3.25, 0.4),
            (960.0, 540.0, 3.7),
            (12.0, -96.0, 2.5),
        ];
        let worlds = [[0.0, 0.0], [1.0, -1.0], [-320.5, 88.25], [4096.0, 2048.0]];
        for (pan_x, pan_y, zoom) in cases {
            let viewport = camera_viewport(pan_x, pan_y, zoom);
            cam.snap_tile_zoom(&viewport);
            assert!(near(cam.tile_zoom(), zoom) && near(cam.scale().get(), 1.0));
            for world in worlds {
                let got = cam.world_to_screen_via_camera(world);
                let want = [world[0] * zoom + pan_x, world[1] * zoom + pan_y];
                assert!(
                    near(got[0], want[0]) && near(got[1], want[1]),
                    "{world:?} at {viewport:?}: {got:?} != {want:?}"
                );
            }
        }
    }

    #[test]
    fn the_live_camera_reproduces_a_viewport_while_cached_tiles_are_scaled() {
        let cam = InteractiveCamera::new();
        let mut viewport = camera_viewport(40.0, -20.0, 1.0);
        cam.snap_tile_zoom(&viewport);
        for (pan_x, pan_y, zoom) in [(10.0, 30.0, 1.7), (-80.0, 65.5, 0.6), (300.0, -140.0, 1.75)] {
            viewport = camera_viewport(pan_x, pan_y, zoom);
            // All three stay inside the 1.8x limit, so the cached 1.0 tiles carry the view.
            assert!(!cam.sync_live(&viewport, Instant::now()));
            assert!(near(cam.tile_zoom(), 1.0) && near(cam.scale().get(), zoom));
            for world in [[0.0, 0.0], [250.0, -75.0], [-13.5, 42.75]] {
                let got = cam.world_to_screen_via_camera(world);
                let want = [world[0] * zoom + pan_x, world[1] * zoom + pan_y];
                assert!(
                    near(got[0], want[0]) && near(got[1], want[1]),
                    "{world:?} at {viewport:?}: {got:?} != {want:?}"
                );
            }
        }
    }

    #[test]
    fn zooming_about_the_cursor_keeps_its_world_point_on_every_step() {
        let cam = InteractiveCamera::new();
        let cursor = [640.0, 360.0];
        let mut viewport = camera_viewport(0.0, 0.0, 1.0);
        cam.snap_tile_zoom(&viewport);
        // The world point under the cursor when the gesture starts; a zoom about the cursor must
        // leave it on the same window point for every step.
        let world = [
            (cursor[0] - viewport.pan_x) / viewport.zoom,
            (cursor[1] - viewport.pan_y) / viewport.zoom,
        ];
        let mut rebuilds = 0;
        for factor in [1.1, 1.1, 1.1, 1.1, 1.1, 1.1, 1.1, 1.1, 1.1, 1.1, 0.5, 0.5] {
            let zoom = viewport.zoom * factor;
            viewport = camera_viewport(
                cursor[0] - world[0] * zoom,
                cursor[1] - world[1] * zoom,
                zoom,
            );
            if cam.sync_live(&viewport, Instant::now()) {
                rebuilds += 1;
                assert!(near(cam.tile_zoom(), zoom) && near(cam.scale().get(), 1.0));
            }
            let under = cam.world_to_screen_via_camera(world);
            assert!(
                near(under[0], cursor[0]) && near(under[1], cursor[1]),
                "step to {zoom}: {under:?} leaves the cursor at {cursor:?}"
            );
        }
        // The ten 10% steps pass 1.8x and rebuild; the two halves afterwards cross back under
        // 1/1.8 on the way down. Two rebuilds, and the cursor never drifts.
        assert_eq!(rebuilds, 2);
        assert!(near(cam.tile_zoom(), viewport.zoom));
    }

    #[test]
    fn a_wheel_burst_keeps_the_tiles_until_the_ratio_is_stretched() {
        let cam = InteractiveCamera::new();
        let mut viewport = camera_viewport(0.0, 0.0, 1.0);
        cam.snap_tile_zoom(&viewport);
        let now = Instant::now();
        // Seven 10% steps zoom in to 1.7, still inside 1.8x of the cached 1.0.
        for step in 1..=7 {
            viewport.zoom = 1.0 + step as f32 * 0.1;
            assert!(!cam.sync_live(&viewport, now), "step {step}");
            assert!(near(cam.tile_zoom(), 1.0) && near(cam.scale().get(), viewport.zoom));
        }
        // The next event passes 1.8x and snaps the tiles immediately, in that same event.
        viewport.zoom = 1.81;
        assert!(cam.sync_live(&viewport, now));
        assert!(near(cam.tile_zoom(), viewport.zoom) && near(cam.scale().get(), 1.0));
        assert!(!cam.is_zoom_settling());
        // Zooming back out far enough snaps on the way down too.
        let tile = cam.tile_zoom();
        viewport.zoom = tile / ZOOM_REBUILD_RATIO - 0.01;
        assert!(cam.sync_live(&viewport, now));
        assert!(near(cam.tile_zoom(), viewport.zoom) && near(cam.scale().get(), 1.0));
    }

    #[test]
    fn a_zoom_settles_into_crisp_tiles_after_the_quiet_period() {
        let cam = InteractiveCamera::new();
        let mut viewport = camera_viewport(10.0, 20.0, 1.0);
        cam.snap_tile_zoom(&viewport);
        let start = Instant::now();
        viewport.zoom = 1.5;
        assert!(!cam.sync_live(&viewport, start));
        assert!(cam.is_zoom_settling());
        // Nothing is due while the zoom is fresh.
        assert!(!cam.settle_if_due(&viewport, start + ZOOM_SETTLE / 2));
        assert!(!cam.settle_if_due(&viewport, start + ZOOM_SETTLE - Duration::from_millis(1)));
        assert!(cam.is_zoom_settling());
        // The quiet period passes: the tiles snap and the live scale hands back to them.
        assert!(cam.settle_if_due(&viewport, start + ZOOM_SETTLE));
        assert!(near(cam.tile_zoom(), 1.5) && near(cam.scale().get(), 1.0));
        assert!(!cam.is_zoom_settling());
        // One rebuild, not one per poll.
        assert!(!cam.settle_if_due(&viewport, start + ZOOM_SETTLE * 2));
    }

    #[test]
    fn pan_delta_tracks_the_pan_until_a_view_at_the_new_pan_rebases_it() {
        let cam = InteractiveCamera::new();
        let viewport = camera_viewport(100.0, 50.0, 1.0);
        cam.snap_tile_zoom(&viewport);
        cam.on_view(&viewport);
        assert_eq!(cam.pan_delta().get(), [0.0, 0.0]);
        let panned = camera_viewport(140.0, 35.5, 1.0);
        assert!(!cam.sync_live(&panned, Instant::now()));
        assert_eq!(cam.pan().get(), [140.0, 35.5]);
        let delta = cam.pan_delta().get();
        assert!(near(delta[0], 40.0) && near(delta[1], -14.5));
        // A view between live frames (Rune's debug check) keeps the overlays laid out where
        // they were; the live delta still puts them on the new pan.
        cam.on_view(&panned);
        let delta = cam.pan_delta().get();
        assert!(near(delta[0], 40.0) && near(delta[1], -14.5));
        assert_eq!(cam.pan_origin(), [100.0, 50.0]);
        // A second view at the same pan is a real commit, and rebases the delta.
        cam.on_view(&panned);
        assert_eq!(cam.pan_delta().get(), [0.0, 0.0]);
        assert_eq!(cam.pan_origin(), [140.0, 35.5]);
        let again = camera_viewport(135.0, 35.5, 1.0);
        cam.sync_live(&again, Instant::now());
        let delta = cam.pan_delta().get();
        assert!(near(delta[0], -5.0) && near(delta[1], 0.0));
    }

    #[test]
    fn the_zoom_label_reads_whole_percent() {
        let cam = InteractiveCamera::new();
        let mut viewport = camera_viewport(0.0, 0.0, 1.0);
        cam.snap_tile_zoom(&viewport);
        assert_eq!(&*cam.zoom_label().get(), "100%");
        viewport.zoom = 1.5;
        cam.sync_live(&viewport, Instant::now());
        assert_eq!(&*cam.zoom_label().get(), "150%");
        viewport.zoom = 0.5;
        cam.sync_live(&viewport, Instant::now());
        assert_eq!(&*cam.zoom_label().get(), "50%");
        // A sub-percent change formats the same text, so the readout does not move.
        viewport.zoom = 0.5004;
        cam.sync_live(&viewport, Instant::now());
        assert_eq!(&*cam.zoom_label().get(), "50%");
    }

    #[test]
    fn the_tiled_grid_wraps_one_spacing_behind_the_pan() {
        let spacing = grid_spacing(1.0);
        assert!(near(spacing, 24.0));
        // Zoomed far out the spacing has a floor, so the dots stay apart.
        assert!(near(grid_spacing(0.05), 10.0));
        for pan in [
            0.0, 1.0, 23.999, 24.0, 25.5, 1000.5, -0.001, -1.0, -24.0, -777.25,
        ] {
            let [x, y] = grid_offset_for(pan, -pan, spacing);
            assert!(
                x <= 0.0 && x >= -spacing && y <= 0.0 && y >= -spacing,
                "{pan}: [{x}, {y}] outside [-{spacing}, 0]"
            );
            assert!(near(x + spacing, pan.rem_euclid(spacing)));
            assert!(near(y + spacing, (-pan).rem_euclid(spacing)));
        }
        // The live grid follows the camera: it respaces for the tile zoom and moves with the pan.
        let cam = InteractiveCamera::new();
        let viewport = camera_viewport(30.0, -18.0, 2.0);
        cam.snap_tile_zoom(&viewport);
        let offset = cam.grid_offset().get();
        let want = grid_offset_for(30.0, -18.0, grid_spacing(2.0));
        assert!((offset[0] - want[0]).abs() < 1e-3 && (offset[1] - want[1]).abs() < 1e-3);
    }

    #[test]
    fn a_drag_offset_is_the_world_delta_at_the_tile_zoom() {
        let cam = InteractiveCamera::new();
        let viewport = camera_viewport(0.0, 0.0, 2.0);
        cam.snap_tile_zoom(&viewport);
        cam.set_drag_offset(3.0, -4.5);
        assert_eq!(cam.drag_offset().get(), [6.0, -9.0]);
        cam.clear_drag_offset();
        assert_eq!(cam.drag_offset().get(), [0.0, 0.0]);
        // During a zoom in flight the world delta still goes through the tile zoom, and the live
        // scale turns it into dx * zoom on screen.
        let mut zoomed = viewport.clone();
        zoomed.zoom = 3.0;
        assert!(!cam.sync_live(&zoomed, Instant::now()));
        cam.set_drag_offset(1.0, 1.0);
        assert_eq!(cam.drag_offset().get(), [2.0, 2.0]);
        assert!(near(cam.drag_offset().get()[0] * cam.scale().get(), 3.0));
    }

    #[test]
    fn a_view_commit_keeps_the_tiles_while_a_zoom_is_in_flight() {
        let cam = InteractiveCamera::new();
        let mut viewport = camera_viewport(0.0, 0.0, 1.0);
        cam.snap_tile_zoom(&viewport);
        viewport.zoom = 1.4;
        assert!(!cam.sync_live(&viewport, Instant::now()));
        cam.on_view(&viewport);
        assert!(near(cam.tile_zoom(), 1.0) && near(cam.scale().get(), 1.4));
        assert!(cam.is_zoom_settling());
        // The settle still lands once the zoom has rested.
        assert!(cam.settle_if_due(&viewport, Instant::now() + ZOOM_SETTLE));
        assert!(near(cam.tile_zoom(), 1.4) && near(cam.scale().get(), 1.0));
        assert!(!cam.is_zoom_settling());
    }

    #[test]
    fn snapping_the_camera_forgets_a_gesture_in_flight() {
        let cam = InteractiveCamera::new();
        let mut viewport = camera_viewport(0.0, 0.0, 1.0);
        cam.snap_tile_zoom(&viewport);
        viewport.zoom = 1.8;
        cam.sync_live(&viewport, Instant::now());
        assert!(cam.is_zoom_settling());
        viewport = camera_viewport(500.0, 250.0, 0.75);
        cam.snap_tile_zoom(&viewport);
        assert!(!cam.is_zoom_settling());
        assert!(near(cam.tile_zoom(), 0.75) && near(cam.scale().get(), 1.0));
        assert_eq!(cam.pan().get(), [500.0, 250.0]);
        assert_eq!(cam.pan_delta().get(), [0.0, 0.0]);
        assert_eq!(&*cam.zoom_label().get(), "75%");
        // Nothing is owed after a snap.
        assert!(!cam.settle_if_due(&viewport, Instant::now() + ZOOM_SETTLE));
    }

    #[test]
    fn an_invalid_zoom_falls_back_to_one() {
        let cam = InteractiveCamera::new();
        for bad in [f32::NAN, f32::INFINITY, 0.0, -2.0] {
            let viewport = camera_viewport(5.0, 6.0, bad);
            cam.snap_tile_zoom(&viewport);
            assert!(near(cam.tile_zoom(), 1.0) && near(cam.scale().get(), 1.0));
            assert_eq!(&*cam.zoom_label().get(), "100%");
        }
    }

    #[test]
    fn entering_pan_draft_swaps_opacities_and_matches_world_to_screen() {
        let cam = InteractiveCamera::new();
        let start = Instant::now();
        let viewport = camera_viewport(120.0, -45.5, 2.0);
        cam.snap_tile_zoom(&viewport);

        // Starts in crisp mode.
        assert!(!cam.is_pan_draft());
        assert!(near(cam.crisp_opacity().get(), 1.0));
        assert!(near(cam.overview_opacity().get(), 0.0));

        // Enter pan draft while zoomed slightly away from tile_zoom.
        let zoomed = camera_viewport(180.0, -90.25, 2.5);
        assert!(!cam.sync_live(&zoomed, start));
        let oz = cam.enter_pan_draft(&zoomed, start);
        assert!(cam.is_pan_draft());
        assert!(near(oz, 2.0 * OVERVIEW_RATIO));
        assert!(near(cam.overview_zoom(), oz));
        assert!(near(cam.crisp_opacity().get(), 0.0));
        assert!(near(cam.overview_opacity().get(), 1.0));
        assert!(near(cam.overview_scale().get(), zoomed.zoom / oz));

        // Exact world-to-screen match through the overview transform:
        // pan + world * overview_zoom * overview_scale == pan + world * zoom.
        let pan = cam.pan().get();
        let overview_scale = cam.overview_scale().get();
        for world in [
            [0.0, 0.0],
            [15.25, -42.5],
            [-812.0, 333.75],
            [2048.0, 1024.0],
        ] {
            let got = [
                pan[0] + world[0] * oz * overview_scale,
                pan[1] + world[1] * oz * overview_scale,
            ];
            let want = [
                zoomed.pan_x + world[0] * zoomed.zoom,
                zoomed.pan_y + world[1] * zoomed.zoom,
            ];
            assert!(
                near(got[0], want[0]) && near(got[1], want[1]),
                "{world:?}: overview {got:?} != viewport {want:?}"
            );
        }

        // Re-entering pan draft while already active keeps the current overview_zoom.
        let panned_zoomed = camera_viewport(240.0, -110.0, 2.8);
        assert!(!cam.sync_live(&panned_zoomed, start));
        let oz2 = cam.enter_pan_draft(&panned_zoomed, start);
        assert!(near(oz2, oz));
        assert!(near(cam.overview_zoom(), oz));
        assert!(near(cam.overview_scale().get(), panned_zoomed.zoom / oz));
    }

    #[test]
    fn ending_pan_draft_restores_crisp_layer_and_is_idempotent() {
        let cam = InteractiveCamera::new();
        let viewport = camera_viewport(30.0, 40.0, 1.5);
        cam.snap_tile_zoom(&viewport);

        // Ending when not in pan draft is a no-op returning false.
        assert!(!cam.end_pan_draft());
        assert!(near(cam.crisp_opacity().get(), 1.0));
        assert!(near(cam.overview_opacity().get(), 0.0));

        cam.enter_pan_draft(&viewport, Instant::now());
        assert!(cam.is_pan_draft());
        assert!(near(cam.crisp_opacity().get(), 0.0));
        assert!(near(cam.overview_opacity().get(), 1.0));

        assert!(cam.end_pan_draft());
        assert!(!cam.is_pan_draft());
        assert!(near(cam.crisp_opacity().get(), 1.0));
        assert!(near(cam.overview_opacity().get(), 0.0));

        // Second call is idempotent.
        assert!(!cam.end_pan_draft());
        assert!(!cam.is_pan_draft());
        assert!(near(cam.crisp_opacity().get(), 1.0));
        assert!(near(cam.overview_opacity().get(), 0.0));
    }

    #[test]
    fn pan_draft_settles_after_quiet_period_from_last_touch() {
        let cam = InteractiveCamera::new();
        let mut viewport = camera_viewport(0.0, 0.0, 1.0);
        cam.snap_tile_zoom(&viewport);
        let t0 = Instant::now();

        // Not due when not in pan draft.
        assert!(!cam.settle_pan_if_due(t0 + PAN_SETTLE * 2));

        let oz = cam.enter_pan_draft(&viewport, t0);
        assert!(near(oz, OVERVIEW_RATIO));

        // Not due before PAN_SETTLE elapses.
        assert!(!cam.settle_pan_if_due(t0 + PAN_SETTLE / 2));
        assert!(cam.is_pan_draft());

        // Touching pushes the deadline forward and refreshes overview_scale.
        let t1 = t0 + PAN_SETTLE - Duration::from_millis(20);
        viewport.pan_x = -200.0;
        viewport.zoom = 1.25;
        cam.touch_pan_draft(&viewport, t1);
        assert!(near(cam.overview_scale().get(), 1.25 / oz));

        // Original deadline is no longer enough.
        assert!(!cam.settle_pan_if_due(t0 + PAN_SETTLE));
        assert!(!cam.settle_pan_if_due(t1 + PAN_SETTLE - Duration::from_millis(1)));
        assert!(cam.is_pan_draft());

        // Once PAN_SETTLE passes after the last touch, crisp mode is restored.
        assert!(cam.settle_pan_if_due(t1 + PAN_SETTLE));
        assert!(!cam.is_pan_draft());
        assert!(near(cam.crisp_opacity().get(), 1.0));
        assert!(near(cam.overview_opacity().get(), 0.0));

        // One settle per draft gesture.
        assert!(!cam.settle_pan_if_due(t1 + PAN_SETTLE * 2));
    }

    #[test]
    fn snap_tile_zoom_and_tile_alignment_exit_pan_draft_cleanly() {
        let cam = InteractiveCamera::new();
        let t0 = Instant::now();
        let mut viewport = camera_viewport(10.0, 20.0, 1.0);
        cam.snap_tile_zoom(&viewport);

        let oz = cam.enter_pan_draft(&viewport, t0);
        assert!(cam.is_pan_draft());

        // sync_live within the rebuild ratio keeps overview_scale aligned with live zoom.
        viewport.zoom = 1.4;
        assert!(!cam.sync_live(&viewport, t0));
        assert!(cam.is_pan_draft());
        assert!(near(cam.overview_scale().get(), 1.4 / oz));

        // snap_tile_zoom exits pan draft and restores crisp opacities.
        let jumped = camera_viewport(300.0, -150.0, 0.8);
        cam.snap_tile_zoom(&jumped);
        assert!(!cam.is_pan_draft());
        assert!(near(cam.crisp_opacity().get(), 1.0));
        assert!(near(cam.overview_opacity().get(), 0.0));
        assert!(!cam.settle_pan_if_due(t0 + PAN_SETTLE * 2));

        // A zoom settle (via align_tiles) also exits pan draft so overview never gets stuck.
        let mut v2 = jumped.clone();
        v2.zoom = 1.1;
        assert!(!cam.sync_live(&v2, t0));
        cam.enter_pan_draft(&v2, t0);
        assert!(cam.is_pan_draft());
        assert!(cam.settle_if_due(&v2, t0 + ZOOM_SETTLE));
        assert!(!cam.is_pan_draft());
        assert!(near(cam.crisp_opacity().get(), 1.0));
        assert!(near(cam.overview_opacity().get(), 0.0));
    }

    #[test]
    fn live_snap_guides_toggle_offsets_and_opacities_cleanly() {
        let cam = InteractiveCamera::new();
        assert_eq!(cam.snap_v_offset().get(), [0.0, 0.0]);
        assert!(near(cam.snap_v_opacity().get(), 0.0));
        assert_eq!(cam.snap_h_offset().get(), [0.0, 0.0]);
        assert!(near(cam.snap_h_opacity().get(), 0.0));

        // Vertical only.
        cam.set_snap_guides(Some(245.5), None);
        assert_eq!(cam.snap_v_offset().get(), [245.5, 0.0]);
        assert!(near(cam.snap_v_opacity().get(), 1.0));
        assert!(near(cam.snap_h_opacity().get(), 0.0));

        // Both vertical and horizontal.
        cam.set_snap_guides(Some(300.0), Some(180.25));
        assert_eq!(cam.snap_v_offset().get(), [300.0, 0.0]);
        assert!(near(cam.snap_v_opacity().get(), 1.0));
        assert_eq!(cam.snap_h_offset().get(), [0.0, 180.25]);
        assert!(near(cam.snap_h_opacity().get(), 1.0));

        // Horizontal only hides vertical.
        cam.set_snap_guides(None, Some(96.0));
        assert!(near(cam.snap_v_opacity().get(), 0.0));
        assert_eq!(cam.snap_h_offset().get(), [0.0, 96.0]);
        assert!(near(cam.snap_h_opacity().get(), 1.0));

        // Explicit clear hides both.
        cam.clear_snap_guides();
        assert!(near(cam.snap_v_opacity().get(), 0.0));
        assert!(near(cam.snap_h_opacity().get(), 0.0));

        // Clearing drag offset also hides active snap guides.
        cam.set_drag_offset(10.0, 20.0);
        cam.set_snap_guides(Some(50.0), Some(75.0));
        assert!(near(cam.snap_v_opacity().get(), 1.0));
        assert!(near(cam.snap_h_opacity().get(), 1.0));
        cam.clear_drag_offset();
        assert_eq!(cam.drag_offset().get(), [0.0, 0.0]);
        assert!(near(cam.snap_v_opacity().get(), 0.0));
        assert!(near(cam.snap_h_opacity().get(), 0.0));
    }

    #[test]
    fn measured_evidence_drafts_the_dense_low_zoom_pan_the_static_triggers_miss() {
        // 10k scene at 33%: the static triggers see neither zoom >= 2 nor 32 tiles, but
        // one entering column built 1350 element-instances and the mounted set holds 6000.
        let dense_low = PanDraftEvidence {
            tile_zoom: 0.33,
            element_count: 10_000,
            crisp_visible_tiles: 8.0,
            mounted_elements: 6_000,
            last_entering_elements: 1_350,
            pressure_high: false,
            pan_step_px: 120.0,
        };
        assert_eq!(
            pan_draft_reason(&dense_low),
            Some(PanDraftReason::Measured),
            "dense 33% pan drafts on measured work"
        );
        // The established triggers are unchanged.
        let zoomed_in = PanDraftEvidence {
            tile_zoom: 2.0,
            element_count: 1_000,
            ..dense_low
        };
        assert_eq!(pan_draft_reason(&zoomed_in), Some(PanDraftReason::Legacy));
        let wide = PanDraftEvidence {
            crisp_visible_tiles: 32.0,
            element_count: 50,
            ..dense_low
        };
        assert_eq!(pan_draft_reason(&wide), Some(PanDraftReason::Legacy));
        // A light scene at 100% (the thousand-element pan) never drafts on measurements.
        let light = PanDraftEvidence {
            tile_zoom: 1.0,
            element_count: 1_000,
            crisp_visible_tiles: 6.0,
            mounted_elements: 300,
            last_entering_elements: 150,
            pressure_high: false,
            pan_step_px: 140.0,
        };
        assert_eq!(pan_draft_reason(&light), None);
        // Pressure alone needs motion: a pressured but stationary view stays crisp.
        let pressured_still = PanDraftEvidence {
            pan_step_px: 0.0,
            pressure_high: true,
            ..light
        };
        assert_eq!(pan_draft_reason(&pressured_still), None);
        let pressured_moving = PanDraftEvidence {
            pressure_high: true,
            ..light
        };
        assert_eq!(
            pan_draft_reason(&pressured_moving),
            Some(PanDraftReason::Pressure)
        );
        // Tiny scenes never draft whatever was measured.
        let tiny = PanDraftEvidence {
            element_count: 49,
            mounted_elements: 9_999,
            last_entering_elements: 9_999,
            pressure_high: true,
            ..light
        };
        assert_eq!(pan_draft_reason(&tiny), None);
    }

    #[test]
    fn pressured_zoom_latches_past_the_legacy_ratio_and_settles_later() {
        let cam = InteractiveCamera::new();
        let mut viewport = camera_viewport(0.0, 0.0, 1.0);
        cam.snap_tile_zoom(&viewport);
        let t0 = Instant::now();
        // One heavy measured sample (3000 built) turns pressure on at once.
        cam.record_nav_work(3_000, Duration::from_millis(4), t0);
        assert!(cam.nav_pressure_high());
        assert!(cam.nav_pressure() >= 1.0);
        // Zooming to 2.5x would snap at the legacy 1.8 ratio; pressured, the cached tiles
        // scale instead and nothing remounts mid-gesture.
        viewport.zoom = 2.5;
        assert!(!cam.sync_live(&viewport, t0 + Duration::from_millis(16)));
        assert!(near(cam.tile_zoom(), 1.0) && near(cam.scale().get(), 2.5));
        assert!(cam.is_zoom_settling());
        // The crisp settle waits the pressured delay, not the legacy one.
        assert_eq!(cam.zoom_settle_delay(), ZOOM_SETTLE_PRESSURE);
        assert!(!cam.settle_if_due(&viewport, t0 + Duration::from_millis(16) + ZOOM_SETTLE));
        assert!(cam.settle_if_due(
            &viewport,
            t0 + Duration::from_millis(16) + ZOOM_SETTLE_PRESSURE,
        ));
        assert!(near(cam.tile_zoom(), 2.5) && near(cam.scale().get(), 1.0));
        assert!(!cam.is_zoom_settling());
    }

    #[test]
    fn light_zoom_keeps_the_legacy_ratio_and_settle() {
        let cam = InteractiveCamera::new();
        let mut viewport = camera_viewport(0.0, 0.0, 1.0);
        cam.snap_tile_zoom(&viewport);
        let t0 = Instant::now();
        cam.record_nav_work(40, Duration::from_millis(1), t0);
        assert!(!cam.nav_pressure_high());
        assert_eq!(cam.zoom_settle_delay(), ZOOM_SETTLE);
        viewport.zoom = 1.81;
        assert!(
            cam.sync_live(&viewport, t0 + Duration::from_millis(16)),
            "light scenes still snap at the legacy ratio"
        );
        assert!(near(cam.tile_zoom(), 1.81));
    }

    #[test]
    fn pressure_hysteresis_holds_then_releases_and_idles_out() {
        let cam = InteractiveCamera::new();
        let t0 = Instant::now();
        cam.record_nav_work(3_000, Duration::ZERO, t0);
        assert!(cam.nav_pressure_high());
        // Empty syncs between crossings decay the EMA slowly (alpha 0.08): still high.
        for i in 1..=3 {
            cam.record_nav_work(0, Duration::ZERO, t0 + Duration::from_millis(i * 16));
        }
        assert!(
            cam.nav_pressure_high(),
            "3000 * 0.92^3 stays far above the exit level"
        );
        // Sustained cheap work releases pressure at the exit level, not the enter level.
        for i in 4..40 {
            cam.record_nav_work(0, Duration::ZERO, t0 + Duration::from_millis(i * 16));
        }
        assert!(!cam.nav_pressure_high());
        // Pressure also idles out: a heavy sample, then a live sync 10 s later at the
        // same zoom, comes back not-pressured.
        let cam2 = InteractiveCamera::new();
        let viewport = camera_viewport(0.0, 0.0, 1.0);
        cam2.snap_tile_zoom(&viewport);
        cam2.record_nav_work(3_000, Duration::ZERO, t0);
        assert!(cam2.nav_pressure_high());
        assert!(!cam2.sync_live(&viewport, t0 + Duration::from_secs(10)));
        assert!(!cam2.nav_pressure_high());
    }

    #[test]
    fn live_motion_tracks_step_always_and_speed_only_over_honest_intervals() {
        let cam = InteractiveCamera::new();
        let t0 = Instant::now();
        cam.snap_tile_zoom(&camera_viewport(0.0, 0.0, 1.0));
        // First step after a snap: distance exact, no honest dt yet so speed stays 0.
        assert!(!cam.sync_live(&camera_viewport(100.0, 0.0, 1.0), t0));
        assert_eq!(cam.last_pan_step(), [100.0, 0.0]);
        assert_eq!(cam.pan_speed(), 0.0);
        // 100 px in 20 ms is 5000 px/s; the EMA takes 35% of it.
        assert!(!cam.sync_live(
            &camera_viewport(200.0, 0.0, 1.0),
            t0 + Duration::from_millis(20),
        ));
        assert!(cam.pan_speed() > 1_000.0, "speed {}", cam.pan_speed());
        let speed = cam.pan_speed();
        // A burst inside 2 ms still reports its step but must not poison the speed.
        assert!(!cam.sync_live(
            &camera_viewport(320.0, 0.0, 1.0),
            t0 + Duration::from_millis(20) + Duration::from_micros(500),
        ));
        assert_eq!(cam.last_pan_step(), [120.0, 0.0]);
        assert_eq!(cam.pan_speed(), speed);
    }

    #[test]
    fn draft_reentry_cooldown_blocks_small_measured_reentry_only() {
        let cam = InteractiveCamera::new();
        let viewport = camera_viewport(100.0, 50.0, 1.0);
        cam.snap_tile_zoom(&viewport);
        cam.enter_pan_draft(&viewport, Instant::now());
        assert!(cam.end_pan_draft());
        let now = Instant::now();
        // Same pan, small step: blocked.
        assert!(cam.pan_draft_cooldown_blocks(&viewport, now, 508.0, 10.0));
        // Moved a full tile since the exit: allowed.
        let moved = camera_viewport(700.0, 50.0, 1.0);
        assert!(!cam.pan_draft_cooldown_blocks(&moved, now, 508.0, 10.0));
        // A fling step overrides the quiet window at the same pan.
        assert!(!cam.pan_draft_cooldown_blocks(&viewport, now, 508.0, 200.0));
        // And the window expires.
        assert!(!cam.pan_draft_cooldown_blocks(
            &viewport,
            now + PAN_DRAFT_REENTRY_QUIET + Duration::from_millis(1),
            508.0,
            10.0,
        ));
    }
    #[test]
    fn zoom_settle_remaining_counts_down_the_delay_in_force() {
        let cam = InteractiveCamera::new();
        let mut viewport = camera_viewport(0.0, 0.0, 1.0);
        cam.snap_tile_zoom(&viewport);
        let t0 = Instant::now();
        cam.record_nav_work(3_000, Duration::from_millis(4), t0);
        viewport.zoom = 2.0;
        let changed = t0 + Duration::from_millis(16);
        assert!(!cam.sync_live(&viewport, changed));
        assert!(cam.is_zoom_settling());
        // Pressured: the remaining time counts down from the pressured delay, not ZOOM_SETTLE.
        assert_eq!(
            cam.zoom_settle_remaining(changed + Duration::from_millis(100)),
            Some(ZOOM_SETTLE_PRESSURE - Duration::from_millis(100))
        );
        assert_eq!(
            cam.zoom_settle_remaining(changed + ZOOM_SETTLE_PRESSURE),
            Some(Duration::ZERO)
        );
        assert!(cam.settle_if_due(&viewport, changed + ZOOM_SETTLE_PRESSURE));
        assert_eq!(
            cam.zoom_settle_remaining(changed + ZOOM_SETTLE_PRESSURE),
            None
        );
    }
}
