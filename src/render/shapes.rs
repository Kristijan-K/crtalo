//! Outlines, strokes, fills, connectors and heads as Rune shapes.
use super::{Local, Theme, fill, text};
use crate::geometry::{self, Point};
use crate::scene::{Dash, Element, FillStyle};
use rune::{Area, Color, El, FillRule, LineCap, Path, Shape, canvas, el};

/// Smallest distance between drawn points, in screen points.
const STEP: f32 = 0.35;
const MAX_DASHES: f32 = 4_000.0;

/// The drawn width of a stroke, or `None` when there is no line.
pub fn line_width(e: &Element, zoom: f32) -> Option<f32> {
    (e.style.stroke_width > 0.0).then(|| (e.style.stroke_width * zoom).max(0.7))
}

/// A canvas the size of the element's wrapper. Translucent colours fade the whole canvas once, so
/// overlapping pieces do not double up.
pub(super) fn layer(local: &Local, color: Color, build: impl FnOnce(Color) -> Shape) -> Option<El> {
    if color.a <= 0.0 {
        return None;
    }
    let shape = build(color.alpha(1.0));
    (!shape.is_empty()).then(|| {
        if local.unit {
            // World units under a view box: the canvas fills its wrapper, which the zoom sizes.
            canvas(shape.view_box(local.size[0], local.size[1]))
                .w_full()
                .h_full()
                .absolute(0.0, 0.0)
                .layer_opacity(color.a)
        } else {
            canvas(shape)
                .size(local.size[0], local.size[1])
                .absolute(0.0, 0.0)
                .layer_opacity(color.a)
        }
    })
}

/// The spacing and width of the parallel marker strokes a plain (not hand-drawn) marker lays.
const MARKER_GAP: f32 = 9.0;
const MARKER_WIDTH: f32 = 10.0;

/// A closed region under `FillStyle::Solid`, as shape ops. `convex` skips the
/// self-intersection split; everything else is filled through [`fill`], which also repairs the
/// seams between the polygons it decomposes a region into.
pub(super) fn solid(mut shape: Shape, regions: &[Vec<Point>], convex: bool, color: Color) -> Shape {
    if convex {
        for r in regions {
            shape = fill_polygon(shape, r.clone(), color);
        }
        return shape;
    }
    let filled = fill::fill(regions);
    for [a, b] in filled.seams {
        shape = shape.line(a, b, 1.6, LineCap::Butt, color);
    }
    for polygon in filled.polygons {
        shape = fill_polygon(shape, polygon, color);
    }
    shape
}

/// Colour a closed region given in wrapper coordinates.
pub(super) fn region(
    local: &Local,
    e: &Element,
    regions: &[Vec<Point>],
    convex: bool,
    color: Color,
) -> Option<El> {
    let zoom = local.zoom;
    match e.style.fill_style {
        FillStyle::None => None,
        FillStyle::Solid => layer(local, color, |color| {
            solid(Shape::new(), regions, convex, color)
        }),
        style => {
            let marker = style == FillStyle::Marker;
            let (gap, width) = if marker {
                (MARKER_GAP, MARKER_WIDTH)
            } else {
                (7.0, 1.6)
            };
            let (wash, marker_alpha) = crate::ink::fill::marker_opacities(color.a);
            let angle = e.style.fill_angle.unwrap_or(-45.0);
            let mut overflow = false;
            let marks = layer(
                local,
                color.alpha(if marker { marker_alpha } else { color.a }),
                |color| {
                    let mut shape = Shape::new();
                    for [a, b] in fill::hatch(regions, gap * zoom, angle) {
                        if marker {
                            // Shortening a centreline by half the width along the line is not enough
                            // at a sloping or curved edge. Intersect the actual round-capped mark.
                            let mark = fill::capsule(a, b, width * zoom * 0.5);
                            match clipped(shape, regions, &mark, color) {
                                Ok(next) => shape = next,
                                Err(_) => {
                                    overflow = true;
                                    return Shape::new();
                                }
                            }
                            continue;
                        }
                        // Round ends stay inside the outline.
                        let (reach, half) = ((b[0] - a[0]).hypot(b[1] - a[1]), width * zoom / 2.0);
                        if reach <= half * 2.0 {
                            continue;
                        }
                        let k = half / reach;
                        let mix = |p: Point, q: Point| {
                            [p[0] + (q[0] - p[0]) * k, p[1] + (q[1] - p[1]) * k]
                        };
                        let (a, b) = (mix(a, b), mix(b, a));
                        shape = shape.line(a, b, width * zoom, LineCap::Round, color);
                    }
                    shape
                },
            );
            if !marker {
                return marks;
            }
            if overflow {
                // Too intricate to clip: the region itself, as one solid wash, rather than nothing.
                return layer(local, color.alpha(marker_alpha), |color| {
                    solid_wash(Shape::new(), regions, color)
                });
            }
            let under = regions.first().and_then(|_| {
                layer(local, color.alpha(wash), |color| {
                    wash_area(Shape::new(), regions, color)
                })
            });
            let children: Vec<El> = under.into_iter().chain(marks).collect();
            (!children.is_empty()).then(|| {
                el().size(local.size[0], local.size[1])
                    .absolute(0.0, 0.0)
                    .children(children)
            })
        }
    }
}

/// Paint a clipped mark and repair the antialiased seams between its decomposed polygons. Seam
/// repairs are themselves clipped: drawing ordinary wide lines would leak at the boundary again.
/// Fails when the clipping budget is exceeded, so the caller can paint something else.
pub(super) fn clipped(
    mut shape: Shape,
    region: &[Vec<Point>],
    mark: &[Point],
    color: Color,
) -> Result<Shape, fill::Exceeded> {
    for polygon in fill::clipped(region, mark, 0.8)? {
        shape = fill_polygon(shape, polygon, color);
    }
    Ok(shape)
}

/// Each marker pass, clipped to `region`, as a layer of its own. `None` when any pass exceeds the
/// clipping budget, so the caller paints the region as one solid wash instead of dropping passes.
pub(super) fn clipped_passes(
    local: &Local,
    region: &[Vec<Point>],
    passes: &[Vec<Vec<Point>>],
    color: Color,
) -> Option<Vec<El>> {
    let mut out = Vec::new();
    for polygons in passes {
        let mut pieces = Vec::new();
        for polygon in polygons {
            pieces.extend(fill::clipped(region, polygon, 0.8).ok()?);
        }
        out.extend(layer(local, color, |color| {
            pieces.into_iter().fold(Shape::new(), |shape, piece| {
                fill_polygon(shape, piece, color)
            })
        }));
    }
    Some(out)
}

/// Whether a plain marker over `regions` (drawn at `zoom` as [`region`] lays it) has a mark the
/// clipping budget cannot hold, so the region falls back to a solid wash.
pub(super) fn plain_marker_overflows(regions: &[Vec<Point>], zoom: f32, angle: f32) -> bool {
    fill::hatch(regions, MARKER_GAP * zoom, angle)
        .iter()
        .any(|&[a, b]| {
            fill::clipped(
                regions,
                &fill::capsule(a, b, MARKER_WIDTH * zoom * 0.5),
                0.8,
            )
            .is_err()
        })
}

/// The whole region as one solid wash. It is its own clip, so it needs no budget: the fallback
/// for a marker whose passes cannot be clipped.
pub(super) fn solid_wash(mut shape: Shape, region: &[Vec<Point>], color: Color) -> Shape {
    for polygon in crate::ink::fill::solid_loops(region) {
        shape = fill_polygon(shape, polygon, color);
    }
    shape
}

pub(super) fn wash_area(shape: Shape, region: &[Vec<Point>], color: Color) -> Shape {
    match fill::area(region, 0.8) {
        Ok(polygons) => polygons
            .into_iter()
            .fold(shape, |shape, polygon| fill_polygon(shape, polygon, color)),
        Err(_) => solid_wash(shape, region, color),
    }
}

/// Cut a polyline into dashes.
fn dashes(points: &[Point], on: f32, off: f32) -> Option<Vec<Vec<Point>>> {
    let total = geometry::path_length(points);
    if total / (on + off) > MAX_DASHES {
        return None;
    }
    let mut out = Vec::new();
    let mut part = vec![*points.first()?];
    let (mut drawing, mut left) = (true, on);
    for w in points.windows(2) {
        let span = (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]);
        let mut done = 0.0;
        while span - done > left {
            done += left;
            let k = done / span;
            let p = [
                w[0][0] + (w[1][0] - w[0][0]) * k,
                w[0][1] + (w[1][1] - w[0][1]) * k,
            ];
            if drawing {
                part.push(p);
                out.push(std::mem::take(&mut part));
            } else {
                part = vec![p];
            }
            drawing = !drawing;
            left = if drawing { on } else { off };
        }
        left -= span - done;
        if drawing {
            part.push(w[1]);
        }
    }
    if drawing && part.len() >= 2 {
        out.push(part);
    }
    Some(out)
}

/// Add a polyline to a shape with the element's dash pattern.
fn stroke(
    shape: Shape,
    points: &[Point],
    closed: bool,
    dash: Dash,
    lw: f32,
    color: Color,
) -> Shape {
    if dash == Dash::Solid {
        return shape.stroke_with(points.to_vec(), closed, lw, LineCap::Round, color);
    }
    let mut ring = points.to_vec();
    if closed && let Some(&first) = points.first() {
        ring.push(first);
    }
    let unit = lw.max(1.0);
    let (on, off) = match dash {
        Dash::Dotted => (0.02, unit * 2.4),
        _ => (unit * 3.0 + 2.0, unit * 2.6 + 2.0),
    };
    match dashes(&ring, on, off) {
        Some(parts) => parts.into_iter().fold(shape, |shape, part| {
            shape.stroke_with(part, false, lw, LineCap::Round, color)
        }),
        None => shape.stroke_with(ring, false, lw, LineCap::Round, color),
    }
}

/// Whether an upright, solid, unbroken box is drawn as a Rune box rather than as an outline.
/// Rune's box snaps its edges to device pixels, so such a box keeps its own node in a tile and
/// cannot join a [`Shape`] batch without changing its edges.
pub(super) fn plain_box(e: &Element) -> bool {
    e.rotation == 0.0 && e.style.dash == Dash::Solid && e.style.fill_style == FillStyle::Solid
}

/// Rectangles and UI boxes.
pub fn boxed(local: &Local, e: &Element, theme: &Theme) -> Vec<El> {
    let fill = theme.fill(e);
    let ink = theme.color(&e.style.stroke);
    let lw = line_width(e, local.zoom);
    // An ordinary box is a Rune box, whose edges snap to device pixels.
    if plain_box(e) {
        let [x, y] = local.at([e.x, e.y]);
        return vec![
            el().absolute(x, y)
                .size((e.w * local.zoom).max(1.0), (e.h * local.zoom).max(1.0))
                .radius(e.style.corner_radius * local.zoom)
                .fill(fill)
                .border(lw.unwrap_or(0.0), ink),
        ];
    }
    outlined(local, e, fill, ink, lw)
}

/// The outline an ellipse, diamond or turned box fills, and the inset line it strokes. Lines sit
/// inside the bounds of boxes and ellipses, and on those of diamonds.
fn outlines(local: &Local, e: &Element) -> (Vec<Point>, Option<Vec<Point>>) {
    let tolerance = 0.06 / local.zoom;
    let shape = local.all(&geometry::outline(e, tolerance));
    if line_width(e, local.zoom).is_none() {
        return (shape, None);
    }
    let line = if e.kind == "diamond" {
        shape.clone()
    } else {
        let inset = (e.style.stroke_width / 2.0).min(e.w / 2.0).min(e.h / 2.0);
        let mut inner = e.clone();
        (inner.x, inner.y) = (e.x + inset, e.y + inset);
        (inner.w, inner.h) = (e.w - inset * 2.0, e.h - inset * 2.0);
        inner.style.corner_radius = (e.style.corner_radius - inset).max(0.0);
        local.all(&geometry::outline(&inner, tolerance))
    };
    (shape, Some(line))
}

/// An ellipse, diamond or turned box: its real outline, filled and stroked.
pub fn outlined(local: &Local, e: &Element, fill: Color, ink: Color, lw: Option<f32>) -> Vec<El> {
    let (shape, line) = outlines(local, e);
    let mut out = Vec::new();
    out.extend(region(local, e, std::slice::from_ref(&shape), true, fill));
    if let (Some(lw), Some(line)) = (lw, line) {
        out.extend(layer(local, ink, |color| {
            stroke(Shape::new(), &line, true, e.style.dash, lw, color)
        }));
    }
    out
}

/// A plain (not hand-drawn) ellipse, diamond or turned box's fill and outline, appended to an
/// opaque batch. The same [`solid`] and [`stroke`] ops [`outlined`] puts in their own layers;
/// the caller has checked that both colours paint whole.
pub(super) fn append_outlined(shape: Shape, local: &Local, e: &Element, theme: &Theme) -> Shape {
    let fill = theme.fill(e);
    let ink = theme.color(&e.style.stroke);
    let lw = line_width(e, local.zoom);
    let (outline, line) = outlines(local, e);
    let mut shape = shape;
    if e.style.fill_style == FillStyle::Solid && fill.a > 0.0 {
        shape = solid(shape, std::slice::from_ref(&outline), true, fill.alpha(1.0));
    }
    if let (Some(lw), Some(line)) = (lw, line)
        && ink.a > 0.0
    {
        shape = stroke(shape, &line, true, e.style.dash, lw, ink.alpha(1.0));
    }
    shape
}

pub fn freehand(
    local: &Local,
    e: &Element,
    theme: &Theme,
    strokes: &[Vec<Point>],
    version: u32,
) -> Vec<El> {
    let mut out = Vec::new();
    if geometry::has_fill(e, version) {
        let regions = freehand_regions(local, e, strokes);
        if !regions.is_empty() {
            out.extend(region(
                local,
                e,
                &regions,
                false,
                theme.color(&e.style.fill),
            ));
        }
    }
    if let Some(lw) = line_width(e, local.zoom) {
        out.extend(layer(local, theme.color(&e.style.stroke), |color| {
            freehand_strokes(Shape::new(), local, e, strokes, lw, color)
        }));
    }
    out
}

/// A plain freehand's fill regions in wrapper coordinates, thinned for drawing.
fn freehand_regions(local: &Local, e: &Element, strokes: &[Vec<Point>]) -> Vec<Vec<Point>> {
    geometry::regions_of(e, strokes)
        .iter()
        .map(|r| fill::thin(&local.all(r), STEP))
        .collect()
}

/// A plain freehand's strokes in wrapper coordinates, thinned and dashed.
fn freehand_strokes(
    shape: Shape,
    local: &Local,
    e: &Element,
    strokes: &[Vec<Point>],
    lw: f32,
    color: Color,
) -> Shape {
    strokes.iter().fold(shape, |shape, s| {
        let points = fill::thin(&local.all(s), STEP);
        let points = if points.len() < 2 {
            local.all(s)
        } else {
            points
        };
        stroke(shape, &points, false, e.style.dash, lw, color)
    })
}

/// A plain freehand's solid fill and stroke, appended to an opaque batch. The same
/// [`solid`] and [`stroke`] ops [`freehand`] puts in their own layers.
pub(super) fn append_freehand(
    shape: Shape,
    local: &Local,
    e: &Element,
    theme: &Theme,
    strokes: &[Vec<Point>],
    version: u32,
) -> Shape {
    let mut shape = shape;
    if geometry::has_fill(e, version) {
        let regions = freehand_regions(local, e, strokes);
        let fill = theme.color(&e.style.fill);
        if !regions.is_empty() && e.style.fill_style == FillStyle::Solid && fill.a > 0.0 {
            shape = solid(shape, &regions, false, fill.alpha(1.0));
        }
    }
    if let Some(lw) = line_width(e, local.zoom) {
        let ink = theme.color(&e.style.stroke);
        if ink.a > 0.0 {
            shape = freehand_strokes(shape, local, e, strokes, lw, ink.alpha(1.0));
        }
    }
    shape
}

/// The shaft and heads of a connector, appended to `shape` in wrapper coordinates. A label
/// leaves a gap in the shaft rather than being painted over.
fn connector_into(
    shape: Shape,
    local: &Local,
    e: &Element,
    color: Color,
    path: &[Point],
    label: Option<&text::Placed>,
) -> Shape {
    let Some(lw) = line_width(e, local.zoom) else {
        return shape;
    };
    let kinds = geometry::heads(e);
    let mut back = path.to_vec();
    back.reverse();
    let heads = [
        geometry::element_head(e, kinds[0], &back),
        geometry::element_head(e, kinds[1], path),
    ];
    let body = geometry::connector_shaft(path, kinds, [heads[0].trim, heads[1].trim]);
    let gap = label.map(|l| {
        let pad = 4.0;
        [
            l.at[0] - pad,
            l.at[1] - pad / 2.0,
            l.at[0] + l.width + pad,
            l.at[1] + l.height() + pad / 2.0,
        ]
    });
    let parts = match gap {
        // Leave room for the label rather than painting over what is behind it.
        Some(gap) => around(&body, gap),
        None if body.len() >= 2 => vec![body],
        None => Vec::new(),
    };
    let mut shape = shape;
    for part in parts {
        shape = stroke(shape, &local.all(&part), false, e.style.dash, lw, color);
    }
    for head in &heads {
        for s in &head.strokes {
            shape = shape.stroke(local.all(s), lw, color);
        }
        for f in &head.fills {
            shape = fill_polygon(shape, local.all(f), color).stroke_with(
                local.all(f),
                true,
                (lw * 0.4).min(1.5),
                LineCap::Round,
                color,
            );
        }
    }
    shape
}

pub fn connector(local: &Local, e: &Element, theme: &Theme, path: &[Point]) -> Vec<El> {
    let total = geometry::path_length(path);
    let label = text::place_on_line(e, geometry::along(path, total / 2.0));
    let mut out = Vec::new();
    if line_width(e, local.zoom).is_some() {
        out.extend(layer(local, theme.color(&e.style.stroke), |color| {
            connector_into(Shape::new(), local, e, color, path, label.as_ref())
        }));
    }
    if let Some(label) = label {
        out.push(label.el(
            local.zoom,
            theme.label(e),
            [-local.origin[0], -local.origin[1]],
        ));
    }
    out
}

/// A connector's shaft and heads, appended to an opaque batch. Its label leaves a gap, so a
/// labelled connector is not batchable and is drawn as its own element instead.
pub(super) fn append_connector(
    shape: Shape,
    local: &Local,
    e: &Element,
    theme: &Theme,
    path: &[Point],
) -> Shape {
    if e.label.is_some() || line_width(e, local.zoom).is_none() {
        return shape;
    }
    let ink = theme.color(&e.style.stroke);
    if ink.a <= 0.0 {
        return shape;
    }
    connector_into(shape, local, e, ink.alpha(1.0), path, None)
}

/// The parts of a polyline outside a rectangle `[left, top, right, bottom]`.
fn around(path: &[Point], r: [f32; 4]) -> Vec<Vec<Point>> {
    let mut out: Vec<Vec<Point>> = Vec::new();
    let mut current: Vec<Point> = Vec::new();
    for w in path.windows(2) {
        let (a, b) = (w[0], w[1]);
        let d = [b[0] - a[0], b[1] - a[1]];
        // Liang-Barsky: the stretch of this segment inside the rectangle.
        let (mut t0, mut t1) = (0.0_f32, 1.0_f32);
        let mut crosses = true;
        for (p, q) in [
            (-d[0], a[0] - r[0]),
            (d[0], r[2] - a[0]),
            (-d[1], a[1] - r[1]),
            (d[1], r[3] - a[1]),
        ] {
            if p == 0.0 {
                crosses &= q >= 0.0;
            } else if p < 0.0 {
                t0 = t0.max(q / p);
            } else {
                t1 = t1.min(q / p);
            }
        }
        if current.is_empty() {
            current.push(a);
        }
        if !crosses || t0 >= t1 {
            current.push(b);
            continue;
        }
        let at = |t: f32| [a[0] + d[0] * t, a[1] + d[1] * t];
        if t0 > 0.0 {
            current.push(at(t0));
        }
        if current.len() >= 2 {
            out.push(std::mem::take(&mut current));
        }
        current.clear();
        if t1 < 1.0 {
            current = vec![at(t1), b];
        }
    }
    if current.len() >= 2 {
        out.push(current);
    }
    out
}

/// Fills one simple polygon. Its triangles are made here, once, while the drawing is built, rather
/// than each time it is painted: `Shape::fill` triangulates at every paint, so a pan would repeat
/// that for every stroke. A polygon with fewer than three points fills nothing.
pub(super) fn fill_polygon(shape: Shape, points: Vec<Point>, color: Color) -> Shape {
    if points.len() < 3 {
        return shape;
    }
    let area = Area::new(&Path::new().polygon(points), FillRule::NonZero);
    shape.fill_area(&area, color)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dashes_cover_the_line_without_passing_its_end() {
        let line = [[0.0, 0.0], [100.0, 0.0]];
        let parts = dashes(&line, 10.0, 5.0).unwrap();
        assert_eq!(parts.len(), 7);
        assert!(parts.iter().flatten().all(|p| p[0] <= 100.001));
        assert_eq!(parts[0], [[0.0, 0.0], [10.0, 0.0]]);
        assert!(dashes(&[[0.0, 0.0], [1e6, 0.0]], 1.0, 1.0).is_none());
    }

    #[test]
    fn a_line_opens_around_its_label() {
        let parts = around(&[[0.0, 0.0], [100.0, 0.0]], [40.0, -5.0, 60.0, 5.0]);
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0], [[0.0, 0.0], [40.0, 0.0]]);
        assert!((parts[1][0][0] - 60.0).abs() < 0.01);
        assert_eq!(parts[1][1], [100.0, 0.0]);
        let clear = around(&[[0.0, 0.0], [100.0, 0.0]], [40.0, 5.0, 60.0, 15.0]);
        assert_eq!(clear.len(), 1);
        let path = [[0.0, 0.0], [50.0, 0.0], [50.0, 100.0]];
        let parts = around(&path, [40.0, 40.0, 60.0, 60.0]);
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].last(), Some(&[50.0, 40.0]));
        assert!((parts[1][0][1] - 60.0).abs() < 0.01);
    }
}
