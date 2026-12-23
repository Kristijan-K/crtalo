//! Where everything in a document really is, in world coordinates.
//!
//! Rendering, hit-testing, bounds and replay all read this one description, so what is drawn,
//! what is clickable and where connectors attach cannot drift apart. No Rune types.
use crate::scene::{Align, Anchor, Arrowhead, Document, Element, Font, LineJump, Route, Style};
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};

pub type Point = [f32; 2];

/// Points kept from one flattened path.
const MAX_PATH_POINTS: usize = 50_000;
/// Lines drawn on one code card.
const MAX_CODE_LINES: usize = 400;
/// How far a connector leaves a shape before it may turn.
const STUB: f32 = 20.0;

pub const TITLE_BAR: f32 = 36.0;
pub const FRAME_TITLE: f32 = 22.0;

/// The soft shadow of code cards and elevated UI boxes, in points: a downward offset, a CSS blur
/// (twice the Gaussian's σ) and the opacity of black. The canvas and the vector exports both draw
/// it from here, so every picture of a drawing agrees.
pub const CARD_SHADOW: (f32, f32, f32) = (2.0, 10.0, 0.12);

/// Element lookup by ID for one pass over a document.
pub struct Index<'a> {
    elements: HashMap<&'a str, &'a Element>,
    version: u32,
    document: &'a Document,
    /// Connectors whose jumps were already resolved for this index. Built lazily, so a document
    /// with no line jumps pays nothing beyond one reference for it.
    jumps: RefCell<Option<HashMap<String, Vec<Vec<Point>>>>>,
}

impl<'a> Index<'a> {
    pub fn new(document: &'a Document) -> Self {
        Self {
            version: document.version,
            document,
            elements: document
                .elements
                .iter()
                .map(|e| (e.id.as_str(), e))
                .collect(),
            jumps: RefCell::new(None),
        }
    }
    pub fn get(&self, id: &str) -> Option<&'a Element> {
        self.elements.get(id).copied()
    }
}

pub fn centre(e: &Element) -> Point {
    [e.x + e.w / 2.0, e.y + e.h / 2.0]
}

/// `p` turned clockwise by `degrees` around `about`.
pub fn rotate(p: Point, about: Point, degrees: f32) -> Point {
    if degrees == 0.0 {
        return p;
    }
    let (sin, cos) = degrees.to_radians().sin_cos();
    let (x, y) = (p[0] - about[0], p[1] - about[1]);
    [about[0] + x * cos - y * sin, about[1] + x * sin + y * cos]
}

fn turned(e: &Element, p: Point) -> Point {
    rotate(p, centre(e), e.rotation)
}

fn distance(a: Point, b: Point) -> f32 {
    (b[0] - a[0]).hypot(b[1] - a[1])
}

pub fn is_path(e: &Element) -> bool {
    matches!(e.kind.as_str(), "line" | "arrow" | "freehand")
}

pub fn is_connector(e: &Element) -> bool {
    matches!(e.kind.as_str(), "line" | "arrow")
}

/// The element indices in painting order: document order, with a frame pulled behind its
/// first child.
pub fn draw_order(document: &Document) -> Vec<usize> {
    let at: HashMap<&str, usize> = document
        .elements
        .iter()
        .enumerate()
        .filter(|(_, e)| matches!(e.kind.as_str(), "frame" | "lane"))
        .map(|(i, e)| (e.id.as_str(), i))
        .collect();
    let mut placed = vec![false; document.elements.len()];
    let mut seen = vec![0usize; document.elements.len()];
    let mut order = Vec::with_capacity(document.elements.len());
    for (i, element) in document.elements.iter().enumerate() {
        // The frames this element sits in, outermost last. A cycle ends at the first repeat.
        let mut chain = Vec::new();
        let mut parent = element.parent.as_deref();
        while let Some(&frame) = parent.and_then(|id| at.get(id)) {
            if frame == i || placed[frame] || seen[frame] == i + 1 {
                break;
            }
            seen[frame] = i + 1;
            chain.push(frame);
            parent = document.elements[frame].parent.as_deref();
        }
        for frame in chain.into_iter().rev().chain([i]) {
            if !placed[frame] {
                placed[frame] = true;
                order.push(frame);
            }
        }
    }
    order
}

/// The outline of an ellipse or diamond, or the (rounded) box of anything else, as one closed
/// polygon. `tolerance` is the largest allowed distance from the true curve.
pub fn outline(e: &Element, tolerance: f32) -> Vec<Point> {
    let points = match e.kind.as_str() {
        "ellipse" => ellipse(centre(e), [e.w / 2.0, e.h / 2.0], tolerance),
        "diamond" => {
            let c = centre(e);
            vec![
                [c[0], e.y],
                [e.x + e.w, c[1]],
                [c[0], e.y + e.h],
                [e.x, c[1]],
            ]
        }
        "triangle" => vec![
            [e.x + e.w / 2.0, e.y],
            [e.x + e.w, e.y + e.h],
            [e.x, e.y + e.h],
        ],
        "shape" | "frame" if e.shape.is_some() => crate::shape::outline_rings(e)
            .and_then(|(rings, _)| {
                rings.first().map(|ring| {
                    ring.iter()
                        .map(|p| [e.x + p[0], e.y + p[1]])
                        .collect::<Vec<Point>>()
                })
            })
            .unwrap_or_else(|| {
                rounded_rect([e.x, e.y, e.w, e.h], e.style.corner_radius, tolerance)
            }),
        _ => rounded_rect([e.x, e.y, e.w, e.h], e.style.corner_radius, tolerance),
    };
    points.into_iter().map(|p| turned(e, p)).collect()
}

fn arc_steps(radius: f32, sweep: f32, tolerance: f32) -> usize {
    if radius <= tolerance {
        return 1;
    }
    let step = 2.0 * (1.0 - tolerance / radius).clamp(-1.0, 1.0).acos();
    ((sweep / step.max(0.01)).ceil() as usize).clamp(1, 360)
}

pub fn ellipse(c: Point, r: Point, tolerance: f32) -> Vec<Point> {
    let n = arc_steps(r[0].max(r[1]), std::f32::consts::TAU, tolerance).max(12);
    (0..n)
        .map(|i| {
            let (sin, cos) = (i as f32 / n as f32 * std::f32::consts::TAU).sin_cos();
            [c[0] + r[0] * cos, c[1] + r[1] * sin]
        })
        .collect()
}

pub fn rounded_rect([x, y, w, h]: [f32; 4], radius: f32, tolerance: f32) -> Vec<Point> {
    let r = radius.min(w / 2.0).min(h / 2.0).max(0.0);
    if r < 0.01 {
        return vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h]];
    }
    let n = arc_steps(r, std::f32::consts::FRAC_PI_2, tolerance);
    let corners = [
        ([x + w - r, y + r], -90.0f32),
        ([x + w - r, y + h - r], 0.0),
        ([x + r, y + h - r], 90.0),
        ([x + r, y + r], 180.0),
    ];
    corners
        .into_iter()
        .flat_map(|(c, from)| {
            (0..=n).map(move |i| {
                let (sin, cos) = (from + 90.0 * i as f32 / n as f32).to_radians().sin_cos();
                [c[0] + r * cos, c[1] + r * sin]
            })
        })
        .collect()
}

/// The strokes of a freehand, line or arrow exactly as they are drawn. Every stroke has at least
/// two points: a one-point freehand dot is a zero-length stroke at its true point. An arrow with a
/// milestone end that does not resolve has none.
pub fn paths(index: &Index, e: &Element) -> Vec<Vec<Point>> {
    if e.kind != "freehand" {
        let path = connector(index, e);
        return if path.is_empty() {
            Vec::new()
        } else {
            vec![path]
        };
    }
    let mut strokes: Vec<Vec<Point>> = e.d.as_deref().map(svg_path).unwrap_or_default();
    if strokes.is_empty()
        && let Some(d) = e.d.as_deref()
        && let Ok(flat) = crate::ink::path::flatten(d, 0.15)
    {
        // `svg_path` drops a lone move, but the ink engine draws it as a dot at that point, so
        // geometry (bounds, hit-testing, culling) must see the same dot. A mixed path keeps the
        // strokes above and drops its lone moves, exactly as the ink engine does. The fallback
        // keeps svg_path's 1e6 coordinate cap (ink allows up to 1e7): larger coordinates stay
        // rejected rather than re-entering through this path.
        strokes = flat
            .into_iter()
            .map(|s| s.points)
            .filter(|p| {
                !p.is_empty()
                    && p.iter()
                        .flatten()
                        .all(|n| n.is_finite() && n.abs() <= 1_000_000.0)
            })
            .collect();
    }
    for p in strokes.iter_mut().flatten() {
        *p = turned(e, [e.x + p[0], e.y + p[1]]);
    }
    if strokes.is_empty() {
        strokes = vec![raw_points(e)];
    }
    // Keep the at-least-two-points invariant consumers rely on: a dot is `[p, p]`.
    for stroke in &mut strokes {
        if stroke.len() == 1 {
            let p = stroke[0];
            stroke.push(p);
        }
    }
    if e.closed {
        for stroke in &mut strokes {
            if stroke.len() >= 3 {
                let first = stroke[0];
                if stroke[stroke.len() - 1] != first {
                    stroke.push(first);
                }
            }
        }
    }
    strokes
}

// Line jumps

/// Radius of a bridge hop or half-gap, in world units. Stroke width can widen it.
const JUMP_RADIUS: f32 = 8.0;
/// Extra clear space kept between a jump and any join or endpoint of either line.
const JUMP_CLEARANCE: f32 = 4.0;
/// Segments whose endpoints differ by no more than this on one axis are orthogonal.
const ORTHO_EPS: f32 = 1e-3;
/// Polyline pieces in one side of a bridge hop.
const BRIDGE_STEPS: usize = 12;

fn jump_radius(stroke_width: f32) -> f32 {
    JUMP_RADIUS.max(stroke_width.abs() * 2.0 + 2.0)
}

fn visible_connector(e: &Element) -> bool {
    is_connector(e)
        && !e.hidden
        && e.style.opacity > 0.0
        && e.style.stroke_width > 0.0
        && e.style.stroke != "transparent"
}

fn wants_jump(e: &Element) -> bool {
    e.style.line_jump != LineJump::None
}

#[derive(Clone, Copy, Debug)]
struct OrthSeg {
    segment: usize,
    horizontal: bool,
    a: Point,
    b: Point,
    min_x: f32,
    max_x: f32,
    min_y: f32,
    max_y: f32,
}

#[derive(Clone, Copy, Debug)]
struct JumpEvent {
    segment: usize,
    /// Distance from the segment's start to the crossing.
    t: f32,
}

fn orth_segments(path: &[Point]) -> Vec<OrthSeg> {
    let mut out = Vec::new();
    for (i, w) in path.windows(2).enumerate() {
        let (a, b) = (w[0], w[1]);
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len = dx.hypot(dy);
        if !len.is_finite() || len <= ORTHO_EPS {
            continue;
        }
        let horizontal = dy.abs() <= ORTHO_EPS;
        let vertical = dx.abs() <= ORTHO_EPS;
        if horizontal == vertical {
            continue;
        }
        out.push(OrthSeg {
            segment: i,
            horizontal,
            a,
            b,
            min_x: a[0].min(b[0]),
            max_x: a[0].max(b[0]),
            min_y: a[1].min(b[1]),
            max_y: a[1].max(b[1]),
        });
    }
    out
}

/// Where a horizontal segment and a vertical segment cross, if they do.
fn orthogonal_crossing(h: &OrthSeg, v: &OrthSeg) -> Option<Point> {
    let p = [v.a[0], h.a[1]];
    if !p[0].is_finite() || !p[1].is_finite() {
        return None;
    }
    (p[0] >= h.min_x - ORTHO_EPS
        && p[0] <= h.max_x + ORTHO_EPS
        && p[1] >= v.min_y - ORTHO_EPS
        && p[1] <= v.max_y + ORTHO_EPS)
        .then_some(p)
}

/// Distance along `seg` (from `a` towards `b`) of a point on it.
fn segment_t(seg: &OrthSeg, p: Point) -> f32 {
    let (dx, dy) = (seg.b[0] - seg.a[0], seg.b[1] - seg.a[1]);
    let len = dx.hypot(dy).max(1e-6);
    ((p[0] - seg.a[0]) * dx + (p[1] - seg.a[1]) * dy) / len
}

/// Whether `p` keeps `clearance` away from every vertex (endpoint or join) of `path`.
fn clear_of_joins(path: &[Point], p: Point, clearance: f32) -> bool {
    path.iter().all(|&v| distance(v, p) >= clearance)
}

/// Collects the jump each owning connector must draw for its crossings with the others.
/// When both connectors ask for a jump, the horizontal one owns the crossing, so exactly one
/// connector draws it and the choice does not depend on document or paint order.
fn polyline_aabb(points: &[Point]) -> [f32; 4] {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for p in points {
        min_x = min_x.min(p[0]);
        min_y = min_y.min(p[1]);
        max_x = max_x.max(p[0]);
        max_y = max_y.max(p[1]);
    }
    [min_x, min_y, max_x, max_y]
}

fn collect_jump_events(entries: &[(&Element, Vec<Point>)]) -> Vec<Vec<JumpEvent>> {
    let segments: Vec<Vec<OrthSeg>> = entries.iter().map(|(_, p)| orth_segments(p)).collect();
    let aabbs: Vec<[f32; 4]> = entries.iter().map(|(_, p)| polyline_aabb(p)).collect();
    let mut events: Vec<Vec<JumpEvent>> = vec![Vec::new(); entries.len()];
    // Only pairs with at least one jumping connector need checking. Legacy documents therefore
    // never enter this loop, and a single jumping connector is linear in the other connectors.
    let active: Vec<usize> = (0..entries.len())
        .filter(|&i| wants_jump(entries[i].0))
        .collect();
    for &i in &active {
        let ei = entries[i].0;
        let pi = &entries[i].1;
        let ai = aabbs[i];
        for j in 0..entries.len() {
            if j == i {
                continue;
            }
            let ej = entries[j].0;
            let wants_j = wants_jump(ej);
            if wants_j && j < i {
                continue;
            }
            let aj = aabbs[j];
            if ai[2] < aj[0] || aj[2] < ai[0] || ai[3] < aj[1] || aj[3] < ai[1] {
                continue;
            }
            let pj = &entries[j].1;
            for si in &segments[i] {
                for sj in &segments[j] {
                    if si.horizontal == sj.horizontal {
                        continue;
                    }
                    let (h, v) = if si.horizontal { (si, sj) } else { (sj, si) };
                    let Some(at) = orthogonal_crossing(h, v) else {
                        continue;
                    };
                    // One owner per crossing: the only requester, or the horizontal connector
                    // when both request it. That choice is independent of paint and document order.
                    let owner_is_i = !wants_j || si.horizontal;
                    let (owner_el, other_el, owner_seg, owner_idx) = if owner_is_i {
                        (ei, ej, *si, i)
                    } else {
                        (ej, ei, *sj, j)
                    };
                    let owner_r = jump_radius(owner_el.style.stroke_width);
                    let other_r = if wants_jump(other_el) {
                        jump_radius(other_el.style.stroke_width)
                    } else {
                        0.0
                    };
                    let clearance = owner_r.max(other_r) + JUMP_CLEARANCE;
                    if !clear_of_joins(pi, at, clearance) || !clear_of_joins(pj, at, clearance) {
                        continue;
                    }
                    let t = segment_t(&owner_seg, at);
                    if !t.is_finite() || t <= 0.0 {
                        continue;
                    }
                    events[owner_idx].push(JumpEvent {
                        segment: owner_seg.segment,
                        t,
                    });
                }
            }
        }
    }
    events
}

/// Sorts events along the path and drops any that would overlap an earlier jump on the same
/// segment (several connectors crossing at one point get one jump, not stacked jumps).
fn filter_events(mut events: Vec<JumpEvent>, radius: f32) -> Vec<JumpEvent> {
    events.sort_by(|a, b| a.segment.cmp(&b.segment).then_with(|| a.t.total_cmp(&b.t)));
    let mut out: Vec<JumpEvent> = Vec::new();
    for ev in events {
        if let Some(prev) = out.last()
            && prev.segment == ev.segment
            && (ev.t - prev.t).abs() < radius * 2.0 + 2.0
        {
            continue;
        }
        out.push(ev);
    }
    out
}

fn push_point(points: &mut Vec<Point>, p: Point) {
    if points.last().is_none_or(|&q| distance(q, p) > 1e-4) {
        points.push(p);
    }
}

fn lerp(a: Point, b: Point, k: f32) -> Point {
    [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k]
}

/// Rewrites the resolved connector route with its jumps. A bridge replaces the straight stretch
/// with a semicircular hop on the fixed side of its axis (up for horizontal, right for vertical);
/// a gap splits the route into separate open polylines.
fn apply_jumps(base: &[Point], e: &Element, events: &[JumpEvent]) -> Vec<Vec<Point>> {
    if base.is_empty() || events.is_empty() || e.style.line_jump == LineJump::None {
        return vec![base.to_vec()];
    }
    let radius = jump_radius(e.style.stroke_width);
    let mut pieces: Vec<Vec<Point>> = Vec::new();
    let mut current: Vec<Point> = vec![base[0]];
    let mut next_event = 0usize;
    for (segment, w) in base.windows(2).enumerate() {
        let (a, b) = (w[0], w[1]);
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len = dx.hypot(dy);
        if !len.is_finite() || len <= ORTHO_EPS {
            push_point(&mut current, b);
            continue;
        }
        let dir = [dx / len, dy / len];
        let horizontal = dy.abs() <= ORTHO_EPS && dx.abs() > ORTHO_EPS;
        let normal = if horizontal { [0.0, -1.0] } else { [1.0, 0.0] };
        while next_event < events.len() && events[next_event].segment < segment {
            next_event += 1;
        }
        let mut k = next_event;
        while k < events.len() && events[k].segment == segment {
            let ev = events[k];
            let half = radius.min(ev.t).min(len - ev.t).max(0.0);
            if half > 0.0 {
                let t0 = (ev.t - half).clamp(0.0, len);
                let t1 = (ev.t + half).clamp(0.0, len);
                let from = lerp(a, b, t0 / len);
                let to = lerp(a, b, t1 / len);
                let center = [a[0] + dir[0] * ev.t, a[1] + dir[1] * ev.t];
                match e.style.line_jump {
                    LineJump::Bridge => {
                        push_point(&mut current, from);
                        for step in 1..=BRIDGE_STEPS {
                            let angle = std::f32::consts::PI * step as f32 / BRIDGE_STEPS as f32;
                            let (sin, cos) = angle.sin_cos();
                            let p = [
                                center[0] - dir[0] * half * cos + normal[0] * half * sin,
                                center[1] - dir[1] * half * cos + normal[1] * half * sin,
                            ];
                            push_point(&mut current, p);
                        }
                        push_point(&mut current, to);
                    }
                    LineJump::Gap => {
                        push_point(&mut current, from);
                        if current.len() >= 2 {
                            pieces.push(std::mem::take(&mut current));
                        } else {
                            current.clear();
                        }
                        current.push(to);
                    }
                    LineJump::None => {}
                }
            }
            k += 1;
        }
        next_event = k;
        push_point(&mut current, b);
    }
    if current.len() >= 2 {
        pieces.push(current);
    }
    if pieces.is_empty() {
        vec![base.to_vec()]
    } else {
        pieces
    }
}

fn jumped_paths(base: Vec<Point>, e: &Element, events: Vec<JumpEvent>) -> Vec<Vec<Point>> {
    let list = filter_events(events, jump_radius(e.style.stroke_width));
    if list.is_empty() {
        return vec![base];
    }
    let pieces = apply_jumps(&base, e, &list);
    if pieces.len() == 1 && pieces[0] == base {
        vec![base]
    } else {
        let mut out = Vec::with_capacity(pieces.len() + 1);
        out.push(base);
        out.extend(pieces);
        out
    }
}

fn build_jump_cache(index: &Index) -> HashMap<String, Vec<Vec<Point>>> {
    let entries: Vec<(&Element, Vec<Point>)> = index
        .document
        .elements
        .iter()
        .filter(|e| visible_connector(e))
        .filter_map(|e| {
            let path = connector(index, e);
            (path.len() >= 2).then_some((e, path))
        })
        .collect();
    let mut events = collect_jump_events(&entries);
    let mut cache = HashMap::new();
    for (i, (e, base)) in entries.into_iter().enumerate() {
        if !wants_jump(e) {
            continue;
        }
        cache.insert(
            e.id.clone(),
            jumped_paths(base, e, std::mem::take(&mut events[i])),
        );
    }
    cache
}

fn indexed_jump_paths(index: &Index, id: &str) -> Option<Vec<Vec<Point>>> {
    {
        let cached = index.jumps.borrow();
        if let Some(cache) = cached.as_ref() {
            return cache.get(id).cloned();
        }
    }
    let cache = build_jump_cache(index);
    let found = cache.get(id).cloned();
    *index.jumps.borrow_mut() = Some(cache);
    found
}

/// The paths a drawing uses for `element`, in world coordinates. For an element that is not a
/// jumped connector this is exactly [`paths`]. A connector with jumps keeps its full resolved
/// route first (for arrowheads, labels, bounds and hit testing), followed by the pieces that are
/// actually stroked: one piece carrying a bridge arc, or the separate pieces around a gap.
/// Legacy connectors have a single entry, so no jump work is done for them.
pub fn draw_paths(index: &Index, e: &Element) -> Vec<Vec<Point>> {
    if !is_connector(e) || !wants_jump(e) {
        return paths(index, e);
    }
    if let Some(cached) = indexed_jump_paths(index, &e.id) {
        return cached;
    }
    let base = connector(index, e);
    if base.len() < 2 {
        return if base.is_empty() {
            Vec::new()
        } else {
            vec![base]
        };
    }
    let mut entries: Vec<(&Element, Vec<Point>)> = vec![(e, base.clone())];
    for other in &index.document.elements {
        if other.id == e.id || std::ptr::eq(other, e) || !visible_connector(other) {
            continue;
        }
        let path = connector(index, other);
        if path.len() >= 2 {
            entries.push((other, path));
        }
    }
    let mut events = collect_jump_events(&entries);
    jumped_paths(base, e, std::mem::take(&mut events[0]))
}

const SVG_PATH_CACHE_LIMIT: usize = 1024;
const SVG_PATH_CACHE_MAX_LEN: usize = 16_384;

#[derive(Default)]
struct SvgPathCache {
    map: HashMap<String, Vec<Vec<Point>>>,
    order: VecDeque<String>,
}

thread_local! {
    static SVG_PATH_CACHE: RefCell<SvgPathCache> = RefCell::default();
}

/// SVG path data as polylines in its own coordinates. Bad data gives nothing.
pub fn svg_path(d: &str) -> Vec<Vec<Point>> {
    if d.len() <= SVG_PATH_CACHE_MAX_LEN
        && let Some(cached) = SVG_PATH_CACHE.with_borrow(|c| c.map.get(d).cloned())
    {
        return cached;
    }
    let strokes = svg_path_uncached(d);
    if d.len() <= SVG_PATH_CACHE_MAX_LEN {
        SVG_PATH_CACHE.with_borrow_mut(|c| {
            if !c.map.contains_key(d) {
                if c.map.len() >= SVG_PATH_CACHE_LIMIT {
                    let drop_n = SVG_PATH_CACHE_LIMIT / 2;
                    for _ in 0..drop_n {
                        if let Some(old) = c.order.pop_front() {
                            c.map.remove(&old);
                        }
                    }
                }
                let key = d.to_owned();
                c.order.push_back(key.clone());
                c.map.insert(key, strokes.clone());
            }
        });
    }
    strokes
}

fn svg_path_uncached(d: &str) -> Vec<Vec<Point>> {
    let Ok(path) = kurbo::BezPath::from_svg(d) else {
        return Vec::new();
    };
    let legal = |p: kurbo::Point| {
        p.x.is_finite() && p.y.is_finite() && p.x.abs() <= 1_000_000.0 && p.y.abs() <= 1_000_000.0
    };
    if path.elements().iter().any(|el| match *el {
        kurbo::PathEl::MoveTo(p) | kurbo::PathEl::LineTo(p) => !legal(p),
        kurbo::PathEl::QuadTo(a, b) => !legal(a) || !legal(b),
        kurbo::PathEl::CurveTo(a, b, c) => !legal(a) || !legal(b) || !legal(c),
        kurbo::PathEl::ClosePath => false,
    }) {
        return Vec::new();
    }
    let mut strokes: Vec<Vec<Point>> = Vec::new();
    let mut total = 0;
    let point = |p: kurbo::Point| [p.x as f32, p.y as f32];
    let (mut current, mut start) = (None, None);
    for &el in path.elements() {
        if total >= MAX_PATH_POINTS {
            break;
        }
        match el {
            kurbo::PathEl::MoveTo(p) => {
                strokes.push(vec![point(p)]);
                current = Some(p);
                start = Some(p);
                total += 1;
            }
            kurbo::PathEl::ClosePath => {
                if let (Some(stroke), Some(first)) = (strokes.last_mut(), start) {
                    if stroke.last() != Some(&point(first)) {
                        stroke.push(point(first));
                        total += 1;
                    }
                    current = Some(first);
                }
            }
            _ => {
                let Some(from) = current else { continue };
                let end = match el {
                    kurbo::PathEl::LineTo(p)
                    | kurbo::PathEl::QuadTo(_, p)
                    | kurbo::PathEl::CurveTo(_, _, p) => p,
                    _ => unreachable!(),
                };
                // Flatten one bounded curve at a time; the global point cap can then stop work
                // between segments instead of merely discarding an unbounded stream of points.
                kurbo::flatten([kurbo::PathEl::MoveTo(from), el], 0.15, |element| {
                    if let kurbo::PathEl::LineTo(p) = element
                        && total < MAX_PATH_POINTS
                        && let Some(stroke) = strokes.last_mut()
                    {
                        stroke.push(point(p));
                        total += 1;
                    }
                });
                current = Some(end);
            }
        }
    }
    strokes.retain(|s| s.len() >= 2 && s.iter().flatten().all(|n| n.is_finite()));
    strokes
}

/// `d` with `affine` applied to every point, as SVG path data. Bad data, or a result outside the
/// document's coordinate limit, gives nothing, so a caller keeps the path it had.
pub fn transform_svg_path(d: &str, affine: kurbo::Affine) -> Option<String> {
    let mut path = kurbo::BezPath::from_svg(d).ok()?;
    path.apply_affine(affine);
    let legal = |p: kurbo::Point| {
        p.x.is_finite() && p.y.is_finite() && p.x.abs() <= 1_000_000.0 && p.y.abs() <= 1_000_000.0
    };
    let fits = path.elements().iter().all(|el| match *el {
        kurbo::PathEl::MoveTo(p) | kurbo::PathEl::LineTo(p) => legal(p),
        kurbo::PathEl::QuadTo(a, b) => legal(a) && legal(b),
        kurbo::PathEl::CurveTo(a, b, c) => legal(a) && legal(b) && legal(c),
        kurbo::PathEl::ClosePath => true,
    });
    fits.then(|| path.to_svg())
}

/// The regions a freehand stroke encloses, if it is closed: marked so, or ending where it began.
pub fn regions_of(e: &Element, strokes: &[Vec<Point>]) -> Vec<Vec<Point>> {
    let meet = (e.style.stroke_width * 2.0).max(6.0);
    strokes
        .iter()
        .filter(|s| {
            e.kind == "freehand"
                && s.len() >= 3
                && (e.closed || distance(s[0], s[s.len() - 1]) <= meet)
        })
        .cloned()
        .collect()
}

/// Version 1 freehand never painted a fill; version 2 honours every explicit fill colour.
pub fn has_fill(e: &Element, version: u32) -> bool {
    version >= 2
        && e.style.fill != "transparent"
        && e.style.fill_style != crate::scene::FillStyle::None
}

fn raw_points(e: &Element) -> Vec<Point> {
    let mut points: Vec<Point> = e.points.iter().map(|p| [e.x + p[0], e.y + p[1]]).collect();
    if points.is_empty() {
        // No stored points at all: keep the box diagonal callers have always fallen back to.
        points = vec![[e.x, e.y], [e.x + e.w, e.y + e.h]];
    } else if points.len() == 1 {
        // A dot: its one stored point, twice. Replacing it with the box diagonal misplaces the
        // dot whenever the local point is not the box origin (and invents a line when the box
        // is not zero-sized).
        let p = points[0];
        points = vec![p, p];
    }
    points.into_iter().map(|p| turned(e, p)).collect()
}

// Connectors

/// The actual drawn polyline after bindings, routing and rounded elbows are resolved.
pub fn arrow_points(document: &Document, e: &Element) -> Vec<Point> {
    connector(&Index::new(document), e)
}

/// Route vertices before an elbow's corners are rounded, for preserving an editable route.
pub fn connector_vertices(document: &Document, e: &Element) -> Vec<Point> {
    vertices(&Index::new(document), e)
}

/// The drawn polyline of a connector with an existing index, for passes over many
/// connectors: one [`Index`] instead of one per connector.
pub fn arrow_points_with(index: &Index, e: &Element) -> Vec<Point> {
    connector(index, e)
}

/// Whether a connector has a milestone end that does not resolve: a timeline that does not have
/// that milestone shown now. Such an arrow is not drawn at all; it never falls back to an edge.
fn lost_mark(index: &Index, e: &Element) -> bool {
    let Some(binding) = &e.bindings else {
        return false;
    };
    [
        (&binding.start_id, &binding.start_anchor),
        (&binding.end_id, &binding.end_anchor),
    ]
    .into_iter()
    .any(|(id, anchor)| match anchor {
        Some(Anchor::Mark(mark)) => {
            !id.as_deref()
                .and_then(|id| index.get(id))
                .is_some_and(|target| {
                    let target = shown(index, target);
                    let ctx = crate::source_element::Ctx::new(None, false);
                    crate::source_element::of(&target)
                        .and_then(|kind| kind.mark_point(&target, &ctx, mark))
                        .is_some()
                })
        }
        _ => false,
    })
}

/// The element as it is drawn. A chart linked to a table is read with the table's rows in its source,
/// so its data points (marks) resolve; every other element is borrowed as it is.
fn shown<'a>(index: &Index<'a>, e: &'a Element) -> Cow<'a, Element> {
    let Some(kind) = crate::source_element::of(e) else {
        return Cow::Borrowed(e);
    };
    let find = |id: &str| index.get(id);
    let ctx = crate::source_element::Ctx::with_find(&find);
    match kind.resolved(e, &ctx) {
        Ok(Some(resolved)) => Cow::Owned(resolved),
        _ => Cow::Borrowed(e),
    }
}

/// The host and mark a pin sits on, when it is one: a pin keeps that one anchor on its own
/// `bindings.start_anchor`, since it has no second end to bind. `start_id` is its host and
/// `end_id`/`end_anchor` are unused.
fn pin_mark(e: &Element) -> Option<(&str, &str)> {
    let binding = e.pin.then_some(e.bindings.as_ref()).flatten()?;
    let host = binding.start_id.as_deref()?;
    match &binding.start_anchor {
        Some(Anchor::Mark(mark)) => Some((host, mark.as_str())),
        _ => None,
    }
}

/// A pin as it is actually drawn: centred on the mark it is bound to, as long as that mark still
/// resolves (its host is there, and a linked chart still reads). A pin with no such binding, or
/// whose mark has gone, is drawn exactly as stored, the same way a lost connector end falls back.
pub fn resolved_pin<'a>(index: &Index<'a>, e: &'a Element) -> Cow<'a, Element> {
    let Some((host_id, _)) = pin_mark(e) else {
        return Cow::Borrowed(e);
    };
    let Some(host) = index.get(host_id) else {
        return Cow::Borrowed(e);
    };
    let host = shown(index, host);
    let anchor = e.bindings.as_ref().and_then(|b| b.start_anchor.clone());
    let Some([cx, cy]) = anchor_point(&host, anchor, None) else {
        return Cow::Borrowed(e);
    };
    let mut owned = e.clone();
    (owned.x, owned.y) = (cx - e.w / 2.0, cy - e.h / 2.0);
    Cow::Owned(owned)
}

/// A pin pulled free of the mark it is bound to: its stored position becomes the one it is
/// actually drawn at, and the binding is gone, so a later move starts from there instead of
/// snapping back. A pin with nothing to detach (no binding, or a mark that does not resolve) gets
/// back `None`, the same cases `resolved_pin` leaves as stored.
pub fn detach_pin(index: &Index, e: &Element) -> Option<Element> {
    let Cow::Owned(mut owned) = resolved_pin(index, e) else {
        return None;
    };
    owned.bindings = None;
    Some(owned)
}

fn connector(index: &Index, e: &Element) -> Vec<Point> {
    if lost_mark(index, e) {
        return Vec::new();
    }
    let points = vertices(index, e);
    if e.style.route == Route::Elbow {
        round_corners(&points, e.style.corner_radius)
    } else {
        points
    }
}

/// One resolved end of a connector.
struct End {
    at: Point,
    /// The way the connector leaves, when its target decides.
    out: Option<Point>,
}

fn vertices(index: &Index, e: &Element) -> Vec<Point> {
    let mut points = raw_points(e);
    if e.points.len() < 2 {
        // A connector needs two ends. With fewer than two stored points it keeps the box
        // diagonal it has always had; `raw_points`'s true one-point dot is for freehand only.
        points = vec![turned(e, [e.x, e.y]), turned(e, [e.x + e.w, e.y + e.h])];
    }
    let last = points.len() - 1;
    let route = e.style.route;
    let mut outs = [None, None];
    if let Some(binding) = &e.bindings {
        let find = |id: &Option<String>| {
            id.as_deref()
                .filter(|id| *id != e.id)
                .and_then(|id| index.get(id))
                .map(|target| shown(index, target))
        };
        let targets = [find(&binding.start_id), find(&binding.end_id)];
        let anchors = [binding.start_anchor.clone(), binding.end_anchor.clone()];
        // Where the other end roughly is, before its own edge is known.
        let rough = |i: usize, points: &[Point]| match &targets[i] {
            Some(t) => anchor_point(t, anchors[i].clone(), None).unwrap_or_else(|| centre(t)),
            None => points[if i == 0 { 0 } else { last }],
        };
        let towards = if last >= 2 {
            [points[1], points[last - 1]]
        } else {
            [rough(1, &points), rough(0, &points)]
        };
        for i in 0..2 {
            let Some(target) = &targets[i] else { continue };
            let at = if i == 0 { 0 } else { last };
            // A smart-grid connector without an explicit anchor stores the port
            // the router chose on its target. Honour that point (when it still
            // sits on the target's boundary) instead of forcing the side midpoint,
            // so several automatic connectors can leave the same side at spaced ports.
            if e.style.smart_grid
                && route == Route::Elbow
                && anchors[i].is_none()
                && target.rotation == 0.0
                && target.w > 0.0
                && target.h > 0.0
            {
                let p = points[at];
                let near_x =
                    (p[0] - target.x).abs() <= 0.1 || (p[0] - (target.x + target.w)).abs() <= 0.1;
                let near_y =
                    (p[1] - target.y).abs() <= 0.1 || (p[1] - (target.y + target.h)).abs() <= 0.1;
                let in_x = p[0] >= target.x - 0.1 && p[0] <= target.x + target.w + 0.1;
                let in_y = p[1] >= target.y - 0.1 && p[1] <= target.y + target.h + 0.1;
                if (near_x && in_y) || (near_y && in_x) {
                    let neighbor = if i == 0 { points[1] } else { points[last - 1] };
                    points[at] = p;
                    outs[i] = Some(axis(p, neighbor));
                    continue;
                }
            }
            let other = if last >= 2 {
                None
            } else {
                targets[1 - i].as_deref()
            };
            let end = attach(target, anchors[i].clone(), towards[i], other, route);
            points[at] = end.at;
            outs[i] = end.out;
        }
    }
    match route {
        Route::Straight => points,
        Route::Elbow if last >= 2 => points,
        Route::Elbow => elbow(points[0], points[1], outs),
        Route::Curved if last >= 2 => smooth(&points),
        Route::Curved => curve(points[0], points[1], outs),
    }
}

/// Where an anchor is on its target, or None when it does not fit the target. `towards` picks the
/// side for line and row anchors.
pub fn anchor_point(e: &Element, anchor: Option<Anchor>, towards: Option<Point>) -> Option<Point> {
    let side = |y: f32| {
        let right = towards.is_none_or(|t| rotate(t, centre(e), -e.rotation)[0] >= centre(e)[0]);
        turned(e, [if right { e.x + e.w } else { e.x }, y])
    };
    match anchor? {
        Anchor::At([fx, fy]) => Some(turned(
            e,
            [
                e.x + e.w * fx.clamp(0.0, 1.0),
                e.y + e.h * fy.clamp(0.0, 1.0),
            ],
        )),
        Anchor::Line(line) => {
            let layout = code_layout(e)?;
            let y = layout.top + (line.max(1) as f32 - 0.5) * layout.line_height;
            Some(side(y.min(e.y + e.h - 2.0)))
        }
        Anchor::Row(row) => {
            let layout = table_layout(e)?;
            let row = (row as usize).min(layout.rows.len().saturating_sub(2));
            Some(side((layout.rows[row] + layout.rows[row + 1]) / 2.0))
        }
        Anchor::Mark(id) => {
            let ctx = crate::source_element::Ctx::new(None, false);
            let kind = crate::source_element::of(e);
            match towards {
                Some(towards) => kind.and_then(|kind| kind.mark_toward(e, &ctx, &id, towards)),
                None => kind.and_then(|kind| kind.mark_point(e, &ctx, &id)),
            }
        }
        Anchor::Spot(spot) => Some(spot_point(e, spot)),
    }
}

/// Where a spot on the whole picture is on the picture as it is now. A spot that a crop has cut
/// away sits on the nearest visible edge. On anything but a picture the spot is a fraction of the box.
fn spot_point(e: &Element, [sx, sy]: [f32; 2]) -> Point {
    let [cx, cy, cw, ch] = e
        .image
        .as_ref()
        .and_then(|data| data.crop)
        .unwrap_or([0.0, 0.0, 1.0, 1.0]);
    let visible = |s: f32, c: f32, size: f32| ((s - c) / size.max(f32::EPSILON)).clamp(0.0, 1.0);
    turned(
        e,
        [
            e.x + e.w * visible(sx, cx, cw),
            e.y + e.h * visible(sy, cy, ch),
        ],
    )
}
fn attach(
    target: &Element,
    anchor: Option<Anchor>,
    towards: Point,
    other: Option<&Element>,
    route: Route,
) -> End {
    if let Some(at) = anchor_point(target, anchor, Some(towards)) {
        let local = rotate(at, centre(target), -target.rotation);
        let sides = [
            (local[0] - target.x, [-1.0, 0.0]),
            (target.x + target.w - local[0], [1.0, 0.0]),
            (local[1] - target.y, [0.0, -1.0]),
            (target.y + target.h - local[1], [0.0, 1.0]),
        ];
        let out = sides
            .into_iter()
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, out)| rotate(out, [0.0, 0.0], target.rotation));
        return End { at, out };
    }
    if route == Route::Straight {
        return End {
            at: edge(target, towards),
            out: None,
        };
    }
    // Curved and elbow connectors leave from the middle of the side facing the other end.
    let c = centre(target);
    let o = other.map_or([towards[0], towards[1], 0.0, 0.0], |o| [o.x, o.y, o.w, o.h]);
    let gap = |lo: f32, size: f32, other_lo: f32, other_size: f32| {
        (other_lo - lo - size).max(lo - other_lo - other_size)
    };
    let horizontal = gap(target.x, target.w, o[0], o[2]) >= gap(target.y, target.h, o[1], o[3]);
    let out = if horizontal {
        [if o[0] + o[2] / 2.0 >= c[0] { 1.0 } else { -1.0 }, 0.0]
    } else {
        [0.0, if o[1] + o[3] / 2.0 >= c[1] { 1.0 } else { -1.0 }]
    };
    let at = [
        c[0] + out[0] * target.w / 2.0,
        c[1] + out[1] * target.h / 2.0,
    ];
    End {
        at: turned(target, at),
        out: Some(rotate(out, [0.0, 0.0], target.rotation)),
    }
}

/// Where the line from the middle of `e` towards a point crosses its outline.
pub fn edge(e: &Element, towards: Point) -> Point {
    let (hw, hh) = ((e.w / 2.0).max(0.01), (e.h / 2.0).max(0.01));
    let c = centre(e);
    let local = rotate(towards, c, -e.rotation);
    let (dx, dy) = (local[0] - c[0], local[1] - c[1]);
    if (e.kind == "shape" || (e.kind == "frame" && e.shape.is_some()))
        && let Some((rings, _)) = crate::shape::outline_rings(e)
    {
        let origin = [e.w / 2.0, e.h / 2.0];
        let dir = [local[0] - e.x - origin[0], local[1] - e.y - origin[1]];
        if dir[0].hypot(dir[1]) > 1e-5 {
            let mut best: Option<f32> = None;
            for ring in rings.iter() {
                let n = ring.len();
                if n < 2 {
                    continue;
                }
                for i in 0..n {
                    let a = ring[i];
                    let b = ring[(i + 1) % n];
                    if let Some(t) = ray_segment(origin, dir, a, b)
                        && best.is_none_or(|bt| t < bt)
                    {
                        best = Some(t);
                    }
                }
            }
            if let Some(t) = best {
                let p = [e.x + origin[0] + dir[0] * t, e.y + origin[1] + dir[1] * t];
                return turned(e, p);
            }
        }
    }
    if e.kind == "triangle" {
        let (u, v) = (dx / hw, dy / hh);
        let mut t = f32::INFINITY;
        if v > 1e-6 {
            t = t.min(1.0 / v);
        }
        let d_right = 2.0 * u - v;
        if d_right > 1e-6 {
            t = t.min(1.0 / d_right);
        }
        let d_left = -2.0 * u - v;
        if d_left > 1e-6 {
            t = t.min(1.0 / d_left);
        }
        let scale = if t.is_finite() { t } else { 1.0 };
        return turned(e, [c[0] + dx * scale, c[1] + dy * scale]);
    }
    let (nx, ny) = (dx.abs() / hw, dy.abs() / hh);
    let scale = match e.kind.as_str() {
        "ellipse" => nx.hypot(ny),
        "diamond" => nx + ny,
        _ => nx.max(ny),
    }
    .max(0.001);
    turned(e, [c[0] + dx / scale, c[1] + dy / scale])
}

/// `origin + t * dir` meeting segment `a`-`b`, returning the smallest non-negative `t`.
fn ray_segment(origin: Point, dir: Point, a: Point, b: Point) -> Option<f32> {
    let e = [b[0] - a[0], b[1] - a[1]];
    let denom = dir[0] * e[1] - dir[1] * e[0];
    if denom.abs() < 1e-9 {
        return None;
    }
    let o = [a[0] - origin[0], a[1] - origin[1]];
    let t = (o[0] * e[1] - o[1] * e[0]) / denom;
    let u = (o[0] * dir[1] - o[1] * dir[0]) / denom;
    (t >= -1e-6 && (-1e-6..=1.0 + 1e-6).contains(&u)).then_some(t.max(0.0))
}

/// The axis direction a free end leaves in.
fn axis(from: Point, to: Point) -> Point {
    let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
    if dx.abs() >= dy.abs() {
        [if dx >= 0.0 { 1.0 } else { -1.0 }, 0.0]
    } else {
        [0.0, if dy >= 0.0 { 1.0 } else { -1.0 }]
    }
}

fn directions(a: Point, b: Point, outs: [Option<Point>; 2]) -> [Point; 2] {
    [
        outs[0].unwrap_or_else(|| axis(a, b)),
        outs[1].unwrap_or_else(|| axis(b, a)),
    ]
}

fn elbow(a: Point, b: Point, outs: [Option<Point>; 2]) -> Vec<Point> {
    let [da, db] = directions(a, b, outs).map(|d| axis([0.0, 0.0], d));
    // Work with a horizontal departure; swap axes otherwise.
    let swap = da[0] == 0.0;
    let s = |p: Point| if swap { [p[1], p[0]] } else { p };
    let (a, b, da, db) = (s(a), s(b), s(da), s(db));
    let a1 = [a[0] + da[0] * STUB, a[1]];
    let b1 = [b[0] + db[0] * STUB, b[1] + db[1] * STUB];
    let mut points = if db[1] == 0.0 {
        if da[0] == db[0] {
            let x = if da[0] > 0.0 {
                a1[0].max(b1[0])
            } else {
                a1[0].min(b1[0])
            };
            vec![a, [x, a[1]], [x, b[1]], b]
        } else if (b[0] - a[0]) * da[0] >= STUB {
            let x = (a[0] + b[0]) / 2.0;
            vec![a, [x, a[1]], [x, b[1]], b]
        } else {
            let y = (a[1] + b[1]) / 2.0;
            vec![a, a1, [a1[0], y], [b1[0], y], b1, b]
        }
    } else if (b[0] - a[0]) * da[0] >= 0.0 && (a[1] - b[1]) * db[1] >= 0.0 {
        vec![a, [b[0], a[1]], b]
    } else {
        vec![a, a1, [a1[0], b1[1]], b1, b]
    };
    points.dedup_by(|p, q| distance(*p, *q) < 0.01);
    if points.len() < 2 {
        points = vec![a, b];
    }
    // A corner on a straight run is not a corner.
    let mut i = 1;
    while i + 1 < points.len() {
        let (p, q, r) = (points[i - 1], points[i], points[i + 1]);
        let cross = (q[0] - p[0]) * (r[1] - q[1]) - (q[1] - p[1]) * (r[0] - q[0]);
        let onward = (q[0] - p[0]) * (r[0] - q[0]) + (q[1] - p[1]) * (r[1] - q[1]);
        if cross.abs() < 0.01 && onward > 0.0 {
            points.remove(i);
        } else {
            i += 1;
        }
    }
    points.into_iter().map(s).collect()
}

fn round_corners(points: &[Point], radius: f32) -> Vec<Point> {
    if points.len() < 3 || radius <= 0.0 {
        return points.to_vec();
    }
    let mut out = vec![points[0]];
    for w in points.windows(3) {
        let (p, q, r) = (w[0], w[1], w[2]);
        let (before, after) = (distance(p, q), distance(q, r));
        let cut = radius.min(before / 2.0).min(after / 2.0);
        if cut < 0.1 {
            out.push(q);
            continue;
        }
        let a = [
            q[0] + (p[0] - q[0]) * cut / before,
            q[1] + (p[1] - q[1]) * cut / before,
        ];
        let b = [
            q[0] + (r[0] - q[0]) * cut / after,
            q[1] + (r[1] - q[1]) * cut / after,
        ];
        out.extend((0..=8).map(|i| {
            let t = i as f32 / 8.0;
            let u = 1.0 - t;
            [0, 1].map(|k| u * u * a[k] + 2.0 * u * t * q[k] + t * t * b[k])
        }));
    }
    out.push(points[points.len() - 1]);
    out
}

fn curve(a: Point, b: Point, outs: [Option<Point>; 2]) -> Vec<Point> {
    let [da, db] = directions(a, b, outs);
    let span = distance(a, b);
    let reach = |d: Point, from: Point, to: Point| {
        let along = (to[0] - from[0]) * d[0] + (to[1] - from[1]) * d[1];
        (along * 0.5).max(span * 0.3)
    };
    let (ra, rb) = (reach(da, a, b), reach(db, b, a));
    let c1 = [a[0] + da[0] * ra, a[1] + da[1] * ra];
    let c2 = [b[0] + db[0] * rb, b[1] + db[1] * rb];
    let n = ((span / 5.0) as usize).clamp(12, 96);
    (0..=n)
        .map(|i| {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            [0, 1].map(|k| {
                u * u * u * a[k]
                    + 3.0 * u * u * t * c1[k]
                    + 3.0 * u * t * t * c2[k]
                    + t * t * t * b[k]
            })
        })
        .collect()
}

/// A centripetal Catmull-Rom curve through every point.
fn smooth(points: &[Point]) -> Vec<Point> {
    let mut points = points.to_vec();
    points.dedup_by(|a, b| distance(*a, *b) < 0.01);
    if points.len() < 3 || points.len() > 2_000 {
        return points;
    }
    let n = points.len();
    let mirror = |a: Point, b: Point| [2.0 * a[0] - b[0], 2.0 * a[1] - b[1]];
    let at = |i: isize| -> Point {
        if i < 0 {
            mirror(points[0], points[1])
        } else if i as usize >= n {
            mirror(points[n - 1], points[n - 2])
        } else {
            points[i as usize]
        }
    };
    let mut out = vec![points[0]];
    for i in 0..n - 1 {
        let i = i as isize;
        let (p0, p1, p2, p3) = (at(i - 1), at(i), at(i + 1), at(i + 2));
        let t1 = distance(p0, p1).sqrt().max(0.01);
        let t2 = t1 + distance(p1, p2).sqrt().max(0.01);
        let t3 = t2 + distance(p2, p3).sqrt().max(0.01);
        let steps = ((distance(p1, p2) / 5.0) as usize).clamp(4, 48);
        for s in 1..=steps {
            let t = t1 + (t2 - t1) * s as f32 / steps as f32;
            let mix = |a: Point, b: Point, ta: f32, tb: f32| {
                let k = (t - ta) / (tb - ta);
                [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k]
            };
            let (a1, a2, a3) = (
                mix(p0, p1, 0.0, t1),
                mix(p1, p2, t1, t2),
                mix(p2, p3, t2, t3),
            );
            let (b1, b2) = (mix(a1, a2, 0.0, t2), mix(a2, a3, t1, t3));
            out.push(mix(b1, b2, t1, t2));
        }
    }
    out
}

/// The point `length` along a path from its start, and the total length.
pub fn along(path: &[Point], length: f32) -> Point {
    let mut left = length;
    for w in path.windows(2) {
        let d = distance(w[0], w[1]);
        if d >= left && d > 0.0 {
            let k = left / d;
            return [
                w[0][0] + (w[1][0] - w[0][0]) * k,
                w[0][1] + (w[1][1] - w[0][1]) * k,
            ];
        }
        left -= d;
    }
    path.last().copied().unwrap_or([0.0, 0.0])
}

pub fn path_length(path: &[Point]) -> f32 {
    path.windows(2).map(|w| distance(w[0], w[1])).sum()
}

// Arrowheads

/// An arrowhead in world coordinates, and how much of the line it covers.
#[derive(Default)]
pub struct Head {
    pub strokes: Vec<Vec<Point>>,
    pub fills: Vec<Vec<Point>>,
    /// Hollow heads are filled with the paper colour, under their outline, so the shaft does not
    /// show through. Drawn before `strokes` and `fills`.
    pub paper_fills: Vec<Vec<Point>>,
    pub trim: f32,
}

/// The visible shaft, cut back around filled heads and optionality circles. For the new hollow
/// cardinalities, omit the shaft entirely when a very short connector fits inside the heads;
/// retaining the old 45% cap there would paint a line through the circle. Other heads keep their
/// historical short-line behaviour.
pub fn connector_shaft(path: &[Point], kinds: [Arrowhead; 2], trims: [f32; 2]) -> Vec<Point> {
    let total = path_length(path);
    let hollow = kinds
        .iter()
        .any(|k| matches!(k, Arrowhead::ZeroOrOne | Arrowhead::ZeroOrMany));
    if path.len() < 2 || total <= 0.0 {
        return if hollow { Vec::new() } else { path.to_vec() };
    }
    let limit = if hollow { total } else { total * 0.45 };
    let start = trims[0].min(limit).max(0.0);
    let end = trims[1].min(limit).max(0.0);
    if start + end >= total {
        return Vec::new();
    }
    if start == 0.0 && end == 0.0 {
        return path.to_vec();
    }
    let mut out = vec![along(path, start)];
    let mut done = 0.0;
    for pair in path.windows(2) {
        done += distance(pair[0], pair[1]);
        if done > start && done < total - end {
            out.push(pair[1]);
        }
    }
    out.push(along(path, total - end));
    out
}

/// Like [`connector_shaft`] for a connector drawn as several pieces (a gapped line, or a bridge
/// whose arc is part of one piece). Only the outer ends are trimmed; interior pieces stay whole.
pub fn connector_shafts(
    pieces: &[Vec<Point>],
    kinds: [Arrowhead; 2],
    trims: [f32; 2],
) -> Vec<Vec<Point>> {
    if pieces.len() <= 1 {
        return pieces
            .first()
            .map(|path| {
                let shaft = connector_shaft(path, kinds, trims);
                if shaft.is_empty() {
                    Vec::new()
                } else {
                    vec![shaft]
                }
            })
            .unwrap_or_default();
    }
    let total: f32 = pieces.iter().map(|p| path_length(p)).sum();
    if total <= 0.0 {
        return Vec::new();
    }
    let hollow = kinds
        .iter()
        .any(|k| matches!(k, Arrowhead::ZeroOrOne | Arrowhead::ZeroOrMany));
    let limit = if hollow { total } else { total * 0.45 };
    let start = trims[0].min(limit).max(0.0);
    let end = trims[1].min(limit).max(0.0);
    if start + end >= total {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut elapsed = 0.0_f32;
    for piece in pieces {
        let len = path_length(piece);
        if len <= 0.0 {
            continue;
        }
        let piece_start = elapsed;
        let piece_end = elapsed + len;
        elapsed = piece_end;
        let (keep_from, keep_to) = (start.max(piece_start), (total - end).min(piece_end));
        if keep_to <= keep_from + 1e-4 {
            continue;
        }
        let (from, to) = (keep_from - piece_start, keep_to - piece_start);
        let trimmed = if from <= 1e-4 && to >= len - 1e-4 {
            piece.clone()
        } else {
            let mut part = vec![along(piece, from)];
            let mut done = 0.0_f32;
            for w in piece.windows(2) {
                done += distance(w[0], w[1]);
                if done > from + 1e-4 && done < to - 1e-4 {
                    push_point(&mut part, w[1]);
                }
            }
            push_point(&mut part, along(piece, to));
            part
        };
        if trimmed.len() >= 2 {
            out.push(trimmed);
        }
    }
    out
}

pub fn heads(e: &Element) -> [Arrowhead; 2] {
    let arrow = e.kind == "arrow";
    [
        e.style.arrow_start.unwrap_or(Arrowhead::None),
        e.style.arrow_end.unwrap_or(if arrow {
            Arrowhead::Arrow
        } else {
            Arrowhead::None
        }),
    ]
}

/// The head at the end of `path`.
pub fn head(kind: Arrowhead, path: &[Point], width: f32) -> Head {
    let cardinal = matches!(
        kind,
        Arrowhead::ZeroOrOne | Arrowhead::ExactlyOne | Arrowhead::ZeroOrMany | Arrowhead::OneOrMany
    );
    let size = if cardinal {
        14.0_f32.max(width * 4.2)
    } else {
        10.0_f32.max(width * 3.2)
    };
    head_sized(kind, path, size)
}

/// A connector's head, including any explicit size from scaling a whole drawing.
pub fn element_head(e: &Element, kind: Arrowhead, path: &[Point]) -> Head {
    match e.style.arrow_size {
        Some(size) => head_sized(kind, path, size),
        None => head(kind, path, e.style.stroke_width),
    }
}

pub(crate) fn head_sized(kind: Arrowhead, path: &[Point], size: f32) -> Head {
    let length = path_length(path);
    if path.len() < 2 || length <= 0.0 {
        return Head::default();
    }
    let tip = path[path.len() - 1];
    // The way the last stretch runs, so a tiny final segment does not twist the head.
    let back = along(path, (length - size.min(length)).max(0.0));
    let angle = (tip[1] - back[1]).atan2(tip[0] - back[0]);
    let (sin, cos) = angle.sin_cos();
    // Local coordinates: x backwards from the tip, y to the side.
    let at = |x: f32, y: f32| [tip[0] - x * cos - y * sin, tip[1] - x * sin + y * cos];
    let mut head = Head::default();
    match kind {
        Arrowhead::None => {}
        Arrowhead::Arrow => {
            let (x, y) = (size * 0.5f32.cos(), size * 0.5f32.sin());
            head.strokes = vec![vec![at(x, y), tip, at(x, -y)]];
        }
        Arrowhead::Triangle => {
            head.fills = vec![vec![tip, at(size, size * 0.5), at(size, -size * 0.5)]];
            head.trim = size * 0.8;
        }
        Arrowhead::TriangleOpen => {
            let outline = vec![tip, at(size, size * 0.5), at(size, -size * 0.5)];
            let mut closed = outline.clone();
            closed.push(tip);
            head.strokes = vec![closed];
            head.paper_fills = vec![outline];
            head.trim = size * 0.8;
        }
        Arrowhead::Dot => {
            let r = size * 0.38;
            head.fills = vec![ellipse(at(r, 0.0), [r, r], 0.05)];
            head.trim = r;
        }
        Arrowhead::Bar => {
            head.strokes = vec![vec![at(0.0, size * 0.6), at(0.0, -size * 0.6)]];
        }
        Arrowhead::Diamond => {
            let long = size * 1.3;
            head.fills = vec![vec![
                tip,
                at(long / 2.0, size * 0.42),
                at(long, 0.0),
                at(long / 2.0, -size * 0.42),
            ]];
            head.trim = long * 0.8;
        }
        Arrowhead::DiamondOpen => {
            let long = size * 1.3;
            let outline = vec![
                tip,
                at(long / 2.0, size * 0.42),
                at(long, 0.0),
                at(long / 2.0, -size * 0.42),
            ];
            let mut closed = outline.clone();
            closed.push(tip);
            head.strokes = vec![closed];
            head.paper_fills = vec![outline];
            head.trim = long * 0.8;
        }
        Arrowhead::One => {
            head.strokes = vec![vec![
                at(size * 0.7, size * 0.6),
                at(size * 0.7, -size * 0.6),
            ]];
        }
        Arrowhead::Many => {
            head.strokes = vec![
                vec![
                    at(0.0, size * 0.6),
                    at(size * 1.1, 0.0),
                    at(0.0, -size * 0.6),
                ],
                vec![at(size * 1.1, 0.0), tip],
            ];
        }
        // The circle is an outline, not a filled dot. Trim the shaft behind it and
        // draw the short inner stem explicitly so the shaft cannot show through the hole.
        Arrowhead::ZeroOrOne | Arrowhead::ZeroOrMany => {
            let many = kind == Arrowhead::ZeroOrMany;
            let (centre, radius) = if many { (1.00, 0.32) } else { (0.80, 0.32) };
            let near = centre - radius;
            let ring: Vec<Point> = (0..=24)
                .map(|i| {
                    let angle = std::f32::consts::TAU * i as f32 / 24.0;
                    at(
                        size * (centre + radius * angle.cos()),
                        size * radius * angle.sin(),
                    )
                })
                .collect();
            head.strokes.push(vec![tip, at(size * near, 0.0)]);
            if many {
                head.strokes.push(vec![
                    at(0.0, size * 0.55),
                    at(size * near, 0.0),
                    at(0.0, -size * 0.55),
                ]);
            } else {
                head.strokes.push(vec![
                    at(size * 0.20, size * 0.55),
                    at(size * 0.20, -size * 0.55),
                ]);
            }
            head.strokes.push(ring);
            head.trim = size * (centre + radius);
        }
        Arrowhead::ExactlyOne => {
            head.strokes = [0.20, 0.75]
                .into_iter()
                .map(|x| vec![at(size * x, size * 0.55), at(size * x, -size * 0.55)])
                .collect();
        }
        Arrowhead::OneOrMany => {
            head.strokes = vec![
                vec![
                    at(0.0, size * 0.55),
                    at(size * 0.75, 0.0),
                    at(0.0, -size * 0.55),
                ],
                vec![at(size * 1.10, size * 0.55), at(size * 1.10, -size * 0.55)],
            ];
        }
    }
    head
}

// Connector end labels

/// Distance along the shaft from each end that an end label's anchor sits.
pub const END_LABEL_ALONG: f32 = 14.0;
/// Perpendicular distance from the shaft to an end label's anchor.
pub const END_LABEL_OFFSET: f32 = 10.0;
/// End labels are set at this share of the connector's font size.
pub const END_LABEL_SCALE: f32 = 0.85;

/// The unit direction of the path at distance `s` from its start, travelling start to end.
fn path_tangent(path: &[Point], s: f32) -> Point {
    let total = path_length(path);
    if total <= 0.0 || !total.is_finite() {
        return [1.0, 0.0];
    }
    let eps = (total * 0.002).clamp(0.01, 2.0);
    let a = along(path, (s - eps).max(0.0));
    let b = along(path, (s + eps).min(total));
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len = dx.hypot(dy);
    if len > 1e-4 && len.is_finite() {
        [dx / len, dy / len]
    } else {
        let (a, b) = (path[0], path[path.len() - 1]);
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len = dx.hypot(dy);
        if len > 1e-4 {
            [dx / len, dy / len]
        } else {
            [1.0, 0.0]
        }
    }
}

/// One end label's anchor and text alignment. `end` 0 is the start, 1 the end. The point is 14 px
/// along the shaft from the trimmed end, offset 10 px to the left of travel; when a target box is
/// given and that side lands inside it, the offset goes to the right side instead. A horizontal
/// side places the start label extending right and the end label extending left; a vertical side
/// extends away from the line.
fn end_label_point(
    path: &[Point],
    trims: [f32; 2],
    end: usize,
    boxes: [Option<[f32; 4]>; 2],
) -> (Point, Align) {
    let total = path_length(path);
    if path.len() < 2 || total <= 0.0 || !total.is_finite() {
        return (
            [0.0, 0.0],
            if end == 0 { Align::Left } else { Align::Right },
        );
    }
    let trim = trims[end].max(0.0).min(total);
    let dist = (trim + END_LABEL_ALONG).min(total);
    let s = if end == 0 {
        dist
    } else {
        (total - dist).max(0.0)
    };
    let base = along(path, s);
    let dir = path_tangent(path, s);
    let left = [dir[1], -dir[0]];
    let mut side = left;
    let mut point = [
        base[0] + side[0] * END_LABEL_OFFSET,
        base[1] + side[1] * END_LABEL_OFFSET,
    ];
    if let Some(b) = boxes[end]
        && point[0] >= b[0]
        && point[0] <= b[2]
        && point[1] >= b[1]
        && point[1] <= b[3]
    {
        side = [-side[0], -side[1]];
        point = [
            base[0] + side[0] * END_LABEL_OFFSET,
            base[1] + side[1] * END_LABEL_OFFSET,
        ];
    }
    let align = if side[0] > 0.35 {
        Align::Left
    } else if side[0] < -0.35 {
        Align::Right
    } else if end == 0 {
        Align::Left
    } else {
        Align::Right
    };
    (point, align)
}

/// End label anchors and alignment for a connector path, without target boxes.
pub fn end_label_points(path: &[Point], trims: [f32; 2]) -> [(Point, Align); 2] {
    end_label_points_avoiding(path, trims, [None, None])
}

/// End label anchors and alignment, flipping a side that would land inside its target box.
pub fn end_label_points_avoiding(
    path: &[Point],
    trims: [f32; 2],
    boxes: [Option<[f32; 4]>; 2],
) -> [(Point, Align); 2] {
    [
        end_label_point(path, trims, 0, boxes),
        end_label_point(path, trims, 1, boxes),
    ]
}

/// The element boxes at a connector's start and end, when they are bound to elements.
pub fn connector_end_boxes(index: &Index, e: &Element) -> [Option<[f32; 4]>; 2] {
    let Some(bindings) = &e.bindings else {
        return [None, None];
    };
    let box_of = |id: &Option<String>| {
        id.as_deref()
            .filter(|id| *id != e.id)
            .and_then(|id| index.get(id))
            .map(|target| bounds(index, target))
    };
    [box_of(&bindings.start_id), box_of(&bindings.end_id)]
}

/// End label anchors for a connector, using its head trims and (when available) target boxes.
pub fn connector_end_label_points(
    index: Option<&Index>,
    e: &Element,
    path: &[Point],
) -> [(Point, Align); 2] {
    let mut reversed = path.to_vec();
    reversed.reverse();
    let kinds = heads(e);
    let trims = [
        element_head(e, kinds[0], &reversed).trim,
        element_head(e, kinds[1], path).trim,
    ];
    let boxes = index
        .map(|index| connector_end_boxes(index, e))
        .unwrap_or([None, None]);
    if boxes.iter().all(Option::is_none) {
        end_label_points(path, trims)
    } else {
        end_label_points_avoiding(path, trims, boxes)
    }
}

/// The typeset layout of one end label at `point` with `align` (world coordinates).
pub fn end_label_placed(
    e: &Element,
    content: &str,
    point: Point,
    align: Align,
) -> Option<crate::render::text::Placed> {
    let content = content.trim();
    let look = crate::render::text::Type {
        font: font(e),
        size: e.style.font_size.unwrap_or(13.0) * END_LABEL_SCALE,
        weight: crate::render::text::weight(e, 500.0),
        italic: crate::render::text::italic(e),
    };
    let wrapped = crate::render::text::wrap(content, look, 180.0_f32.max(look.size * 8.0), 8);
    let width = wrapped
        .lines
        .iter()
        .map(|line| crate::render::text::advance(line, look))
        .fold(1.0_f32, f32::max)
        .ceil();
    let height = wrapped.lines.len() as f32 * look.size * crate::render::text::LINE;
    let left = match align {
        Align::Left => point[0],
        Align::Center => point[0] - width / 2.0,
        Align::Right => point[0] - width,
    };
    Some(crate::render::text::Placed {
        lines: wrapped.lines,
        look,
        at: [left, point[1] - height / 2.0],
        width,
        align,
    })
}

/// The connector's drawn end labels: `(0 for start / 1 for end, text, placed layout)`.
pub fn connector_end_labels(
    e: &Element,
    index: Option<&Index>,
    path: &[Point],
) -> Vec<(usize, String, crate::render::text::Placed)> {
    let boxes = index
        .map(|index| connector_end_boxes(index, e))
        .unwrap_or([None, None]);
    connector_end_labels_with_boxes(e, boxes, path)
}

/// [`connector_end_labels`] with already-resolved target boxes, for renderers that have an
/// element index without borrowing it. Both ends use the same target avoidance as export and
/// hit testing.
pub fn connector_end_labels_with_boxes(
    e: &Element,
    boxes: [Option<[f32; 4]>; 2],
    path: &[Point],
) -> Vec<(usize, String, crate::render::text::Placed)> {
    let Some(extras) = &e.connector else {
        return Vec::new();
    };
    if extras.start_label.is_none() && extras.end_label.is_none() {
        return Vec::new();
    }
    let mut reversed = path.to_vec();
    reversed.reverse();
    let kinds = heads(e);
    let trims = [
        element_head(e, kinds[0], &reversed).trim,
        element_head(e, kinds[1], path).trim,
    ];
    let points = end_label_points_avoiding(path, trims, boxes);
    let mut out = Vec::new();
    for (end, label) in [
        (0usize, extras.start_label.as_deref()),
        (1usize, extras.end_label.as_deref()),
    ] {
        let Some(label) = label else { continue };
        if let Some(placed) = end_label_placed(e, label, points[end].0, points[end].1) {
            out.push((end, label.trim().to_owned(), placed));
        }
    }
    out
}

// Markdown cards

/// Body text of a Markdown card in world units, set at this many times its size per line.
pub const MARKDOWN_BODY: f32 = 14.0;
pub const MARKDOWN_BODY_LINE: f32 = 1.5;
/// Heading sizes for levels 1 to 4 in world units; deeper levels use the body size.
pub const MARKDOWN_HEADINGS: [f32; 4] = [22.0, 18.0, 16.0, 14.0];
/// Fenced code text in world units, set at this many times its size per line.
pub const MARKDOWN_CODE: f32 = 12.5;
pub const MARKDOWN_CODE_LINE: f32 = 1.5;
/// Room between a Markdown card's edge and its text, in world units.
pub const MARKDOWN_PAD: f32 = 16.0;
/// Space between blocks, which a blank line stands for when the height is estimated.
pub const MARKDOWN_GAP: f32 = 10.0;
/// Space after each list item, and above and below the text of a code block.
const MARKDOWN_ITEM_GAP: f32 = 4.0;
const MARKDOWN_CODE_PAD: f32 = 8.0;
/// Space a table row takes beyond its text.
const MARKDOWN_ROW_PAD: f32 = 8.0;

/// The height of a Markdown card's content in world units, estimated from its source at the
/// card's inner width. It is only used to limit scrolling, size the scroll thumb and size new
/// cards, so it is close rather than exact.
pub fn markdown_height(e: &Element) -> f32 {
    let Some(md) = e.markdown.as_ref() else {
        return 0.0;
    };
    let width = (e.w - 2.0 * MARKDOWN_PAD).max(1.0);
    let mut flow = MarkdownFlow::default();
    md.text
        .lines()
        .map(|line| flow.line(line, md.plain, width))
        .sum()
}

/// The furthest a Markdown card's content can scroll, in world units.
pub fn markdown_max_scroll(e: &Element) -> f32 {
    (markdown_height(e) - (e.h - 2.0 * MARKDOWN_PAD)).max(0.0)
}

/// A scroll position kept within what the card's content allows. A position that is not a
/// number reads as the top.
pub fn clamp_markdown_scroll(e: &Element, scroll: f32) -> f32 {
    if scroll.is_finite() {
        scroll.clamp(0.0, markdown_max_scroll(e))
    } else {
        0.0
    }
}

/// Where the height estimate is as it walks a card's lines.
#[derive(Default)]
struct MarkdownFlow {
    fenced: bool,
    after_heading: bool,
}

impl MarkdownFlow {
    /// The height one source line takes up.
    fn line(&mut self, line: &str, plain: bool, width: f32) -> f32 {
        let trimmed = line.trim();
        if plain {
            return if trimmed.is_empty() {
                MARKDOWN_GAP
            } else {
                wrapped_lines(line, MARKDOWN_BODY, width) as f32 * body_line()
            };
        }
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            self.fenced = !self.fenced;
            return if self.fenced {
                2.0 * MARKDOWN_CODE_PAD
            } else {
                0.0
            };
        }
        if self.fenced {
            // Code keeps its lines whole and scrolls sideways, so each source line is one line.
            return MARKDOWN_CODE * MARKDOWN_CODE_LINE;
        }
        if trimmed.is_empty() {
            // A heading already left its gap below, so a blank line after it adds nothing.
            let gap = if self.after_heading {
                0.0
            } else {
                MARKDOWN_GAP
            };
            self.after_heading = false;
            return gap;
        }
        if let Some((size, text)) = heading(trimmed) {
            self.after_heading = true;
            let lines = wrapped_lines(text, size, width) as f32;
            return lines * size * 1.3 + 0.6 * size;
        }
        self.after_heading = false;
        if trimmed.starts_with('|') {
            return body_line() + MARKDOWN_ROW_PAD;
        }
        let lines = wrapped_lines(trimmed, MARKDOWN_BODY, width) as f32;
        let item = is_list_item(trimmed);
        lines * body_line() + if item { MARKDOWN_ITEM_GAP } else { 0.0 }
    }
}

fn body_line() -> f32 {
    MARKDOWN_BODY * MARKDOWN_BODY_LINE
}

/// The level, size and text of an ATX heading line, if it is one.
fn heading(line: &str) -> Option<(f32, &str)> {
    let level = line.bytes().take_while(|b| *b == b'#').count();
    let rest = line.get(level..)?;
    if !(1..=6).contains(&level) || !(rest.is_empty() || rest.starts_with(' ')) {
        return None;
    }
    let size = MARKDOWN_HEADINGS
        .get(level - 1)
        .copied()
        .unwrap_or(MARKDOWN_BODY);
    Some((size, rest.trim()))
}

/// Whether a trimmed line starts a bulleted or numbered list item.
fn is_list_item(line: &str) -> bool {
    let bullet = matches!(line.as_bytes(), [b'-' | b'*' | b'+', b' ', ..]);
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    bullet
        || (digits > 0
            && line
                .get(digits..)
                .is_some_and(|rest| rest.starts_with(". ")))
}

/// How many lines a text takes when wrapped to a width at a size. Very long lines are measured
/// whole, because the wrapper gives up on them.
fn wrapped_lines(text: &str, size: f32, width: f32) -> usize {
    let look = crate::render::text::Type {
        font: Font::Sans,
        size,
        weight: 400.0,
        italic: false,
    };
    if text.len() > 4_096 {
        let whole = crate::render::text::advance(text, look);
        return (whole / width).ceil().max(1.0) as usize;
    }
    crate::render::text::wrap(text, look, width, usize::MAX)
        .lines
        .len()
        .max(1)
}

// Code cards and tables

pub struct CodeLayout {
    pub font_size: f32,
    pub line_height: f32,
    /// World y of the top of line 1.
    pub top: f32,
    /// World x where the code starts.
    pub left: f32,
    /// Lines that fit in the card.
    pub visible: usize,
}

/// Where the lines of a code card are. The font shrinks to fit when no size is set.
pub fn code_layout(e: &Element) -> Option<CodeLayout> {
    let code = e.code.as_ref()?;
    let lines = code.text.split('\n').count().max(1);
    let widest = code
        .text
        .split('\n')
        .take(1_000)
        .map(|l| {
            l.chars()
                .map(|c| if c == '\t' { 4 } else { 1 })
                .sum::<usize>()
        })
        .max()
        .unwrap_or(1)
        .max(1);
    let digits = if code.line_numbers {
        (code.start_line as usize + lines).to_string().len().max(2) + 2
    } else {
        0
    };
    let room = (e.w - 32.0, e.h - TITLE_BAR - 12.0);
    let font_size = e.style.font_size.unwrap_or_else(|| {
        let wide = room.0 / ((widest + digits) as f32 * 0.6);
        let tall = room.1 / (lines as f32 * 1.6);
        wide.min(tall).clamp(6.0, 13.0)
    });
    let line_height = font_size * 1.6;
    Some(CodeLayout {
        font_size,
        line_height,
        top: e.y + TITLE_BAR,
        left: e.x + 16.0 + digits as f32 * font_size * 0.6,
        visible: (((room.1 + 8.0) / line_height).max(0.0).ceil() as usize).min(MAX_CODE_LINES),
    })
}

/// Roughly how wide sans text is, in multiples of its size.
fn estimated_ems(text: &str) -> f32 {
    text.chars()
        .take(400)
        .map(|c| match c {
            ' ' | 'i' | 'j' | 'l' | 'I' | '.' | ',' | ':' | ';' | '\'' | '|' | '!' => 0.29,
            'f' | 't' | 'r' | '/' | '(' | ')' | '[' | ']' | '-' => 0.4,
            'm' | 'w' | 'M' | 'W' | '@' => 0.92,
            'A'..='Z' => 0.71,
            c if c as u32 >= 0x2E80 => 1.0,
            _ => 0.6,
        })
        .sum()
}

pub struct TableLayout {
    /// World x of every column edge, left to right.
    pub columns: Vec<f32>,
    /// World y of every row edge, top to bottom.
    pub rows: Vec<f32>,
    pub font_size: f32,
}

/// Column and row edges, sized by how much text each holds and fitted to the element.
pub fn table_layout(e: &Element) -> Option<TableLayout> {
    let table = e.table.as_ref()?;
    let columns = table.rows.iter().map(Vec::len).max().unwrap_or(0).max(1);
    let rows = table.rows.len().max(1);
    let font_size = e.style.font_size.unwrap_or(13.0);
    // Padding and the narrowest column grow with the text, so a table drawn smaller (an import
    // scaled by `box`) wraps its cells as it does at full size.
    let scale = font_size.max(1.0) / 13.0;
    let pad = 22.0 * scale;
    // Text widths are estimated, so the layout needs no fonts: first room for the longest word of
    // each column, then a share of what is left by how much more each could use.
    let mut least = vec![0.0_f32; columns];
    let mut ideal = vec![0.0_f32; columns];
    for (i, text) in table.rows.iter().flat_map(|row| row.iter().enumerate()) {
        let widest = |parts: &mut dyn Iterator<Item = &str>| {
            parts.map(estimated_ems).fold(0.0, f32::max) * font_size
        };
        let word = widest(&mut text.split_whitespace()).min(font_size * 10.0);
        let line = widest(&mut text.lines()).min(font_size * 28.0);
        least[i] = least[i].max(word + pad);
        ideal[i] = ideal[i].max(line.max(word) + pad);
    }
    let total = |sizes: &[f32]| sizes.iter().sum::<f32>();
    let (floor, wish) = (total(&least), total(&ideal));
    let padded: Vec<f32> = if floor >= e.w || wish <= floor {
        least.iter().map(|w| w.max(8.0 * scale)).collect()
    } else if wish >= e.w {
        let k = (e.w - floor) / (wish - floor);
        least
            .iter()
            .zip(&ideal)
            .map(|(l, i)| l + (i - l) * k)
            .collect()
    } else {
        ideal.iter().map(|w| w.max(24.0 * scale)).collect()
    };
    let edges = |sizes: &[f32], start: f32, size: f32| {
        let total: f32 = sizes.iter().sum::<f32>().max(0.001);
        let mut at = 0.0;
        let mut out = vec![start];
        for s in sizes {
            at += s;
            out.push(start + size * at / total);
        }
        out
    };
    let xs = edges(&padded, e.x, e.w);
    let heights: Vec<f32> = (0..rows)
        .map(|r| {
            let lines = table.rows.get(r).map_or(1, |row| {
                row.iter()
                    .enumerate()
                    .map(|(i, cell)| {
                        let room = ((xs[i + 1] - xs[i] - pad) / font_size).max(1.0);
                        cell.split('\n')
                            .map(|l| ((estimated_ems(l) * 1.08 / room).ceil() as usize).max(1))
                            .sum::<usize>()
                    })
                    .max()
                    .unwrap_or(1)
            });
            lines.clamp(1, 20) as f32 + 0.9
        })
        .collect();
    Some(TableLayout {
        rows: edges(&heights, e.y, e.h),
        columns: xs,
        font_size,
    })
}

// Bounds

fn bounds_of<'a>(points: impl IntoIterator<Item = &'a Point>) -> Option<[f32; 4]> {
    let mut b = [
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    ];
    for p in points {
        b = [
            b[0].min(p[0]),
            b[1].min(p[1]),
            b[2].max(p[0]),
            b[3].max(p[1]),
        ];
    }
    (b[0] <= b[2]).then_some(b)
}

pub fn union(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

/// The world rectangle `[left, top, right, bottom]` around an element's own geometry.
pub fn bounds(index: &Index, e: &Element) -> [f32; 4] {
    let e = resolved_pin(index, e);
    if is_path(&e) {
        bounds_with(&e, &paths(index, &e))
    } else {
        bounds_with(&e, &[])
    }
}

pub(crate) fn bounds_with(e: &Element, strokes: &[Vec<Point>]) -> [f32; 4] {
    let found = if is_path(e) {
        bounds_of(strokes.iter().flatten())
    } else {
        let corners = [
            [e.x, e.y],
            [e.x + e.w, e.y],
            [e.x + e.w, e.y + e.h],
            [e.x, e.y + e.h],
        ]
        .map(|p| turned(e, p));
        bounds_of(&corners)
    };
    found.unwrap_or([e.x, e.y, e.x + e.w, e.y + e.h])
}

/// `bounds` including everything painted outside it: line width, heads, shadows and titles.
pub fn painted_bounds(e: &Element, strokes: &[Vec<Point>]) -> [f32; 4] {
    painted(e, strokes, true)
}

/// `painted_bounds`. `memo` says whether the ink outline may come from the cache; the uncached
/// answer is the reference the tests compare against.
fn painted(e: &Element, strokes: &[Vec<Point>], memo: bool) -> [f32; 4] {
    let mut b = bounds_with(e, strokes);
    let width = e.style.stroke_width;
    // An outline paints half its width beyond the path; a transparent one paints nothing.
    let outlined = width > 0.0 && e.style.stroke != "transparent";
    let grow = match e.kind.as_str() {
        "arrow" | "line" => {
            width
                + e.style
                    .arrow_size
                    .unwrap_or_else(|| 10.0_f32.max(width * 3.2))
        }
        "freehand" => width / 2.0 + 1.0,
        // How far their shadows reach (see `CARD_SHADOW` and the sticky's).
        "sticky" | "code" | "markdown" | "table" | "ui_card" | "ui_modal" => 14.0,
        // A timeline paints exactly its box: its lines and labels are kept inside it.
        kind if crate::source_element::is_source(kind) => 0.0,
        "diamond" | "triangle" => width,
        "text" => e.style.font_size.unwrap_or(14.0),
        _ => 1.0,
    };
    b = [b[0] - grow, b[1] - grow, b[2] + grow, b[3] + grow];
    if is_connector(e)
        && let Some(path) = strokes.first()
    {
        let mut reversed = path.clone();
        reversed.reverse();
        for (kind, path) in heads(e).into_iter().zip([&reversed, path]) {
            // The head as drawn, including any explicit `arrow_size` from scaling a drawing.
            let h = element_head(e, kind, path);
            if let Some(head) = bounds_of(
                h.strokes
                    .iter()
                    .chain(&h.fills)
                    .chain(&h.paper_fills)
                    .flatten(),
            ) {
                let r = width.max(0.0) / 2.0;
                b = union(b, [head[0] - r, head[1] - r, head[2] + r, head[3] + r]);
            }
        }
        for (_, _, placed) in connector_end_labels(e, None, path) {
            let r = width.max(0.0) / 2.0;
            b = union(
                b,
                [
                    placed.at[0] - r,
                    placed.at[1] - r,
                    placed.at[0] + placed.width + r,
                    placed.at[1] + placed.height() + r,
                ],
            );
        }
    }
    // The ink engine fits curves, varies the nib width, and adds hand movement. None of
    // those are bounded by the nominal element box or by half the requested stroke width.
    // Use the very same generated outline as the renderer, including rotation.
    if e.kind == "freehand"
        && outlined
        && (e.brush.is_some() || e.hand.is_some() || e.d.is_some() || !e.time_ms.is_empty())
    {
        let ink = if memo {
            cached_ink_bounds(e)
        } else {
            ink_bounds(e)
        };
        if let Some(ink) = ink {
            b = union(b, ink);
        }
    }
    // Hand-drawn outlines and hand-coloured hatch/marker fills can also overrun their
    // underlying geometry. Mine may be any valid calibrated profile, not just Sketch.
    if e.hand.is_some_and(|h| h != crate::scene::Hand::Clean) {
        let h = e.hand.unwrap_or(crate::scene::Hand::Clean);
        let (wobble, tremor, overshoot) = if h == crate::scene::Hand::Mine {
            (12.0, 3.0, 60.0)
        } else {
            let profile = crate::ink::profile(h).sane();
            (
                profile.wobble as f32,
                profile.tremor as f32,
                profile.overshoot as f32,
            )
        };
        let reach = wobble * 8.0 + tremor * 4.0 + overshoot + 2.0;
        let is_hand_shape = matches!(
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
        );
        // The default profile's exact freehand outline is already included; a calibrated
        // hand can be different, so conservatively allow every valid profile for Mine.
        // Marker and solid fills are clipped to their region, so only an outline or a hatch
        // (whose passes the hand draws) can reach past it with a calibrated hand.
        let hand_moves = outlined || e.style.fill_style == crate::scene::FillStyle::Hatch;
        if is_hand_shape || (e.kind == "freehand" && h == crate::scene::Hand::Mine && hand_moves) {
            let margin = reach + e.style.stroke_width.max(0.0) * 0.725;
            let base = bounds_with(e, strokes);
            b = union(
                b,
                [
                    base[0] - margin,
                    base[1] - margin,
                    base[2] + margin,
                    base[3] + margin,
                ],
            );
        }
    }
    if e.kind == "freehand"
        && e.closed
        && matches!(
            e.style.fill_style,
            crate::scene::FillStyle::Hatch | crate::scene::FillStyle::Marker
        )
    {
        let loops = crate::ink::region(&e.points, e.d.as_deref());
        if e.style.fill_style == crate::scene::FillStyle::Marker {
            // Marker paint (the wash and every pass) is clipped to the region, so it lies within
            // the region's own bounds. The hand's wobble and overshoot do not move clipped paint:
            // only the outline's width and the antialiased edge reach beyond the region.
            let mut region = bounds_with(e, strokes);
            for ring in &loops {
                let world: Vec<Point> = ring
                    .iter()
                    .map(|p| turned(e, [e.x + p[0], e.y + p[1]]))
                    .collect();
                if let Some(bounds) = bounds_of(&world) {
                    region = union(region, bounds);
                }
            }
            let outline = if outlined {
                e.style.stroke_width.max(0.0) / 2.0
            } else {
                0.0
            };
            let margin = outline + 1.0;
            b = union(
                b,
                [
                    region[0] - margin,
                    region[1] - margin,
                    region[2] + margin,
                    region[3] + margin,
                ],
            );
        } else if !loops.is_empty() {
            // Hatch passes are drawn by the hand, so they keep the hand's allowance.
            let size = e.style.stroke_width.max(2.0);
            let h = e.hand.unwrap_or(crate::scene::Hand::Clean);
            let hand = crate::ink::profile(h).sane();
            let (wobble, tremor, overshoot) = if h == crate::scene::Hand::Mine {
                (12.0, 3.0, 60.0)
            } else {
                (
                    hand.wobble as f32,
                    hand.tremor as f32,
                    hand.overshoot as f32,
                )
            };
            let margin = size * 0.725 + wobble * 8.0 + tremor * 4.0 + overshoot + 2.0;
            let base = bounds_with(e, strokes);
            b = union(
                b,
                [
                    base[0] - margin,
                    base[1] - margin,
                    base[2] + margin,
                    base[3] + margin,
                ],
            );
        }
    }
    if e.kind == "frame"
        && e.shape.is_none()
        && e.label.as_deref().is_some_and(|s| !s.trim().is_empty())
    {
        // The title is above the frame before the whole card is rotated.
        let title = [
            [e.x, e.y - FRAME_TITLE],
            [e.x + e.w.max(40.0), e.y - FRAME_TITLE],
            [e.x + e.w.max(40.0), e.y],
            [e.x, e.y],
        ]
        .map(|p| turned(e, p));
        if let Some(title) = bounds_of(&title) {
            b = union(b, title);
        }
    }
    if is_connector(e)
        && e.label.as_deref().is_some_and(|s| !s.trim().is_empty())
        && let Some(path) = strokes.first()
    {
        // Connector labels may extend beyond the line, in particular on a vertical connector.
        // Eight lines and this width are the renderer's maximum for a connector label.
        let size = e.style.font_size.unwrap_or(13.0);
        let middle = along(path, path_length(path) / 2.0);
        let half_width = 180.0_f32.max(size * 8.0) / 2.0 + 4.0;
        let half_height = size * 1.3 * 8.0 / 2.0 + 4.0;
        b = union(
            b,
            [
                middle[0] - half_width,
                middle[1] - half_height,
                middle[0] + half_width,
                middle[1] + half_height,
            ],
        );
    }
    b
}

/// The painted outline of a hand-drawn stroke from the ink engine, in world coordinates, rotation
/// included. This is the uncached computation; `cached_ink_bounds` gives the same answer.
fn ink_bounds(e: &Element) -> Option<[f32; 4]> {
    use crate::ink::{self, StrokeInput};
    use crate::scene::{Brush, Hand};
    let hand = ink::profile(e.hand.unwrap_or(Hand::Clean));
    let ink = ink::ink(&StrokeInput {
        points: &e.points,
        d: e.d.as_deref(),
        closed: e.closed,
        brush: e.brush.unwrap_or(Brush::Ink),
        hand: &hand,
        size: e.style.stroke_width,
        pressure: &e.pressure,
        tilt: &e.tilt,
        time_ms: &e.time_ms,
        seed: &e.id,
        natural: !e.time_ms.is_empty(),
        smooth: e.smooth.unwrap_or(true),
    });
    let outline: Vec<Point> = ink
        .outlines()
        .into_iter()
        .flatten()
        .map(|p| turned(e, [e.x + p[0], e.y + p[1]]))
        .collect();
    bounds_of(&outline)
}

/// Most ink outlines kept at once. The ink engine is the slow part of `painted_bounds`, and a
/// canvas redraws every frame, so the answers are remembered between frames.
const INK_CACHE_LIMIT: usize = 16_384;

thread_local! {
    static INK_BOUNDS: RefCell<HashMap<u64, Option<[f32; 4]>>> = RefCell::default();
}

/// `ink_bounds`, remembered under a hash of every input it reads.
fn cached_ink_bounds(e: &Element) -> Option<[f32; 4]> {
    let key = ink_key(e);
    INK_BOUNDS.with_borrow_mut(|cache| remember(cache, key, || ink_bounds(e)))
}

/// The answer under `key`, computed and stored when missing. The store is emptied first when it
/// is full, so it never grows past `INK_CACHE_LIMIT`.
fn remember(
    cache: &mut HashMap<u64, Option<[f32; 4]>>,
    key: u64,
    compute: impl FnOnce() -> Option<[f32; 4]>,
) -> Option<[f32; 4]> {
    if let Some(found) = cache.get(&key) {
        return *found;
    }
    if cache.len() >= INK_CACHE_LIMIT {
        cache.clear();
    }
    let bounds = compute();
    cache.insert(key, bounds);
    bounds
}

/// A 64-bit hash of every field `ink_bounds` reads. Destructured, so a new field cannot be
/// left out without a decision here.
fn ink_key(e: &Element) -> u64 {
    let Element {
        id,
        kind,
        x,
        y,
        w,
        h,
        label: _,
        style,
        points,
        bindings: _,
        connector,
        rotation,
        group: _,
        parent: _,
        pin: _,
        locked: _,
        hidden: _,
        author: _,
        stage: _,
        // Replay settings only; a scene is never painted.
        scene: _,
        component: _,
        style_ref: _,
        palette: _,
        brush,
        hand,
        smooth,
        closed,
        d,
        pressure,
        time_ms,
        tilt,
        image: _,
        code: _,
        table: _,
        markdown: _,
        lane: _,
        timeline: _,
        chart: _,
        diagram: _,
        shape: _,
        uml_class,
        uml_sequence,
        stencil: _,
        ports: _,
        link: _,
        source: _,
    } = e;
    let Style {
        stroke_width,
        stroke: _,
        fill: _,
        corner_radius: _,
        roughness: _,
        opacity: _,
        fill_style: _,
        fill_angle: _,
        dash: _,
        route: _,
        arrow_start: _,
        arrow_end: _,
        arrow_size: _,
        font: _,
        font_size: _,
        align: _,
        text_color: _,
        flow,
        effect,
        ..
    } = style;
    let mut state = DefaultHasher::new();
    (id, kind, brush, hand, smooth, closed, d, time_ms).hash(&mut state);
    uml_class.hash(&mut state);
    uml_sequence
        .as_ref()
        .map(|s| s.text.as_str())
        .hash(&mut state);
    crate::flow::hash_optional_flow(flow.as_ref(), &mut state);
    crate::flow::hash_optional_effect(effect.as_ref(), &mut state);
    connector.hash(&mut state);
    [*x, *y, *w, *h, *rotation, *stroke_width]
        .map(f32::to_bits)
        .hash(&mut state);
    points.len().hash(&mut state);
    for p in points {
        p.map(f32::to_bits).hash(&mut state);
    }
    pressure.len().hash(&mut state);
    for v in pressure {
        v.to_bits().hash(&mut state);
    }
    tilt.len().hash(&mut state);
    for t in tilt {
        t.map(f32::to_bits).hash(&mut state);
    }
    state.finish()
}

/// The world rectangle `[left, top, right, bottom]` around everything visible.
pub fn content_bounds(document: &Document, keep: impl Fn(&Element) -> bool) -> Option<[f32; 4]> {
    let index = Index::new(document);
    document
        .elements
        .iter()
        .filter(|e| !e.hidden && e.kind != "scene" && keep(e))
        .map(|e| {
            let e = resolved_pin(&index, e);
            let strokes = if is_path(&e) {
                paths(&index, &e)
            } else {
                Vec::new()
            };
            painted_bounds(&e, &strokes)
        })
        .reduce(union)
}

// Hit-testing

fn segment_distance(p: Point, a: Point, b: Point) -> f32 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let length2 = dx * dx + dy * dy;
    let t = if length2 < f32::EPSILON {
        0.0
    } else {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / length2).clamp(0.0, 1.0)
    };
    distance(p, [a[0] + t * dx, a[1] + t * dy])
}

/// The winding number of a point around one ring: non-zero inside, signed by direction.
pub fn winding(p: Point, polygon: &[Point]) -> i32 {
    let mut winding = 0;
    for (i, a) in polygon.iter().enumerate() {
        let b = polygon[(i + 1) % polygon.len()];
        if (a[1] <= p[1]) != (b[1] <= p[1]) {
            let x = a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
            if x > p[0] {
                winding += if b[1] > a[1] { 1 } else { -1 };
            }
        }
    }
    winding
}

/// Nonzero winding, the rule fills are drawn with.
pub fn inside(p: Point, polygon: &[Point]) -> bool {
    winding(p, polygon) != 0
}

/// Whether a point lies in a compound region under the non-zero rule: inside an outer ring
/// and not in a hole wound against it, or inside an island within a hole. This is the fill
/// the renderer paints, so a boolean result's hole does not take a click.
pub fn inside_compound(p: Point, regions: &[Vec<Point>]) -> bool {
    regions.iter().map(|r| winding(p, r)).sum::<i32>() != 0
}

/// Whether a point is on an element, with `slack` world units of tolerance.
pub fn touches(index: &Index, e: &Element, p: Point, slack: f32) -> bool {
    let bound = resolved_pin(index, e);
    let e = bound.as_ref();
    if is_path(e) {
        let reach = slack.max(e.style.stroke_width / 2.0);
        let strokes = paths(index, e);
        let body = strokes
            .iter()
            .flat_map(|s| s.windows(2))
            .any(|w| segment_distance(p, w[0], w[1]) <= reach)
            // A one-point stroke has no segment to measure; its point is the whole mark. For
            // longer strokes this adds nothing: a vertex within reach is an endpoint of a
            // segment already within reach.
            || strokes
                .iter()
                .flat_map(|s| s.iter())
                .any(|&v| distance(p, v) <= reach)
            || (has_fill(e, index.version) && inside_compound(p, &regions_of(e, &strokes)));
        if body || !is_connector(e) {
            return body;
        }
        let Some(path) = strokes.first() else {
            return false;
        };
        let mut reversed = path.clone();
        reversed.reverse();
        let on = |line: &Vec<Point>| {
            line.windows(2)
                .any(|w| segment_distance(p, w[0], w[1]) <= reach)
        };
        let on_head = heads(e)
            .into_iter()
            .zip([&reversed, path])
            .map(|(kind, path)| element_head(e, kind, path))
            .any(|head| {
                head.strokes.iter().any(on)
                    || head.fills.iter().any(|fill| {
                        inside(p, fill)
                            || on(fill)
                            || fill
                                .first()
                                .zip(fill.last())
                                .is_some_and(|(a, b)| segment_distance(p, *a, *b) <= reach)
                    })
            });
        if on_head {
            return true;
        }
        let dye = reach.max(2.0);
        return connector_end_labels(e, Some(index), path)
            .into_iter()
            .any(|(_, _, placed)| {
                p[0] >= placed.at[0] - dye
                    && p[0] <= placed.at[0] + placed.width + dye
                    && p[1] >= placed.at[1] - dye
                    && p[1] <= placed.at[1] + placed.height() + dye
            });
    }
    contains(e, p, 0.0)
}

/// Whether a point is within `margin` of an area element's real outline.
fn contains(e: &Element, p: Point, margin: f32) -> bool {
    let c = centre(e);
    let local = rotate(p, c, -e.rotation);
    if (e.kind == "shape" || (e.kind == "frame" && e.shape.is_some()))
        && let Some((rings, rule)) = crate::shape::outline_rings(e)
    {
        let q = [local[0] - e.x, local[1] - e.y];
        let sum: i32 = rings.iter().map(|ring| winding(q, ring)).sum();
        let inside = match rule {
            crate::packs::format::FillRule::NonZero => sum != 0,
            crate::packs::format::FillRule::EvenOdd => sum % 2 != 0,
        };
        let edge_dist = rings
            .iter()
            .map(|ring| ring_distance(q, ring))
            .fold(f32::INFINITY, f32::min);
        let filled = e.kind == "shape"
            || (e.style.fill != "transparent" && e.style.fill_style != crate::scene::FillStyle::None);
        if filled {
            return inside || edge_dist <= margin.max(0.5);
        }
        return edge_dist <= 6.0_f32.max(margin);
    }
    let (hw, hh) = (
        (e.w / 2.0 + margin).max(0.01),
        (e.h / 2.0 + margin).max(0.01),
    );
    let (nx, ny) = ((local[0] - c[0]).abs() / hw, (local[1] - c[1]).abs() / hh);
    match e.kind.as_str() {
        "ellipse" => nx * nx + ny * ny <= 1.0,
        "diamond" => nx + ny <= 1.0,
        "triangle" => {
            let sy = (local[1] - c[1]) / hh;
            sy >= -1.0 && sy <= 1.0 && nx <= (sy + 1.0) * 0.5
        }
        _ => nx <= 1.0 && ny <= 1.0,
    }
}

/// Whether world point `p` falls inside `e`'s unrotated outline (inverse-rotated by `-e.rotation`).
/// Uses exact geometry for ellipses, diamonds, pack shape outlines, and closed freehand shapes.
pub fn point_inside_shape_outline(e: &Element, p: Point) -> bool {
    if e.w <= 0.0 || e.h <= 0.0 {
        return false;
    }
    let c = centre(e);
    let local = if e.rotation == 0.0 {
        p
    } else {
        rotate(p, c, -e.rotation)
    };
    if (e.kind == "shape" || (e.kind == "frame" && e.shape.is_some()))
        && let Some((rings, rule)) = crate::shape::outline_rings(e)
    {
        let q = [local[0] - e.x, local[1] - e.y];
        let sum: i32 = rings.iter().map(|ring| winding(q, ring)).sum();
        return match rule {
            crate::packs::format::FillRule::NonZero => sum != 0,
            crate::packs::format::FillRule::EvenOdd => sum % 2 != 0,
        };
    }
    if e.kind == "freehand" && e.closed {
        let poly = outline(e, 1.5);
        if poly.len() >= 3 {
            return winding(local, &poly) != 0;
        }
        return false;
    }
    let (rx, ry) = (e.w / 2.0, e.h / 2.0);
    match e.kind.as_str() {
        "ellipse" => {
            let dx = (local[0] - c[0]) / rx;
            let dy = (local[1] - c[1]) / ry;
            dx * dx + dy * dy <= 1.001
        }
        "diamond" => (local[0] - c[0]).abs() / rx + (local[1] - c[1]).abs() / ry <= 1.001,
        "triangle" => {
            let nx = (local[0] - c[0]).abs() / rx;
            let sy = (local[1] - c[1]) / ry;
            sy >= -1.001 && sy <= 1.001 && nx <= (sy + 1.0) * 0.5 + 0.001
        }
        _ => {
            local[0] >= e.x
                && local[0] <= e.x + e.w
                && local[1] >= e.y
                && local[1] <= e.y + e.h
        }
    }
}

/// Computes the largest axis-aligned rectangle `[x, y, w, h]` inside a boolean grid
/// using the classic histogram-stack algorithm. Returns cell coordinates `(c0, r0, c1, r1)`
/// inclusive-exclusive.
fn largest_grid_rect(grid: &[bool], cols: usize, rows: usize) -> Option<(usize, usize, usize, usize)> {
    let mut heights = vec![0usize; cols];
    let mut best_area = 0usize;
    let mut best = None;
    let mut stack: Vec<(usize, usize)> = Vec::with_capacity(cols);
    for r in 0..rows {
        for c in 0..cols {
            heights[c] = if grid[r * cols + c] { heights[c] + 1 } else { 0 };
        }
        stack.clear();
        for c in 0..=cols {
            let h = if c < cols { heights[c] } else { 0 };
            let mut start = c;
            while let Some(&(prev_c, prev_h)) = stack.last() {
                if prev_h <= h {
                    break;
                }
                stack.pop();
                let area = prev_h * (c - prev_c);
                if area > best_area {
                    best_area = area;
                    best = Some((prev_c, r + 1 - prev_h, c, r + 1));
                }
                start = prev_c;
            }
            stack.push((start, h));
        }
    }
    best
}

/// Canonical safe interior rectangle `[x, y, w, h]` in element-local (unrotated, top-left origin)
/// coordinates for shapes that enclose usable rectangular space for text, tables, or child items.
/// Returns `None` for connectors, bare text, images, thin bars, stick figures, or shapes too small.
pub fn interior_rect(e: &Element) -> Option<[f32; 4]> {
    if e.hidden || !e.w.is_finite() || !e.h.is_finite() || e.w < 44.0 || e.h < 24.0 {
        return None;
    }
    let (w, h) = (e.w, e.h);
    let pad = 6.0_f32.min(w * 0.08).min(h * 0.08);
    let raw = match e.kind.as_str() {
        "rect" | "sticky" | "frame" | "ui_card" | "ui_modal" | "ui_navbar" | "ui_button"
        | "ui_input" => {
            if e.shape.is_some() {
                shape_interior_rect(e)?
            } else {
                [pad, pad, (w - 2.0 * pad).max(0.0), (h - 2.0 * pad).max(0.0)]
            }
        }
        "lane" => {
            let vertical = e
                .lane
                .as_ref()
                .is_some_and(|l| l.orientation == crate::scene::LaneOrientation::Vertical);
            if vertical {
                let top = h.min(40.0) + pad;
                [pad, top, (w - 2.0 * pad).max(0.0), (h - top - pad).max(0.0)]
            } else {
                let left = w.min(112.0) + pad;
                [
                    left,
                    pad,
                    (w - left - pad).max(0.0),
                    (h - 2.0 * pad).max(0.0),
                ]
            }
        }
        "ellipse" => [0.15 * w, 0.15 * h, 0.70 * w, 0.70 * h],
        "diamond" => [0.25 * w, 0.25 * h, 0.50 * w, 0.50 * h],
        "triangle" => [0.25 * w, 0.50 * h, 0.50 * w, 0.50 * h],
        "database" => {
            let cap = (h / 5.0).clamp(1.0, 18.0);
            let top = cap * 1.35;
            let bot = cap * 0.65;
            [pad, top, (w - 2.0 * pad).max(0.0), (h - top - bot).max(0.0)]
        }
        "shape" => shape_interior_rect(e)?,
        "freehand" if e.closed => {
            let poly = outline(e, 2.0);
            if poly.len() < 3 {
                return None;
            }
            const N: usize = 16;
            let mut grid = [false; N * N];
            for r in 0..N {
                let fy = (r as f32 + 0.5) / N as f32;
                for c in 0..N {
                    let fx = (c as f32 + 0.5) / N as f32;
                    let pt = [e.x + fx * w, e.y + fy * h];
                    grid[r * N + c] = winding(pt, &poly) != 0;
                }
            }
            let (c0, r0, c1, r1) = largest_grid_rect(&grid, N, N)?;
            let frac_area = ((c1 - c0) * (r1 - r0)) as f32 / (N * N) as f32;
            if frac_area < 0.22 {
                return None;
            }
            [
                (c0 as f32 / N as f32) * w,
                (r0 as f32 / N as f32) * h,
                ((c1 - c0) as f32 / N as f32) * w,
                ((r1 - r0) as f32 / N as f32) * h,
            ]
        }
        _ => return None,
    };
    if raw[2] < 32.0 || raw[3] < 18.0 {
        return None;
    }
    Some(raw)
}

fn shape_interior_rect(e: &Element) -> Option<[f32; 4]> {
    let shape = e.shape.as_ref()?;
    let (w, h) = (e.w, e.h);
    // If the shape defines a top header label_box (e.g. network/boundary, uml/package,
    // uml/system-boundary), reserve the body below the header strip for contained elements.
    if let Some([bx, by, bw, bh]) = shape.label_box
        && shape.label_at == crate::packs::format::LabelAt::Inside
        && by <= 0.16
        && by + bh <= 0.40
        && bw >= 0.45
    {
        let pad = 6.0_f32.min(w * 0.06).min(h * 0.06);
        let top = (by + bh) * h + pad * 0.5;
        let rect = [
            (bx * w).max(pad),
            top,
            (w - 2.0 * (bx * w).max(pad)).max(0.0),
            (h - top - pad).max(0.0),
        ];
        if rect[2] >= 32.0 && rect[3] >= 18.0 {
            return Some(rect);
        }
    }
    let (rings, rule) = crate::shape::outline_rings(e)?;
    const N: usize = 16;
    let mut grid = [false; N * N];
    for r in 0..N {
        let fy = (r as f32 + 0.5) / N as f32;
        for c in 0..N {
            let fx = (c as f32 + 0.5) / N as f32;
            let q = [fx * w, fy * h];
            let sum: i32 = rings.iter().map(|ring| winding(q, ring)).sum();
            grid[r * N + c] = match rule {
                crate::packs::format::FillRule::NonZero => sum != 0,
                crate::packs::format::FillRule::EvenOdd => sum % 2 != 0,
            };
        }
    }
    let (c0, r0, c1, r1) = largest_grid_rect(&grid, N, N)?;
    let frac_area = ((c1 - c0) * (r1 - r0)) as f32 / (N * N) as f32;
    if frac_area < 0.22 {
        return None;
    }
    Some([
        (c0 as f32 / N as f32) * w,
        (r0 as f32 / N as f32) * h,
        ((c1 - c0) as f32 / N as f32) * w,
        ((r1 - r0) as f32 / N as f32) * h,
    ])
}

/// The smallest distance from a point to a closed ring of points.
fn ring_distance(p: Point, ring: &[Point]) -> f32 {
    if ring.len() < 2 {
        return f32::INFINITY;
    }
    let n = ring.len();
    (0..n)
        .map(|i| segment_distance(p, ring[i], ring[(i + 1) % n]))
        .fold(f32::INFINITY, f32::min)
}

/// The topmost visible element under a point. Tests use it; the editor uses `hit_where`.
#[cfg(test)]
pub fn hit(document: &Document, x: f32, y: f32) -> Option<String> {
    hit_where(document, x, y, |_| true)
}

/// The topmost visible element under a point that `allowed` accepts. Elements it refuses are
/// passed over, so the element beneath them can be found.
pub fn hit_where(
    document: &Document,
    x: f32,
    y: f32,
    allowed: impl Fn(&Element) -> bool,
) -> Option<String> {
    let slack = 8.0 / document.viewport.zoom;
    // Only elements whose painted box reaches the point can be touched. The cache walks the
    // grid cells around it instead of the whole document, and returns them in the exact order
    // a reverse scan of draw_order would.
    let mut candidates = Vec::new();
    crate::spatial::DocCache::with_cached(document, |cache| {
        cache.query_point([x, y], slack, &mut candidates);
    });
    if candidates.is_empty() {
        return None;
    }
    let index = Index::new(document);
    candidates
        .into_iter()
        .map(|i| &document.elements[i])
        .find(|e| !e.hidden && allowed(e) && touches(&index, e, [x, y], slack))
        .map(|e| e.id.clone())
}

/// The topmost element a connector can attach to within `radius` of a point.
pub fn bindable_near(document: &Document, x: f32, y: f32, radius: f32) -> Option<String> {
    // Targets are selected by their stored boxes, which is what `contains` tests here; a pin
    // bound to a mark still attaches where it was stored.
    let mut candidates = Vec::new();
    crate::spatial::DocCache::with_cached(document, |cache| {
        cache.query_bindable_point([x, y], radius, &mut candidates);
    });
    candidates
        .into_iter()
        .map(|i| &document.elements[i])
        .find(|e| {
            // A scene is never a connector's end: it is not painted.
            !e.hidden
                && !is_path(e)
                && e.kind != "text"
                && e.kind != "scene"
                && contains(e, [x, y], radius)
                // Inside a frame the canvas is free; only its border takes connectors.
                && (!matches!(e.kind.as_str(), "frame" | "lane") || !contains(e, [x, y], -radius))
        })
        .map(|e| e.id.clone())
}

// Text defaults shared by drawing and bounds

pub fn font_size(e: &Element) -> f32 {
    e.style.font_size.unwrap_or(match e.kind.as_str() {
        "sticky" => 16.0,
        _ => 14.0,
    })
}

pub fn align(e: &Element) -> Align {
    e.style.align.unwrap_or(match e.kind.as_str() {
        "table" | "code" => Align::Left,
        _ => Align::Center,
    })
}

pub fn font(e: &Element) -> Font {
    e.style.font.unwrap_or_default()
}

#[cfg(test)]
#[path = "geometry_tests.rs"]
mod tests;

#[cfg(test)]
mod milestone_arrow_tests {
    use super::*;
    use crate::scene::{Anchor, Bindings, Document, Element, TimelineData};

    fn document(mark: &str) -> Document {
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
        let mut shot = Element::new("rect", 900.0, 200.0);
        shot.id = "shot".into();
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "arrow".into();
        arrow.bindings = Some(Bindings {
            start_id: Some("life".into()),
            end_id: Some("shot".into()),
            start_anchor: Some(Anchor::Mark(mark.into())),
            end_anchor: None,
            ..Bindings::default()
        });
        Document {
            elements: vec![tl, shot, arrow],
            ..Document::default()
        }
    }

    #[test]
    fn an_arrow_from_a_milestone_starts_exactly_on_it() {
        let doc = document("job");
        let job = crate::timeline::mark_point(&doc.elements[0], "job").expect("shown");
        let path = arrow_points(&doc, &doc.elements[2]);
        assert_eq!(path[0], job);
    }

    #[test]
    fn an_arrow_to_an_unknown_milestone_is_not_drawn() {
        let doc = document("nope");
        assert!(arrow_points(&doc, &doc.elements[2]).is_empty());
        assert!(paths(&Index::new(&doc), &doc.elements[2]).is_empty());
    }

    #[test]
    fn an_arrow_to_a_milestone_not_yet_reached_is_not_drawn() {
        let mut doc = document("lead");
        doc.elements[0].timeline.as_mut().unwrap().until = Some(2010.0);
        assert!(arrow_points(&doc, &doc.elements[2]).is_empty());
    }
}

#[cfg(test)]
mod pin_mark_tests {
    use super::*;
    use crate::scene::{Anchor, Bindings, ChartData, Document, Element, TimelineData};

    fn close(a: Point, b: Point) -> bool {
        (a[0] - b[0]).hypot(a[1] - b[1]) < 0.01
    }

    fn pin_on(host: Element, mark: &str) -> Document {
        let mut pin = Element::new("ellipse", 0.0, 0.0);
        pin.id = "pin".into();
        pin.pin = true;
        pin.w = 32.0;
        pin.h = 32.0;
        pin.parent = Some(host.id.clone());
        pin.bindings = Some(Bindings {
            start_id: Some(host.id.clone()),
            start_anchor: Some(Anchor::Mark(mark.into())),
            end_id: None,
            end_anchor: None,
            ..Bindings::default()
        });
        Document {
            elements: vec![host, pin],
            ..Document::default()
        }
    }

    fn timeline_host() -> Element {
        let mut tl = Element::new("timeline", 100.0, 50.0);
        tl.id = "life".into();
        tl.w = 700.0;
        tl.h = 600.0;
        tl.timeline = Some(TimelineData {
            text: crate::timeline::MILESTONE_EXAMPLE.into(),
            until: None,
        });
        tl
    }

    fn chart_host() -> Element {
        let mut c = Element::new("chart", 100.0, 100.0);
        c.id = "sales".into();
        c.w = 640.0;
        c.h = 420.0;
        c.chart = Some(ChartData {
            text: "chart bar\ndata\nQ,A\nq1,50\nq2,80\n".into(),
            reveal: None,
        });
        c
    }

    #[test]
    fn a_pin_on_a_milestone_is_drawn_exactly_on_it() {
        let doc = pin_on(timeline_host(), "job");
        let job = crate::timeline::mark_point(&doc.elements[0], "job").expect("shown");
        let index = Index::new(&doc);
        let resolved = resolved_pin(&index, &doc.elements[1]);
        let centre = centre(&resolved);
        assert!(close(centre, job), "{centre:?} is not on {job:?}");
    }

    #[test]
    fn a_pin_on_a_data_point_moves_when_the_chart_moves() {
        let mut doc = pin_on(chart_host(), "q2");
        let before = {
            let index = Index::new(&doc);
            centre(&resolved_pin(&index, &doc.elements[1]))
        };
        doc.elements[0].x += 50.0;
        doc.elements[0].y += 30.0;
        let after = {
            let index = Index::new(&doc);
            centre(&resolved_pin(&index, &doc.elements[1]))
        };
        assert_eq!(after, [before[0] + 50.0, before[1] + 30.0]);
    }

    #[test]
    fn a_pin_with_no_binding_is_drawn_exactly_as_stored() {
        let mut doc = pin_on(chart_host(), "q2");
        doc.elements[1].bindings = None;
        doc.elements[1].x = 5.0;
        doc.elements[1].y = 7.0;
        let index = Index::new(&doc);
        let resolved = resolved_pin(&index, &doc.elements[1]);
        assert_eq!((resolved.x, resolved.y), (5.0, 7.0));
    }

    #[test]
    fn a_pin_on_an_unknown_mark_falls_back_to_where_it_is_stored() {
        let mut doc = pin_on(chart_host(), "q9");
        doc.elements[1].x = 11.0;
        doc.elements[1].y = 13.0;
        let index = Index::new(&doc);
        let resolved = resolved_pin(&index, &doc.elements[1]);
        assert_eq!((resolved.x, resolved.y), (11.0, 13.0));
    }

    #[test]
    fn detaching_a_bound_pin_leaves_it_where_it_was_drawn_with_no_binding() {
        let doc = pin_on(chart_host(), "q2");
        let index = Index::new(&doc);
        let drawn = centre(&resolved_pin(&index, &doc.elements[1]));
        let detached = detach_pin(&index, &doc.elements[1]).expect("a binding to detach");
        assert_eq!(centre(&detached), drawn);
        assert!(detached.bindings.is_none());
    }

    #[test]
    fn a_pin_with_nothing_to_detach_gets_back_none() {
        let mut doc = pin_on(chart_host(), "q2");
        doc.elements[1].bindings = None;
        let index = Index::new(&doc);
        assert!(detach_pin(&index, &doc.elements[1]).is_none());
    }
}

#[cfg(test)]
mod line_jump_tests {
    use super::*;
    use crate::scene::{Bindings, LineJump};

    fn polyline(id: &str, points: Vec<Point>, jump: LineJump) -> Element {
        let mut e = Element::new("line", 0.0, 0.0);
        e.id = id.into();
        (e.x, e.y) = (0.0, 0.0);
        e.points = points;
        e.style.line_jump = jump;
        e
    }

    fn document(elements: Vec<Element>) -> Document {
        Document {
            elements,
            ..Document::default()
        }
    }

    fn has_point_near(path: &[Point], target: Point, tol: f32) -> bool {
        path.iter().any(|&p| distance(p, target) <= tol)
    }

    #[test]
    fn legacy_connectors_draw_exactly_as_before_without_touching_jump_cache() {
        let h = polyline("h", vec![[0.0, 100.0], [200.0, 100.0]], LineJump::None);
        let v = polyline("v", vec![[100.0, 0.0], [100.0, 200.0]], LineJump::None);
        let doc = document(vec![h, v]);
        let index = Index::new(&doc);
        let drawn = draw_paths(&index, &doc.elements[0]);
        assert_eq!(drawn.len(), 1);
        assert_eq!(drawn[0], paths(&index, &doc.elements[0])[0]);
        assert_eq!(drawn, vec![vec![[0.0, 100.0], [200.0, 100.0]]]);
        assert!(
            index.jumps.borrow().is_none(),
            "legacy rendering must not build the jump cache"
        );
    }

    #[test]
    fn a_gap_splits_the_owning_line_around_the_crossing_and_keeps_bindings_hit_testing() {
        let h = polyline("h", vec![[0.0, 100.0], [200.0, 100.0]], LineJump::Gap);
        let v = polyline("v", vec![[100.0, 0.0], [100.0, 200.0]], LineJump::None);
        let doc = document(vec![h, v]);
        let index = Index::new(&doc);
        let base = arrow_points(&doc, &doc.elements[0]);
        let drawn = draw_paths(&index, &doc.elements[0]);
        assert_eq!(drawn.len(), 3, "base route plus the two sides of the gap");
        assert_eq!(drawn[0], base, "the complete route stays first");
        let (left, right) = (&drawn[1], &drawn[2]);
        assert_eq!(left.first(), Some(&[0.0, 100.0]));
        assert_eq!(right.last(), Some(&[200.0, 100.0]));
        assert!(left.last().unwrap()[0] < 100.0 - 5.0);
        assert!(right.first().unwrap()[0] > 100.0 + 5.0);
        assert!(
            left.windows(2)
                .chain(right.windows(2))
                .all(|w| !(w[0][0] <= 100.0 && w[1][0] >= 100.0)),
            "nothing is stroked across the crossing"
        );
        // The other line is untouched, and the owning line is still hit on its full route.
        let other = draw_paths(&index, &doc.elements[1]);
        assert_eq!(other, vec![vec![[100.0, 0.0], [100.0, 200.0]]]);
        assert!(touches(&index, &doc.elements[0], [100.0, 100.0], 1.0));
        assert_eq!(arrow_points(&doc, &doc.elements[0]), base);
    }

    #[test]
    fn a_horizontal_bridge_hops_over_the_crossing_and_a_vertical_one_hops_right() {
        let h = polyline("h", vec![[0.0, 100.0], [200.0, 100.0]], LineJump::Bridge);
        let v = polyline("v", vec![[100.0, 0.0], [100.0, 200.0]], LineJump::None);
        let doc = document(vec![h, v]);
        let index = Index::new(&doc);
        let drawn = draw_paths(&index, &doc.elements[0]);
        assert_eq!(drawn.len(), 2, "base route plus the bridged piece");
        assert_eq!(drawn[0], vec![[0.0, 100.0], [200.0, 100.0]]);
        let piece = &drawn[1];
        assert!(piece.len() > 10, "the bridge is an arc polyline");
        assert_eq!(piece.first(), Some(&[0.0, 100.0]));
        assert_eq!(piece.last(), Some(&[200.0, 100.0]));
        let r = jump_radius(2.0);
        assert!(
            has_point_near(piece, [100.0, 100.0 - r], 0.05),
            "the horizontal bridge hops upward: {piece:?}"
        );
        assert!(piece.iter().all(|p| p[1] <= 100.001));
        assert!(piece.iter().all(|p| p[0] >= 0.0 && p[0] <= 200.0));

        let h2 = polyline("h2", vec![[0.0, 100.0], [200.0, 100.0]], LineJump::None);
        let v2 = polyline("v2", vec![[100.0, 0.0], [100.0, 200.0]], LineJump::Bridge);
        let doc = document(vec![h2, v2]);
        let index = Index::new(&doc);
        let drawn = draw_paths(&index, &doc.elements[1]);
        assert_eq!(drawn.len(), 2);
        assert_eq!(drawn[0], vec![[100.0, 0.0], [100.0, 200.0]]);
        let piece = &drawn[1];
        assert!(
            has_point_near(piece, [100.0 + r, 100.0], 0.05),
            "the vertical bridge hops right: {piece:?}"
        );
        assert_eq!(piece.first(), Some(&[100.0, 0.0]));
        assert_eq!(piece.last(), Some(&[100.0, 200.0]));
    }

    #[test]
    fn both_connectors_asking_for_a_jump_still_give_it_exactly_one_owner() {
        let h = polyline("h", vec![[0.0, 100.0], [200.0, 100.0]], LineJump::Gap);
        let v = polyline("v", vec![[100.0, 0.0], [100.0, 200.0]], LineJump::Bridge);
        // Swap document order: the horizontal line owns the crossing either way.
        for elements in [vec![h.clone(), v.clone()], vec![v.clone(), h.clone()]] {
            let doc = document(elements);
            let index = Index::new(&doc);
            let hd = draw_paths(&index, &doc.elements.iter().find(|e| e.id == "h").unwrap());
            let vd = draw_paths(&index, &doc.elements.iter().find(|e| e.id == "v").unwrap());
            assert_eq!(hd.len(), 3, "horizontal owns the gap");
            assert_eq!(vd.len(), 1, "vertical passes straight through");
        }
        // Only one of them asking still gives that connector the jump.
        let h = polyline("h", vec![[0.0, 100.0], [200.0, 100.0]], LineJump::None);
        let v = polyline("v", vec![[100.0, 0.0], [100.0, 200.0]], LineJump::Gap);
        let doc = document(vec![h, v]);
        let index = Index::new(&doc);
        assert_eq!(draw_paths(&index, &doc.elements[0]).len(), 1);
        assert_eq!(draw_paths(&index, &doc.elements[1]).len(), 3);
    }

    #[test]
    fn jumps_are_skipped_at_endpoints_corners_and_shared_joins() {
        // Crossing only 10 units from the horizontal line's end: inside the join clearance.
        let h = polyline("h", vec![[0.0, 100.0], [110.0, 100.0]], LineJump::Gap);
        let v = polyline("v", vec![[100.0, 0.0], [100.0, 200.0]], LineJump::None);
        let doc = document(vec![h, v]);
        let index = Index::new(&doc);
        assert_eq!(draw_paths(&index, &doc.elements[0]).len(), 1);

        // Crossing 5 units from the horizontal line's elbow corner: no gap there either.
        let bent = polyline(
            "bent",
            vec![[0.0, 100.0], [100.0, 100.0], [100.0, 200.0]],
            LineJump::Gap,
        );
        let crossing = polyline("cross", vec![[95.0, 0.0], [95.0, 200.0]], LineJump::None);
        let doc = document(vec![bent, crossing]);
        let index = Index::new(&doc);
        assert_eq!(draw_paths(&index, &doc.elements[0]).len(), 1);

        // A crossing right on the other connector's corner is not jumped either.
        let bent = polyline(
            "bent",
            vec![[0.0, 110.0], [100.0, 110.0], [100.0, 200.0]],
            LineJump::None,
        );
        let owner = polyline(
            "owner",
            vec![[100.0, 0.0], [100.0, 200.0]],
            LineJump::Bridge,
        );
        let doc = document(vec![bent, owner]);
        let index = Index::new(&doc);
        assert_eq!(draw_paths(&index, &doc.elements[1]).len(), 1);
    }

    #[test]
    fn only_orthogonal_interior_crossings_jump() {
        // A slanted line crossing the horizontal one is not an orthogonal crossing.
        let h = polyline("h", vec![[0.0, 100.0], [200.0, 100.0]], LineJump::Bridge);
        let slant = polyline("s", vec![[50.0, 0.0], [150.0, 200.0]], LineJump::None);
        let doc = document(vec![h, slant]);
        let index = Index::new(&doc);
        assert_eq!(draw_paths(&index, &doc.elements[0]).len(), 1);

        // Collinear overlaps are not crossings either.
        let a = polyline("a", vec![[0.0, 100.0], [200.0, 100.0]], LineJump::Gap);
        let b = polyline("b", vec![[100.0, 100.0], [300.0, 100.0]], LineJump::None);
        let doc = document(vec![a, b]);
        let index = Index::new(&doc);
        assert_eq!(draw_paths(&index, &doc.elements[0]).len(), 1);
    }

    #[test]
    fn several_crossings_on_one_line_get_ordered_non_overlapping_jumps() {
        let h = polyline("h", vec![[0.0, 100.0], [300.0, 100.0]], LineJump::Gap);
        let v1 = polyline("v1", vec![[60.0, 0.0], [60.0, 200.0]], LineJump::None);
        let v2 = polyline("v2", vec![[240.0, 0.0], [240.0, 200.0]], LineJump::None);
        // A third line crosses almost on top of the first: it must not stack a second gap.
        let v3 = polyline("v3", vec![[64.0, 0.0], [64.0, 200.0]], LineJump::None);
        let doc = document(vec![h, v1, v2, v3]);
        let index = Index::new(&doc);
        let drawn = draw_paths(&index, &doc.elements[0]);
        assert_eq!(drawn.len(), 4, "base route plus three pieces for two gaps");
        assert_eq!(drawn[1].first(), Some(&[0.0, 100.0]));
        assert!((drawn[1].last().unwrap()[0] - 52.0).abs() < 0.01);
        assert!((drawn[2].first().unwrap()[0] - 68.0).abs() < 0.01);
        assert!((drawn[2].last().unwrap()[0] - 232.0).abs() < 0.01);
        assert!((drawn[3].first().unwrap()[0] - 248.0).abs() < 0.01);
        assert_eq!(drawn[3].last(), Some(&[300.0, 100.0]));
    }

    #[test]
    fn a_bound_jumping_arrow_keeps_its_target_anchors() {
        let mut a = Element::new("rect", 0.0, 0.0);
        a.id = "a".into();
        (a.x, a.y, a.w, a.h) = (40.0, 80.0, 40.0, 40.0);
        let mut b = Element::new("rect", 0.0, 0.0);
        b.id = "b".into();
        (b.x, b.y, b.w, b.h) = (320.0, 80.0, 40.0, 40.0);
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "jumping-arrow".into();
        (arrow.x, arrow.y, arrow.w, arrow.h) = (0.0, 0.0, 1.0, 1.0);
        arrow.points = vec![[0.0, 0.0], [1.0, 1.0]];
        arrow.bindings = Some(Bindings {
            start_id: Some("a".into()),
            end_id: Some("b".into()),
            ..Bindings::default()
        });
        arrow.style.line_jump = LineJump::Gap;
        let v = polyline("v", vec![[200.0, 0.0], [200.0, 200.0]], LineJump::None);
        let doc = document(vec![a, b, arrow, v]);
        let index = Index::new(&doc);
        let arrow = &doc.elements[2];
        let base = arrow_points(&doc, arrow);
        assert_eq!(base[0], [80.0, 100.0]);
        assert!(distance(base[base.len() - 1], [320.0, 100.0]) < 0.01);
        let drawn = draw_paths(&index, arrow);
        assert_eq!(drawn.len(), 3, "bound arrow still gets its gap");
        assert_eq!(drawn[0], base, "the base route keeps its bound endpoints");
        assert_eq!(drawn[1].first(), Some(&base[0]));
        assert_eq!(drawn[2].last(), Some(&base[base.len() - 1]));
        assert!(touches(&index, arrow, [80.0, 100.0], 1.0));
        assert!(touches(
            &index,
            arrow,
            [base[base.len() - 1][0], base[base.len() - 1][1]],
            1.0
        ));
    }

    #[test]
    fn connector_shafts_trim_only_the_outer_ends_of_jumped_pieces() {
        let pieces = vec![
            vec![[0.0, 0.0], [80.0, 0.0]],
            vec![[120.0, 0.0], [200.0, 0.0]],
        ];
        let shaft = connector_shafts(&pieces, [Arrowhead::None, Arrowhead::None], [10.0, 20.0]);
        assert_eq!(shaft.len(), 2);
        assert_eq!(shaft[0], vec![[10.0, 0.0], [80.0, 0.0]]);
        assert_eq!(shaft[1], vec![[120.0, 0.0], [180.0, 0.0]]);
        let whole = connector_shafts(&pieces, [Arrowhead::None, Arrowhead::None], [0.0, 0.0]);
        assert_eq!(whole, pieces);
    }
}
