//! Hand-drawn ink for freehand strokes, their fills, and sketchy basic shapes.
//!
//! One `ink::InkStroke` per document stroke becomes one filled polygon (its painted area). Rune's
//! own fill expects a simple polygon, so a there-and-back ink outline (closed strokes trace their
//! ring in one direction then back along the other side) is decomposed the same way any other
//! self-intersecting region is, in `super::fill`, before it is drawn: still one `Shape` per stroke.
use super::shapes::layer;
use super::{Local, Theme};
use crate::geometry::{self, Point};
use crate::ink::{self, BrushLook, HandProfile, StrokeInput};
use crate::scene::{Brush, Element, FillStyle, Hand};
use rune::{Color, El, LineCap, Shape};
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

/// Most ink drawings kept at once.
///
/// One entry is one freehand stroke or one hand-drawn shape: its already painted, already
/// triangulated parts in the element's own wrapper. The same entry serves every tile the element
/// crosses, every later frame and, for a drawing that does not depend on the zoom, every zoom the
/// canvas settles at. The cache empties when full, as the expanded chart cache does.
const INK_SHAPE_LIMIT: usize = 4096;

thread_local! {
    /// Ink drawings by input key, as templates of the element's parts. Cloning a template wraps
    /// fresh nodes around the same shapes, so nothing is redrawn, filled or triangulated again.
    static INK_SHAPES: RefCell<HashMap<u64, Rc<Vec<El>>>> = RefCell::default();
}

#[cfg(test)]
thread_local! {
    /// Drawings built rather than reused, so a test can prove the cache is hit.
    static INK_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many ink drawings have actually been drawn since the process started. Tests only.
#[cfg(test)]
pub(crate) fn ink_builds() -> usize {
    INK_BUILDS.with(std::cell::Cell::get)
}

/// The key an ink drawing is cached under: the element's own fields, the theme, the zoom it is
/// drawn at, the wrapper box and its origin, and the taught hand when the element asks for it.
/// Where the element sits on the canvas is not part of it: paths are drawn in the wrapper, whose
/// own position moves with the element.
fn ink_key(e: &Element, local: &Local, theme: &Theme, mine: Option<&HandProfile>) -> u64 {
    let mut key = DefaultHasher::new();
    super::fingerprint(e, &mut key);
    let unit = zoom_free(e);
    let draw_zoom = if unit { 1.0 } else { local.zoom };
    (theme, draw_zoom.to_bits(), local.unit).hash(&mut key);
    if !unit {
        // A world-unit drawing maps its box onto the wrapper, so the fringe the box carries for
        // its zoom (and where the wrapper starts) cancels out. Only drawings measured in wrapper
        // points need them in the key.
        local.size.map(f32::to_bits).hash(&mut key);
        local.origin.map(f32::to_bits).hash(&mut key);
    }
    if e.hand == Some(Hand::Mine) {
        super::hand_bits(mine, &mut key);
    }
    key.finish()
}

/// The cached drawing under the key, built once by the closure.
fn cached_ink(key: u64, build: impl FnOnce() -> Vec<El>) -> Rc<Vec<El>> {
    INK_SHAPES.with_borrow_mut(|cache| {
        if let Some(found) = cache.get(&key) {
            return found.clone();
        }
        if cache.len() >= INK_SHAPE_LIMIT {
            cache.clear();
        }
        #[cfg(test)]
        INK_BUILDS.with(|n| n.set(n.get() + 1));
        let built = Rc::new(build());
        cache.insert(key, built.clone());
        built
    })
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
    })
}

/// A faint second pass of the same outline, offset by a stable amount, standing in for the paper
/// texture a soft pencil or brush would pick up. Cheap: one more fill of the same polygon.
fn textured(
    local: &Local,
    e: &Element,
    polygon: &[Point],
    look: &BrushLook,
    color: Color,
) -> Option<El> {
    if look.grain <= 0.03 || polygon.len() < 3 {
        return None;
    }
    let reach = look.grain * 2.4;
    let jittered: Vec<Point> = polygon
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let dx = (noise(&e.id, i * 2) - 0.5) * reach;
            let dy = (noise(&e.id, i * 2 + 1) - 0.5) * reach;
            [p[0] + dx, p[1] + dy]
        })
        .collect();
    layer(local, color.alpha(color.a * look.grain * 0.4), |color| {
        paint(Shape::new(), &jittered, color)
    })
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
    // Each pass is a layer of its own. Where two overlap the colour deepens, and paper shows
    // between them as streaks, as a felt marker leaves it. One layer for all of them would
    // composite them as a single flat tint.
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
            };
            ink::ink(&input)
                .outlines()
                .iter()
                .map(|polygon| placed(local, e, polygon))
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
fn solid_fill(shape: Shape, polygons: &[Vec<Point>], color: Color) -> Shape {
    polygons.iter().fold(shape, |shape, polygon| {
        super::shapes::fill_polygon(shape, polygon.clone(), color)
    })
}

/// The fill of a closed freehand region, drawn as a hand would colour it in: a flat wash for
/// solid, or zig-zag and parallel passes of ink for hatch and marker.
fn fill(local: &Local, e: &Element, theme: &Theme, hand: &HandProfile) -> Vec<El> {
    let style = e.style.fill_style;
    if style == FillStyle::None {
        return Vec::new();
    }
    let color = theme.color(&e.style.fill);
    if color.a <= 0.0 {
        return Vec::new();
    }
    let loops = ink::fill::region(&e.points, e.d.as_deref());
    if loops.is_empty() {
        return Vec::new();
    }
    if style == FillStyle::Solid {
        let polygons = solid_polygons(local, e, &loops);
        return layer(local, color, |color| {
            solid_fill(Shape::new(), &polygons, color)
        })
        .into_iter()
        .collect();
    }
    if style == FillStyle::Marker {
        let (region, passes) = marker_passes(local, e, hand, &loops);
        // A faint wash reaches the outline and the corners that no pass quite reaches. It is kept
        // light so the passes stay visible on top of it.
        let mut out: Vec<El> = layer(local, color.alpha(color.a * MARKER_WASH), |color| {
            super::shapes::wash_area(Shape::new(), &region, color)
        })
        .into_iter()
        .collect();
        // Clip the actual painted outline, after fitting, caps and hand motion. A region too
        // intricate for that budget is painted as one solid wash rather than losing its passes.
        let pass_colour = color.alpha(color.a * ink::MARKER_FILL.opacity);
        match super::shapes::clipped_passes(local, &region, &passes, pass_colour) {
            Some(layers) => out.extend(layers),
            None => out.extend(layer(local, pass_colour, |color| {
                super::shapes::solid_wash(Shape::new(), &region, color)
            })),
        }
        return out;
    }
    // Pen hatching: separate strokes, in the element's own hand.
    let size = e.style.stroke_width.max(2.0);
    let mut options = ink::Hatch::pen(size);
    options.angle = e.style.fill_angle.unwrap_or(options.angle);
    options.holes = loops[1..].to_vec();
    let passes: Vec<Vec<Vec<Point>>> = ink::hatch(&loops[0], &options, &e.id)
        .iter()
        .enumerate()
        .map(|(i, pass)| {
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
            };
            ink::ink(&input)
                .outlines()
                .iter()
                .map(|polygon| placed(local, e, polygon))
                .collect()
        })
        .collect();
    layer(local, color.alpha(color.a * 0.9), |color| {
        passes.iter().fold(Shape::new(), |shape, polygons| {
            polygons
                .iter()
                .fold(shape, |shape, polygon| paint(shape, polygon, color))
        })
    })
    .into_iter()
    .collect()
}

/// The painted outline polygons of one ink stroke, in wrapper coordinates.
fn stroke_polygons(
    local: &Local,
    e: &Element,
    brush: Brush,
    hand: &HandProfile,
    size: f32,
) -> Vec<Vec<Point>> {
    let stroke = ink_stroke(e, brush, hand, size, &e.id);
    stroke
        .outlines()
        .iter()
        .map(|polygon| placed(local, e, polygon))
        .collect()
}

/// Painted ink polygons, appended to `shape`.
fn paint_polygons(shape: Shape, polygons: &[Vec<Point>], color: Color) -> Shape {
    polygons
        .iter()
        .fold(shape, |shape, polygon| paint(shape, polygon, color))
}

/// A freehand element with a brush, a hand, a `d` path or recorded timing: drawn by `src/ink`.
///
/// The drawing is cached against everything it reads, so drawing the same stroke into another
/// tile, on another frame or at another zoom reuses its painted shapes, its decomposed fills
/// and their triangulations instead of running the ink engine again.
pub(super) fn freehand(
    local: &Local,
    e: &Element,
    theme: &Theme,
    mine: Option<&HandProfile>,
) -> Vec<El> {
    let key = ink_key(e, local, theme, mine);
    cached_ink(key, || freehand_parts(local, e, theme, mine))
        .as_ref()
        .clone()
}

/// The drawing itself, built once per input key.
fn freehand_parts(
    local: &Local,
    e: &Element,
    theme: &Theme,
    mine: Option<&HandProfile>,
) -> Vec<El> {
    let mut out = Vec::new();
    let hand_kind = e.hand.unwrap_or(Hand::Clean);
    let hand = hand_profile(hand_kind, mine);
    let brush = e.brush.unwrap_or(Brush::Ink);
    if geometry::has_fill(e, 2) && e.closed {
        out.extend(fill(local, e, theme, &hand));
    }
    let size = e.style.stroke_width;
    if size > 0.0 {
        let color = theme.color(&e.style.stroke);
        if color.a > 0.0 {
            let on_screen = stroke_polygons(local, e, brush, &hand, size);
            if !on_screen.is_empty() {
                let look = ink::look(brush);
                let opacity = look.opacity_on(theme.dark);
                out.extend(layer(local, color.alpha(color.a * opacity), |color| {
                    paint_polygons(Shape::new(), &on_screen, color)
                }));
                for polygon in &on_screen {
                    out.extend(textured(local, e, polygon, &look, color));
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
        let color = theme.color(&e.style.fill);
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
    cached_ink(key, || hand_shape_parts(local, e, theme, mine))
        .as_ref()
        .clone()
}

/// The drawing itself, built once per input key.
fn hand_shape_parts(
    local: &Local,
    e: &Element,
    theme: &Theme,
    mine: Option<&HandProfile>,
) -> Vec<El> {
    let kind = match e.kind.as_str() {
        "rect" | "ui_button" | "ui_input" | "ui_card" | "ui_modal" | "ui_navbar" => {
            ink::outline::Shape::Rect
        }
        "ellipse" => ink::outline::Shape::Ellipse,
        "diamond" => ink::outline::Shape::Diamond,
        _ => return super::shapes::boxed(local, e, theme),
    };
    let hand = hand_profile(e.hand.unwrap_or(Hand::Sketch), mine);
    // Ink is generated in world units and then scaled by `placed`; do not scale it twice.
    let lw = (e.style.stroke_width > 0.0).then_some(e.style.stroke_width);
    let fill_color = theme.fill(e);
    let ink_color = theme.color(&e.style.stroke);
    let outline = local.all(&geometry::outline(e, 0.06 / local.zoom));
    let mut out: Vec<El> = if matches!(e.style.fill_style, FillStyle::Marker | FillStyle::Hatch) {
        let mut region = e.clone();
        region.x = 0.0;
        region.y = 0.0;
        region.rotation = 0.0;
        let points = geometry::outline(&region, 0.06);
        region.x = e.x;
        region.y = e.y;
        region.rotation = e.rotation;
        region.points = points;
        fill(local, &region, theme, &hand).into_iter().collect()
    } else {
        super::shapes::region(local, e, std::slice::from_ref(&outline), true, fill_color)
            .into_iter()
            .collect()
    };
    let Some(lw) = lw else { return out };
    if ink_color.a <= 0.0 {
        return out;
    }
    let sides = ink::outline::outline(kind, e.w, e.h, e.style.corner_radius);
    let opacity = ink::look(e.brush.unwrap_or(Brush::Ink)).opacity_on(theme.dark);
    out.extend(layer(
        local,
        ink_color.alpha(ink_color.a * opacity),
        |color| {
            sides
                .iter()
                .enumerate()
                .fold(Shape::new(), |shape, (i, side)| {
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
                    };
                    let polygon = ink::ink(&input).outline_polygon();
                    paint(shape, &placed(local, e, &polygon), color)
                })
        },
    ));
    out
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
}
