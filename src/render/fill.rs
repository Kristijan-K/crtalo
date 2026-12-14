//! Filling any region, self-intersections included, with shapes Rune can draw.
//!
//! `solid` has the signature `crate::ink` will offer; this stays until that module lands.
use crate::geometry::Point;

/// Edges handled exactly. Denser outlines are simplified first; the stroke covers the difference.
const MAX_EDGES: usize = 1_200;
const MAX_PIECES: usize = 20_000;
/// Keep exact boundaries for clipping; pathological input fails closed instead of approximating an
/// outline in a way that might move it outwards.
const MAX_CLIP_EDGE_PAIRS: usize = 1_000_000;
/// Keep each polygon small so Rune's ear-clipping stays linear-ish instead of going cubic.
const MAX_CHAIN: usize = 48;

/// The inside of `region` under the nonzero rule as simple polygons, and the horizontal seams
/// where two of them meet (antialiased edges would leave a hairline there).
#[derive(Default)]
pub struct Filled {
    pub polygons: Vec<Vec<Point>>,
    pub seams: Vec<[Point; 2]>,
}

/// Clipping gave up: the region and the mark together have more edges, crossings or pieces than
/// the budget allows. Nothing is painted for that mark, so a caller must paint something else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Exceeded;

struct Edge {
    top: Point,
    bottom: Point,
    winding: i32,
    set: usize,
}

impl Edge {
    fn x(&self, y: f32) -> f32 {
        let span = self.bottom[1] - self.top[1];
        if span <= 0.0 {
            return self.top[0];
        }
        let t = ((y - self.top[1]) / span).clamp(0.0, 1.0);
        self.top[0] + (self.bottom[0] - self.top[0]) * t
    }
}

/// Drop points nearer than `step` to the last one kept.
pub fn thin(points: &[Point], step: f32) -> Vec<Point> {
    let mut out: Vec<Point> = Vec::with_capacity(points.len());
    for (i, p) in points.iter().enumerate() {
        let keep = out
            .last()
            .is_none_or(|q| (p[0] - q[0]).hypot(p[1] - q[1]) >= step);
        if keep {
            out.push(*p);
        } else if i + 1 == points.len() && out.len() > 1 {
            *out.last_mut().expect("not empty") = *p;
        }
    }
    out
}

fn edges(regions: &[Vec<Point>]) -> Vec<Edge> {
    edges_in_set(regions, 0, true)
}

fn edges_in_set(regions: &[Vec<Point>], set: usize, simplify: bool) -> Vec<Edge> {
    let count: usize = regions.iter().map(Vec::len).sum();
    let mut step = 0.05;
    let mut kept: Vec<Vec<Point>> = regions.to_vec();
    if simplify && count > MAX_EDGES {
        loop {
            kept = regions.iter().map(|r| thin(r, step)).collect();
            if kept.iter().map(Vec::len).sum::<usize>() <= MAX_EDGES || step > 10_000.0 {
                break;
            }
            step *= 1.6;
        }
    }
    kept.iter()
        .flat_map(|r| {
            (0..r.len()).filter_map(|i| {
                let (a, b) = (r[i], r[(i + 1) % r.len()]);
                let ok = a.iter().chain(&b).all(|n| n.is_finite());
                match a[1].partial_cmp(&b[1]) {
                    Some(std::cmp::Ordering::Less) if ok => Some(Edge {
                        top: a,
                        bottom: b,
                        winding: 1,
                        set,
                    }),
                    Some(std::cmp::Ordering::Greater) if ok => Some(Edge {
                        top: b,
                        bottom: a,
                        winding: -1,
                        set,
                    }),
                    _ => None,
                }
            })
        })
        .collect()
}

/// Every height at which the set of spans can change: vertices and crossings.
fn levels(edges: &[Edge], fail_closed: bool) -> Result<Vec<f32>, Exceeded> {
    let mut ys: Vec<f32> = edges.iter().flat_map(|e| [e.top[1], e.bottom[1]]).collect();
    if fail_closed && ys.len() > MAX_PIECES {
        return Err(Exceeded);
    }
    let mut order: Vec<usize> = (0..edges.len()).collect();
    order.sort_by(|a, b| edges[*a].top[1].total_cmp(&edges[*b].top[1]));
    let mut pairs = 0;
    for (n, &i) in order.iter().enumerate() {
        let a = &edges[i];
        for &j in &order[n + 1..] {
            let b = &edges[j];
            if b.top[1] >= a.bottom[1] {
                break;
            }
            pairs += 1;
            if fail_closed && pairs > MAX_CLIP_EDGE_PAIRS {
                return Err(Exceeded);
            }
            let (y0, y1) = (a.top[1].max(b.top[1]), a.bottom[1].min(b.bottom[1]));
            let (d0, d1) = (a.x(y0) - b.x(y0), a.x(y1) - b.x(y1));
            if d0 * d1 < 0.0 {
                ys.push(y0 + (y1 - y0) * d0 / (d0 - d1));
            }
        }
        if ys.len() > MAX_PIECES {
            if fail_closed {
                // Missing a crossing could make a clipped band extend outside its boundary.
                return Err(Exceeded);
            }
            break;
        }
    }
    ys.sort_by(f32::total_cmp);
    ys.dedup_by(|a, b| (*a - *b).abs() < 0.002);
    Ok(ys)
}

/// The left and right edge of every filled span between two levels.
fn spans(edges: &[Edge], active: &[usize], y: f32) -> Vec<(usize, usize)> {
    let mut crossing: Vec<(f32, usize)> = active
        .iter()
        .filter(|&&i| edges[i].top[1] <= y && edges[i].bottom[1] > y)
        .map(|&i| (edges[i].x(y), i))
        .collect();
    crossing.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut winding = 0;
    let mut left = 0;
    let mut out = Vec::new();
    for (_, i) in crossing {
        let before = winding;
        winding += edges[i].winding;
        if before == 0 {
            left = i;
        } else if winding == 0 {
            out.push((left, i));
        }
    }
    out
}

/// A polygon growing downwards.
struct Chain {
    left: Vec<Point>,
    right: Vec<Point>,
}

impl Chain {
    fn close(self) -> Vec<Point> {
        let mut polygon = self.left;
        polygon.extend(self.right.into_iter().rev());
        polygon.dedup_by(|a, b| (a[0] - b[0]).abs() + (a[1] - b[1]).abs() < 0.001);
        polygon
    }
}

pub fn fill(regions: &[Vec<Point>]) -> Filled {
    let edges = edges(regions);
    let ys = levels(&edges, false).unwrap_or_default();
    bands(edges, ys, false).unwrap_or_default()
}

/// A filled brush polygon intersected with a region. The first loop is the outer boundary;
/// remaining loops are holes, irrespective of their direction, as in the hatch generator.
/// Unlike clipping only pass centrelines, this also contains caps, joins, wobble and overshoot.
pub fn intersection(regions: &[Vec<Point>], painted: &[Point]) -> Result<Filled, Exceeded> {
    intersection_inner(regions, painted, true)
}

fn intersection_inner(
    regions: &[Vec<Point>],
    painted: &[Point],
    simplify_mark: bool,
) -> Result<Filled, Exceeded> {
    let Some((outer, holes)) = regions.split_first() else {
        return Ok(Filled::default());
    };
    let mut edges = edges_in_set(std::slice::from_ref(outer), 0, false);
    for (i, hole) in holes.iter().enumerate() {
        edges.extend(edges_in_set(std::slice::from_ref(hole), i + 2, false));
    }
    // A dense brush may be simplified; the region boundary must never be moved outwards.
    edges.extend(edges_in_set(&[painted.to_vec()], 1, simplify_mark));
    let ys = levels(&edges, true)?;
    bands(edges, ys, true)
}

/// Round-capped mark, as a polygon rather than an unclippable stroked line.
pub fn capsule(a: Point, b: Point, radius: f32) -> Vec<Point> {
    let angle = (b[1] - a[1]).atan2(b[0] - a[0]);
    let mut out = Vec::with_capacity(18);
    for (centre, from) in [
        (a, angle + std::f32::consts::FRAC_PI_2),
        (b, angle - std::f32::consts::FRAC_PI_2),
    ] {
        for i in 0..=8 {
            let t = from + std::f32::consts::PI * i as f32 / 8.0;
            out.push([centre[0] + radius * t.cos(), centre[1] + radius * t.sin()]);
        }
    }
    out
}

/// Contained pieces plus seam repairs. A repair is clipped too, otherwise its width leaks.
pub fn clipped(
    region: &[Vec<Point>],
    mark: &[Point],
    seam_radius: f32,
) -> Result<Vec<Vec<Point>>, Exceeded> {
    repair_seams(region, intersection(region, mark)?, seam_radius)
}

/// A wash of the entire area, using its exact boundary (never a simplified copy).
pub fn area(region: &[Vec<Point>], seam_radius: f32) -> Result<Vec<Vec<Point>>, Exceeded> {
    let Some(outer) = region.first() else {
        return Ok(Vec::new());
    };
    repair_seams(
        region,
        intersection_inner(region, outer, false)?,
        seam_radius,
    )
}

fn repair_seams(
    region: &[Vec<Point>],
    mut result: Filled,
    seam_radius: f32,
) -> Result<Vec<Vec<Point>>, Exceeded> {
    for [a, b] in std::mem::take(&mut result.seams) {
        result
            .polygons
            .extend(intersection(region, &capsule(a, b, seam_radius))?.polygons);
    }
    Ok(result.polygons)
}

/// Intersection spans: maintain the winding of the boundary, holes and brush separately.
fn intersection_spans(edges: &[Edge], active: &[usize], y: f32) -> Vec<(usize, usize)> {
    let mut crossing: Vec<(f32, usize)> = active
        .iter()
        .filter(|&&i| edges[i].top[1] <= y && edges[i].bottom[1] > y)
        .map(|&i| (edges[i].x(y), i))
        .collect();
    crossing.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut winding = vec![0; edges.iter().map(|edge| edge.set).max().unwrap_or(1).max(1) + 1];
    let mut active_holes = 0;
    let mut open = 0;
    let mut out = Vec::new();
    for (_, i) in crossing {
        let before = winding[0] != 0 && winding[1] != 0 && active_holes == 0;
        let set = edges[i].set;
        let was = winding[set];
        winding[set] += edges[i].winding;
        if set >= 2 {
            if was == 0 && winding[set] != 0 {
                active_holes += 1;
            } else if was != 0 && winding[set] == 0 {
                active_holes -= 1;
            }
        }
        let after = winding[0] != 0 && winding[1] != 0 && active_holes == 0;
        if !before && after {
            open = i;
        } else if before && !after {
            out.push((open, i));
        }
    }
    out
}

fn bands(edges: Vec<Edge>, ys: Vec<f32>, clipped: bool) -> Result<Filled, Exceeded> {
    let mut out = Filled::default();
    let mut starts: Vec<usize> = (0..edges.len()).collect();
    starts.sort_by(|a, b| edges[*a].top[1].total_cmp(&edges[*b].top[1]));
    let mut next = 0;
    let mut active: Vec<usize> = Vec::new();
    let mut open: Vec<Chain> = Vec::new();
    let mut pieces = 0;
    for w in ys.windows(2) {
        let (y0, y1) = (w[0], w[1]);
        let mid = (y0 + y1) / 2.0;
        while next < starts.len() && edges[starts[next]].top[1] <= mid {
            active.push(starts[next]);
            next += 1;
        }
        active.retain(|&i| edges[i].bottom[1] > mid);
        let mut following: Vec<Chain> = Vec::new();
        let mut waiting = std::mem::take(&mut open);
        let spans = if clipped {
            intersection_spans(&edges, &active, mid)
        } else {
            spans(&edges, &active, mid)
        };
        for (l, r) in spans {
            pieces += 1;
            if pieces > MAX_PIECES {
                if clipped {
                    // Fail closed rather than returning an unbounded or partially clipped stroke.
                    return Err(Exceeded);
                }
                return Ok(out);
            }
            let (a, b) = ([edges[l].x(y0), y0], [edges[r].x(y0), y0]);
            let (c, d) = ([edges[l].x(y1), y1], [edges[r].x(y1), y1]);
            let near = |p: Point, q: Point| (p[0] - q[0]).abs() < 0.02;
            let joins = waiting.iter().position(|chain| {
                near(*chain.left.last().expect("a chain has points"), a)
                    && near(*chain.right.last().expect("a chain has points"), b)
            });
            let mut chain = match joins {
                Some(i) => waiting.remove(i),
                None => {
                    for above in &waiting {
                        seam(&mut out, above, a, b);
                    }
                    for done in following.iter().filter(|c| c.left.len() == 1) {
                        seam(&mut out, done, a, b);
                    }
                    Chain {
                        left: vec![a],
                        right: vec![b],
                    }
                }
            };
            chain.left.push(c);
            chain.right.push(d);
            if chain.left.len() >= MAX_CHAIN {
                out.seams.push([c, d]);
                following.push(Chain {
                    left: vec![c],
                    right: vec![d],
                });
                out.polygons.push(chain.close());
            } else {
                following.push(chain);
            }
        }
        out.polygons.extend(waiting.into_iter().map(Chain::close));
        open = following;
    }
    out.polygons.extend(open.into_iter().map(Chain::close));
    out.polygons.retain(|p| p.len() >= 3);
    Ok(out)
}

/// Where two span ends on one level count as the same point, in drawing units. Well under the
/// 1/64 Rune quantises shared edges to, so a level's ends never snap across a real gap.
const LEVEL_SNAP: f32 = 0.004;

/// The inside of `regions` under the nonzero rule as ready-made triangles (every three points one
/// triangle) for `rune::Shape::triangles`, which cuts an edge shared by two triangles hard and
/// antialiases only the rest.
///
/// The region is swept into the same horizontal bands as [`fill`], but each band's spans become
/// strips whose top and bottom edges are split at every span end on that level, above and below.
/// So wherever two bands meet, they share whole edges exactly, and no horizontal join is
/// antialiased: a translucent colour paints the whole region at one strength, with no light or
/// dark hairline where the bands meet. Only the region's real boundary is soft.
pub fn seamless_triangles(regions: &[Vec<Point>]) -> Vec<Point> {
    let edges = edges(regions);
    let ys = levels(&edges, false).unwrap_or_default();
    // Every span of every band, as (band, left top, right top, left bottom, right bottom) x's.
    let mut strips: Vec<(usize, [f32; 4])> = Vec::new();
    let mut starts: Vec<usize> = (0..edges.len()).collect();
    starts.sort_by(|a, b| edges[*a].top[1].total_cmp(&edges[*b].top[1]));
    let mut next = 0;
    let mut active: Vec<usize> = Vec::new();
    'sweep: for (band, w) in ys.windows(2).enumerate() {
        let (y0, y1) = (w[0], w[1]);
        let mid = (y0 + y1) / 2.0;
        while next < starts.len() && edges[starts[next]].top[1] <= mid {
            active.push(starts[next]);
            next += 1;
        }
        active.retain(|&i| edges[i].bottom[1] > mid);
        for (l, r) in spans(&edges, &active, mid) {
            if strips.len() >= MAX_PIECES {
                break 'sweep;
            }
            let x = [
                edges[l].x(y0),
                edges[r].x(y0),
                edges[l].x(y1),
                edges[r].x(y1),
            ];
            strips.push((band, x));
        }
    }
    // Each level's span ends from the band above and the band below, sorted and snapped together.
    let mut ends: Vec<Vec<f32>> = vec![Vec::new(); ys.len()];
    for &(band, [lt, rt, lb, rb]) in &strips {
        ends[band].extend([lt, rt]);
        ends[band + 1].extend([lb, rb]);
    }
    for level in &mut ends {
        level.sort_by(f32::total_cmp);
        let mut snapped: Vec<f32> = Vec::with_capacity(level.len());
        for &x in level.iter() {
            if snapped.last().is_none_or(|&s| x - s > LEVEL_SNAP) {
                snapped.push(x);
            }
        }
        *level = snapped;
    }
    // A span's edge on a level: its two ends and every other end between them, left to right.
    let row = |level: &[f32], y: f32, from: f32, to: f32| -> Vec<Point> {
        let snap = |x: f32| {
            let i = level.partition_point(|&s| s < x - LEVEL_SNAP);
            level
                .get(i)
                .copied()
                .filter(|s| (s - x).abs() <= LEVEL_SNAP)
                .unwrap_or(x)
        };
        let (a, b) = (snap(from), snap(to));
        let mut out = vec![[a, y]];
        out.extend(level.iter().filter(|&&x| x > a && x < b).map(|&x| [x, y]));
        if b > a {
            out.push([b, y]);
        }
        out
    };
    let mut out = Vec::new();
    for (band, [lt, rt, lb, rb]) in strips {
        let top = row(&ends[band], ys[band], lt, rt);
        let bottom = row(&ends[band + 1], ys[band + 1], lb, rb);
        // Zip the two rows into triangles, always advancing the side whose next point is further
        // left, so the strip covers the trapezoid once with no sliver triangles crossing.
        let (mut i, mut j) = (0, 0);
        while i + 1 < top.len() || j + 1 < bottom.len() {
            let take_top =
                j + 1 >= bottom.len() || (i + 1 < top.len() && top[i + 1][0] <= bottom[j + 1][0]);
            if take_top {
                out.extend([top[i], top[i + 1], bottom[j]]);
                i += 1;
            } else {
                out.extend([top[i], bottom[j + 1], bottom[j]]);
                j += 1;
            }
        }
    }
    out
}

fn seam(out: &mut Filled, above: &Chain, a: Point, b: Point) {
    if let (Some(l), Some(r)) = (above.left.last(), above.right.last()) {
        let (x0, x1) = (l[0].max(a[0]), r[0].min(b[0]));
        if x1 - x0 > 0.5 {
            out.seams.push([[x0, a[1]], [x1, a[1]]]);
        }
    }
}

/// Parallel lines across a region, `gap` apart, at `angle` degrees.
pub fn hatch(regions: &[Vec<Point>], gap: f32, angle: f32) -> Vec<[Point; 2]> {
    let (sin, cos) = angle.to_radians().sin_cos();
    let turn = |p: &Point| [p[0] * cos + p[1] * sin, p[1] * cos - p[0] * sin];
    let back = |p: Point| [p[0] * cos - p[1] * sin, p[0] * sin + p[1] * cos];
    let turned: Vec<Vec<Point>> = regions
        .iter()
        .map(|r| r.iter().map(turn).collect())
        .collect();
    let edges = edges(&turned);
    let (Some(top), Some(bottom)) = (
        edges.iter().map(|e| e.top[1]).min_by(f32::total_cmp),
        edges.iter().map(|e| e.bottom[1]).max_by(f32::total_cmp),
    ) else {
        return Vec::new();
    };
    let gap = gap.max((bottom - top) / 2_000.0).max(0.5);
    let all: Vec<usize> = (0..edges.len()).collect();
    let mut out = Vec::new();
    let mut y = top + gap * 0.5;
    while y < bottom {
        for (l, r) in spans(&edges, &all, y) {
            out.push([back([edges[l].x(y), y]), back([edges[r].x(y), y])]);
        }
        y += gap;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::inside;

    fn area(polygon: &[Point]) -> f32 {
        (0..polygon.len())
            .map(|i| {
                let (a, b) = (polygon[i], polygon[(i + 1) % polygon.len()]);
                a[0] * b[1] - b[0] * a[1]
            })
            .sum::<f32>()
            .abs()
            / 2.0
    }

    #[test]
    fn marker_intersection_contains_the_painted_area_and_preserves_holes() {
        let outer = vec![
            [0.0, 0.0],
            [90.0, 0.0],
            [90.0, 30.0],
            [50.0, 30.0],
            [50.0, 90.0],
            [0.0, 90.0],
        ];
        let hole = vec![[10.0, 35.0], [35.0, 35.0], [35.0, 60.0], [10.0, 60.0]];
        let mark = vec![[-10.0, 10.0], [75.0, -5.0], [100.0, 65.0], [20.0, 100.0]];
        for hole in [hole.clone(), hole.into_iter().rev().collect()] {
            let clipped = intersection(&[outer.clone(), hole.clone()], &mark).unwrap();
            assert!(!clipped.polygons.is_empty());
            for y in 0..96 {
                for x in 0..96 {
                    let q = [x as f32 + 0.37, y as f32 + 0.43];
                    let expected = inside(q, &outer) && !inside(q, &hole) && inside(q, &mark);
                    let actual = clipped.polygons.iter().any(|piece| inside(q, piece));
                    assert_eq!(actual, expected, "at {q:?}");
                }
            }
        }
        // Opposite windings must not cancel where two explicit holes overlap.
        let outer = vec![[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]];
        let a = vec![[20.0, 20.0], [70.0, 20.0], [70.0, 70.0], [20.0, 70.0]];
        let b = vec![[40.0, 40.0], [40.0, 80.0], [80.0, 80.0], [80.0, 40.0]];
        let result = intersection(&[outer.clone(), a, b], &outer).unwrap();
        assert!(result.polygons.iter().any(|p| inside([10.3, 10.4], p)));
        for q in [[30.3, 30.4], [50.3, 50.4], [75.3, 75.4]] {
            assert!(
                !result.polygons.iter().any(|p| inside(q, p)),
                "hole at {q:?}"
            );
        }
    }

    /// Every sample point must be inside exactly one piece if and only if it is inside the region.
    fn covers(region: &[Point], lo: f32, hi: f32) {
        let filled = fill(&[region.to_vec()]);
        let mut y = lo + 0.37;
        while y < hi {
            let mut x = lo + 0.41;
            while x < hi {
                let wanted = usize::from(inside([x, y], region));
                let got = filled.polygons.iter().filter(|p| inside([x, y], p)).count();
                assert_eq!(got, wanted, "at {x},{y}");
                x += 1.7;
            }
            y += 1.9;
        }
    }

    #[test]
    fn simple_concave_and_self_crossing_regions_are_covered_exactly_once() {
        covers(
            &[[0.0, 0.0], [80.0, 0.0], [80.0, 60.0], [0.0, 60.0]],
            -5.0,
            90.0,
        );
        // An L, a figure of eight, and a five-pointed star drawn in one stroke.
        covers(
            &[
                [0.0, 0.0],
                [20.0, 0.0],
                [20.0, 50.0],
                [70.0, 50.0],
                [70.0, 80.0],
                [0.0, 80.0],
            ],
            -5.0,
            90.0,
        );
        covers(
            &[[0.0, 0.0], [80.0, 80.0], [80.0, 0.0], [0.0, 80.0]],
            -5.0,
            90.0,
        );
        let star: Vec<Point> = (0..5)
            .map(|i| {
                let (s, c) = (i as f32 * 2.0 * std::f32::consts::TAU / 5.0 - 1.57).sin_cos();
                [45.0 + 40.0 * c, 45.0 + 40.0 * s]
            })
            .collect();
        covers(&star, 0.0, 90.0);
    }

    #[test]
    fn a_rectangle_is_one_polygon_and_a_dense_circle_stays_small() {
        let rect = fill(&[vec![[0.0, 0.0], [10.0, 0.0], [10.0, 5.0], [0.0, 5.0]]]);
        assert_eq!(rect.polygons.len(), 1);
        assert!(rect.seams.is_empty());
        let circle: Vec<Point> = (0..20_000)
            .map(|i| {
                let (s, c) = (i as f32 / 20_000.0 * std::f32::consts::TAU).sin_cos();
                [100.0 + 100.0 * c, 100.0 + 100.0 * s]
            })
            .collect();
        let filled = fill(&[circle]);
        assert!(filled.polygons.iter().all(|p| p.len() <= MAX_CHAIN * 2));
        let total: f32 = filled.polygons.iter().map(|p| area(p)).sum();
        assert!((total - 31_415.9).abs() < 60.0, "{total}");
    }

    #[test]
    fn hostile_input_is_bounded() {
        let zigzag: Vec<Point> = (0..50_000_u64)
            .map(|i| [(i * 7_919 % 1_000) as f32, (i * 104_729 % 1_000) as f32])
            .collect();
        assert!(fill(std::slice::from_ref(&zigzag)).polygons.len() <= MAX_PIECES);
        assert!(hatch(&[zigzag], 8.0, 30.0).len() < 2_000_000);
        assert!(fill(&[vec![[0.0, 0.0]; 5]]).polygons.is_empty());
        assert!(fill(&[]).polygons.is_empty());
        // A boundary too complex for an exact intersection is skipped, never approximated
        // beyond its true edge. This cap also bounds clipping work on untrusted documents.
        let boundary: Vec<Point> = (0..10_010).map(|i| [i as f32, (i % 2) as f32]).collect();
        assert_eq!(
            intersection(&[boundary], &[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]]).err(),
            Some(Exceeded)
        );
    }

    /// A zigzag comb spanning the full height: every tooth overlaps every other in height, so the
    /// clipping sweep is quadratic in its teeth and exceeds its budget.
    fn comb(teeth: usize) -> Vec<Point> {
        let mut p: Vec<Point> = (0..=2 * teeth)
            .map(|i| [i as f32 * 0.5, (i % 2) as f32 * 100.0])
            .collect();
        p.push([teeth as f32, 200.0]);
        p.push([0.0, 200.0]);
        p
    }

    #[test]
    fn clipping_past_the_budget_is_reported_not_silently_empty() {
        let mark = [
            [-10.0, -10.0],
            [500.0, -10.0],
            [500.0, 300.0],
            [-10.0, 300.0],
        ];
        let region = comb(800);
        assert_eq!(
            clipped(std::slice::from_ref(&region), &mark, 0.8).err(),
            Some(Exceeded)
        );
        let square = vec![[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]];
        assert!(clipped(&[square], &mark, 0.8).is_ok_and(|p| !p.is_empty()));
    }

    #[test]
    fn seamless_triangles_cover_a_rectangle_with_two_triangles() {
        let rect = vec![[0.0, 0.0], [100.0, 0.0], [100.0, 40.0], [0.0, 40.0]];
        let soup = seamless_triangles(std::slice::from_ref(&rect));
        assert_eq!(soup.len(), 6, "one rectangle is two triangles, {soup:?}");
        // Sampled points inside the rectangle are inside exactly one triangle.
        for y in [2.5, 20.0, 37.5] {
            for x in [3.5, 50.0, 97.5] {
                let count = soup
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .filter(|t| inside([x, y], *t))
                    .count();
                assert_eq!(count, 1, "at [{x}, {y}]");
            }
        }
        assert!(!inside([50.0, 50.0], &soup[0..3]) || !inside([50.0, 50.0], &rect));
    }

    /// Every edge the triangulation shares between two triangles must quantise to the same
    /// 1/64 bucket Rune uses to decide shared (hard) vs outer (antialiased) edges. An interior
    /// horizontal join left over from banding would appear exactly once and paint soft.
    fn quantised_edge_counts(
        tris: &[[f32; 2]],
    ) -> std::collections::HashMap<([i64; 2], [i64; 2]), usize> {
        let quant = |p: &[f32; 2]| [(p[0] * 64.0).round() as i64, (p[1] * 64.0).round() as i64];
        let mut counts = std::collections::HashMap::new();
        for t in tris.as_chunks::<3>().0 {
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                let (qa, qb) = (quant(&a), quant(&b));
                let key = if qa <= qb { (qa, qb) } else { (qb, qa) };
                *counts.entry(key).or_insert(0) += 1;
            }
        }
        counts
    }

    #[test]
    fn seamless_triangles_share_whole_edges_across_bands() {
        // A top bar over a stem: the sweep has bands above and below y=30, joined at [40,60].
        let shape = vec![
            [0.0, 0.0],
            [100.0, 0.0],
            [100.0, 30.0],
            [60.0, 30.0],
            [60.0, 60.0],
            [40.0, 60.0],
            [40.0, 30.0],
            [0.0, 30.0],
        ];
        let soup = seamless_triangles(std::slice::from_ref(&shape));
        assert!(!soup.is_empty() && soup.len().is_multiple_of(3));
        // The join segment itself is interior: both of its directed edges appear twice.
        let counts = quantised_edge_counts(&soup);
        let join = (
            [
                (40.0f32 * 64.0).round() as i64,
                (30.0f32 * 64.0).round() as i64,
            ],
            [
                (60.0f32 * 64.0).round() as i64,
                (30.0f32 * 64.0).round() as i64,
            ],
        );
        assert_eq!(counts.get(&join), Some(&2), "join {join:?} in {counts:?}");
        // Full coverage: every interior sample is inside exactly one triangle.
        for (x, y, want) in [
            (10.0, 10.0, 1),
            (50.0, 10.0, 1),
            (50.0, 50.0, 1),
            (10.0, 50.0, 0),
            (90.0, 50.0, 0),
        ] {
            let got = soup
                .as_chunks::<3>()
                .0
                .iter()
                .filter(|t| inside([x, y], *t))
                .count();
            assert_eq!(got, want, "at [{x}, {y}]");
        }
    }

    #[test]
    fn seamless_triangles_reject_degenerate_input() {
        assert!(seamless_triangles(&[]).is_empty());
        assert!(seamless_triangles(&[vec![[0.0, 0.0], [1.0, 1.0]]]).is_empty());
        assert!(seamless_triangles(&[vec![[0.0, 0.0], [f32::NAN, 0.0], [1.0, 1.0]]]).is_empty());
    }

    #[test]
    fn hatching_stays_inside() {
        let region = vec![[0.0, 0.0], [100.0, 0.0], [50.0, 90.0]];
        let lines = hatch(std::slice::from_ref(&region), 8.0, -45.0);
        assert!(lines.len() > 8);
        for [a, b] in lines {
            let mid = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
            assert!(inside(mid, &region));
        }
    }
}
