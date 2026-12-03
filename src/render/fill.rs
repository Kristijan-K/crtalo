//! Filling any region, self-intersections included, with shapes Rune can draw.
//!
//! `solid` has the signature `crate::ink` will offer; this stays until that module lands.
use crate::geometry::Point;

/// Edges handled exactly. Denser outlines are simplified first; the stroke covers the difference.
const MAX_EDGES: usize = 1_200;
const MAX_PIECES: usize = 20_000;
/// Rune triangulates a polygon every frame, so each stays small.
const MAX_CHAIN: usize = 48;

/// The inside of `region` under the nonzero rule as simple polygons, and the horizontal seams
/// where two of them meet (antialiased edges would leave a hairline there).
pub struct Filled {
    pub polygons: Vec<Vec<Point>>,
    pub seams: Vec<[Point; 2]>,
}

struct Edge {
    top: Point,
    bottom: Point,
    winding: i32,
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
    let count: usize = regions.iter().map(Vec::len).sum();
    let mut step = 0.05;
    let mut kept: Vec<Vec<Point>> = regions.to_vec();
    if count > MAX_EDGES {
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
                    }),
                    Some(std::cmp::Ordering::Greater) if ok => Some(Edge {
                        top: b,
                        bottom: a,
                        winding: -1,
                    }),
                    _ => None,
                }
            })
        })
        .collect()
}

/// Every height at which the set of spans can change: vertices and crossings.
fn levels(edges: &[Edge]) -> Vec<f32> {
    let mut ys: Vec<f32> = edges.iter().flat_map(|e| [e.top[1], e.bottom[1]]).collect();
    let mut order: Vec<usize> = (0..edges.len()).collect();
    order.sort_by(|a, b| edges[*a].top[1].total_cmp(&edges[*b].top[1]));
    for (n, &i) in order.iter().enumerate() {
        let a = &edges[i];
        for &j in &order[n + 1..] {
            let b = &edges[j];
            if b.top[1] >= a.bottom[1] {
                break;
            }
            let (y0, y1) = (a.top[1].max(b.top[1]), a.bottom[1].min(b.bottom[1]));
            let (d0, d1) = (a.x(y0) - b.x(y0), a.x(y1) - b.x(y1));
            if d0 * d1 < 0.0 {
                ys.push(y0 + (y1 - y0) * d0 / (d0 - d1));
            }
        }
        if ys.len() > MAX_PIECES {
            break;
        }
    }
    ys.sort_by(f32::total_cmp);
    ys.dedup_by(|a, b| (*a - *b).abs() < 0.002);
    ys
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
    let ys = levels(&edges);
    let mut out = Filled {
        polygons: Vec::new(),
        seams: Vec::new(),
    };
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
        for (l, r) in spans(&edges, &active, mid) {
            pieces += 1;
            if pieces > MAX_PIECES {
                return out;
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
