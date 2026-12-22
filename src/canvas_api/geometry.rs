//! World-space geometry shared by the tools: rectangles, paths and stroke measurements.
use crate::scene::{Document, Element, arrow_points};
use kurbo::{Affine, BezPath, PathEl, Shape};

/// [x, y, w, h] in world units.
pub type Rect = [f32; 4];
pub type Point = [f32; 2];

pub const MAX_PATH_BYTES: usize = 20_000;
pub const MAX_STROKE_POINTS: usize = 4_000;

pub fn bounds(points: &[Point]) -> Option<Rect> {
    let mut it = points.iter();
    let first = it.next()?;
    let (mut a, mut b) = (*first, *first);
    for p in it {
        a = [a[0].min(p[0]), a[1].min(p[1])];
        b = [b[0].max(p[0]), b[1].max(p[1])];
    }
    Some([a[0], a[1], b[0] - a[0], b[1] - a[1]])
}

pub fn union(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a[0].min(b[0]), a[1].min(b[1]));
    [
        x,
        y,
        (a[0] + a[2]).max(b[0] + b[2]) - x,
        (a[1] + a[3]).max(b[1] + b[3]) - y,
    ]
}

pub fn union_all(rects: impl IntoIterator<Item = Rect>) -> Option<Rect> {
    rects.into_iter().reduce(union)
}

pub fn overlap_area(a: Rect, b: Rect) -> f32 {
    let w = (a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0]);
    let h = (a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1]);
    w.max(0.0) * h.max(0.0)
}

pub fn area(r: Rect) -> f32 {
    r[2] * r[3]
}

pub fn grow(r: Rect, by: f32) -> Rect {
    [r[0] - by, r[1] - by, r[2] + by * 2.0, r[3] + by * 2.0]
}

pub fn inside(inner: Rect, outer: Rect, slack: f32) -> bool {
    inner[0] >= outer[0] - slack
        && inner[1] >= outer[1] - slack
        && inner[0] + inner[2] <= outer[0] + outer[2] + slack
        && inner[1] + inner[3] <= outer[1] + outer[3] + slack
}

pub fn contains(r: Rect, p: Point) -> bool {
    p[0] >= r[0] && p[1] >= r[1] && p[0] <= r[0] + r[2] && p[1] <= r[1] + r[3]
}

pub fn diagonal(r: Rect) -> f32 {
    r[2].hypot(r[3])
}

pub fn round(n: f32) -> f32 {
    (n * 100.0).round() / 100.0
}

/// Whole numbers are plenty for a model reading positions back.
pub fn report(r: Rect) -> [i64; 4] {
    r.map(|n| n.round() as i64)
}

/// Parses SVG path data from an untrusted source.
pub fn parse_path(d: &str) -> Result<BezPath, String> {
    let d = d.trim();
    if d.is_empty() {
        return Err("is empty".into());
    }
    if d.len() > MAX_PATH_BYTES {
        return Err(format!(
            "must be at most {MAX_PATH_BYTES} characters; split it into several strokes"
        ));
    }
    if let Some(bad) = d.chars().find(|c| {
        !(c.is_ascii_digit()
            || c.is_ascii_whitespace()
            || "MmLlHhVvCcSsQqTtAaZz+-.,eE".contains(*c))
    }) {
        return Err(format!("{bad:?} is not SVG path data"));
    }
    if !d.starts_with(['M', 'm']) {
        return Err("must start with M".into());
    }
    let path = BezPath::from_svg(d).map_err(|e| format!("is not valid SVG path data: {e}"))?;
    if path.segments().next().is_none() {
        return Err("draws nothing".into());
    }
    let limit = f64::from(super::args::MAX_COORDINATE);
    let fits = |p: kurbo::Point| {
        p.x.is_finite() && p.y.is_finite() && p.x.abs() <= limit && p.y.abs() <= limit
    };
    let ok = path.elements().iter().all(|el| match *el {
        PathEl::MoveTo(a) | PathEl::LineTo(a) => fits(a),
        PathEl::QuadTo(a, b) => fits(a) && fits(b),
        PathEl::CurveTo(a, b, c) => fits(a) && fits(b) && fits(c),
        PathEl::ClosePath => true,
    });
    if !ok {
        return Err(format!("has coordinates beyond ±{limit}"));
    }
    Ok(path)
}

/// One pen-down stretch per subpath.
pub fn subpaths(path: &BezPath) -> Vec<BezPath> {
    let mut out: Vec<BezPath> = Vec::new();
    for el in path.elements() {
        match el {
            PathEl::MoveTo(p) => {
                let mut sub = BezPath::new();
                sub.move_to(*p);
                out.push(sub);
            }
            other => {
                // Drawing on after Z continues from the start point.
                let restart = out
                    .last()
                    .is_some_and(|s| matches!(s.elements().last(), Some(PathEl::ClosePath)));
                if restart {
                    let start = out.last().and_then(|s| match s.elements().first() {
                        Some(PathEl::MoveTo(p)) => Some(*p),
                        _ => None,
                    });
                    let mut sub = BezPath::new();
                    sub.move_to(start.unwrap_or_default());
                    out.push(sub);
                }
                if let Some(sub) = out.last_mut() {
                    sub.push(*other);
                }
            }
        }
    }
    out.retain(|s| s.segments().next().is_some());
    out
}

pub fn ends_closed(path: &BezPath) -> bool {
    matches!(path.elements().last(), Some(PathEl::ClosePath))
}

pub fn path_bounds(path: &BezPath) -> Rect {
    let b = path.bounding_box();
    [
        b.x0 as f32,
        b.y0 as f32,
        b.width() as f32,
        b.height() as f32,
    ]
}

/// Path data moved so that (x, y) becomes the origin.
pub fn local_path(path: &BezPath, x: f32, y: f32) -> String {
    let mut path = path.clone();
    path.apply_affine(Affine::translate((-f64::from(x), -f64::from(y))));
    path_text(&path)
}

pub fn path_text(path: &BezPath) -> String {
    use std::fmt::Write;
    let r = |n: f64| (n * 100.0).round() / 100.0;
    let mut out = String::new();
    for el in path.elements() {
        let _ = match *el {
            PathEl::MoveTo(a) => write!(out, "M{} {}", r(a.x), r(a.y)),
            PathEl::LineTo(a) => write!(out, "L{} {}", r(a.x), r(a.y)),
            PathEl::QuadTo(a, b) => write!(out, "Q{} {} {} {}", r(a.x), r(a.y), r(b.x), r(b.y)),
            PathEl::CurveTo(a, b, c) => write!(
                out,
                "C{} {} {} {} {} {}",
                r(a.x),
                r(a.y),
                r(b.x),
                r(b.y),
                r(c.x),
                r(c.y)
            ),
            PathEl::ClosePath => write!(out, "Z"),
        };
    }
    out
}

pub fn transform_path(d: &str, affine: Affine) -> Option<String> {
    let mut path = BezPath::from_svg(d).ok()?;
    path.apply_affine(affine);
    path.is_finite().then(|| path_text(&path))
}

pub fn flatten(path: &BezPath) -> Vec<Point> {
    let mut out: Vec<Point> = Vec::new();
    let mut start = None;
    let push = |p: kurbo::Point, out: &mut Vec<Point>| {
        if out.len() < 100_000 {
            out.push([p.x as f32, p.y as f32]);
        }
    };
    kurbo::flatten(path.elements().iter().copied(), 0.5, |el| match el {
        PathEl::MoveTo(p) => {
            start = Some(p);
            push(p, &mut out);
        }
        PathEl::LineTo(p) => push(p, &mut out),
        PathEl::ClosePath => {
            if let Some(p) = start {
                push(p, &mut out);
            }
        }
        _ => {}
    });
    out
}

/// The pen-down lines of an element in world coordinates. Bound connectors resolve
/// through their targets: both `arrow` and `line` use the resolved path when bound,
/// so moving stored coordinates alone leaves this unchanged (the no-op guard).
pub fn lines(document: &Document, e: &Element) -> Vec<Vec<Point>> {
    let world = |p: &Point| [e.x + p[0], e.y + p[1]];
    match e.kind.as_str() {
        "arrow" => vec![arrow_points(document, e)],
        "line" if e.bindings.is_some() => vec![arrow_points(document, e)],
        "freehand" | "line" => {
            if let Some(path) = e.d.as_deref().and_then(|d| BezPath::from_svg(d).ok()) {
                return subpaths(&path)
                    .iter()
                    .map(|s| flatten(s).iter().map(world).collect())
                    .collect();
            }
            if e.points.len() >= 2 {
                vec![e.points.iter().map(world).collect()]
            } else {
                vec![vec![[e.x, e.y], [e.x + e.w, e.y + e.h]]]
            }
        }
        "ellipse" => vec![
            (0..=48)
                .map(|i| {
                    let a = i as f32 * std::f32::consts::TAU / 48.0;
                    [
                        e.x + e.w * (0.5 + 0.5 * a.cos()),
                        e.y + e.h * (0.5 + 0.5 * a.sin()),
                    ]
                })
                .collect(),
        ],
        "diamond" => vec![vec![
            [e.x + e.w / 2.0, e.y],
            [e.x + e.w, e.y + e.h / 2.0],
            [e.x + e.w / 2.0, e.y + e.h],
            [e.x, e.y + e.h / 2.0],
            [e.x + e.w / 2.0, e.y],
        ]],
        "triangle" => vec![vec![
            [e.x + e.w / 2.0, e.y],
            [e.x + e.w, e.y + e.h],
            [e.x, e.y + e.h],
            [e.x + e.w / 2.0, e.y],
        ]],
        _ => vec![vec![
            [e.x, e.y],
            [e.x + e.w, e.y],
            [e.x + e.w, e.y + e.h],
            [e.x, e.y + e.h],
            [e.x, e.y],
        ]],
    }
}

pub fn element_bounds(document: &Document, e: &Element) -> Rect {
    if e.kind == "arrow" {
        return bounds(&arrow_points(document, e)).unwrap_or([e.x, e.y, e.w, e.h]);
    }
    [e.x, e.y, e.w, e.h]
}

/// Bounds with a shared index, for passes over many elements: resolving every arrow used
/// to build a fresh index of the whole document per arrow.
pub fn element_bounds_with(index: &crate::geometry::Index, e: &Element) -> Rect {
    if e.kind == "arrow" {
        return bounds(&crate::geometry::arrow_points_with(index, e))
            .unwrap_or([e.x, e.y, e.w, e.h]);
    }
    [e.x, e.y, e.w, e.h]
}

pub fn content_bounds(document: &Document) -> Option<Rect> {
    let index = crate::geometry::Index::new(document);
    union_all(
        document
            .elements
            .iter()
            .filter(|e| !e.hidden && e.kind != "scene")
            .map(|e| element_bounds_with(&index, e)),
    )
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Measure {
    pub length: f32,
    /// The longest straight run between two points.
    pub longest: f32,
    /// Sum of direction changes, in degrees.
    pub turning: f32,
    pub points: usize,
}

pub fn measure(points: &[Point]) -> Measure {
    let mut m = Measure {
        points: points.len(),
        ..Measure::default()
    };
    let mut last: Option<f32> = None;
    for pair in points.windows(2) {
        let (dx, dy) = (pair[1][0] - pair[0][0], pair[1][1] - pair[0][1]);
        let step = dx.hypot(dy);
        if step < 1e-4 {
            continue;
        }
        m.length += step;
        m.longest = m.longest.max(step);
        let angle = dy.atan2(dx).to_degrees();
        if let Some(before) = last {
            let turn = (angle - before).rem_euclid(360.0);
            m.turning += turn.min(360.0 - turn);
        }
        last = Some(angle);
    }
    m
}

pub fn distance(a: Point, b: Point) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

pub fn polygon_area(points: &[Point]) -> f32 {
    let mut sum = 0.0_f64;
    for i in 0..points.len() {
        let (a, b) = (points[i], points[(i + 1) % points.len()]);
        sum += f64::from(a[0]) * f64::from(b[1]) - f64::from(b[0]) * f64::from(a[1]);
    }
    (sum / 2.0).abs() as f32
}

/// Scanlines across a region's height at which its overlap with a shape is measured.
const OVERLAP_ROWS: usize = 128;

/// How much of `region` a shape covers: the share of the region inside the shape, and the
/// intersection over union of the two. Both are measured on horizontal scanlines, so a thin region
/// counts as well as a broad one. The region's loops fill even-odd, as an SVG path with holes does.
/// Each loop of the shape is closed and the loops are unioned, as an open stroke's fill is. None
/// when the region has no area.
pub fn overlap(region: &[Vec<Point>], shape: &[Vec<Point>]) -> Option<(f32, f32)> {
    let [_, top, _, height] = bounds(&region.concat())?;
    if height <= 0.0 {
        return None;
    }
    let step = height / OVERLAP_ROWS as f32;
    let (mut area, mut both) = (0.0_f64, 0.0_f64);
    for row in 0..OVERLAP_ROWS {
        let at = top + (row as f32 + 0.5) * step;
        let inside = spans(region, at);
        if inside.is_empty() {
            continue;
        }
        area += f64::from(span_length(&inside));
        both += f64::from(common_length(&inside, &union_spans(shape, at)));
    }
    let (area, both) = (area * f64::from(step), both * f64::from(step));
    if area <= 0.0 {
        return None;
    }
    let shape_area: f64 = shape.iter().map(|l| f64::from(polygon_area(l))).sum();
    let coverage = (both / area).min(1.0);
    let union = (area + shape_area - both).max(area);
    Some((coverage as f32, (both / union) as f32))
}

/// The x-ranges of a scanline inside the loops together, filled even-odd.
fn spans(loops: &[Vec<Point>], y: f32) -> Vec<(f32, f32)> {
    let mut xs: Vec<f32> = Vec::new();
    for points in loops.iter().filter(|p| p.len() > 1) {
        for (a, b) in points.iter().zip(points.iter().cycle().skip(1)) {
            if (a[1] > y) != (b[1] > y) {
                xs.push(a[0] + (y - a[1]) * (b[0] - a[0]) / (b[1] - a[1]));
            }
        }
    }
    xs.sort_by(f32::total_cmp);
    xs.as_chunks::<2>().0.iter().map(|&[a, b]| (a, b)).collect()
}

/// The x-ranges of a scanline inside any one loop: each loop is filled on its own, then merged.
fn union_spans(loops: &[Vec<Point>], y: f32) -> Vec<(f32, f32)> {
    let mut all: Vec<(f32, f32)> = loops
        .iter()
        .flat_map(|l| spans(std::slice::from_ref(l), y))
        .collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f32, f32)> = Vec::new();
    for (start, end) in all {
        match merged.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    merged
}

fn span_length(spans: &[(f32, f32)]) -> f32 {
    spans.iter().map(|(a, b)| b - a).sum()
}

/// The length that two sorted, non-overlapping sets of spans have in common.
fn common_length(a: &[(f32, f32)], b: &[(f32, f32)]) -> f32 {
    let (mut i, mut j, mut total) = (0, 0, 0.0);
    while i < a.len() && j < b.len() {
        let (lo, hi) = (a[i].0.max(b[j].0), a[i].1.min(b[j].1));
        if hi > lo {
            total += hi - lo;
        }
        if a[i].1 < b[j].1 {
            i += 1;
        } else {
            j += 1;
        }
    }
    total
}

/// Strokes joined end to end into one outline.
#[derive(Clone, Debug, PartialEq)]
pub struct Joined {
    pub outline: Vec<Point>,
    /// The widest gap that had to be bridged with a straight line, and the strokes it lies between
    /// (indices into the strokes given).
    pub gap: f32,
    pub between: (usize, usize),
}

/// Joins open strokes into one outline. Each join goes to the nearest free end, reversing a
/// stroke when its far end is nearer, and the outline closes back to its start. The start stroke
/// and direction are chosen so the widest gap is as small as it can be.
pub fn join(strokes: &[Vec<Point>]) -> Option<Joined> {
    let usable: Vec<usize> = (0..strokes.len())
        .filter(|&i| strokes[i].len() >= 2)
        .collect();
    let mut best: Option<Joined> = None;
    for &start in &usable {
        for flip in [false, true] {
            let candidate = join_from(strokes, &usable, start, flip);
            if best.as_ref().is_none_or(|b| candidate.gap < b.gap) {
                best = Some(candidate);
            }
        }
    }
    best
}

fn join_from(strokes: &[Vec<Point>], usable: &[usize], start: usize, flip: bool) -> Joined {
    let mut left: Vec<usize> = usable.iter().copied().filter(|&i| i != start).collect();
    let mut out = strokes[start].clone();
    if flip {
        out.reverse();
    }
    let (mut gap, mut between, mut owner) = (0.0_f32, (start, start), start);
    while !left.is_empty() {
        let tail = out[out.len() - 1];
        // (distance, position in `left`, reversed)
        let mut pick = (f32::INFINITY, 0, false);
        for (k, &i) in left.iter().enumerate() {
            let s = &strokes[i];
            for (d, reversed) in [
                (distance(tail, s[0]), false),
                (distance(tail, s[s.len() - 1]), true),
            ] {
                if d < pick.0 {
                    pick = (d, k, reversed);
                }
            }
        }
        let next = left.remove(pick.1);
        if pick.0 > gap {
            (gap, between) = (pick.0, (owner, next));
        }
        let mut part = strokes[next].clone();
        if pick.2 {
            part.reverse();
        }
        out.extend(part);
        owner = next;
    }
    let closing = distance(out[0], out[out.len() - 1]);
    if closing > gap {
        (gap, between) = (closing, (owner, start));
    }
    Joined {
        outline: out,
        gap,
        between,
    }
}

fn crosses(a: Point, b: Point, c: Point, d: Point) -> bool {
    let side = |p: Point, q: Point, r: Point| {
        (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0])
    };
    side(a, b, c) * side(a, b, d) < 0.0 && side(c, d, a) * side(c, d, b) < 0.0
}

/// Where the first crossing of two sets of lines is, looking at no more than budget segment pairs.
pub fn first_crossing(a: &[Vec<Point>], b: &[Vec<Point>], budget: &mut usize) -> Option<Point> {
    for x in a {
        let Some(xb) = bounds(x) else { continue };
        for y in b {
            let Some(yb) = bounds(y) else { continue };
            if overlap_area(grow(xb, 0.5), grow(yb, 0.5)) <= 0.0 {
                continue;
            }
            for p in x.windows(2) {
                for q in y.windows(2) {
                    if *budget == 0 {
                        return None;
                    }
                    *budget -= 1;
                    if crosses(p[0], p[1], q[0], q[1]) {
                        return Some(intersection(p[0], p[1], q[0], q[1]));
                    }
                }
            }
        }
    }
    None
}

/// Where segment ab meets the line through cd, for segments already known to cross.
fn intersection(a: Point, b: Point, c: Point, d: Point) -> Point {
    let r = [b[0] - a[0], b[1] - a[1]];
    let s = [d[0] - c[0], d[1] - c[1]];
    let denom = r[0] * s[1] - r[1] * s[0];
    let t = if denom.abs() < 1e-9 {
        0.5
    } else {
        ((c[0] - a[0]) * s[1] - (c[1] - a[1]) * s[0]) / denom
    };
    [a[0] + t * r[0], a[1] + t * r[1]]
}

/// How often two sets of lines cross, looking at no more than budget segment pairs.
pub fn crossings(a: &[Vec<Point>], b: &[Vec<Point>], budget: &mut usize) -> usize {
    let mut count = 0;
    for x in a {
        let Some(xb) = bounds(x) else { continue };
        for y in b {
            let Some(yb) = bounds(y) else { continue };
            if overlap_area(grow(xb, 0.5), grow(yb, 0.5)) <= 0.0 {
                continue;
            }
            for p in x.windows(2) {
                for q in y.windows(2) {
                    if *budget == 0 {
                        return count;
                    }
                    *budget -= 1;
                    if crosses(p[0], p[1], q[0], q[1]) {
                        count += 1;
                    }
                }
            }
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_bounds_are_tight_and_local_paths_start_at_the_box() {
        let path = parse_path("M100,200 C100,100 300,100 300,200").unwrap();
        let b = path_bounds(&path);
        assert_eq!([b[0], b[2]], [100.0, 200.0]);
        assert!(
            (b[1] - 125.0).abs() < 0.1,
            "the curve, not its control points: {b:?}"
        );
        let local = local_path(&path, b[0], b[1]);
        let again = path_bounds(&parse_path(&local).unwrap());
        assert!(again[0].abs() < 0.02 && again[1].abs() < 0.02, "{again:?}");
        assert!((again[2] - b[2]).abs() < 0.05 && (again[3] - b[3]).abs() < 0.05);
    }

    #[test]
    fn untrusted_path_data_is_refused_not_crashed_on() {
        for bad in [
            "",
            "L10 10",
            "M",
            "M0",
            "M0 0",
            "M 0 0 L",
            "M0 0 L1e400 0",
            "M0 0 X9 9",
            "M0 0 L\u{1F98A}",
            "M0 0 A0 0 0 0",
            "M0 0 L9999999 0",
            "M1e-999,--3",
        ] {
            assert!(parse_path(bad).is_err(), "{bad}");
        }
        assert!(parse_path(&format!("M0 0{}", "L1 1".repeat(6_000))).is_err());
        assert!(parse_path("M0 0 A 10 10 0 0 1 20 0").is_ok());
    }

    #[test]
    fn subpaths_become_separate_strokes() {
        let path = parse_path("M0 0 L10 0 M20 0 Q25 5 30 0 Z L40 40").unwrap();
        let parts = subpaths(&path);
        assert_eq!(parts.len(), 3);
        assert!(ends_closed(&parts[1]) && !ends_closed(&parts[0]));
        assert_eq!(flatten(&parts[0]), vec![[0.0, 0.0], [10.0, 0.0]]);
    }

    #[test]
    fn joining_reverses_strokes_and_reports_the_gap() {
        let joined = join(&[
            vec![[0.0, 0.0], [10.0, 0.0]],
            vec![[10.0, 10.0], [10.0, 1.0]],
            vec![[9.0, 10.0], [0.0, 2.0]],
        ])
        .unwrap();
        assert_eq!(joined.outline.len(), 6);
        assert_eq!(joined.outline[2], [10.0, 1.0]);
        assert!((joined.gap - 2.0).abs() < 1e-4, "{joined:?}");
    }

    #[test]
    fn joining_starts_where_the_gap_is_smallest() {
        // A square given as four strokes, the first one out of place: the closing gap must be
        // zero, not the distance from the first stroke's far end.
        let square = vec![
            vec![[100.0, 300.0], [100.0, 100.0]],
            vec![[300.0, 100.0], [300.0, 300.0]],
            vec![[100.0, 100.0], [300.0, 100.0]],
            vec![[300.0, 300.0], [100.0, 300.0]],
        ];
        let joined = join(&square).unwrap();
        assert!(joined.gap < 1e-3, "{joined:?}");
        let (lo, hi) = bounds_of(&joined.outline);
        assert!(lo[0] >= 100.0 - 1e-3 && hi[0] <= 300.0 + 1e-3);
    }

    fn bounds_of(points: &[Point]) -> (Point, Point) {
        points
            .iter()
            .fold(([f32::MAX; 2], [f32::MIN; 2]), |(lo, hi), p| {
                (
                    [lo[0].min(p[0]), lo[1].min(p[1])],
                    [hi[0].max(p[0]), hi[1].max(p[1])],
                )
            })
    }

    #[test]
    fn measures_and_crossings() {
        let m = measure(&[[0.0, 0.0], [10.0, 0.0], [10.0, 0.0], [10.0, 10.0]]);
        assert_eq!((m.length, m.longest, m.turning), (20.0, 10.0, 90.0));
        let a = [vec![[0.0, 0.0], [10.0, 10.0]]];
        let b = [
            vec![[0.0, 10.0], [10.0, 0.0]],
            vec![[50.0, 50.0], [60.0, 60.0]],
        ];
        assert_eq!(crossings(&a, &b, &mut 100), 1);
        assert_eq!(crossings(&a, &b, &mut 0), 0);
    }

    fn square(x: f32, y: f32, side: f32) -> Vec<Vec<Point>> {
        vec![vec![
            [x, y],
            [x + side, y],
            [x + side, y + side],
            [x, y + side],
        ]]
    }

    #[test]
    fn overlap_measures_coverage_and_intersection_over_union() {
        let outer = square(0.0, 0.0, 100.0);
        let (same, matched) = overlap(&outer, &outer).unwrap();
        assert!(same > 0.99 && matched > 0.99, "{same} {matched}");
        // A small square inside the big one is all covered, but is a small share of the union.
        let (inside, share) = overlap(&square(40.0, 40.0, 20.0), &outer).unwrap();
        assert!(
            inside > 0.99 && (share - 0.04).abs() < 0.01,
            "{inside} {share}"
        );
        // Half of this region lies inside.
        let (half, _) = overlap(&square(90.0, 0.0, 20.0), &outer).unwrap();
        assert!((half - 0.5).abs() < 0.02, "{half}");
        // A thin region is measured as well as a broad one.
        let (thin, _) = overlap(
            &[vec![[10.0, 50.0], [90.0, 50.0], [90.0, 52.0], [10.0, 52.0]]],
            &outer,
        )
        .unwrap();
        assert!(thin > 0.99, "{thin}");
        assert_eq!(overlap(&square(200.0, 200.0, 10.0), &outer).unwrap().0, 0.0);
        assert!(overlap(&[vec![[0.0, 0.0], [10.0, 0.0]]], &outer).is_none());
    }

    #[test]
    fn an_open_outline_fills_as_if_closed() {
        let open = vec![vec![[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]]];
        let (inside, _) = overlap(&square(40.0, 40.0, 20.0), &open).unwrap();
        assert!(inside > 0.99, "{inside}");
    }
}
