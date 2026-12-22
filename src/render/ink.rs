//! Hand-drawn ink for freehand strokes, their fills, and sketchy basic shapes.
//!
//! One `ink::InkStroke` per document stroke becomes one filled polygon (its painted area). Rune's
//! own fill expects a simple polygon, so a there-and-back ink outline (closed strokes trace their
//! ring in one direction then back along the other side) is decomposed the same way any other
//! self-intersecting region is, in `super::fill`, before it is drawn: still one `Shape` per stroke.
use super::shapes::{compound_area, direct};
use super::{Local, Theme};
use crate::geometry::{self, Point};
use crate::ink::{self, BrushLook, HandProfile, StrokeInput};
use crate::scene::{Brush, Element, FillStyle, Hand};
use rune::{Area, Color, El, FillRule, LineCap, Path, Shape};
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

/// Most ink drawings kept at once.
///
/// One entry is one freehand stroke or one hand-drawn shape: its already painted, already
/// triangulated parts in the element's own wrapper. The same entry serves every tile the element
/// crosses, every later frame and, for a drawing that does not depend on the zoom, every zoom in
/// its LOD tier. Sized for 1,800+ item boards across both full and coarse LOD tiers. The entry
/// count alone does not bound memory (one giant stroke can triangulate to megabytes), so the
/// estimated byte total below bounds it too; `InkCache::evict_down` keeps both under their
/// limits by evicting least-recently-used entries in batches rather than clearing everything.
const INK_SHAPE_LIMIT: usize = 8192;

/// Most estimated ink-geometry bytes kept at once across all `INK_SHAPES` entries. Sized above
/// what the entry limit holds for an ordinary stroke (a few KiB of triangles), so the count
/// limit binds first on normal boards and the byte limit only reins in pathological ones.
const INK_SHAPE_BYTES_LIMIT: usize = 48 * 1024 * 1024;

/// Elements a pre-warm plan examines before it first honours an expired budget, so even a zero
/// budget makes progress on every tick instead of spinning.
const PREWARM_SCAN_MIN: usize = 32;
/// Interval, in elements examined, between budget checks while a pre-warm plan scans.
const PREWARM_SCAN_CHECK: usize = 16;

/// Zoom at or below which marker and hatch fills collapse to a lightweight solid wash.
pub(super) const FILL_LOD_ZOOM: f32 = 0.45;
/// Projected element extent (screen points) below which marker and hatch fills collapse to a wash.
pub(super) const FILL_LOD_MIN_PX: f32 = 18.0;
/// World-unit outline simplification tolerance for coarse zoomed-out freehand ink (`lod == 1`).
const COARSE_LOD_TOL: f32 = 0.65;
/// Minimum arc length (world units) before an opaque open stroke is split into spatial chunks.
const CHUNK_THRESHOLD: f32 = 300.0;
/// Target chunk arc length (world units) for long opaque open strokes.
const CHUNK_LEN: f32 = 220.0;

/// Discrete detail tier for freehand ink: `0` is full detail (`zoom > 0.5`), `1` is coarse
/// zoomed-out detail (`zoom <= 0.5`). Keeping only two discrete tiers preserves zoom-free sharing
/// across all interactive zooms in `(0.5, ∞)` and across all overview zooms in `(0, 0.5]`.
pub(super) fn ink_lod(zoom: f32) -> u8 {
    if zoom.is_finite() && zoom <= 0.5 {
        1
    } else {
        0
    }
}

/// One pre-triangulated fill area with its cached local AABB and colour.
#[derive(Clone)]
struct AreaPiece {
    area: Area,
    bounds: [f32; 4],
    color: Color,
}

impl AreaPiece {
    fn from_area(area: Area, color: Color) -> Option<Self> {
        let bounds = area.bounds()?;
        (!area.is_empty()).then_some(Self {
            area,
            bounds,
            color,
        })
    }

    fn from_polygon(points: Vec<Point>, color: Color) -> Option<Self> {
        if points.len() < 3 {
            return None;
        }
        let area = Area::new(&Path::new().polygon(points), FillRule::NonZero);
        Self::from_area(area, color)
    }
}

/// One seam-repair line between decomposed polygons of an opaque stroke.
#[derive(Clone, Copy)]
struct SeamPiece {
    a: Point,
    b: Point,
    color: Color,
}

/// One ready-made triangle soup for a translucent stroke: every three points form one triangle
/// for `rune::Shape::triangles`, which cuts shared edges hard and antialiases only the outer
/// boundary. Neighbouring triangles share whole edges exactly, so no horizontal join is ever
/// antialiased and no hairline shows through the translucency.
#[derive(Clone)]
struct TrisPiece {
    points: Vec<Point>,
    bounds: [f32; 4],
    color: Color,
}

impl TrisPiece {
    fn from_tris(points: Vec<Point>, color: Color) -> Option<Self> {
        if points.len() < 3 || !points.len().is_multiple_of(3) {
            return None;
        }
        let mut bounds = [
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        ];
        for p in &points {
            if !p[0].is_finite() || !p[1].is_finite() {
                return None;
            }
            bounds[0] = bounds[0].min(p[0]);
            bounds[1] = bounds[1].min(p[1]);
            bounds[2] = bounds[2].max(p[0]);
            bounds[3] = bounds[3].max(p[1]);
        }
        if !(bounds[2] > bounds[0] && bounds[3] > bounds[1]) {
            return None;
        }
        Some(Self {
            points,
            bounds,
            color,
        })
    }
}

/// One cached drawing piece of an ink element, ready to emit (optionally AABB-culled to a tile).
#[derive(Clone)]
enum InkPart {
    /// Direct canvas with no `.layer_opacity` isolation; opaque `Area`s carry hard interior
    /// edges, and translucent strokes ride as seamless triangle soups (see [`TrisPiece`]).
    Direct {
        areas: Vec<AreaPiece>,
        tris: Vec<TrisPiece>,
        seams: Vec<SeamPiece>,
    },
    /// Fallback element (e.g. a plain box or region).
    Node(El),
}

fn hits_clip(bounds: [f32; 4], clip: [f32; 4]) -> bool {
    bounds[2] >= clip[0] && bounds[0] <= clip[2] && bounds[3] >= clip[1] && bounds[1] <= clip[3]
}

fn seam_hits_clip(a: Point, b: Point, clip: [f32; 4]) -> bool {
    let pad = 1.6;
    a[0].max(b[0]) + pad >= clip[0]
        && a[0].min(b[0]) - pad <= clip[2]
        && a[1].max(b[1]) + pad >= clip[1]
        && a[1].min(b[1]) - pad <= clip[3]
}

/// The painted ink of one cached drawing, with the element's own `fade` applied at paint time. The
/// cached pieces never hold it, so one translucent drawing serves every opacity it is shown at.
fn materialize(local: &Local, parts: &[InkPart]) -> Vec<El> {
    let clip = local.tile_clip;
    let mut out = Vec::with_capacity(parts.len());
    for part in parts {
        match part {
            InkPart::Direct { areas, tris, seams } => {
                let mut shape = Shape::new();
                for piece in areas {
                    if clip.is_none_or(|c| hits_clip(piece.bounds, c)) {
                        let colour = fade_colour(piece.color, local.fade);
                        note_paint(colour);
                        shape = shape.fill_area(&piece.area, colour);
                    }
                }
                for soup in tris {
                    if clip.is_none_or(|c| hits_clip(soup.bounds, c)) {
                        let colour = fade_colour(soup.color, local.fade);
                        note_paint(colour);
                        shape = shape.triangles(soup.points.clone(), std::slice::from_ref(&colour));
                    }
                }
                for seam in seams {
                    if clip.is_none_or(|c| seam_hits_clip(seam.a, seam.b, c)) {
                        let colour = fade_colour(seam.color, local.fade);
                        note_paint(colour);
                        shape = shape.line(seam.a, seam.b, 1.6, LineCap::Butt, colour);
                    }
                }
                out.extend(direct(local, shape));
            }
            InkPart::Node(node) => out.push(node.clone()),
        }
    }
    out
}

/// `colour` with its alpha scaled by the ink's `fade`, the opacity a baked stroke paints itself
/// (see [`opacity_split`]). A fade of one leaves the colour as it is.
fn fade_colour(colour: Color, fade: f32) -> Color {
    if is_faded(fade) {
        colour.alpha(colour.a * fade)
    } else {
        colour
    }
}

/// Whether an ink drawing at this `fade` is translucent, so it is built as triangle soup. The
/// exact fade is not part of the cache key: only this bool is.
fn is_faded(fade: f32) -> bool {
    fade < 0.999
}

#[cfg(test)]
thread_local! {
    /// The alpha of every ink colour `materialize` painted on this thread, since the last take.
    static PAINTED_ALPHAS: std::cell::RefCell<Vec<f32>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The alphas the ink painted since the last call, in paint order. Tests only: they read what a
/// draw actually paints, after the element's fade has been applied.
#[cfg(test)]
pub(crate) fn take_painted_alphas() -> Vec<f32> {
    PAINTED_ALPHAS.with_borrow_mut(std::mem::take)
}

/// Records one painted colour for [`take_painted_alphas`]. Does nothing outside tests.
#[inline]
fn note_paint(colour: Color) {
    #[cfg(test)]
    PAINTED_ALPHAS.with_borrow_mut(|alphas| alphas.push(colour.a));
    #[cfg(not(test))]
    let _ = colour;
}

/// One cached ink drawing and the bookkeeping its eviction needs.
struct InkCacheEntry {
    parts: Rc<Vec<InkPart>>,
    /// Estimated bytes this entry owns, taken at insert time.
    bytes: usize,
    /// The cache clock tick of its last use: larger is more recent.
    last_used: u64,
}

/// Ink drawings by input key, as pre-triangulated parts, bounded by entry count and estimated
/// bytes. Recency is a per-entry tick from one monotonic clock, so a hit is O(1) and eviction
/// is an exact least-recently-used prefix: when a bound is crossed the batch below sorts the
/// ticks once and drops the oldest entries down to 7/8 of both bounds, leaving the rest (and
/// the just-built entry, which the caller is about to draw) resident instead of clearing all.
#[derive(Default)]
struct InkCache {
    entries: HashMap<u64, InkCacheEntry>,
    bytes: usize,
    clock: u64,
}

impl InkCache {
    /// Whether `key` is resident, without refreshing its recency. Pre-warm planning peeks at
    /// thousands of keys; touching them would pin entries nobody drew.
    fn peek(&self, key: u64) -> bool {
        self.entries.contains_key(&key)
    }

    /// The resident drawing under `key`, marked most-recently-used.
    fn get_touch(&mut self, key: u64) -> Option<Rc<Vec<InkPart>>> {
        let entry = self.entries.get_mut(&key)?;
        self.clock = self.clock.wrapping_add(1);
        entry.last_used = self.clock;
        Some(entry.parts.clone())
    }

    /// Insert a freshly built drawing and evict one LRU batch if a bound was crossed.
    fn insert_built(&mut self, key: u64, parts: Rc<Vec<InkPart>>) {
        let bytes = estimate_parts_bytes(&parts);
        self.clock = self.clock.wrapping_add(1);
        let tick = self.clock;
        if let Some(old) = self.entries.insert(
            key,
            InkCacheEntry {
                parts,
                bytes,
                last_used: tick,
            },
        ) {
            self.bytes -= old.bytes;
        }
        self.bytes += bytes;
        if self.entries.len() > INK_SHAPE_LIMIT || self.bytes > INK_SHAPE_BYTES_LIMIT {
            // The entry just built is the caller's imminent draw: never evict it in its own
            // batch (a lone entry bigger than the whole byte budget stays until a later
            // insert makes it the least-recently-used again).
            self.evict_down(Some(key));
        }
    }

    /// Drop least-recently-used entries (except `protect`) until both bounds sit at 7/8 of
    /// their limits, so eviction runs in amortized batches instead of per insert.
    fn evict_down(&mut self, protect: Option<u64>) {
        let len_target = INK_SHAPE_LIMIT - INK_SHAPE_LIMIT / 8;
        let bytes_target = INK_SHAPE_BYTES_LIMIT - INK_SHAPE_BYTES_LIMIT / 8;
        if self.entries.len() <= len_target && self.bytes <= bytes_target {
            return;
        }
        let mut order: Vec<(u64, u64)> = self
            .entries
            .iter()
            .map(|(key, entry)| (entry.last_used, *key))
            .collect();
        order.sort_unstable();
        for (_, key) in order {
            if self.entries.len() <= len_target && self.bytes <= bytes_target {
                break;
            }
            if Some(key) == protect {
                continue;
            }
            if let Some(evicted) = self.entries.remove(&key) {
                self.bytes = self.bytes.saturating_sub(evicted.bytes);
            }
        }
    }

    /// Whether pre-warming should stop here: the cache is within a small margin of a bound, so
    /// more pre-built entries would only evict other entries (often the nearer ones just
    /// built) instead of staying resident. Rendering still builds on demand past this point.
    fn soft_full(&self) -> bool {
        self.entries.len() + 64 >= INK_SHAPE_LIMIT
            || self.bytes >= INK_SHAPE_BYTES_LIMIT - INK_SHAPE_BYTES_LIMIT / 16
    }
}

/// Estimated bytes one cached drawing owns: its containers plus, per `Area`, the vertices,
/// triangles and source contours the shared `Arc` holds, and per triangle soup its points.
/// `Node` fallbacks are tree `El`s the cache cannot introspect cheaply, so they take a fixed
/// conservative estimate; overestimating only evicts sooner, never changes the drawing.
fn estimate_parts_bytes(parts: &[InkPart]) -> usize {
    const ENTRY_OVERHEAD: usize = 96;
    const AREA_OVERHEAD: usize = 96;
    const NODE_ESTIMATE: usize = 256;
    let mut total = ENTRY_OVERHEAD + std::mem::size_of_val(parts);
    for part in parts {
        match part {
            InkPart::Direct { areas, tris, seams } => {
                total += areas.len() * std::mem::size_of::<AreaPiece>()
                    + seams.len() * std::mem::size_of::<SeamPiece>();
                for piece in areas {
                    let (verts, tris) = piece.area.triangles();
                    total +=
                        AREA_OVERHEAD + std::mem::size_of_val(verts) + std::mem::size_of_val(tris);
                    for contour in piece.area.contours() {
                        total += contour.len() * std::mem::size_of::<[f32; 2]>()
                            + std::mem::size_of::<Vec<[f32; 2]>>();
                    }
                }
                for soup in tris {
                    total += std::mem::size_of::<TrisPiece>()
                        + soup.points.len() * std::mem::size_of::<Point>();
                }
            }
            InkPart::Node(_) => total += NODE_ESTIMATE,
        }
    }
    total
}

thread_local! {
    /// Ink drawings by input key, as pre-triangulated parts. Emitting for a tile shares the
    /// `Arc`-backed `Area`s and culls off-tile pieces without redrawing or re-triangulating.
    static INK_SHAPES: RefCell<InkCache> = RefCell::default();
}

#[cfg(test)]
thread_local! {
    /// Drawings built rather than reused, so a test can prove the cache is hit.
    static INK_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Pre-warm plans created, so a test can prove planning happens once per content key.
    static INK_PREWARM_PLANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Document elements examined while scanning for a pre-warm plan, so a test can prove no
    /// tick ever re-scans elements an earlier tick already examined.
    static INK_PREWARM_SCANNED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many ink drawings have actually been drawn since the process started. Tests only.
#[cfg(test)]
pub(crate) fn ink_builds() -> usize {
    INK_BUILDS.with(std::cell::Cell::get)
}

/// How many pre-warm plans have been created on this thread. Tests only.
#[cfg(test)]
pub(crate) fn ink_prewarm_plans() -> usize {
    INK_PREWARM_PLANS.with(std::cell::Cell::get)
}

/// How many document elements pre-warm planning has examined on this thread. Tests only.
#[cfg(test)]
pub(crate) fn ink_prewarm_scanned() -> usize {
    INK_PREWARM_SCANNED.with(std::cell::Cell::get)
}

/// The key an ink drawing is cached under: the element's own fields, the theme, the zoom and LOD
/// tier it is drawn at, the wrapper box and its origin (for zoom-dependent drawings), whether it
/// is faded (a bool, see [`is_faded`]) and the taught hand when the element asks for it. Where the
/// element sits on the canvas is not part of it: paths are drawn in the wrapper, whose own
/// position moves with the element. Neither is the fade's value: the ink paints it at materialize
/// time, so every translucent opacity shares one drawing.
fn ink_key(e: &Element, local: &Local, theme: &Theme, mine: Option<&HandProfile>) -> u64 {
    ink_key_parts(
        e,
        local.unit,
        local.zoom,
        local.lod,
        local.size,
        local.origin,
        is_faded(local.fade),
        theme,
        mine,
    )
}

#[allow(clippy::too_many_arguments)]
fn ink_key_parts(
    e: &Element,
    unit_flag: bool,
    local_zoom: f32,
    lod: u8,
    size: [f32; 2],
    origin: Point,
    faded: bool,
    theme: &Theme,
    mine: Option<&HandProfile>,
) -> u64 {
    let mut key = DefaultHasher::new();
    super::fingerprint(e, &mut key);
    // A child element drawn inside a source wrapper is placed in that wrapper's local
    // coordinates even when it is a zoom-free kind: only a top-level unit wrapper cancels zoom.
    let unit = unit_flag && zoom_free(e);
    let draw_zoom = if unit { 1.0 } else { local_zoom };
    (theme, draw_zoom.to_bits(), unit_flag, lod, faded).hash(&mut key);
    if !unit {
        // A world-unit drawing maps its box onto the wrapper, so the fringe the box carries for
        // its zoom (and where the wrapper starts) cancels out. Only drawings measured in wrapper
        // points need them in the key.
        size.map(f32::to_bits).hash(&mut key);
        origin.map(f32::to_bits).hash(&mut key);
    }
    if e.hand == Some(Hand::Mine) {
        super::hand_bits(mine, &mut key);
    }
    key.finish()
}

/// The cached drawing under the key, built once by the closure. A hit refreshes the entry's
/// recency; a miss builds, inserts, and (past a bound) evicts the least-recently-used batch.
/// Eviction only ever drops entries that rebuild identically on their next miss, so the drawn
/// output and the key it is stored under are exactly what they were before.
fn cached_ink(key: u64, build: impl FnOnce() -> Vec<InkPart>) -> Rc<Vec<InkPart>> {
    INK_SHAPES.with_borrow_mut(|cache| {
        if let Some(found) = cache.get_touch(key) {
            return found;
        }
        #[cfg(test)]
        INK_BUILDS.with(|n| n.set(n.get() + 1));
        let built = Rc::new(build());
        cache.insert_built(key, built.clone());
        built
    })
}

/// Whether `key` is resident, without refreshing its recency (see `InkCache::peek`).
fn ink_cache_peek(key: u64) -> bool {
    INK_SHAPES.with_borrow(|cache| cache.peek(key))
}

/// Whether the cache is at the margin where pre-warming stops (see `InkCache::soft_full`).
fn ink_cache_soft_full() -> bool {
    INK_SHAPES.with_borrow(|cache| cache.soft_full())
}

/// Whether a freehand element says enough about how it was drawn to go through the ink engine.
/// Plain version 1 points with no brush, hand or recording keep the simple polyline they always
/// had, so old drawings are not redrawn pixel for pixel differently for no reason.
/// Whether a freehand drawing depends on nothing but its own shape, so it can be drawn in world
/// units and a zoom change rebuilds nothing for it. A label is laid out at the zoom, and a hatched
/// or marker fill spaces its marks in screen points, so those keep the zoom.
pub(super) fn zoom_free(e: &Element) -> bool {
    e.kind == "freehand"
        && wants_ink(e)
        && e.label.is_none()
        && !matches!(e.style.fill_style, FillStyle::Hatch | FillStyle::Marker)
}

pub(super) fn wants_ink(e: &Element) -> bool {
    e.brush.is_some() || e.hand.is_some() || e.d.is_some() || !e.time_ms.is_empty()
}

/// Whether a rect, ellipse, diamond, line or arrow should be drawn as a hand would draw it.
pub(super) fn wants_hand_shape(e: &Element) -> bool {
    e.hand.is_some_and(|h| h != Hand::Clean)
}

/// The measured hand for `mine`, or the built-in one for anything else.
fn hand_profile(hand: Hand, mine: Option<&HandProfile>) -> HandProfile {
    match hand {
        Hand::Mine => mine.copied().unwrap_or_else(|| ink::profile(Hand::Mine)),
        other => ink::profile(other),
    }
}

/// A point in an element's own, unrotated local space (as `points` and `d` store them) to a
/// point in its draw wrapper, with the element's own rotation and the document's zoom applied.
fn place(local: &Local, e: &Element, p: Point) -> Point {
    let world = geometry::rotate([e.x + p[0], e.y + p[1]], geometry::centre(e), e.rotation);
    local.at(world)
}

fn placed(local: &Local, e: &Element, points: &[[f32; 2]]) -> Vec<Point> {
    points.iter().map(|&p| place(local, e, p)).collect()
}

/// Fills a painted-ink polygon into `shape`, splitting it into the simple polygons Rune can draw
/// first (an open stroke already is one; a closed stroke's ring is not).
#[cfg(test)]
fn paint(shape: Shape, polygon: &[Point], color: Color) -> Shape {
    if polygon.len() < 3 {
        return shape;
    }
    let found = super::fill::fill(std::slice::from_ref(&polygon.to_vec()));
    let mut shape = found.polygons.into_iter().fold(shape, |shape, p| {
        super::shapes::fill_polygon(shape, p, color)
    });
    for [a, b] in found.seams {
        shape = shape.line(a, b, 1.6, LineCap::Butt, color);
    }
    shape
}

/// How strong the faint wash under a marker area is, as a share of the colour's own alpha.
const MARKER_WASH: f32 = 0.06;

/// A stable pseudo-random value in 0..1 from a seed and an index. Cheap, and the same every time.
fn noise(seed: &str, i: usize) -> f32 {
    let mut h = DefaultHasher::new();
    (seed, i).hash(&mut h);
    ((h.finish() >> 11) as f32) / (1u64 << 53) as f32
}

/// One drawn line, as the ink engine draws it.
fn ink_stroke(
    e: &Element,
    brush: Brush,
    hand: &HandProfile,
    size: f32,
    seed: &str,
) -> ink::InkStroke {
    let natural = !e.time_ms.is_empty();
    ink::ink(&StrokeInput {
        points: &e.points,
        d: e.d.as_deref(),
        closed: e.closed,
        brush,
        hand,
        size: if size.is_finite() {
            size.max(0.05)
        } else {
            1.0
        },
        pressure: &e.pressure,
        tilt: &e.tilt,
        time_ms: &e.time_ms,
        seed,
        natural,
        smooth: e.smooth.unwrap_or(true),
    })
}

/// Decompose one painted-ink polygon and push its pieces into `areas`/`seams` (opaque) or into
/// `merged_polys` (translucent, to be unioned into one compound `Area` with hard interior edges).
fn push_painted_opaque(
    polygon: &[Point],
    color: Color,
    areas: &mut Vec<AreaPiece>,
    seams: &mut Vec<SeamPiece>,
) {
    if polygon.len() < 3 {
        return;
    }
    let found = super::fill::fill(std::slice::from_ref(&polygon.to_vec()));
    for p in found.polygons {
        if let Some(piece) = AreaPiece::from_polygon(p, color) {
            areas.push(piece);
        }
    }
    for [a, b] in found.seams {
        seams.push(SeamPiece { a, b, color });
    }
}

/// A translucent stroke's painted polygons as one seamless triangle soup, so it paints
/// directly without `.layer_opacity` isolation.
///
/// One soup, not a piece per polygon or per band: neighbouring triangles share whole edges
/// exactly, and `Shape::triangles` cuts shared edges hard while antialiasing only the true
/// boundary. Splitting into horizontal bands (as opaque ink does, with seam lines over the
/// joins) left every band edge antialiased on its own; at 42% opacity those joins showed as
/// light and dark horizontal hairlines across the stroke, and a seam line cannot cover them
/// without doubling the alpha.
fn push_painted_translucent(polygons: &[Vec<Point>], color: Color, tris: &mut Vec<TrisPiece>) {
    if color.a <= 0.0 {
        return;
    }
    let rings: Vec<Vec<Point>> = polygons.iter().filter(|p| p.len() >= 3).cloned().collect();
    if rings.is_empty() {
        return;
    }
    let soup = super::fill::seamless_triangles(&rings);
    if let Some(piece) = TrisPiece::from_tris(soup, color) {
        tris.push(piece);
    }
}

/// Whether a freehand ink element has only a stroke (no fill or label) and a sub-1 element
/// opacity. Such a stroke paints that opacity itself, as the fade [`opacity_split`] gives, so its
/// wrapper stays opaque and no isolated `.layer_opacity` offscreen pass is needed.
pub(super) fn bakes_element_opacity(e: &Element, theme: &Theme) -> bool {
    if e.kind != "freehand"
        || !wants_ink(e)
        || e.label.is_some()
        || e.style.opacity >= 0.999
        || e.style.opacity <= 0.0
    {
        return false;
    }
    let has_fill = e.closed
        && geometry::has_fill(e, 2)
        && e.style.fill_style != FillStyle::None
        && theme.fill(e).a > 0.0;
    !has_fill && e.style.stroke_width > 0.0 && theme.color(&e.style.stroke).a > 0.0
}

/// How a top-level element's own opacity is applied, as `(wrapper, fade)`: the wrapper's
/// `.layer_opacity` and the opacity the ink paints itself. A stroke that bakes its opacity has an
/// opaque wrapper and its opacity as the fade; every other element has a fade of one, and its
/// wrapper carries the opacity once. Shared by the document and tile draws, and by the pre-warm
/// keys that must match them.
pub(super) fn opacity_split(e: &Element, theme: &Theme) -> (f32, f32) {
    if bakes_element_opacity(e, theme) {
        (1.0, e.style.opacity)
    } else {
        (e.style.opacity, 1.0)
    }
}

/// A faint second pass of the same outline, offset by a stable amount, standing in for the paper
/// texture a soft pencil or brush would pick up. Thinned first so vertex jitter does not fold
/// adjacent sub-pixel segments over each other into dense self-intersections.
fn push_textured_pieces(
    e: &Element,
    polygon: &[Point],
    look: &BrushLook,
    color: Color,
    tris: &mut Vec<TrisPiece>,
) {
    if look.grain <= 0.03 || polygon.len() < 3 {
        return;
    }
    let reach = look.grain * 2.4;
    let thinned = ink::brush::simplify_ring(polygon, (reach * 0.5).max(0.45));
    if thinned.len() < 3 {
        return;
    }
    let jittered: Vec<Point> = thinned
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let dx = (noise(&e.id, i * 2) - 0.5) * reach;
            let dy = (noise(&e.id, i * 2 + 1) - 0.5) * reach;
            [p[0] + dx, p[1] + dy]
        })
        .collect();
    let grain_color = color.alpha(color.a * look.grain * 0.4);
    push_painted_translucent(&[jittered], grain_color, tris);
}

/// The painted outlines of a closed region's marker passes, with the region itself, both placed
/// in the wrapper. `loops` are the region's loops in the element's own coordinates. Shared by the
/// drawing and by [`marker_overflows`], so the check sees the passes the drawing lays down.
fn marker_passes(
    local: &Local,
    e: &Element,
    hand: &HandProfile,
    loops: &[Vec<Point>],
) -> (Vec<Vec<Point>>, Vec<Vec<Vec<Point>>>) {
    let size = ink::fill::marker_width(&loops[0], e.style.stroke_width.max(1.0));
    let mut options = ink::Hatch::marker(size);
    options.angle = e.style.fill_angle.unwrap_or(options.angle);
    options.holes = loops[1..].to_vec();
    let region: Vec<Vec<Point>> = loops.iter().map(|ring| placed(local, e, ring)).collect();
    let fill_hand = ink::fill::fill_hand(hand);
    // Each pass is clipped to the region and painted as disjoint translucent bands (no per-pass
    // `.layer_opacity` offscreen target). Simplify pass outlines to ~0.35 px before clipping so
    // straight marker strokes do not explode into hundreds of sub-pixel triangles.
    let passes = ink::hatch(&loops[0], &options, &e.id)
        .iter()
        .enumerate()
        .map(|(i, pass)| {
            let input = StrokeInput {
                points: pass,
                d: None,
                closed: false,
                brush: Brush::Marker,
                hand: &fill_hand,
                size,
                pressure: &[],
                tilt: &[],
                time_ms: &[],
                seed: &format!("{}-fill-{i}", e.id),
                natural: false,
                smooth: true,
            };
            ink::ink(&input)
                .outlines()
                .iter()
                .map(|polygon| ink::brush::simplify_ring(&placed(local, e, polygon), 0.35))
                .collect()
        })
        .collect();
    (region, passes)
}

/// Whether a marker fill drawn by the ink engine has a pass the clipping budget cannot hold. Such
/// a region is painted as one solid wash instead (see [`fill`]).
pub(super) fn marker_overflows(e: &Element, mine: Option<&HandProfile>) -> bool {
    let loops = ink::fill::region(&e.points, e.d.as_deref());
    if loops.is_empty() {
        return false;
    }
    let hand = hand_profile(e.hand.unwrap_or(Hand::Clean), mine);
    let unit = Local {
        origin: [0.0, 0.0],
        zoom: 1.0,
        size: [0.0, 0.0],
        scroll: None,
        link_error: None,
        unit: false,
        lod: 0,
        tile_world: None,
        tile_clip: None,
        fade: 1.0,
    };
    let (region, passes) = marker_passes(&unit, e, &hand, &loops);
    passes.iter().any(|polygons| {
        polygons
            .iter()
            .any(|polygon| super::fill::clipped(&region, polygon, 0.8).is_err())
    })
}

/// The painted polygons of a closed region's solid fill, in wrapper coordinates. Already simple
/// polygons under the nonzero rule: nothing more to split.
fn solid_polygons(local: &Local, e: &Element, loops: &[Vec<Point>]) -> Vec<Vec<Point>> {
    ink::fill::solid_loops(loops)
        .into_iter()
        .map(|polygon| placed(local, e, &polygon))
        .collect()
}

/// A solid fill's painted polygons, appended to `shape`.
#[cfg(test)]
fn solid_fill(shape: Shape, polygons: &[Vec<Point>], color: Color) -> Shape {
    polygons.iter().fold(shape, |shape, polygon| {
        super::shapes::fill_polygon(shape, polygon.clone(), color)
    })
}

/// The fill of a closed freehand region, drawn as a hand would colour it in: a flat wash for
/// solid, or zig-zag and parallel passes of ink for hatch and marker.
fn fill(local: &Local, e: &Element, theme: &Theme, hand: &HandProfile) -> Vec<InkPart> {
    let style = e.style.fill_style;
    if style == FillStyle::None {
        return Vec::new();
    }
    let color = theme.fill(e);
    if color.a <= 0.0 {
        return Vec::new();
    }
    let loops = ink::fill::region(&e.points, e.d.as_deref());
    if loops.is_empty() {
        return Vec::new();
    }
    let coarse = local.lod > 0;
    if style == FillStyle::Solid {
        let mut polygons = solid_polygons(local, e, &loops);
        if coarse {
            polygons = polygons
                .into_iter()
                .map(|p| ink::brush::simplify_ring(&p, COARSE_LOD_TOL))
                .collect();
        }
        let areas: Vec<AreaPiece> = if color.a >= 0.999 {
            polygons
                .into_iter()
                .filter_map(|p| AreaPiece::from_polygon(p, color.alpha(1.0)))
                .collect()
        } else {
            compound_area(polygons)
                .and_then(|area| AreaPiece::from_area(area, color))
                .into_iter()
                .collect()
        };
        if areas.is_empty() {
            return Vec::new();
        }
        return vec![InkPart::Direct {
            areas,
            tris: Vec::new(),
            seams: Vec::new(),
        }];
    }
    // Zoomed-out or tiny marker/hatch fills collapse into a single lightweight solid wash instead
    // of clipping and triangulating dozens of sub-pixel passes.
    let screen_extent = super::shapes::region_extent(&loops) * local.zoom;
    if local.zoom <= FILL_LOD_ZOOM || screen_extent < FILL_LOD_MIN_PX {
        let region: Vec<Vec<Point>> = loops
            .iter()
            .map(|ring| {
                let placed_ring = placed(local, e, ring);
                if coarse {
                    ink::brush::simplify_ring(&placed_ring, COARSE_LOD_TOL)
                } else {
                    placed_ring
                }
            })
            .collect();
        let wash_alpha = if style == FillStyle::Marker {
            color.a * (MARKER_WASH + (1.0 - MARKER_WASH) * ink::MARKER_FILL.opacity)
        } else {
            color.a * 0.28
        };
        let wash_colour = color.alpha(wash_alpha.clamp(0.0, 1.0));
        let areas: Vec<AreaPiece> = super::shapes::solid_wash_areas(&region)
            .into_iter()
            .filter_map(|wash| AreaPiece::from_area(wash, wash_colour))
            .collect();
        if areas.is_empty() {
            return Vec::new();
        }
        return vec![InkPart::Direct {
            areas,
            tris: Vec::new(),
            seams: Vec::new(),
        }];
    }
    if style == FillStyle::Marker {
        let (region, passes) = marker_passes(local, e, hand, &loops);
        let mut areas = Vec::with_capacity(passes.len() + 2);
        // A faint wash reaches the outline and the corners that no pass quite reaches. It is kept
        // light so the passes stay visible on top of it.
        let wash_colour = color.alpha(color.a * MARKER_WASH);
        for wash in super::shapes::solid_wash_areas(&region) {
            if let Some(piece) = AreaPiece::from_area(wash, wash_colour) {
                areas.push(piece);
            }
        }
        // Clip the actual painted outline, after fitting, caps and hand motion. Each pass is
        // emitted as disjoint band Areas painted directly with translucent colour (no per-pass
        // `.layer_opacity` offscreen target). Too intricate falls back to one solid wash.
        let pass_colour = color.alpha(color.a * ink::MARKER_FILL.opacity);
        match super::shapes::clipped_pass_areas(&region, &passes) {
            Some(pass_areas) => {
                for area in pass_areas {
                    if let Some(piece) = AreaPiece::from_area(area, pass_colour) {
                        areas.push(piece);
                    }
                }
            }
            None => {
                for fallback in super::shapes::solid_wash_areas(&region) {
                    if let Some(piece) = AreaPiece::from_area(fallback, pass_colour) {
                        areas.push(piece);
                    }
                }
            }
        }
        if areas.is_empty() {
            return Vec::new();
        }
        return vec![InkPart::Direct {
            areas,
            tris: Vec::new(),
            seams: Vec::new(),
        }];
    }
    // Pen hatching: separate parallel strokes, in the element's own hand. Each stroke is
    // disjoint, so building one Area per stroke keeps construction O(N) and lets tiles cull
    // off-tile hatch lines individually.
    let size = e.style.stroke_width.max(2.0);
    let mut options = ink::Hatch::pen(size);
    options.angle = e.style.fill_angle.unwrap_or(options.angle);
    options.holes = loops[1..].to_vec();
    let hatch_color = color.alpha(color.a * 0.9);
    let areas: Vec<AreaPiece> = ink::hatch(&loops[0], &options, &e.id)
        .iter()
        .enumerate()
        .flat_map(|(i, pass)| {
            let input = StrokeInput {
                points: pass,
                d: None,
                closed: false,
                brush: Brush::Ink,
                hand,
                size,
                pressure: &[],
                tilt: &[],
                time_ms: &[],
                seed: &format!("{}-fill-{i}", e.id),
                natural: false,
                smooth: true,
            };
            ink::ink(&input)
                .outlines()
                .iter()
                .filter_map(|polygon| {
                    AreaPiece::from_polygon(placed(local, e, polygon), hatch_color)
                })
                .collect::<Vec<_>>()
        })
        .collect();
    if areas.is_empty() {
        Vec::new()
    } else {
        vec![InkPart::Direct {
            areas,
            tris: Vec::new(),
            seams: Vec::new(),
        }]
    }
}

/// The painted outline polygons of one ink stroke, in wrapper coordinates.
#[cfg(test)]
fn stroke_polygons(
    local: &Local,
    e: &Element,
    brush: Brush,
    hand: &HandProfile,
    size: f32,
) -> Vec<Vec<Point>> {
    stroke_polygons_lod(local, e, brush, hand, size, 0.0, None)
}

/// The painted outline polygons of one ink stroke in wrapper coordinates, with optional coarse
/// simplification tolerance and spatial arc-length chunking for long opaque open strokes.
fn stroke_polygons_lod(
    local: &Local,
    e: &Element,
    brush: Brush,
    hand: &HandProfile,
    size: f32,
    min_tol: f32,
    chunk: Option<(f32, f32)>,
) -> Vec<Vec<Point>> {
    let stroke = ink_stroke(e, brush, hand, size, &e.id);
    stroke
        .outlines_lod(min_tol, chunk)
        .iter()
        .map(|polygon| placed(local, e, polygon))
        .collect()
}

/// Painted ink polygons, appended to `shape`.
#[cfg(test)]
fn paint_polygons(shape: Shape, polygons: &[Vec<Point>], color: Color) -> Shape {
    polygons
        .iter()
        .fold(shape, |shape, polygon| paint(shape, polygon, color))
}

/// A freehand element with a brush, a hand, a `d` path or recorded timing: drawn by `src/ink`.
///
/// The drawing is cached against everything it reads, so drawing the same stroke into another
/// tile, on another frame or at another zoom reuses its painted shapes, its decomposed fills
/// and their triangulations instead of running the ink engine again. When `local.tile_clip` is
/// set, only areas intersecting that tile are emitted.
pub(super) fn freehand(
    local: &Local,
    e: &Element,
    theme: &Theme,
    mine: Option<&HandProfile>,
) -> Vec<El> {
    let key = ink_key(e, local, theme, mine);
    let cached = cached_ink(key, || freehand_parts(local, e, theme, mine));
    materialize(local, &cached)
}

/// The drawing itself, built once per input key.
fn freehand_parts(
    local: &Local,
    e: &Element,
    theme: &Theme,
    mine: Option<&HandProfile>,
) -> Vec<InkPart> {
    let mut out = Vec::new();
    let hand_kind = e.hand.unwrap_or(Hand::Clean);
    let hand = hand_profile(hand_kind, mine);
    let brush = e.brush.unwrap_or(Brush::Ink);
    if geometry::has_fill(e, 2) && e.closed {
        out.extend(fill(local, e, theme, &hand));
    }
    let coarse = local.lod > 0;
    let min_tol = if coarse { COARSE_LOD_TOL } else { 0.0 };
    let size = e.style.stroke_width;
    if size > 0.0 {
        // The stroke's own opacity is not in this colour: a faded drawing paints its fade at
        // materialize, so the cached pieces are the same at every translucent opacity.
        let color = theme.color(&e.style.stroke);
        let faded = is_faded(local.fade);
        if color.a > 0.0 {
            let look = ink::look(brush);
            let pressure_opacity = if brush == Brush::Pencil {
                ink::brush::pencil_opacity_factor(&e.pressure)
            } else {
                1.0
            };
            let opacity = (look.opacity_on(theme.dark) * pressure_opacity).clamp(0.0, 1.0);
            let stroke_color = color.alpha(color.a * opacity);
            // Split long opaque grainless open strokes into overlapping spatial chunks so tiles
            // only materialize chunks intersecting their clip rect. Never chunk translucent
            // strokes (overlaps would double-blend).
            let chunk = (!faded && !e.closed && stroke_color.a >= 0.999 && look.grain <= 0.03)
                .then_some((CHUNK_THRESHOLD, CHUNK_LEN));
            let on_screen = stroke_polygons_lod(local, e, brush, &hand, size, min_tol, chunk);
            if !on_screen.is_empty() {
                let mut areas = Vec::new();
                let mut tris = Vec::new();
                let mut seams = Vec::new();
                // A faded stroke takes the soup even when its colour is opaque: opaque chunks and
                // seams would double-blend under the fade.
                if !faded && stroke_color.a >= 0.999 {
                    let opaque = stroke_color.alpha(1.0);
                    for polygon in &on_screen {
                        push_painted_opaque(polygon, opaque, &mut areas, &mut seams);
                    }
                } else {
                    push_painted_translucent(&on_screen, stroke_color, &mut tris);
                }
                if !coarse {
                    for polygon in &on_screen {
                        push_textured_pieces(e, polygon, &look, color, &mut tris);
                    }
                }
                if !areas.is_empty() || !tris.is_empty() || !seams.is_empty() {
                    out.push(InkPart::Direct { areas, tris, seams });
                }
            }
        }
    }
    out
}

/// An ink freehand's solid fill and painted stroke, appended to an opaque batch. Measured only:
/// the batch paints different pixels from the node (see `render::tests`), so `can_batch_vector`
/// never lets ink in and production does not call this.
#[cfg(test)]
pub(super) fn append_freehand(
    shape: Shape,
    local: &Local,
    e: &Element,
    theme: &Theme,
    mine: Option<&HandProfile>,
) -> Shape {
    let brush = e.brush.unwrap_or(Brush::Ink);
    let look = ink::look(brush);
    let opacity = look.opacity_on(theme.dark);
    if opacity < 0.999 || look.grain > 0.03 {
        return shape;
    }
    let hand = hand_profile(e.hand.unwrap_or(Hand::Clean), mine);
    let mut shape = shape;
    if geometry::has_fill(e, 2) && e.closed && e.style.fill_style == FillStyle::Solid {
        let color = theme.fill(e);
        let loops = ink::fill::region(&e.points, e.d.as_deref());
        if color.a * opacity >= 0.999 && !loops.is_empty() {
            let polygons = solid_polygons(local, e, &loops);
            shape = solid_fill(shape, &polygons, color.alpha(1.0));
        }
    }
    let size = e.style.stroke_width;
    if size > 0.0 {
        let color = theme.color(&e.style.stroke);
        if color.a * opacity >= 0.999 {
            let polygons = stroke_polygons(local, e, brush, &hand, size);
            shape = paint_polygons(shape, &polygons, color.alpha(1.0));
        }
    }
    shape
}

/// A rect, ellipse or diamond drawn as separate hand strokes for each side, instead of its exact
/// outline. The fill still uses the shape's real outline: only the line looks hand drawn.
///
/// The drawing is cached against everything it reads, so the sides are inked and filled once for
/// every tile and every frame at the same zoom, instead of once per tile build.
pub(super) fn hand_shape(
    local: &Local,
    e: &Element,
    theme: &Theme,
    mine: Option<&HandProfile>,
) -> Vec<El> {
    let key = ink_key(e, local, theme, mine);
    let cached = cached_ink(key, || hand_shape_parts(local, e, theme, mine));
    materialize(local, &cached)
}

/// The drawing itself, built once per input key.
fn hand_shape_parts(
    local: &Local,
    e: &Element,
    theme: &Theme,
    mine: Option<&HandProfile>,
) -> Vec<InkPart> {
    let kind = match e.kind.as_str() {
        "rect" | "ui_button" | "ui_input" | "ui_card" | "ui_modal" | "ui_navbar" => {
            ink::outline::Shape::Rect
        }
        "ellipse" => ink::outline::Shape::Ellipse,
        "diamond" => ink::outline::Shape::Diamond,
        "triangle" => ink::outline::Shape::Triangle,
        _ => {
            return super::shapes::boxed(local, e, theme)
                .into_iter()
                .map(InkPart::Node)
                .collect();
        }
    };
    let hand = hand_profile(e.hand.unwrap_or(Hand::Sketch), mine);
    // Ink is generated in world units and then scaled by `placed`; do not scale it twice.
    let lw = (e.style.stroke_width > 0.0).then_some(e.style.stroke_width);
    let fill_color = theme.fill(e);
    let ink_color = theme.color(&e.style.stroke);
    let outline = local.all(&geometry::outline(e, 0.06 / local.zoom));
    let mut out: Vec<InkPart> =
        if matches!(e.style.fill_style, FillStyle::Marker | FillStyle::Hatch) {
            let mut region = e.clone();
            region.x = 0.0;
            region.y = 0.0;
            region.rotation = 0.0;
            let points = geometry::outline(&region, 0.06);
            region.x = e.x;
            region.y = e.y;
            region.rotation = e.rotation;
            region.points = points;
            fill(local, &region, theme, &hand)
        } else if e.style.fill_style == FillStyle::Solid && fill_color.a > 0.0 {
            AreaPiece::from_polygon(outline, fill_color)
                .map(|piece| InkPart::Direct {
                    areas: vec![piece],
                    tris: Vec::new(),
                    seams: Vec::new(),
                })
                .into_iter()
                .collect()
        } else {
            super::shapes::region(local, e, std::slice::from_ref(&outline), true, fill_color)
                .into_iter()
                .map(InkPart::Node)
                .collect()
        };
    let Some(lw) = lw else { return out };
    if ink_color.a <= 0.0 {
        return out;
    }
    let sides = ink::outline::outline(kind, e.w, e.h, e.style.corner_radius);
    let opacity = ink::look(e.brush.unwrap_or(Brush::Ink)).opacity_on(theme.dark);
    let stroke_color = ink_color.alpha(ink_color.a * opacity);
    let min_tol = if local.lod > 0 { COARSE_LOD_TOL } else { 0.0 };
    let side_polys: Vec<Vec<Point>> = sides
        .iter()
        .enumerate()
        .map(|(i, side)| {
            let closed = kind == ink::outline::Shape::Ellipse;
            let input = StrokeInput {
                points: side,
                d: None,
                closed,
                brush: e.brush.unwrap_or(Brush::Ink),
                hand: &hand,
                size: lw, // StrokeInput is in world units; `placed` applies zoom afterwards.
                pressure: &[],
                tilt: &[],
                time_ms: &[],
                seed: &format!("{}-side-{i}", e.id),
                natural: false,
                smooth: true,
            };
            let polygon = ink::ink(&input).outline_polygon_lod(min_tol);
            placed(local, e, &polygon)
        })
        .collect();
    let mut areas = Vec::new();
    let mut tris = Vec::new();
    let mut seams = Vec::new();
    if stroke_color.a >= 0.999 {
        let opaque = stroke_color.alpha(1.0);
        for poly in &side_polys {
            push_painted_opaque(poly, opaque, &mut areas, &mut seams);
        }
    } else {
        push_painted_translucent(&side_polys, stroke_color, &mut tris);
    }
    if !areas.is_empty() || !tris.is_empty() || !seams.is_empty() {
        out.push(InkPart::Direct { areas, tris, seams });
    }
    out
}

/// Whether `e` is an element whose ink geometry is cached in `INK_SHAPES` and can be pre-warmed
/// directly from its own fields (i.e. not hidden and not pinned to another element).
fn is_prewarmable_ink(e: &Element) -> bool {
    if e.hidden || e.pin {
        return false;
    }
    if e.kind == "freehand" && wants_ink(e) {
        return true;
    }
    matches!(
        e.kind.as_str(),
        "rect"
            | "ellipse"
            | "diamond"
            | "triangle"
            | "ui_button"
            | "ui_input"
            | "ui_card"
            | "ui_modal"
            | "ui_navbar"
    ) && wants_hand_shape(e)
}

/// One element a pre-warm plan intends to build: its document index, the exact `ink_key` tile
/// rendering will look up for it, and its squared distance from the centre captured when the
/// plan started scanning.
#[derive(Clone, Copy)]
struct PrewarmCandidate {
    idx: usize,
    key: u64,
    dist_sq: f32,
}

/// An incremental pre-warm plan for one tile content snapshot: the nearest-first list of cold
/// ink entries that snapshot needs, planned once and then walked within per-tick budgets.
///
/// Planning and building are separate phases, both resumable across ticks:
///
/// * Scanning examines each document element at most once, in budgeted chunks, collecting the
///   pre-warmable elements whose exact `ink_key` is not yet resident. A later pan moves the
///   viewport centre but never rescans: ordering stays as planned at scan start.
/// * Sorting runs once, when the scan completes, ordering candidates nearest-first (document
///   index breaks ties, so the order is deterministic).
/// * Building walks the sorted candidates, skipping any that rendering warmed meanwhile
///   (peeked by their planned key, without touching recency), and builds the rest at the exact
///   `ink_key` rendering computes. Each tick builds at least one cold entry before honouring
///   its budget, so a zero budget still progresses; when the cache reaches its soft cap the
///   plan stops and reports done instead of looping over an oversize document, leaving the
///   remaining entries to build on demand through the bounded LRU cache.
pub(crate) struct InkPrewarmPlan {
    /// Whether the zoom was captured. An unstarted plan over a soft-full cache reports done
    /// without scanning at all.
    started: bool,
    /// The rasterization zoom the planned keys belong to, captured on the first advance.
    zoom: f32,
    lod: u8,
    /// Next document element index the scan will examine.
    scan_next: usize,
    /// Cold candidates collected so far; sorted in place once the scan completes.
    candidates: Vec<PrewarmCandidate>,
    sorted: bool,
    /// Next candidate the building phase will consider.
    cursor: usize,
}

impl InkPrewarmPlan {
    pub(crate) fn new() -> Self {
        #[cfg(test)]
        INK_PREWARM_PLANS.with(|n| n.set(n.get() + 1));
        Self {
            started: false,
            zoom: 1.0,
            lod: 0,
            scan_next: 0,
            candidates: Vec::new(),
            sorted: false,
            cursor: 0,
        }
    }

    /// Advance planning or building within `budget`, returning `true` while more planned work
    /// remains for a later tick. Every `true` return has made progress (scanned elements,
    /// sorted once, or consumed at least one candidate), so polling cannot spin.
    pub(crate) fn advance(
        &mut self,
        document: &crate::scene::Document,
        center: Point,
        theme: &Theme,
        mine: Option<&HandProfile>,
        zoom: f32,
        budget: std::time::Duration,
    ) -> bool {
        if !self.started {
            // A full cache has no room for pre-built entries to stay resident; report done
            // without spending a scan. Rendering evictions may drain it later, but this
            // snapshot's remaining entries then simply build on demand.
            if ink_cache_soft_full() {
                return false;
            }
            self.started = true;
            self.zoom = if zoom.is_finite() && zoom > 0.0 {
                zoom
            } else {
                1.0
            };
            self.lod = ink_lod(self.zoom);
        }
        let start = std::time::Instant::now();
        let empty_doc = crate::scene::Document::default();
        let empty_index = geometry::Index::new(&empty_doc);
        if !self.sorted {
            let scan_from = self.scan_next;
            while self.scan_next < document.elements.len() {
                let idx = self.scan_next;
                self.scan_next += 1;
                #[cfg(test)]
                INK_PREWARM_SCANNED.with(|n| n.set(n.get() + 1));
                let e = &document.elements[idx];
                if is_prewarmable_ink(e) {
                    let key = self.scan_key(e, &empty_index, theme, mine);
                    if !ink_cache_peek(key) {
                        let c = geometry::centre(e);
                        let dx = c[0] - center[0];
                        let dy = c[1] - center[1];
                        let dist_sq = dx * dx + dy * dy;
                        self.candidates.push(PrewarmCandidate {
                            idx,
                            key,
                            dist_sq: if dist_sq.is_finite() {
                                dist_sq
                            } else {
                                f32::MAX
                            },
                        });
                    }
                }
                let scanned = self.scan_next - scan_from;
                if scanned >= PREWARM_SCAN_MIN
                    && scanned.is_multiple_of(PREWARM_SCAN_CHECK)
                    && start.elapsed() >= budget
                {
                    return true;
                }
            }
            self.candidates.sort_unstable_by(|a, b| {
                a.dist_sq
                    .total_cmp(&b.dist_sq)
                    .then_with(|| a.idx.cmp(&b.idx))
            });
            self.sorted = true;
        }
        let mut built_any = false;
        while self.cursor < self.candidates.len() {
            let candidate = self.candidates[self.cursor];
            if ink_cache_peek(candidate.key) {
                self.cursor += 1;
                continue;
            }
            if built_any && start.elapsed() >= budget {
                return true;
            }
            if ink_cache_soft_full() {
                return false;
            }
            let Some(e) = document.elements.get(candidate.idx) else {
                self.cursor += 1;
                continue;
            };
            let strokes = if e.kind == "freehand" {
                geometry::paths(&empty_index, e)
            } else {
                Vec::new()
            };
            let local = super::ink_local(e, &strokes, self.zoom, theme);
            // Recompute the key at build time exactly as tile rendering does; it equals the
            // planned key for the snapshot this plan was made from, and stays correct even if
            // the document moved under the plan.
            let key = ink_key(e, &local, theme, mine);
            if !ink_cache_peek(key) {
                let _ = cached_ink(key, || {
                    if e.kind == "freehand" {
                        freehand_parts(&local, e, theme, mine)
                    } else {
                        hand_shape_parts(&local, e, theme, mine)
                    }
                });
            }
            self.cursor += 1;
            built_any = true;
            if start.elapsed() >= budget {
                return self.cursor < self.candidates.len() && !ink_cache_soft_full();
            }
        }
        false
    }

    /// The exact `ink_key` tile rendering will look up for `e` at this plan's zoom. Zoom-free
    /// drawings skip the local transform: `ink_local` marks them unit, draws them at zoom 1,
    /// and their size and origin do not enter the key, so the parts key is the same word.
    fn scan_key(
        &self,
        e: &Element,
        empty_index: &geometry::Index,
        theme: &Theme,
        mine: Option<&HandProfile>,
    ) -> u64 {
        if zoom_free(e) {
            let faded = is_faded(opacity_split(e, theme).1);
            return ink_key_parts(
                e,
                true,
                1.0,
                self.lod,
                [0.0, 0.0],
                [0.0, 0.0],
                faded,
                theme,
                mine,
            );
        }
        let strokes = if e.kind == "freehand" {
            geometry::paths(empty_index, e)
        } else {
            Vec::new()
        };
        let local = super::ink_local(e, &strokes, self.zoom, theme);
        ink_key(e, &local, theme, mine)
    }
}

/// Pre-build cold `INK_SHAPES` entries nearest `center` at `zoom = 1.0` within `budget`, returning
/// `true` if more cold ink elements remain in `document`. One-shot wrapper over `InkPrewarmPlan`:
/// callers that poll on an idle tick should keep a plan instead (`TileSource::prewarm_ink` does),
/// so planning is not repeated per tick.
#[allow(dead_code)]
pub(crate) fn prewarm_ink_step(
    document: &crate::scene::Document,
    center: Point,
    theme: &Theme,
    mine: Option<&HandProfile>,
    budget: std::time::Duration,
) -> bool {
    prewarm_ink_step_at_zoom(document, center, theme, mine, 1.0, budget)
}

/// Like [`prewarm_ink_step`], warming `INK_SHAPES` for `zoom` (matching the exact `ink_key` that
/// `render_element_into_tile_clipped` looks up at that tile zoom). Returns `true` if more cold ink
/// elements remain within `budget`.
pub(crate) fn prewarm_ink_step_at_zoom(
    document: &crate::scene::Document,
    center: Point,
    theme: &Theme,
    mine: Option<&HandProfile>,
    zoom: f32,
    budget: std::time::Duration,
) -> bool {
    InkPrewarmPlan::new().advance(document, center, theme, mine, zoom, budget)
}

/// Inspect cached ink areas and triangles for a freehand element at `zoom` (with optional
/// `tile_clip` in `Local` coords): returns `(total_areas, clipped_areas, total_triangles)`.
#[cfg(test)]
pub(crate) fn inspect_freehand_lod(
    e: &Element,
    zoom: f32,
    theme: &Theme,
    mine: Option<&HandProfile>,
    tile_clip: Option<[f32; 4]>,
) -> (usize, usize, usize) {
    let empty_doc = crate::scene::Document::default();
    let empty_index = geometry::Index::new(&empty_doc);
    let strokes = geometry::paths(&empty_index, e);
    let local = super::ink_local(e, &strokes, zoom, theme);
    let key = ink_key(e, &local, theme, mine);
    let cached = cached_ink(key, || freehand_parts(&local, e, theme, mine));
    let mut total_areas = 0usize;
    let mut clipped_areas = 0usize;
    let mut total_triangles = 0usize;
    for part in cached.iter() {
        if let InkPart::Direct { areas, tris, .. } = part {
            for piece in areas {
                total_areas += 1;
                total_triangles += piece.area.triangles().1.len();
                if tile_clip.is_none_or(|c| hits_clip(piece.bounds, c)) {
                    clipped_areas += 1;
                }
            }
            for soup in tris {
                total_areas += 1;
                total_triangles += soup.points.len() / 3;
                if tile_clip.is_none_or(|c| hits_clip(soup.bounds, c)) {
                    clipped_areas += 1;
                }
            }
        }
    }
    (total_areas, clipped_areas, total_triangles)
}

#[cfg(test)]
mod translucent_tests {
    use super::*;

    fn pencil_element() -> Element {
        let mut e = Element::new("freehand", 0.0, 0.0);
        e.id = "pencil-seam-test".into();
        e.points = vec![
            [0.0, 0.0],
            [60.0, 4.0],
            [120.0, 0.0],
            [180.0, 6.0],
            [240.0, 2.0],
        ];
        e.brush = Some(Brush::Pencil);
        e.hand = Some(Hand::Sketch);
        e.style.stroke = "#eeebff".into();
        e.style.stroke_width = 20.0;
        e
    }

    #[test]
    fn translucent_strokes_ride_as_triangle_soup_not_band_areas() {
        let e = pencil_element();
        let mut tris = Vec::new();
        let colour = Color {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 0.42,
        };
        let hand = hand_profile(Hand::Sketch, None);
        let on_screen = stroke_polygons_lod(
            &Local {
                origin: [0.0, 0.0],
                zoom: 1.0,
                size: [0.0, 0.0],
                scroll: None,
                link_error: None,
                unit: false,
                lod: 0,
                tile_world: None,
                tile_clip: None,
                fade: 1.0,
            },
            &e,
            Brush::Pencil,
            &hand,
            20.0,
            0.0,
            None,
        );
        assert!(!on_screen.is_empty());
        push_painted_translucent(&on_screen, colour, &mut tris);
        assert_eq!(
            tris.len(),
            1,
            "one stroke is one soup, not one area per band"
        );
        assert!(tris[0].points.len().is_multiple_of(3) && tris[0].points.len() >= 6);
    }

    #[test]
    fn translucent_freehand_parts_hold_no_band_areas_or_seams() {
        let e = pencil_element();
        let theme = Theme::on_paper(None, true);
        let empty_doc = crate::scene::Document::default();
        let empty_index = geometry::Index::new(&empty_doc);
        let strokes = geometry::paths(&empty_index, &e);
        let local = super::super::ink_local(&e, &strokes, 1.0, &theme);
        let parts = freehand_parts(&local, &e, &theme, None);
        assert!(!parts.is_empty());
        for part in &parts {
            if let InkPart::Direct { areas, tris, seams } = part {
                assert!(areas.is_empty(), "translucent stroke leaves no band areas");
                assert!(seams.is_empty(), "no seam repairs without bands");
                assert!(!tris.is_empty(), "the stroke paints as triangle soup");
            }
        }
    }

    #[test]
    fn opaque_ink_still_uses_areas_and_seams() {
        let mut e = pencil_element();
        e.brush = Some(Brush::Ink);
        let theme = Theme::on_paper(None, true);
        let empty_doc = crate::scene::Document::default();
        let empty_index = geometry::Index::new(&empty_doc);
        let strokes = geometry::paths(&empty_index, &e);
        let local = super::super::ink_local(&e, &strokes, 1.0, &theme);
        let parts = freehand_parts(&local, &e, &theme, None);
        let mut saw_area = false;
        for part in &parts {
            if let InkPart::Direct { areas, tris, .. } = part {
                saw_area |= !areas.is_empty();
                assert!(tris.is_empty(), "opaque ink needs no triangle soup");
            }
        }
        assert!(saw_area, "opaque ink still triangulates into areas");
    }
}

#[cfg(test)]
mod hand_tests {
    use super::*;

    #[test]
    fn mine_is_the_taught_hand_and_the_others_are_not_changed() {
        let taught = HandProfile {
            wobble: 4.0,
            ..ink::profile(Hand::Loose)
        };
        assert_eq!(hand_profile(Hand::Mine, Some(&taught)), taught);
        assert_eq!(hand_profile(Hand::Mine, None), ink::profile(Hand::Mine));
        assert_eq!(
            hand_profile(Hand::Loose, Some(&taught)),
            ink::profile(Hand::Loose)
        );
    }

    #[test]
    fn pencil_with_pressure_stays_translucent_triangle_soup_and_scales_opacity() {
        let mut light = Element::new("freehand", 0.0, 0.0);
        light.points = vec![[0.0, 0.0], [50.0, 0.0], [100.0, 0.0]];
        light.time_ms = vec![0, 16, 32];
        light.pressure = vec![0.1, 0.1, 0.1];
        light.brush = Some(Brush::Pencil);
        light.style.stroke_width = 8.0;

        let mut heavy = light.clone();
        heavy.pressure = vec![0.95, 0.95, 0.95];

        let theme = Theme::on_paper(None, false);
        let empty_doc = crate::scene::Document::default();
        let empty_index = geometry::Index::new(&empty_doc);
        let strokes = geometry::paths(&empty_index, &light);
        let local = super::super::ink_local(&light, &strokes, 1.0, &theme);

        let alpha_of = |el: &Element| -> f32 {
            let parts = freehand_parts(&local, el, &theme, None);
            let mut alpha = None;
            for part in &parts {
                if let InkPart::Direct {
                    areas, tris, seams, ..
                } = part
                {
                    assert!(
                        areas.is_empty(),
                        "translucent pencil must not use band areas"
                    );
                    assert!(seams.is_empty(), "translucent pencil must not use seams");
                    assert!(!tris.is_empty());
                    alpha = Some(tris[0].color.a);
                }
            }
            alpha.expect("tris")
        };

        assert!(alpha_of(&heavy) > alpha_of(&light));
    }

    #[test]
    fn element_smooth_none_matches_true_and_false_differs() {
        let mut base = Element::new("freehand", 0.0, 0.0);
        base.points = vec![[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [40.0, 20.0]];
        base.time_ms = vec![0, 16, 32, 48];
        base.brush = Some(Brush::Ink);
        base.style.stroke_width = 4.0;

        let poly = |smooth: Option<bool>| {
            let mut e = base.clone();
            e.smooth = smooth;
            ink_stroke(&e, Brush::Ink, &ink::profile(Hand::Clean), 4.0, "s").outline_polygon()
        };
        assert_eq!(poly(None), poly(Some(true)));
        assert_ne!(poly(Some(false)), poly(Some(true)));
    }
}

#[cfg(test)]
mod ink_cache_prewarm_tests {
    use super::*;

    fn freehand(id: &str, x: f32) -> Element {
        let mut e = Element::new("freehand", x, 0.0);
        e.id = id.into();
        (e.w, e.h) = (50.0, 20.0);
        e.points = vec![[0.0, 0.0], [10.0, 5.0], [20.0, 0.0]];
        e.brush = Some(Brush::Ink);
        e.hand = Some(Hand::Sketch);
        e.style.stroke_width = 3.0;
        e
    }

    /// The key tile rendering computes for `e` at `zoom`, through the shared `ink_local`.
    fn render_key(e: &Element, zoom: f32, theme: &Theme) -> u64 {
        let empty_doc = crate::scene::Document::default();
        let empty_index = geometry::Index::new(&empty_doc);
        let strokes = if e.kind == "freehand" {
            geometry::paths(&empty_index, e)
        } else {
            Vec::new()
        };
        let local = super::super::ink_local(e, &strokes, zoom, theme);
        ink_key(e, &local, theme, None)
    }

    #[test]
    fn ink_cache_evicts_lru_batch_past_entry_limit_instead_of_clearing_all() {
        for key in 0..INK_SHAPE_LIMIT as u64 {
            let _ = cached_ink(key, Vec::new);
        }
        // Refreshing the oldest entry makes it the most recently used, so the batch the next
        // insert triggers must spare it (and keep the other 7/8) rather than clearing all.
        let _ = cached_ink(0, || panic!("a hit must not build"));
        let before = ink_builds();
        let _ = cached_ink(0, || panic!("a hit must not build"));
        assert_eq!(ink_builds(), before, "hits never rebuild");
        let _ = cached_ink(INK_SHAPE_LIMIT as u64, Vec::new);
        let len = INK_SHAPES.with_borrow(|cache| cache.entries.len());
        assert_eq!(len, INK_SHAPE_LIMIT - INK_SHAPE_LIMIT / 8);
        assert!(ink_cache_peek(0), "touched entry survives eviction");
        assert!(
            ink_cache_peek(INK_SHAPE_LIMIT as u64),
            "just-built entry survives"
        );
        assert!(
            !ink_cache_peek(1),
            "least-recently-used entry is evicted first"
        );
    }

    #[test]
    fn ink_cache_evicts_by_estimated_bytes_before_the_entry_limit() {
        // One entry owns ~300k soup points (~2.4 MB estimated), so the byte bound binds with
        // only a few dozen entries resident, long before the 8192 entry limit.
        let big_parts = || {
            vec![InkPart::Direct {
                areas: Vec::new(),
                tris: vec![TrisPiece {
                    points: vec![[0.0, 0.0]; 300_000],
                    bounds: [0.0, 0.0, 1.0, 1.0],
                    color: Color {
                        r: 1.0,
                        g: 1.0,
                        b: 1.0,
                        a: 1.0,
                    },
                }],
                seams: Vec::new(),
            }]
        };
        for key in 0..30_u64 {
            let _ = cached_ink(10_000 + key, big_parts);
        }
        let (len, bytes) = INK_SHAPES.with_borrow(|cache| (cache.entries.len(), cache.bytes));
        assert!(
            bytes <= INK_SHAPE_BYTES_LIMIT,
            "estimated bytes stay bounded: {bytes}"
        );
        assert!(
            len < 64,
            "byte bound binds far below the entry limit: {len}"
        );
        assert!(
            bytes > INK_SHAPE_BYTES_LIMIT * 3 / 4,
            "eviction keeps a resident batch instead of clearing to empty: {bytes}"
        );
        assert!(!ink_cache_peek(10_000), "oldest big entry evicted");
        assert!(ink_cache_peek(10_029), "newest big entry kept");
    }

    #[test]
    fn prewarm_plan_scans_once_orders_nearest_first_and_progresses_on_zero_budget() {
        let theme = Theme::on_paper(None, true);
        // Ordering: the first entry a zero-budget plan builds is the nearest element's.
        let mut ordered = crate::scene::Document::default();
        for i in 0..40 {
            ordered
                .elements
                .push(freehand(&format!("plan-ord-{i}"), i as f32 * 200.0));
        }
        let builds0 = ink_builds();
        let mut plan = InkPrewarmPlan::new();
        for _ in 0..10 {
            plan.advance(
                &ordered,
                [0.0, 0.0],
                &theme,
                None,
                1.0,
                std::time::Duration::ZERO,
            );
            if ink_builds() > builds0 {
                break;
            }
        }
        assert!(ink_builds() > builds0, "zero budget still builds");
        assert!(
            ink_cache_peek(render_key(&ordered.elements[0], 1.0, &theme)),
            "nearest element built first"
        );
        assert!(
            !ink_cache_peek(render_key(&ordered.elements[39], 1.0, &theme)),
            "farthest element not built yet"
        );

        // Completeness over many zero-budget ticks, including a non-zoom-free marker fill and
        // a hand shape (whose planned keys go through `ink_local`, exactly as rendering does).
        let mut doc = crate::scene::Document::default();
        for i in 0..40 {
            doc.elements
                .push(freehand(&format!("plan-full-{i}"), i as f32 * 200.0));
        }
        let mut marker = Element::new("freehand", 300.0, 80.0);
        marker.id = "plan-marker".into();
        (marker.w, marker.h) = (160.0, 120.0);
        marker.points = vec![
            [0.0, 0.0],
            [160.0, 0.0],
            [160.0, 120.0],
            [0.0, 120.0],
            [0.0, 0.0],
        ];
        marker.closed = true;
        marker.brush = Some(Brush::Ink);
        marker.hand = Some(Hand::Sketch);
        marker.style.fill = "#ef7f27".into();
        marker.style.fill_style = FillStyle::Marker;
        doc.elements.push(marker);
        let mut hand_rect = Element::new("rect", 620.0, 80.0);
        hand_rect.id = "plan-hand-rect".into();
        (hand_rect.w, hand_rect.h) = (160.0, 90.0);
        hand_rect.hand = Some(Hand::Sketch);
        hand_rect.style.fill = "#f2e8d5".into();
        hand_rect.style.stroke = "#3a241a".into();
        doc.elements.push(hand_rect);

        let scanned0 = ink_prewarm_scanned();
        let mut plan = InkPrewarmPlan::new();
        let mut ticks = 0usize;
        while plan.advance(
            &doc,
            [0.0, 0.0],
            &theme,
            None,
            1.0,
            std::time::Duration::ZERO,
        ) {
            ticks += 1;
            assert!(ticks < 250, "zero-budget ticks must progress and terminate");
        }
        assert_eq!(
            ink_prewarm_scanned() - scanned0,
            doc.elements.len(),
            "each element scanned exactly once across all ticks"
        );
        for e in &doc.elements {
            assert!(
                ink_cache_peek(render_key(e, 1.0, &theme)),
                "planned key for {} is resident at its render key",
                e.id
            );
        }
    }

    #[test]
    fn prewarm_plan_stops_at_soft_cap_without_scanning_when_oversize() {
        let theme = Theme::on_paper(None, true);
        for key in 0..INK_SHAPE_LIMIT as u64 {
            let _ = cached_ink(50_000 + key, Vec::new);
        }
        let mut doc = crate::scene::Document::default();
        for i in 0..5 {
            doc.elements
                .push(freehand(&format!("plan-soft-{i}"), i as f32 * 100.0));
        }
        let scanned0 = ink_prewarm_scanned();
        let builds0 = ink_builds();
        let mut plan = InkPrewarmPlan::new();
        assert!(
            !plan.advance(
                &doc,
                [0.0, 0.0],
                &theme,
                None,
                1.0,
                std::time::Duration::from_secs(5),
            ),
            "oversize cache reports done immediately instead of looping"
        );
        assert_eq!(ink_prewarm_scanned(), scanned0, "no scan spent at the cap");
        assert_eq!(ink_builds(), builds0, "no entry built at the cap");
    }
}

#[cfg(test)]
mod source_ink_key_tests {
    use super::*;

    #[test]
    fn a_source_child_freehand_key_depends_on_the_parent_wrapper_zoom_and_box() {
        let mut e = Element::new("freehand", 0.0, 0.0);
        e.id = "shape/part-0".into();
        e.w = 100.0;
        e.h = 50.0;
        e.d = Some("M0 0 L100 50".into());
        e.closed = false;
        e.style.fill = "transparent".into();
        e.style.fill_style = crate::scene::FillStyle::None;
        e.style.stroke = "auto".into();
        e.style.stroke_width = 2.0;
        assert!(zoom_free(&e), "a label-free solid stroke is zoom-free");
        let theme = Theme::on_paper(None, false);
        let key = |zoom: f32, origin: [f32; 2], size: [f32; 2]| {
            // A source expansion passes a wrapper local (`unit_flag` false) even for this kind.
            ink_key_parts(&e, false, zoom, 0, size, origin, false, &theme, None)
        };
        let a = key(1.0, [10.0, 20.0], [104.0, 54.0]);
        let b = key(2.0, [10.0, 20.0], [204.0, 104.0]);
        let c = key(1.0, [50.0, 60.0], [104.0, 54.0]);
        assert_ne!(a, b, "the wrapper zoom changes the drawn placement");
        assert_ne!(a, c, "the wrapper origin changes the drawn placement");
        // A top-level zoom-free wrapper draws in world units, so zoom/size/origin cancel out.
        assert_eq!(
            ink_key_parts(
                &e,
                true,
                1.0,
                0,
                [0.0, 0.0],
                [0.0, 0.0],
                false,
                &theme,
                None,
            ),
            ink_key_parts(
                &e,
                true,
                2.0,
                0,
                [9.0, 9.0],
                [4.0, 4.0],
                false,
                &theme,
                None,
            )
        );
    }
}
