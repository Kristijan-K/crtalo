//! Colouring regions: solid areas as simple polygons, and hatch or marker passes a hand would make.
use super::{
    fit::{self, Mode, P, dist},
    hand::Rng,
    path,
    profile::{HandProfile, segment_distance},
};

/// Passes keep the painted line inside the region to within this many pixels, before the hand's
/// own wobble. Draw them with [`fill_hand`], which adds about half a pixel more.
pub const LEAK: f32 = 0.75;

const MAX_POINTS: usize = 4_000;
/// Crossings a self-intersecting region may have before it is simplified first.
const MAX_CROSSINGS: usize = 384;
/// Bound the sweep even for many overlapping or nearly parallel edges.
const MAX_EDGE_PAIRS: usize = 150_000;
/// Bound the work of clipping hatch rows against intricate outlines.
const MAX_ROW_EDGES: usize = 200_000;
const MAX_ROWS: usize = 1_500;
const MAX_HOLES: usize = 64;
const MAX_PIECES: usize = 32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HatchStyle {
    /// Back and forth without lifting, like a marker or a soft pencil.
    #[default]
    ZigZag,
    /// Separate strokes in one direction.
    Parallel,
    /// Two sets of separate strokes.
    Cross,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hatch {
    /// Direction of the passes in degrees, clockwise from horizontal.
    pub angle: f32,
    pub spacing: f32,
    /// Width of the brush that will draw the passes. They stay half of it from the edge.
    pub size: f32,
    /// Extra distance from the edge. Negative lets the brush cross it.
    pub inset: f32,
    /// Unevenness, 0 to 1.
    pub jitter: f32,
    pub style: HatchStyle,
    /// Areas to leave alone.
    pub holes: Vec<Vec<[f32; 2]>>,
}

impl Hatch {
    /// Zig-zag passes of a felt marker, mostly touching, with thin streaks of paper between some.
    pub fn marker(size: f32) -> Self {
        Hatch {
            angle: -38.0,
            spacing: size * 0.92,
            size,
            inset: 2.0,
            jitter: 0.7,
            style: HatchStyle::ZigZag,
            holes: Vec::new(),
        }
    }

    /// Pen hatching in separate strokes.
    pub fn pen(size: f32) -> Self {
        Hatch {
            angle: -45.0,
            spacing: size * 2.2 + 4.5,
            size,
            inset: 1.0,
            jitter: 0.45,
            style: HatchStyle::Parallel,
            holes: Vec::new(),
        }
    }
}

impl Default for Hatch {
    fn default() -> Self {
        Hatch::marker(12.0)
    }
}

/// The hand for drawing hatch passes: the same one, kept from running past their ends.
pub fn fill_hand(hand: &HandProfile) -> HandProfile {
    HandProfile {
        wobble: hand.wobble * 0.35,
        overshoot: 0.0,
        closure: 0.0,
        ..*hand
    }
}

/// The area a closed stroke encloses, smoothed as the stroke itself is. The first loop is the
/// region; the rest are further subpaths of `d`.
pub fn region(points: &[[f32; 2]], d: Option<&str>) -> Vec<Vec<[f32; 2]>> {
    let fitted = match d.and_then(|d| path::subpaths(d).ok()) {
        Some(subpaths) => subpaths
            .iter()
            .take(MAX_HOLES)
            .map(|s| fit::from_curves(s, true))
            .collect(),
        None => vec![fit::fit(points, true, Mode::Exact)],
    };
    fitted
        .iter()
        .map(|f| {
            let line = fit::resample(f, 6.0, MAX_POINTS);
            straighten(&line.p, 0.05)
                .iter()
                .map(|&q| single(q))
                .collect()
        })
        .filter(|l: &Vec<[f32; 2]>| l.len() > 2)
        .collect()
}

/// A brush size that suits a region: broad for big areas, fine for narrow ones.
pub fn marker_size(region: &[[f32; 2]]) -> f32 {
    let loops = [clean(region)];
    let Some(b) = bounds(&loops) else { return 4.0 };
    let edges = edges(&loops);
    let mut best = 0.0f64;
    const GRID: usize = 22;
    for i in 1..GRID {
        for j in 1..GRID {
            let q = [
                b[0] + (b[2] - b[0]) * i as f64 / GRID as f64,
                b[1] + (b[3] - b[1]) * j as f64 / GRID as f64,
            ];
            if winding(&edges, q) != 0 {
                best = best.max(clearance(&edges, q));
            }
        }
    }
    (best * 0.5).clamp(0.1, 16.0) as f32
}

/// A broad marker fits large regions, but must be narrowed for slivers and small shapes.
pub fn marker_width(region: &[[f32; 2]], requested: f32) -> f32 {
    let suited = marker_size(region);
    suited.max(requested.max(1.0).min(suited * 2.0))
}

/// A light base wash fills tiny edge gaps; passes over it still end at the original 0.55 alpha.
pub fn marker_opacities(alpha: f32) -> (f32, f32) {
    let alpha = alpha.clamp(0.0, 1.0);
    let wash = alpha * 0.28;
    (wash, (alpha * 0.55 - wash) / (1.0 - wash))
}

fn single(p: P) -> [f32; 2] {
    [p[0] as f32, p[1] as f32]
}

/// Finite, bounded, distinct points of a ring, thinned when there are too many.
fn clean(region: &[[f32; 2]]) -> Vec<P> {
    let mut p: Vec<P> = region
        .iter()
        .filter(|q| q[0].is_finite() && q[1].is_finite())
        .map(|q| [f64::from(q[0]), f64::from(q[1])].map(|v| v.clamp(-1e7, 1e7)))
        .collect();
    let size = bounds(std::slice::from_ref(&p)).map_or(0.0, |b| (b[2] - b[0]).hypot(b[3] - b[1]));
    let near = (size * 1e-7).max(1e-5);
    p.dedup_by(|a, b| dist(*a, *b) <= near);
    while p.len() > 1 && dist(p[0], p[p.len() - 1]) <= near {
        p.pop();
    }
    if p.len() > MAX_POINTS {
        // Preserve dense smooth contours cheaply before evenly sampling an excessively
        // detailed or adversarial ring. Do not repeatedly simplify 50,000 random points.
        p = straighten(&p, (size * 1e-6).max(0.1));
        if p.len() > MAX_POINTS {
            let n = p.len();
            p = (0..MAX_POINTS).map(|i| p[i * n / MAX_POINTS]).collect();
        }
    }
    p
}

/// Drops points within `tolerance` of the line between their kept neighbours. Greedy and bounded.
fn straighten(p: &[P], tolerance: f64) -> Vec<P> {
    let n = p.len();
    if n < 4 {
        return p.to_vec();
    }
    let mut out = vec![p[0]];
    let mut from = 0;
    while from + 1 < n {
        let mut to = from + 1;
        while to + 1 < n
            && to - from < 64
            && (from + 1..=to).all(|k| segment_distance(p[k], p[from], p[to + 1]) <= tolerance)
        {
            to += 1;
        }
        out.push(p[to]);
        from = to;
    }
    out
}

fn bounds(loops: &[Vec<P>]) -> Option<[f64; 4]> {
    let mut b: Option<[f64; 4]> = None;
    for q in loops.iter().flatten() {
        b = Some(b.map_or([q[0], q[1], q[0], q[1]], |b| {
            [
                b[0].min(q[0]),
                b[1].min(q[1]),
                b[2].max(q[0]),
                b[3].max(q[1]),
            ]
        }));
    }
    b
}

fn edges(loops: &[Vec<P>]) -> Vec<(P, P)> {
    loops
        .iter()
        .filter(|l| l.len() > 2)
        .flat_map(|l| (0..l.len()).map(|i| (l[i], l[(i + 1) % l.len()])))
        .collect()
}

fn area(p: &[P]) -> f64 {
    (0..p.len())
        .map(|i| {
            let (a, b) = (p[i], p[(i + 1) % p.len()]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum::<f64>()
        * 0.5
}

fn winding(edges: &[(P, P)], q: P) -> i32 {
    edges
        .iter()
        .map(|&(a, b)| {
            if (a[1] <= q[1]) == (b[1] <= q[1]) {
                return 0;
            }
            let x = a[0] + (q[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
            if x <= q[0] {
                0
            } else if b[1] > a[1] {
                1
            } else {
                -1
            }
        })
        .sum()
}

fn clearance(edges: &[(P, P)], q: P) -> f64 {
    edges
        .iter()
        .map(|&(a, b)| segment_distance(q, a, b))
        .fold(f64::MAX, f64::min)
}

/// Splits a region into simple polygons that together cover exactly its inside by the nonzero
/// rule. A region that is already simple comes back as itself.
///
/// Regions with enclosed gaps are cut, and the pieces overlap by half a pixel along each cut so no
/// seam shows. Give translucency to the element, not the colour, or the overlap will show instead.
pub fn solid(region: &[[f32; 2]]) -> Vec<Vec<[f32; 2]>> {
    solid_loops(std::slice::from_ref(&region))
}

/// [`solid`] for several loops at once, such as the subpaths of an SVG path.
pub fn solid_loops<L: AsRef<[[f32; 2]]>>(loops: &[L]) -> Vec<Vec<[f32; 2]>> {
    let loops: Vec<Vec<P>> = loops
        .iter()
        .take(MAX_HOLES)
        .map(|l| clean(l.as_ref()))
        .filter(|l| l.len() > 2)
        .collect();
    let Some(b) = bounds(&loops) else {
        return Vec::new();
    };
    let overlap = ((b[3] - b[1]) * 0.02).min(0.5);
    let plan = Arrangement::new(&loops);
    let mut pieces = Vec::new();
    let mut ranges = vec![(b[1], b[3])];
    while let Some((low, high)) = ranges.pop() {
        let found = plan.boundary(low, high);
        let hole = found
            .iter()
            .filter(|l| area(l) < -0.2)
            .min_by(|a, b| area(a).total_cmp(&area(b)));
        if let Some(hole) = hole
            && ranges.len() + pieces.len() < MAX_PIECES
            && let Some(b) = bounds(std::slice::from_ref(hole))
        {
            let cut = (b[1] + b[3]) * 0.5;
            if cut - low > overlap * 2.0 && high - cut > overlap * 2.0 {
                ranges.push((cut - overlap, high));
                ranges.push((low, cut + overlap));
                continue;
            }
        }
        pieces.extend(found.into_iter().filter(|l| area(l) > 1e-3));
    }
    pieces
        .iter()
        .map(|l| l.iter().map(|&q| single(q)).collect())
        .collect()
}

/// The outline of a filled set of loops: clockwise outside, anticlockwise round holes.
fn union(loops: &[Vec<P>]) -> Vec<Vec<P>> {
    bounds(loops).map_or_else(Vec::new, |b| {
        let mut found = Arrangement::new(loops).boundary(b[1], b[3]);
        found.retain(|l| area(l).abs() > 1e-3);
        found
    })
}

/// Horizontal bands between every vertex and crossing. Inside a band edges do not cross, so the
/// filled spans are trapezoids; their shared sides cancel and what is left is the boundary.
struct Arrangement {
    /// Upper and lower end, and the winding change going right.
    edges: Vec<(P, P, i32)>,
    lines: Vec<f64>,
    /// Set when the only loop does not touch itself.
    simple: Option<Vec<P>>,
    near: f64,
}

impl Arrangement {
    fn new(loops: &[Vec<P>]) -> Self {
        let mut loops = loops.to_vec();
        let size = bounds(&loops).map_or(1.0, |b| (b[2] - b[0]).hypot(b[3] - b[1]).max(1e-6));
        let near = size * 1e-9;
        let mut tolerance = size * 2e-4;
        let (crossings, touching) = loop {
            let (found, touching) = crossings(&loops, near);
            let points: usize = loops.iter().map(Vec::len).sum();
            if found.len() <= MAX_CROSSINGS || points < 8 {
                break (found, touching);
            }
            // Too tangled to resolve exactly: keep the broad shape.
            for l in &mut loops {
                let before = l.len();
                *l = straighten(l, tolerance);
                if l.len() * 10 > before * 8 {
                    *l = l.iter().copied().step_by(2).collect();
                }
            }
            tolerance *= 2.0;
        };
        let simple = (loops.len() == 1 && crossings.is_empty() && !touching).then(|| {
            let mut l = loops[0].clone();
            if area(&l) < 0.0 {
                l.reverse();
            }
            l
        });
        let edges: Vec<(P, P, i32)> = edges(&loops)
            .into_iter()
            .filter(|(a, b)| (a[1] - b[1]).abs() > near)
            .map(|(a, b)| if a[1] < b[1] { (a, b, 1) } else { (b, a, -1) })
            .collect();
        let mut lines: Vec<f64> = loops
            .iter()
            .flatten()
            .map(|q| q[1])
            .chain(crossings)
            .collect();
        lines.sort_by(f64::total_cmp);
        lines.dedup_by(|a, b| *a - *b <= near * 10.0);
        Arrangement {
            edges,
            lines,
            simple,
            near,
        }
    }

    fn boundary(&self, low: f64, high: f64) -> Vec<Vec<P>> {
        if let Some(simple) = &self.simple {
            return vec![simple.clone()];
        }
        let near = self.near * 100.0;
        let mut lines = vec![low];
        lines.extend(
            self.lines
                .iter()
                .copied()
                .filter(|&y| y > low + self.near * 10.0 && y < high - self.near * 10.0),
        );
        lines.push(high);
        let x_at = |e: &(P, P, i32), y: f64| {
            if y <= e.0[1] {
                e.0[0]
            } else if y >= e.1[1] {
                e.1[0]
            } else {
                e.0[0] + (y - e.0[1]) / (e.1[1] - e.0[1]) * (e.1[0] - e.0[0])
            }
        };
        let mut order: Vec<usize> = (0..self.edges.len()).collect();
        order.sort_by(|&a, &b| self.edges[a].0[1].total_cmp(&self.edges[b].0[1]));
        let mut upcoming = order.into_iter().peekable();
        let mut active: Vec<usize> = Vec::new();
        // Per band: left and right x at its top and bottom.
        let mut bands: Vec<Vec<[f64; 4]>> = Vec::with_capacity(lines.len());
        for w in lines.windows(2) {
            let (top, bottom) = (w[0], w[1]);
            let middle = (top + bottom) * 0.5;
            while let Some(&e) = upcoming.peek() {
                if self.edges[e].0[1] >= middle {
                    break;
                }
                active.push(e);
                upcoming.next();
            }
            active.retain(|&e| self.edges[e].1[1] > middle);
            let mut row: Vec<(f64, usize)> = active
                .iter()
                .map(|&e| (x_at(&self.edges[e], middle), e))
                .collect();
            row.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut spans: Vec<[f64; 4]> = Vec::new();
            let mut wound = 0;
            let mut open = 0;
            for &(_, e) in &row {
                let before = wound;
                wound += self.edges[e].2;
                if before == 0 {
                    open = e;
                } else if wound == 0 {
                    let (l, r) = (&self.edges[open], &self.edges[e]);
                    let span = [x_at(l, top), x_at(r, top), x_at(l, bottom), x_at(r, bottom)];
                    if span[1] - span[0] <= near && span[3] - span[2] <= near {
                        continue;
                    }
                    match spans.last_mut() {
                        Some(p) if span[0] - p[1] <= near && span[2] - p[3] <= near => {
                            p[1] = span[1];
                            p[3] = span[3];
                        }
                        _ => spans.push(span),
                    }
                }
            }
            bands.push(spans);
        }
        trace(&lines, &bands, near)
    }
}

/// Joins the sides of the trapezoids into loops.
fn trace(lines: &[f64], bands: &[Vec<[f64; 4]>], near: f64) -> Vec<Vec<P>> {
    // Vertices: the distinct x values on each line.
    let mut vertices: Vec<P> = Vec::new();
    let mut offsets: Vec<(usize, usize)> = Vec::with_capacity(lines.len());
    for (k, &y) in lines.iter().enumerate() {
        let above = k.checked_sub(1).and_then(|k| bands.get(k));
        let mut xs: Vec<f64> = above
            .into_iter()
            .flatten()
            .flat_map(|s| [s[2], s[3]])
            .chain(
                bands
                    .get(k)
                    .into_iter()
                    .flatten()
                    .flat_map(|s| [s[0], s[1]]),
            )
            .collect();
        xs.sort_by(f64::total_cmp);
        xs.dedup_by(|a, b| *a - *b <= near);
        offsets.push((vertices.len(), xs.len()));
        vertices.extend(xs.into_iter().map(|x| [x, y]));
    }
    let find = |k: usize, x: f64| -> usize {
        let (start, n) = offsets[k];
        let row = &vertices[start..start + n];
        let i = row.partition_point(|v| v[0] < x);
        let mut best = i.min(n.saturating_sub(1));
        if i > 0 && (i == n || (x - row[i - 1][0]).abs() < (row[i][0] - x).abs()) {
            best = i - 1;
        }
        start + best
    };
    let mut links: Vec<(usize, usize)> = Vec::new();
    for (k, spans) in bands.iter().enumerate() {
        for s in spans {
            links.push((find(k + 1, s[2]), find(k, s[0])));
            links.push((find(k, s[1]), find(k + 1, s[3])));
        }
    }
    for (k, &(start, n)) in offsets.iter().enumerate() {
        let mut cover = vec![0u8; n];
        let above = k.checked_sub(1).and_then(|k| bands.get(k));
        for s in above.into_iter().flatten() {
            (find(k, s[2])..find(k, s[3])).for_each(|v| cover[v - start] |= 1);
        }
        for s in bands.get(k).into_iter().flatten() {
            (find(k, s[0])..find(k, s[1])).for_each(|v| cover[v - start] |= 2);
        }
        for (g, c) in cover.iter().enumerate() {
            match c {
                2 => links.push((start + g, start + g + 1)),
                1 => links.push((start + g + 1, start + g)),
                _ => {}
            }
        }
    }
    let mut leaving: Vec<Vec<usize>> = vec![Vec::new(); vertices.len()];
    for (i, &(a, b)) in links.iter().enumerate() {
        if a != b {
            leaving[a].push(i);
        }
    }
    let mut used = vec![false; links.len()];
    let mut out = Vec::new();
    for first in 0..links.len() {
        if used[first] || links[first].0 == links[first].1 {
            continue;
        }
        let mut ring = Vec::new();
        let mut link = first;
        loop {
            used[link] = true;
            let (a, b) = links[link];
            ring.push(vertices[a]);
            if b == links[first].0 && leaving[b].iter().all(|&l| used[l]) {
                break;
            }
            let heading = fit::sub(vertices[b], vertices[a]);
            // The sharpest right turn keeps loops that only touch apart.
            let next = leaving[b]
                .iter()
                .copied()
                .filter(|&l| !used[l])
                .max_by(|&x, &y| {
                    let t =
                        |l: usize| fit::turn(heading, fit::sub(vertices[links[l].1], vertices[b]));
                    t(x).total_cmp(&t(y))
                });
            match next {
                Some(next)
                    if b != links[first].0
                        || prefers(&vertices, &links, b, heading, first, next) =>
                {
                    link = next;
                }
                _ => break,
            }
        }
        let ring = flatten_sides(&ring, near);
        if ring.len() > 2 {
            out.push(ring);
        }
    }
    out
}

/// Whether a loop back at its start should carry on along `next` rather than close.
fn prefers(
    vertices: &[P],
    links: &[(usize, usize)],
    at: usize,
    heading: P,
    first: usize,
    next: usize,
) -> bool {
    let t = |l: usize| fit::turn(heading, fit::sub(vertices[links[l].1], vertices[at]));
    t(next) > t(first)
}

/// Removes the points that the bands added along straight sides.
fn flatten_sides(ring: &[P], near: f64) -> Vec<P> {
    let mut out: Vec<P> = Vec::with_capacity(ring.len());
    let tolerance = near.max(1e-7);
    for &q in ring {
        while out.len() > 1 && straight(out[out.len() - 2], out[out.len() - 1], q, tolerance) {
            out.pop();
        }
        out.push(q);
    }
    while out.len() > 3 {
        let n = out.len();
        if straight(out[n - 2], out[n - 1], out[0], tolerance) {
            out.pop();
        } else if straight(out[n - 1], out[0], out[1], tolerance) {
            out.remove(0);
        } else {
            break;
        }
    }
    out
}

fn straight(a: P, b: P, c: P, tolerance: f64) -> bool {
    segment_distance(b, a, c) <= tolerance
}

/// Heights where edges cross, and whether the loops touch themselves at all. Stops early once
/// there are far too many.
fn crossings(loops: &[Vec<P>], near: f64) -> (Vec<f64>, bool) {
    struct Edge {
        a: P,
        b: P,
        ring: usize,
        i: usize,
        n: usize,
    }
    let mut all: Vec<Edge> = Vec::new();
    for (ring, l) in loops.iter().enumerate() {
        let n = l.len();
        all.extend((0..n).map(|i| Edge {
            a: l[i],
            b: l[(i + 1) % n],
            ring,
            i,
            n,
        }));
    }
    all.sort_by(|x, y| x.a[0].min(x.b[0]).total_cmp(&y.a[0].min(y.b[0])));
    let mut found = Vec::new();
    let mut touching = false;
    let mut pairs = 0usize;
    for (k, e) in all.iter().enumerate() {
        let right = e.a[0].max(e.b[0]);
        let (top, bottom) = (e.a[1].min(e.b[1]), e.a[1].max(e.b[1]));
        for f in &all[k + 1..] {
            if f.a[0].min(f.b[0]) > right + near {
                break;
            }
            pairs += 1;
            if pairs > MAX_EDGE_PAIRS {
                // Signal the caller to simplify and try again, just as for too many
                // intersections. Never present these sentinel heights to the planner.
                return (vec![0.0; MAX_CROSSINGS + 1], true);
            }
            if f.a[1].min(f.b[1]) > bottom + near || f.a[1].max(f.b[1]) < top - near {
                continue;
            }
            let beside = e.ring == f.ring && ((e.i + 1) % e.n == f.i || (f.i + 1) % f.n == e.i);
            if beside {
                // Neighbours only overlap when the line folds straight back.
                let (p, q, r) = if (e.i + 1) % e.n == f.i {
                    (e.a, e.b, f.b)
                } else {
                    (f.a, f.b, e.b)
                };
                let (u, v) = (fit::sub(q, p), fit::sub(r, q));
                touching |= fit::turn(u, v).abs() > std::f64::consts::PI - 1e-9;
                continue;
            }
            let side = |p: P, q: P, r: P| {
                let l = dist(p, q).max(1e-12);
                ((q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0])) / l
            };
            let (d1, d2) = (side(f.a, f.b, e.a), side(f.a, f.b, e.b));
            let (d3, d4) = (side(e.a, e.b, f.a), side(e.a, e.b, f.b));
            let apart = |x: f64, y: f64| (x > near && y > near) || (x < -near && y < -near);
            if apart(d1, d2) || apart(d3, d4) {
                continue;
            }
            touching = true;
            if (d1 - d2).abs() > 1e-300 && d1 * d2 <= 0.0 && d3 * d4 <= 0.0 {
                let t = (d1 / (d1 - d2)).clamp(0.0, 1.0);
                found.push(e.a[1] + (e.b[1] - e.a[1]) * t);
                if found.len() > MAX_CROSSINGS {
                    return (found, true);
                }
            }
        }
    }
    (found, touching)
}

/// Colours a region with passes of a brush, in drawing order.
pub fn hatch(region: &[[f32; 2]], options: &Hatch, seed: &str) -> Vec<Vec<[f32; 2]>> {
    let mut rng = Rng::new(seed, 7);
    let outer = union(&[clean(region)]);
    let holes: Vec<Vec<P>> = options
        .holes
        .iter()
        .take(MAX_HOLES)
        .map(|h| clean(h))
        .filter(|h| h.len() > 2)
        .collect();
    let angle = if options.angle.is_finite() {
        f64::from(options.angle)
    } else {
        -38.0
    };
    let sets: &[f64] = match options.style {
        HatchStyle::Cross => &[0.0, 78.0],
        _ => &[0.0],
    };
    let mut out = Vec::new();
    for turn in sets {
        passes(&outer, &holes, options, angle + turn, &mut rng, &mut out);
    }
    out
}

/// One row of a pass: where it starts and ends.
#[derive(Clone, Copy, Debug)]
struct Row {
    y: f64,
    x0: f64,
    x1: f64,
}

struct Area {
    outer: Vec<(P, P)>,
    holes: Vec<(P, P)>,
}

impl Area {
    /// The parts of a horizontal line that stay `r` away from every edge.
    fn spans(&self, y: f64, r: f64) -> Vec<(f64, f64)> {
        let mut marks: Vec<(f64, i32, i32)> = Vec::new();
        let mut blocked: Vec<(f64, f64)> = Vec::new();
        for (edges, hole) in [(&self.outer, 0), (&self.holes, 1)] {
            for &(a, b) in edges {
                if (a[1] <= y) != (b[1] <= y) {
                    let x = a[0] + (y - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
                    let w = if b[1] > a[1] { 1 } else { -1 };
                    marks.push((x, w * (1 - hole), w * hole));
                }
                if r > 0.0
                    && let Some(span) = capsule(a, b, r, y)
                {
                    blocked.push(span);
                }
            }
        }
        marks.sort_by(|a, b| a.0.total_cmp(&b.0));
        blocked.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut outer, mut hole, mut open) = (0, 0, None);
        let mut inside = Vec::new();
        for (x, o, h) in marks {
            let before = outer != 0 && hole == 0;
            outer += o;
            hole += h;
            let after = outer != 0 && hole == 0;
            if after && !before {
                open = Some(x);
            } else if before
                && !after
                && let Some(from) = open.take()
            {
                inside.push((from, x));
            }
        }
        let mut out = Vec::new();
        for (from, to) in inside {
            let mut x = from;
            for &(a, b) in &blocked {
                if b <= x {
                    continue;
                }
                if a >= to {
                    break;
                }
                if a > x {
                    out.push((x, a));
                }
                x = x.max(b);
            }
            if x < to {
                out.push((x, to));
            }
        }
        out.retain(|s| s.1 - s.0 > 1e-6);
        out
    }

    fn holds(&self, q: P, r: f64) -> bool {
        winding(&self.outer, q) != 0
            && winding(&self.holes, q) == 0
            && clearance(&self.outer, q).min(clearance(&self.holes, q)) >= r
    }
}

/// Where a horizontal line passes within `r` of a segment.
fn capsule(a: P, b: P, r: f64, y: f64) -> Option<(f64, f64)> {
    if y < a[1].min(b[1]) - r || y > a[1].max(b[1]) + r {
        return None;
    }
    let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
    let mut reach = |x: f64| {
        low = low.min(x);
        high = high.max(x);
    };
    for c in [a, b] {
        let d = y - c[1];
        if d.abs() <= r {
            let w = (r * r - d * d).sqrt();
            reach(c[0] - w);
            reach(c[0] + w);
        }
    }
    let along = fit::unit(fit::sub(b, a));
    for side in [r, -r] {
        let n = [-along[1] * side, along[0] * side];
        let (p, q) = (fit::add(a, n), fit::add(b, n));
        if (p[1] <= y) != (q[1] <= y) {
            reach(p[0] + (y - p[1]) / (q[1] - p[1]) * (q[0] - p[0]));
        }
    }
    (low < high).then_some((low, high))
}

fn passes(
    outer: &[Vec<P>],
    holes: &[Vec<P>],
    options: &Hatch,
    degrees: f64,
    rng: &mut Rng,
    out: &mut Vec<Vec<[f32; 2]>>,
) {
    let Some(b) = bounds(outer) else { return };
    let middle = [(b[0] + b[2]) * 0.5, (b[1] + b[3]) * 0.5];
    let (sin, cos) = degrees.to_radians().sin_cos();
    let turn_in = |q: &P| {
        let d = fit::sub(*q, middle);
        [d[0] * cos + d[1] * sin, d[1] * cos - d[0] * sin]
    };
    let turn_out = |q: P| {
        [
            (middle[0] + q[0] * cos - q[1] * sin) as f32,
            (middle[1] + q[0] * sin + q[1] * cos) as f32,
        ]
    };
    let rotate = |loops: &[Vec<P>]| -> Vec<Vec<P>> {
        loops
            .iter()
            .map(|l| l.iter().map(turn_in).collect())
            .collect()
    };
    let (outer, holes) = (rotate(outer), rotate(holes));
    let Some(b) = bounds(&outer) else { return };
    let area = Area {
        outer: edges(&outer),
        holes: edges(&holes),
    };
    let height = b[3] - b[1];
    let row_limit =
        (MAX_ROW_EDGES / (area.outer.len() + area.holes.len()).max(1)).clamp(32, MAX_ROWS);
    let number = |v: f32, low: f64, high: f64, instead: f64| {
        if v.is_finite() {
            f64::from(v).clamp(low, high)
        } else {
            instead
        }
    };
    let size = number(options.size, 0.1, 1_000.0, 10.0);
    let spacing = number(options.spacing, 0.5, 10_000.0, size * 0.8).max(height / row_limit as f64);
    let jitter = number(options.jitter, 0.0, 1.0, 0.4);
    let r = (size * 0.5 + number(options.inset, -500.0, 500.0, 0.0)).max(0.01);
    let shortest = match options.style {
        HatchStyle::ZigZag => 0.4,
        _ => (spacing * 0.5).min(4.0),
    };

    let mut rows: Vec<Vec<Row>> = Vec::new();
    let last = b[3] - r;
    let mut y = b[1] + r + spacing * 0.02;
    let mut started = false;
    while y <= last && rows.len() < row_limit * 2 {
        let found: Vec<Row> = area
            .spans(y, r)
            .into_iter()
            .filter(|s| s.1 - s.0 >= shortest)
            .map(|(x0, x1)| Row { y, x0, x1 })
            .collect();
        let empty = found.is_empty();
        if started || !empty {
            rows.push(found);
        }
        // Creep up on the first row so a pointed top is not left bare.
        started |= !empty;
        let step = if started {
            // Some passes overlap; others leave a thin streak of paper, as a
            // real marker does. Symmetric overlap alone reads as a solid fill.
            spacing * (1.0 + rng.range(-0.25, 0.42) * jitter)
        } else {
            spacing * 0.12
        };
        let next = y + step.max(height / (row_limit * 4) as f64);
        // Finish on the far edge rather than leaving a strip.
        y = if next > last && last - y > spacing * 0.4 {
            last - spacing * 0.02
        } else {
            next
        };
    }

    match options.style {
        HatchStyle::ZigZag => zigzag(&rows, &area, spacing, r, jitter, rng, &mut |p| {
            out.push(p.into_iter().map(turn_out).collect());
        }),
        HatchStyle::Parallel | HatchStyle::Cross => {
            for row in rows.iter().flatten() {
                let length = row.x1 - row.x0;
                // Hand hatching starts on the edge and is flicked off a little unevenly.
                let pull =
                    |rng: &mut Rng, k: f64| (rng.unit() * k * jitter * spacing).min(length * 0.25);
                let (a, b) = (row.x0 + pull(rng, 0.25), row.x1 - pull(rng, 1.1));
                let lean = rng.range(-0.14, 0.14) * jitter * spacing;
                let bow = rng.range(0.0, 0.16) * jitter * spacing * (length / 80.0).min(1.0);
                let line: Vec<P> = [0.0, 0.33, 0.67, 1.0]
                    .iter()
                    .map(|&f| {
                        let off = lean * (f - 0.5) + bow * 4.0 * f * (1.0 - f);
                        [a + (b - a) * f, row.y + off]
                    })
                    .collect();
                let line = settle(line, row.y, &area, r);
                out.push(line.into_iter().map(turn_out).collect());
            }
        }
    }
}

/// Straightens a pass that its bow would carry over the edge.
fn settle(mut line: Vec<P>, y: f64, area: &Area, r: f64) -> Vec<P> {
    if !line.iter().all(|&q| area.holds(q, r - 0.35)) {
        for q in &mut line {
            q[1] = y;
        }
    }
    line
}

/// Links rows into continuous back and forth passes, lifting where the region divides.
fn zigzag(
    rows: &[Vec<Row>],
    area: &Area,
    spacing: f64,
    r: f64,
    jitter: f64,
    rng: &mut Rng,
    emit: &mut dyn FnMut(Vec<P>),
) {
    // A person lifts and repositions after a handful of passes. Besides making
    // replay plausible, distinct marker strokes can overlap and build colour.
    const LONGEST: usize = 14;
    let mut chains: Vec<Vec<Row>> = Vec::new();
    // Chains that reached the previous row.
    let mut live: Vec<usize> = Vec::new();
    for row in rows {
        let mut next = Vec::new();
        for &span in row {
            let overlap = |c: usize| {
                let last = chains[c][chains[c].len() - 1];
                let shared = last.x1.min(span.x1) - last.x0.max(span.x0);
                shared / (last.x1 - last.x0).min(span.x1 - span.x0).max(1e-6)
            };
            let best = live
                .iter()
                .copied()
                .filter(|&c| !next.contains(&c) && chains[c].len() < LONGEST && overlap(c) > 0.3)
                .max_by(|&a, &b| overlap(a).total_cmp(&overlap(b)));
            let c = best.unwrap_or_else(|| {
                chains.push(Vec::new());
                chains.len() - 1
            });
            chains[c].push(span);
            next.push(c);
        }
        live = next;
    }
    for chain in &chains {
        let mut right = rng.unit() < 0.5;
        let mut line: Vec<P> = Vec::new();
        let mut reached = 0.0;
        for (i, row) in chain.iter().enumerate() {
            let length = row.x1 - row.x0;
            let pull = |rng: &mut Rng| {
                let k = if rng.unit() < 0.2 { 0.9 } else { 0.3 };
                (rng.unit() * k * jitter * spacing).min(length * 0.2)
            };
            let (a, b) = (row.x0 + pull(rng), row.x1 - pull(rng));
            let (from, to) = if right { (a, b) } else { (b, a) };
            let way = if right { 1.0 } else { -1.0 };
            right = !right;
            // Passes bend with the wrist and tilt a little towards the next one.
            let bow = rng.range(-0.04, 0.12) * spacing * (length / 90.0).min(1.5) * jitter * 2.0;
            let tilt = rng.range(0.0, 0.16) * spacing * jitter;
            let round = (spacing * 0.5).min(length * 0.22);
            let first = line.is_empty();
            let start = if first { from } else { from + way * round };
            let ends = i + 1 == chain.len();
            let stop = if ends { to } else { to - way * round };
            let pass: Vec<P> = [0.0, 0.3, 0.7, 1.0]
                .iter()
                .map(|&f| {
                    let off = bow * 4.0 * f * (1.0 - f) + tilt * (f - 0.5);
                    [start + (stop - start) * f, row.y + off]
                })
                .collect();
            let pass = settle(pass, row.y, area, r);
            if let Some(&last) = line.last() {
                // Turn round through the outer ends of both passes, like the end of a loop.
                let next = pass[0];
                let gap = next[1] - last[1];
                let shoulder = |end: f64, q: P, dy: f64| [end + (q[0] - end) * 0.3, q[1] + dy];
                let bend = [
                    shoulder(reached, last, gap * 0.15),
                    [(reached + from) * 0.5, (last[1] + next[1]) * 0.5],
                    shoulder(from, next, -gap * 0.15),
                ];
                let way_round = [last, bend[0], bend[1], bend[2], next];
                let safe = way_round.windows(2).all(|w| {
                    [0.25, 0.75, 1.0]
                        .iter()
                        .all(|&f| area.holds(fit::mix(w[0], w[1], f), r - 0.35))
                });
                if safe {
                    line.extend(bend);
                } else {
                    emit(std::mem::take(&mut line));
                }
            }
            reached = to;
            line.extend(pass);
        }
        if !line.is_empty() {
            emit(line);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        ink::{StrokeInput, ink},
        scene::{Brush, Hand},
    };

    fn star(n: usize, skip: usize, r: f32) -> Vec<[f32; 2]> {
        (0..n)
            .map(|i| {
                let a = (i * skip) as f32 / n as f32 * std::f32::consts::TAU;
                [r * a.sin(), -r * a.cos()]
            })
            .collect()
    }

    fn inside(polygons: &[Vec<[f32; 2]>], q: P) -> bool {
        polygons.iter().any(|l| {
            let l: Vec<P> = l
                .iter()
                .map(|q| [f64::from(q[0]), f64::from(q[1])])
                .collect();
            winding(&edges(&[l]), q) != 0
        })
    }

    fn assert_simple(polygons: &[Vec<[f32; 2]>]) {
        for l in polygons {
            let l: Vec<P> = l
                .iter()
                .map(|q| [f64::from(q[0]), f64::from(q[1])])
                .collect();
            let (found, _) = crossings(&[l], 1e-3);
            assert!(found.is_empty(), "{found:?}");
        }
    }

    /// Every pixel is filled exactly when the original region fills it.
    fn assert_same(region: &[[f32; 2]], polygons: &[Vec<[f32; 2]>]) {
        assert_simple(polygons);
        let original = edges(&[clean(region)]);
        let b = bounds(&[clean(region)]).unwrap();
        let mut checked = 0;
        for i in 0..60 {
            for j in 0..60 {
                let q = [
                    b[0] + (b[2] - b[0]) * (f64::from(i) + 0.43) / 60.0,
                    b[1] + (b[3] - b[1]) * (f64::from(j) + 0.57) / 60.0,
                ];
                if clearance(&original, q) < 0.05 {
                    continue;
                }
                checked += 1;
                assert_eq!(inside(polygons, q), winding(&original, q) != 0, "{q:?}");
            }
        }
        assert!(checked > 500);
    }

    #[test]
    fn simple_regions_come_back_whole() {
        let l = [
            [0.0, 0.0],
            [90.0, 0.0],
            [90.0, 30.0],
            [30.0, 30.0],
            [30.0, 90.0],
            [0.0, 90.0],
        ];
        let found = solid(&l);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].len(), 6);
        assert_same(&l, &found);
    }

    #[test]
    fn tangled_regions_become_simple_polygons() {
        assert_same(&star(5, 2, 100.0), &solid(&star(5, 2, 100.0)));
        assert_same(&star(9, 4, 100.0), &solid(&star(9, 4, 100.0)));
        let bow = [[0.0, 0.0], [100.0, 100.0], [100.0, 0.0], [0.0, 100.0]];
        let found = solid(&bow);
        assert_eq!(found.len(), 2);
        assert_same(&bow, &found);
        // A loop round a gap that stays empty.
        let ring: Vec<[f32; 2]> = (0..80)
            .map(|i| {
                let a = i as f32 / 40.0 * std::f32::consts::TAU * 0.52;
                [100.0 * a.cos(), 100.0 * a.sin()]
            })
            .chain((0..80).rev().map(|i| {
                let a = i as f32 / 40.0 * std::f32::consts::TAU * 0.52;
                [50.0 * a.cos(), 50.0 * a.sin()]
            }))
            .collect();
        let found = solid(&ring);
        assert!(found.len() >= 2);
        assert_same(&ring, &found);
        assert!(!inside(&found, [0.0, 0.0]));
        // Spikes and repeated edges.
        let spike = [
            [0.0, 0.0],
            [50.0, 0.0],
            [90.0, 0.0],
            [50.0, 0.0],
            [50.0, 50.0],
            [0.0, 50.0],
        ];
        assert_same(&spike, &solid(&spike));
        // Two windings of the same square.
        let twice = [
            [0.0, 0.0],
            [60.0, 0.0],
            [60.0, 60.0],
            [0.0, 60.0],
            [0.0, 0.0],
            [60.0, 0.0],
            [60.0, 60.0],
            [0.0, 60.0],
        ];
        assert_same(&twice, &solid(&twice));
    }

    #[test]
    fn several_loops_make_holes() {
        let outer = vec![[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]];
        let hole = vec![[30.0, 30.0], [30.0, 70.0], [70.0, 70.0], [70.0, 30.0]];
        let found = solid_loops(&[outer, hole]);
        assert_simple(&found);
        assert!(!inside(&found, [50.0, 50.0]));
        for q in [[50.0, 20.0], [50.0, 80.0], [20.0, 50.0], [80.0, 50.0]] {
            assert!(inside(&found, q));
        }
    }

    #[test]
    fn random_scribbles_are_resolved_in_bounded_time() {
        let mut rng = Rng::new("scribble", 0);
        let region: Vec<[f32; 2]> = (0..24)
            .map(|_| [rng.range(0.0, 300.0) as f32, rng.range(0.0, 300.0) as f32])
            .collect();
        assert_same(&region, &solid(&region));
        let start = std::time::Instant::now();
        let hostile: Vec<[f32; 2]> = (0..50_000)
            .map(|_| [rng.range(-1e6, 1e6) as f32, rng.range(-1e6, 1e6) as f32])
            .collect();
        assert!(
            solid(&hostile)
                .iter()
                .flatten()
                .flatten()
                .all(|v| v.is_finite())
        );
        hatch(&hostile, &Hatch::marker(10.0), "x");
        assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
        for bad in [
            vec![],
            vec![[0.0, 0.0]],
            vec![[0.0, 0.0], [1.0, 1.0]],
            vec![[f32::NAN, 0.0], [1.0, f32::INFINITY], [2.0, 2.0]],
            vec![[0.0, 0.0], [10.0, 0.0], [20.0, 0.0]],
        ] {
            assert!(solid(&bad).is_empty(), "{bad:?}");
            assert!(hatch(&bad, &Hatch::default(), "x").is_empty());
        }
    }

    type Ring = Vec<[f32; 2]>;
    type RegionWithHoles = (Ring, Vec<Ring>);

    fn regions() -> Vec<RegionWithHoles> {
        let u = vec![
            [0.0, 0.0],
            [60.0, 0.0],
            [60.0, 120.0],
            [140.0, 120.0],
            [140.0, 0.0],
            [200.0, 0.0],
            [200.0, 180.0],
            [0.0, 180.0],
        ];
        let blob = region(
            &[
                [0.0, 60.0],
                [60.0, 0.0],
                [160.0, 30.0],
                [240.0, 10.0],
                [260.0, 110.0],
                [150.0, 100.0],
                [90.0, 170.0],
                [20.0, 140.0],
            ],
            None,
        )
        .remove(0);
        let square = vec![[0.0, 0.0], [240.0, 0.0], [240.0, 240.0], [0.0, 240.0]];
        let hole = vec![[80.0, 80.0], [160.0, 80.0], [160.0, 160.0], [80.0, 160.0]];
        vec![
            (u, vec![]),
            (blob, vec![]),
            (star(5, 2, 140.0), vec![]),
            (square, vec![hole]),
        ]
    }

    #[test]
    fn passes_stay_inside_and_cover_the_region() {
        for (region, holes) in regions() {
            let outline = [clean(&region)];
            let edges_outer = edges(&outline);
            let edges_clear = edges(&union(&outline));
            let hole_loops: Vec<Vec<P>> = holes.iter().map(|h| clean(h)).collect();
            let edges_holes = edges(&hole_loops);
            let leak = |q: P, r: f64| {
                let outside = winding(&edges_outer, q) == 0 || winding(&edges_holes, q) != 0;
                let gap = clearance(&edges_clear, q).min(clearance(&edges_holes, q));
                if outside { gap + r } else { r - gap }
            };
            for style in [HatchStyle::ZigZag, HatchStyle::Parallel, HatchStyle::Cross] {
                for angle in [-38.0, 0.0, 90.0, 17.0] {
                    let size = 10.0;
                    let options = Hatch {
                        angle,
                        style,
                        holes: holes.clone(),
                        ..Hatch::marker(size)
                    };
                    let lines = hatch(&region, &options, "fill");
                    assert!(!lines.is_empty());
                    assert_eq!(lines, hatch(&region, &options, "fill"), "repeatable");
                    let hand = fill_hand(&super::super::profile(Hand::Sketch));
                    let mut painted: Vec<(P, f64)> = Vec::new();
                    for (i, line) in lines.iter().enumerate() {
                        for w in line.windows(2) {
                            let q = [0, 1].map(|k| f64::from(w[0][k] + w[1][k]) * 0.5);
                            assert!(
                                leak(q, size as f64 * 0.5) <= f64::from(LEAK),
                                "{style:?} {angle} {q:?}"
                            );
                        }
                        let seed = format!("fill-{i}");
                        let stroke = ink(&StrokeInput {
                            points: line,
                            d: None,
                            closed: false,
                            brush: Brush::Marker,
                            hand: &hand,
                            size,
                            pressure: &[],
                            tilt: &[],
                            time_ms: &[],
                            seed: &seed,
                            natural: false,
                            smooth: true,
                        });
                        for s in stroke.samples.iter().step_by(3) {
                            let q = [f64::from(s.x), f64::from(s.y)];
                            let r = f64::from(s.width) * 0.5;
                            assert!(leak(q, r) <= 2.5, "{style:?} {angle} {q:?} {}", leak(q, r));
                            painted.push((q, r));
                        }
                    }
                    let b = bounds(&outline).unwrap();
                    let (mut hit, mut all) = (0, 0);
                    for i in 0..30 {
                        for j in 0..30 {
                            let q = [
                                b[0] + (b[2] - b[0]) * (f64::from(i) + 0.5) / 30.0,
                                b[1] + (b[3] - b[1]) * (f64::from(j) + 0.5) / 30.0,
                            ];
                            if leak(q, 0.0) < -2.0 {
                                all += 1;
                                hit +=
                                    i32::from(painted.iter().any(|(c, r)| dist(*c, q) < r + 0.5));
                            }
                        }
                    }
                    // Passes leave thin streaks of paper between them on purpose, as a marker does, so
                    // most of the interior is covered rather than all of it.
                    assert!(hit * 100 > all * 75, "{style:?} {angle}: {hit} of {all}");
                }
            }
        }
    }

    #[test]
    fn marker_sizes_follow_the_region() {
        let big = [[0.0, 0.0], [400.0, 0.0], [400.0, 300.0], [0.0, 300.0]];
        let thin = [[0.0, 0.0], [400.0, 0.0], [400.0, 12.0], [0.0, 12.0]];
        assert!(marker_size(&big) > 12.0);
        assert!(marker_size(&thin) < 4.0);
        assert!(marker_size(&[]) > 0.0);
    }
}
