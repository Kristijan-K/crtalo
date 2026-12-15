//! Geometry: sparse or noisy points to a smooth line that keeps its real corners.
use super::path::{self, Curves};

/// A point in double precision, so far-away strokes keep their shape.
pub type P = [f64; 2];

const MAX_POINTS: usize = 50_000;
/// Largest coordinate kept. Beyond it single precision cannot show a hand's detail anyway.
const LIMIT: f64 = 1e7;
/// Fine points per stroke before resampling.
const MAX_FINE: usize = 200_000;

/// How far the fit may depart from the given points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Through every point.
    Exact,
    /// Evens out small irregularities, as a confident hand does.
    Drawn,
    /// Removes the jitter of a recorded pointer.
    Recorded,
    /// Faithful polyline through recorded points without denoising or spline rounding.
    Raw,
}

/// A line dense enough to treat as straight between points.
#[derive(Clone, Debug, Default)]
pub struct Fitted {
    pub p: Vec<P>,
    /// The fractional index of the input point each one came from.
    pub u: Vec<f64>,
    /// Indices into `p` of corners, ascending, never the two ends.
    pub corners: Vec<usize>,
    /// Closed lines repeat their first point at the end.
    pub closed: bool,
    /// A closed line whose start is itself a corner.
    pub seam_corner: bool,
}

pub fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}
pub fn add(a: P, b: P) -> P {
    [a[0] + b[0], a[1] + b[1]]
}
pub fn scale(a: P, k: f64) -> P {
    [a[0] * k, a[1] * k]
}
pub fn len(a: P) -> f64 {
    let (x, y) = (a[0].abs(), a[1].abs());
    // Document coordinates are bounded to 1e7, making a single square root
    // safe and substantially cheaper than a fully scaled hypot in the hot
    // path. Retain hypot's overflow/underflow behaviour for external callers.
    if x < 1e100 && y < 1e100 && (x > 1e-150 || y > 1e-150 || (x == 0.0 && y == 0.0)) {
        (x * x + y * y).sqrt()
    } else {
        a[0].hypot(a[1])
    }
}
pub fn dist(a: P, b: P) -> f64 {
    len(sub(a, b))
}
pub fn mix(a: P, b: P, k: f64) -> P {
    [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k]
}
pub fn unit(a: P) -> P {
    let l = len(a);
    if l > 1e-12 {
        scale(a, 1.0 / l)
    } else {
        [1.0, 0.0]
    }
}
/// Signed angle from direction `a` to direction `b`.
pub fn turn(a: P, b: P) -> f64 {
    (a[0] * b[1] - a[1] * b[0]).atan2(a[0] * b[0] + a[1] * b[1])
}

/// Distance along the line at each point.
pub fn lengths(p: &[P]) -> Vec<f64> {
    let mut s = Vec::with_capacity(p.len());
    let mut total = 0.0;
    for (i, &q) in p.iter().enumerate() {
        if i > 0 {
            total += dist(p[i - 1], q);
        }
        s.push(total);
    }
    s
}

fn extent(p: &[P]) -> f64 {
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for q in p {
        for k in 0..2 {
            lo[k] = lo[k].min(q[k]);
            hi[k] = hi[k].max(q[k]);
        }
    }
    if p.is_empty() { 0.0 } else { dist(lo, hi) }
}

/// Fits a smooth line through `points`.
pub fn fit(points: &[[f32; 2]], closed: bool, mode: Mode) -> Fitted {
    let (mut p, mut u) = clean(points);
    let size = extent(&p);
    let mut closed = closed && p.len() > 2;
    if closed {
        let near = (0.004 * size).clamp(1e-6, 1.0);
        while p.len() > 2 && dist(p[0], p[p.len() - 1]) < near {
            p.pop();
            u.pop();
        }
        closed = p.len() > 2;
    }
    if p.len() < 2 {
        return Fitted {
            p,
            u,
            ..Fitted::default()
        };
    }
    if mode == Mode::Raw {
        let corners = (1..p.len().saturating_sub(1)).collect();
        if closed {
            p.push(p[0]);
            u.push(points.len().saturating_sub(1) as f64);
        }
        return Fitted {
            p,
            u,
            corners,
            closed,
            seam_corner: closed,
        };
    }
    let mut corner = corners(&p, closed, mode, size);
    // Extremely tangled recordings can have a corner at virtually every point. Keep
    // ordinary dense handwriting intact, but bound the cost of fitting such input.
    if p.len() > 8_192 && corner.iter().filter(|&&c| c).count() > 2_048 {
        let last = p.len() - 1;
        let indices: Vec<usize> = (0..=2_048).map(|i| i * last / 2_048).collect();
        p = indices.iter().map(|&i| p[i]).collect();
        u = indices.iter().map(|&i| u[i]).collect();
        corner = indices.iter().map(|&i| corner[i]).collect();
    }
    if mode != Mode::Exact {
        denoise(&mut p, &corner, closed, mode, size);
        if mode == Mode::Recorded {
            thin(&mut p, &mut u, &mut corner, closed);
        }
        fair(&mut p, &corner, closed);
    }
    spline(&p, &u, &corner, closed, points.len())
}

/// Keeps finite, bounded, distinct points and remembers which input each came from.
fn clean(points: &[[f32; 2]]) -> (Vec<P>, Vec<f64>) {
    let stride = points.len().div_ceil(MAX_POINTS).max(1);
    let ok = |q: &[f32; 2]| q[0].is_finite() && q[1].is_finite();
    let mut all: Vec<(usize, P)> = Vec::with_capacity(points.len() / stride + 1);
    for (i, q) in points.iter().enumerate() {
        if ok(q) && (i % stride == 0 || i + 1 == points.len()) {
            let q = [
                f64::from(q[0]).clamp(-LIMIT, LIMIT),
                f64::from(q[1]).clamp(-LIMIT, LIMIT),
            ];
            all.push((i, q));
        }
    }
    let size = extent(&all.iter().map(|a| a.1).collect::<Vec<_>>());
    let near = (size * 1e-6).max(1e-4);
    let (mut p, mut u): (Vec<P>, Vec<f64>) = (Vec::new(), Vec::new());
    for &(i, q) in &all {
        if p.last().is_none_or(|&l| dist(l, q) > near) {
            p.push(q);
            u.push(i as f64);
        }
    }
    // Keep the exact end of the line, and the time it was reached.
    if let (Some(&(i, q)), Some(last)) = (all.last(), p.last_mut())
        && u.len() > 1
    {
        *last = q;
        if let Some(index) = u.last_mut() {
            *index = i as f64;
        }
    }
    (p, u)
}

/// The vertex `k` steps from `i`, or `None` past an open end.
fn at(i: usize, k: isize, n: usize, closed: bool) -> Option<usize> {
    let j = i as isize + k;
    if closed {
        Some(j.rem_euclid(n as isize) as usize)
    } else {
        usize::try_from(j).ok().filter(|&j| j < n)
    }
}

const CORNER: f64 = 60.0;

/// Which vertices are real corners. Sparse vertices are judged by their own turn, dense ones by
/// the turn over a short window, so neither pixel steps nor tight curves count.
fn corners(p: &[P], closed: bool, mode: Mode, size: f64) -> Vec<bool> {
    let n = p.len();
    let mut flags = vec![false; n];
    if n < 3 {
        return flags;
    }
    let window = (0.12 * size).clamp(0.6, 8.0);
    let turns: Vec<f64> = (0..n)
        .map(|i| match (at(i, -1, n, closed), at(i, 1, n, closed)) {
            (Some(a), Some(b)) => turn(sub(p[i], p[a]), sub(p[b], p[i])).to_degrees(),
            _ => 0.0,
        })
        .collect();
    // A chord cannot turn more than the total absolute turning of the pieces
    // it spans. Reject smooth dense windows with a linear sweep before doing
    // the more expensive chord tests; leave a margin for floating-point error.
    let possible_half = if !closed && n >= 32 {
        let distance = lengths(p);
        let mut sum = vec![0.0; n + 1];
        for (i, angle) in turns.iter().enumerate() {
            sum[i + 1] = sum[i] + angle.abs();
        }
        let (mut lo, mut hi) = (0, 0);
        let mut possible = vec![false; n];
        for i in 0..n {
            while lo + 1 < i && distance[i] - distance[lo + 1] >= window * 0.5 {
                lo += 1;
            }
            hi = hi.max(i);
            while hi + 1 < n && distance[hi] - distance[i] < window * 0.5 {
                hi += 1;
            }
            possible[i] = sum[hi + 1] - sum[lo] > CORNER - 1e-6;
        }
        Some(possible)
    } else {
        None
    };
    let mut strength = vec![0.0f64; n];
    for i in 0..n {
        let (Some(a), Some(b)) = (at(i, -1, n, closed), at(i, 1, n, closed)) else {
            continue;
        };
        let (before, after) = (dist(p[a], p[i]), dist(p[i], p[b]));
        let here = turns[i].abs();
        if before.min(after) >= window * 0.55 {
            let sharp = if mode == Mode::Recorded {
                // A person slows down for a corner, which makes it dense.
                here > 105.0
            } else if here > 85.0 {
                true
            } else if here > CORNER {
                // Evenly turning vertices are a coarse curve, such as a hexagonal nose.
                let along = |k: isize| {
                    at(i, k, n, closed)
                        .filter(|&j| j != i)
                        .map_or(0.0, |j| turns[j] * turns[i].signum())
                };
                let (x, y) = (along(-1), along(1));
                !(x.max(y) > here * 0.55 && x.min(y) > here * 0.3 && x.max(y) < here * 1.9)
            } else {
                false
            };
            if sharp {
                strength[i] = here;
            }
        } else if possible_half.as_ref().is_none_or(|p| p[i])
            && let (Some(wide), Some(half)) = (
                windowed(p, i, window, closed),
                windowed(p, i, window * 0.5, closed),
            )
            && wide > CORNER
            && half > CORNER
            && half > wide * 0.78
        {
            strength[i] = half + here * 0.1;
        }
    }
    // A corner spread over several dense vertices counts once, at its sharpest.
    for i in 0..n {
        if strength[i] == 0.0 {
            continue;
        }
        let mut best = true;
        for step in [-1isize, 1] {
            let (mut j, mut reach) = (i, 0.0);
            for _ in 0..64 {
                let Some(next) = at(j, step, n, closed) else {
                    break;
                };
                reach += dist(p[j], p[next]);
                if next == i || reach > window * 0.8 {
                    break;
                }
                j = next;
                if strength[j] > strength[i] || (strength[j] == strength[i] && j < i) {
                    best = false;
                }
            }
        }
        flags[i] = best;
    }
    flags
}

/// Turn at `i` between the chords reaching `window` along the line each way.
fn windowed(p: &[P], i: usize, window: f64, closed: bool) -> Option<f64> {
    let reach = |step: isize| -> Option<P> {
        let n = p.len();
        let (mut j, mut left) = (i, window);
        for _ in 0..400 {
            let Some(next) = at(j, step, n, closed) else {
                break;
            };
            let l = dist(p[j], p[next]);
            if l >= left {
                return Some(mix(p[j], p[next], left / l));
            }
            left -= l;
            j = next;
        }
        (left < window * 0.45).then_some(p[j])
    };
    let (a, b) = (reach(-1)?, reach(1)?);
    (dist(a, p[i]) > 1e-9 && dist(b, p[i]) > 1e-9)
        .then(|| turn(sub(p[i], a), sub(b, p[i])).abs().to_degrees())
}

/// Replaces dense vertices by a weighted quadratic through their neighbours. Unlike averaging it
/// does not shrink curves, and no point moves further than a pixel or so.
fn denoise(p: &mut [P], corner: &[bool], closed: bool, mode: Mode, size: f64) {
    let n = p.len();
    let (reach, limit) = if mode == Mode::Recorded {
        (
            (0.06 * size).clamp(0.8, 7.0),
            (0.02 * size).clamp(0.15, 1.1),
        )
    } else {
        (
            (0.03 * size).clamp(0.4, 3.0),
            (0.01 * size).clamp(0.08, 0.5),
        )
    };
    if n < 5 {
        return;
    }
    let source = p.to_vec();
    // At most forty neighbours on each side, plus the point itself. Reuse a
    // stack buffer rather than allocating a vector for every recorded point.
    let mut near = [(0.0, [0.0; 2]); 81];
    for i in 0..n {
        if corner[i] || (!closed && (i == 0 || i == n - 1)) {
            continue;
        }
        // Neighbours with their signed distance along the line, stopping at corners.
        near[0] = (0.0, source[i]);
        let mut used = 1;
        let mut reached = [0.0f64; 2];
        for (side, step) in [-1isize, 1].into_iter().enumerate() {
            let (mut j, mut s) = (i, 0.0);
            for _ in 0..40 {
                let Some(next) = at(j, step, n, closed) else {
                    break;
                };
                s += dist(source[j], source[next]);
                if s > reach || next == i {
                    break;
                }
                near[used] = (s * step as f64, source[next]);
                used += 1;
                reached[side] = s;
                j = next;
                if corner[j] {
                    break;
                }
            }
        }
        // An equal reach each way, so ends and corners do not drag the fit sideways.
        let span = reached[0].min(reached[1]);
        let mut kept = 0;
        for k in 0..used {
            if near[k].0.abs() <= span * 1.0001 {
                near[kept] = near[k];
                kept += 1;
            }
        }
        if kept < 5 {
            continue;
        }
        let radius = span * 1.15;
        let Some(q) = quadratic_at_zero(&near[..kept], radius) else {
            continue;
        };
        let d = sub(q, source[i]);
        let moved = len(d);
        p[i] = if moved > limit {
            add(source[i], scale(d, limit / moved))
        } else {
            q
        };
    }
}

/// Weighted least squares quadratic, evaluated at zero.
fn quadratic_at_zero(near: &[(f64, P)], radius: f64) -> Option<P> {
    let mut m = [0.0f64; 5];
    let mut y = [[0.0f64; 3]; 2];
    for &(s, q) in near {
        let z = s / radius;
        let w = (1.0 - z.abs().powi(3)).max(0.0).powi(3);
        let mut power = w;
        for (k, slot) in m.iter_mut().enumerate() {
            *slot += power;
            if k < 3 {
                y[0][k] += power * q[0];
                y[1][k] += power * q[1];
            }
            power *= z;
        }
    }
    // Symmetric 3x3 system [m0 m1 m2; m1 m2 m3; m2 m3 m4] a = y; only a0 is needed.
    let det = m[0] * (m[2] * m[4] - m[3] * m[3]) - m[1] * (m[1] * m[4] - m[2] * m[3])
        + m[2] * (m[1] * m[3] - m[2] * m[2]);
    if det.abs() < 1e-9 {
        return None;
    }
    let solve = |y: &[f64; 3]| {
        (y[0] * (m[2] * m[4] - m[3] * m[3]) - m[1] * (y[1] * m[4] - m[3] * y[2])
            + m[2] * (y[1] * m[3] - m[2] * y[2]))
            / det
    };
    let q = [solve(&y[0]), solve(&y[1])];
    (q[0].is_finite() && q[1].is_finite()).then_some(q)
}

/// Drops recorded points closer than the detail a hand can make, more of them where it is straight.
fn thin(p: &mut Vec<P>, u: &mut Vec<f64>, corner: &mut Vec<bool>, closed: bool) {
    let n = p.len();
    if n < 6 {
        return;
    }
    let mut keep = vec![false; n];
    let mut last = 0;
    let (mut travelled, mut turned) = (0.0, 0.0f64);
    keep[0] = true;
    for i in 1..n {
        travelled += dist(p[i - 1], p[i]);
        if i + 1 < n {
            turned += turn(sub(p[i], p[i - 1]), sub(p[i + 1], p[i])).to_degrees();
        }
        let end = i == n - 1 && !closed;
        let far = travelled > 5.0
            || (travelled > 0.5 && turned.abs() > 16.0)
            || travelled > 2.5 && turned.abs() > 5.0;
        if corner[i] || end || far {
            // Do not leave a stub of a segment right before a corner or the end.
            if (corner[i] || end) && last != 0 && !corner[last] && travelled < 1.2 {
                keep[last] = false;
            }
            keep[i] = true;
            last = i;
            travelled = 0.0;
            turned = 0.0;
        }
    }
    let mut k = 0;
    p.retain(|_| {
        k += 1;
        keep[k - 1]
    });
    k = 0;
    u.retain(|_| {
        k += 1;
        keep[k - 1]
    });
    k = 0;
    corner.retain(|_| {
        k += 1;
        keep[k - 1]
    });
}

/// Moves vertices slightly towards a fair curve, so whole-number coordinates do not read as lumps.
fn fair(p: &mut [P], corner: &[bool], closed: bool) {
    let n = p.len();
    if n < 5 {
        return;
    }
    let original = p.to_vec();
    for _ in 0..2 {
        let source = p.to_vec();
        for i in 0..n {
            let mut ring = [0usize; 5];
            let mut usable = true;
            for (slot, k) in ring.iter_mut().zip(-2isize..=2) {
                match at(i, k, n, closed) {
                    Some(j) if k == 0 || k.abs() == 2 || !corner[j] => *slot = j,
                    _ => {
                        usable = false;
                        break;
                    }
                }
            }
            if !usable || corner[i] {
                continue;
            }
            let [a, b, _, c, d] = ring.map(|j| source[j]);
            // Only where spacing is even enough for the four point rule to mean anything.
            let gaps = [
                dist(a, b),
                dist(b, source[i]),
                dist(source[i], c),
                dist(c, d),
            ];
            let (low, high) = gaps
                .iter()
                .fold((f64::INFINITY, 0.0f64), |(l, h), &g| (l.min(g), h.max(g)));
            if low * 2.2 < high {
                continue;
            }
            let target = [
                (4.0 * (b[0] + c[0]) - a[0] - d[0]) / 6.0,
                (4.0 * (b[1] + c[1]) - a[1] - d[1]) / 6.0,
            ];
            let limit = (0.05 * low).min(1.2);
            let wanted = add(source[i], scale(sub(target, source[i]), 0.5));
            let d = sub(wanted, original[i]);
            let moved = len(d);
            p[i] = if moved > limit {
                add(original[i], scale(d, limit / moved))
            } else {
                wanted
            };
        }
    }
}

/// Centripetal Catmull-Rom through the vertices, broken at corners.
fn spline(p: &[P], u: &[f64], corner: &[bool], closed: bool, inputs: usize) -> Fitted {
    let n = p.len();
    let pieces = if closed { n } else { n - 1 };
    let most = (MAX_FINE / pieces.max(1)).clamp(1, 200);
    let mut out = Fitted {
        closed,
        seam_corner: closed && corner[0],
        ..Fitted::default()
    };
    out.p.push(p[0]);
    out.u.push(u[0]);
    let tangent = |i: usize| -> Option<(P, f64, f64)> {
        if corner[i] {
            return None;
        }
        let (a, b) = (at(i, -1, n, closed)?, at(i, 1, n, closed)?);
        let (d1, d2) = (dist(p[a], p[i]).sqrt(), dist(p[i], p[b]).sqrt());
        if d1 < 1e-9 || d2 < 1e-9 {
            return None;
        }
        let m = [0, 1].map(|k| {
            (p[i][k] - p[a][k]) / d1 - (p[b][k] - p[a][k]) / (d1 + d2) + (p[b][k] - p[i][k]) / d2
        });
        Some((m, d1, d2))
    };
    let tangents: Vec<_> = (0..n).map(tangent).collect();
    for i in 0..pieces {
        let j = (i + 1) % n;
        let (a, b) = (p[i], p[j]);
        let h = dist(a, b).sqrt();
        let from = tangents[i].map(|(m, _, _)| add(a, scale(m, h / 3.0)));
        let to = tangents[j].map(|(m, _, _)| sub(b, scale(m, h / 3.0)));
        let cubic = match (from, to) {
            (Some(c1), Some(c2)) => [a, c1, c2, b],
            // A free end continues the bend of its neighbour instead of going straight.
            (None, Some(c2)) => {
                let q = add(b, scale(sub(c2, b), 1.5));
                [a, mix(a, q, 2.0 / 3.0), c2, b]
            }
            (Some(c1), None) => {
                let q = add(a, scale(sub(c1, a), 1.5));
                [a, c1, mix(b, q, 2.0 / 3.0), b]
            }
            (None, None) => [a, mix(a, b, 1.0 / 3.0), mix(a, b, 2.0 / 3.0), b],
        };
        let bend = turn(sub(cubic[1], cubic[0]), sub(cubic[2], cubic[1])).abs()
            + turn(sub(cubic[2], cubic[1]), sub(cubic[3], cubic[2])).abs();
        let steps = path::divisions(&cubic, 0.003)
            .max((bend.to_degrees() / 4.0).ceil() as usize)
            .clamp(1, most);
        let end = if closed && j == 0 {
            inputs.saturating_sub(1) as f64
        } else {
            u[j]
        };
        for k in 1..=steps {
            let t = k as f64 / steps as f64;
            out.p.push(if k == steps {
                b
            } else {
                path::point(&cubic, t)
            });
            out.u.push(u[i] + (end - u[i]) * t);
        }
        if corner[j] && !(closed && j == 0) {
            out.corners.push(out.p.len() - 1);
        }
    }
    out
}

/// Samples SVG curves. Joins where the direction jumps are corners.
pub fn from_curves(curves: &Curves, close: bool) -> Fitted {
    let mut out = Fitted::default();
    let total = curves.cubics.len();
    if total == 0 {
        out.p.push(curves.start);
        out.u.push(0.0);
        return out;
    }
    let most = (MAX_FINE / total).clamp(1, 200);
    let mut cubics: Vec<path::Cubic> = curves
        .cubics
        .iter()
        .filter(|c| c.windows(2).any(|w| dist(w[0], w[1]) > 1e-9))
        .copied()
        .collect();
    let closed = curves.closed || close;
    if closed && let (Some(first), Some(last)) = (cubics.first(), cubics.last()) {
        let (a, b) = (last[3], first[0]);
        if dist(a, b) > 1e-6 {
            cubics.push([a, mix(a, b, 1.0 / 3.0), mix(a, b, 2.0 / 3.0), b]);
        }
    }
    let Some(first) = cubics.first() else {
        out.p.push(curves.start);
        out.u.push(0.0);
        return out;
    };
    // The first control point that differs from the end decides its direction.
    let leaving = |c: &path::Cubic| {
        let far = c[1..].iter().find(|q| dist(**q, c[0]) > 1e-7);
        far.map_or([1.0, 0.0], |&q| unit(sub(q, c[0])))
    };
    let arriving = |c: &path::Cubic| {
        let far = c[..3].iter().rev().find(|q| dist(**q, c[3]) > 1e-7);
        far.map_or([1.0, 0.0], |&q| unit(sub(c[3], q)))
    };
    let sharp = |a: P, b: P| turn(a, b).abs().to_degrees() > 24.0;
    out.p.push(first[0]);
    out.u.push(0.0);
    for (i, c) in cubics.iter().enumerate() {
        let bend = turn(sub(c[1], c[0]), sub(c[2], c[1])).abs()
            + turn(sub(c[2], c[1]), sub(c[3], c[2])).abs();
        let steps = path::divisions(c, 0.003)
            .max((bend.to_degrees() / 4.0).ceil() as usize)
            .clamp(1, most);
        for k in 1..=steps {
            let q = if k == steps {
                c[3]
            } else {
                path::point(c, k as f64 / steps as f64)
            };
            out.p.push(q);
            out.u.push(0.0);
        }
        if let Some(next) = cubics.get(i + 1)
            && sharp(arriving(c), leaving(next))
        {
            out.corners.push(out.p.len() - 1);
        }
    }
    if closed && let Some(last) = cubics.last() {
        out.closed = true;
        out.seam_corner = sharp(arriving(last), leaving(first));
    }
    out
}

/// Samples a line at the spacing a nib needs: a few pixels when straight, fine in tight curves,
/// and exactly on every corner.
pub fn resample(line: &Fitted, size: f64, allowance: usize) -> Fitted {
    let n = line.p.len();
    if n < 2 {
        return line.clone();
    }
    let total = lengths(&line.p).last().copied().unwrap_or(0.0);
    if total < 1e-9 {
        return line.clone();
    }
    // A many-million-pixel stroke cannot display subpixel detail. Preserve its
    // broad geometry rather than allocating tens of thousands of invisible pieces.
    let allowance = if total > 1_000_000.0 {
        allowance.min(4_096)
    } else {
        allowance
    };
    let base = (size * 0.35).clamp(0.9, 2.4).min(total / 14.0);
    let mut breaks = vec![0];
    // Hostile input can have a corner at every point; keep room for all of them.
    let stride = (line.corners.len() * 2).div_ceil(allowance.max(1)).max(1);
    breaks.extend(
        line.corners
            .iter()
            .copied()
            .step_by(stride)
            .filter(|&c| c > 0 && c < n - 1),
    );
    breaks.push(n - 1);
    // Work out the wanted count first, then stretch the spacing to fit the allowance.
    let mut runs = Vec::with_capacity(breaks.len());
    let mut wanted = 0.0;
    for w in breaks.windows(2) {
        let run = &line.p[w[0]..=w[1]];
        let s = lengths(run);
        let spacing = spacing(run, &s, base);
        let mut count = Vec::with_capacity(run.len());
        let mut c = 0.0;
        for i in 0..run.len() {
            if i > 0 {
                c += (s[i] - s[i - 1]) * 0.5 * (1.0 / spacing[i] + 1.0 / spacing[i - 1]);
            }
            count.push(c);
        }
        wanted += c.max(1.0);
        runs.push((w[0], count));
    }
    let squeeze = (allowance as f64 / wanted.max(1.0)).min(1.0);
    let mut out = Fitted {
        closed: line.closed,
        seam_corner: line.seam_corner,
        ..Fitted::default()
    };
    out.p.push(line.p[0]);
    out.u.push(line.u[0]);
    let last_run = runs.len() - 1;
    let mut remaining = allowance.saturating_sub(1);
    for (r, (start, count)) in runs.iter().enumerate() {
        let full = count[count.len() - 1];
        // Rounding each run up independently can exceed the budget by thousands of
        // samples on a jagged input. Reserve one sample for every remaining run.
        let room = remaining.saturating_sub(last_run - r).max(1);
        let m = ((full * squeeze).ceil() as usize).clamp(1, room);
        remaining = remaining.saturating_sub(m);
        let mut k = 1;
        for i in 1..=m {
            let q = full * i as f64 / m as f64;
            while k + 1 < count.len() && count[k] < q {
                k += 1;
            }
            let span = count[k] - count[k - 1];
            let f = if i == m || span <= 1e-15 {
                1.0
            } else {
                ((q - count[k - 1]) / span).clamp(0.0, 1.0)
            };
            let k = if i == m { count.len() - 1 } else { k };
            let (a, b) = (start + k - 1, start + k);
            out.p.push(mix(line.p[a], line.p[b], f));
            out.u.push(line.u[a] + (line.u[b] - line.u[a]) * f);
        }
        if r != last_run {
            out.corners.push(out.p.len() - 1);
        }
    }
    out
}

/// Wanted spacing at each point: no more than about eight degrees of turn per sample, changing
/// gradually.
fn spacing(run: &[P], s: &[f64], base: f64) -> Vec<f64> {
    const TURN: f64 = 0.13;
    let n = run.len();
    let mut h = vec![base; n];
    let floor = (base / 128.0).max(1e-9);
    for i in 1..n.saturating_sub(1) {
        let a = turn(sub(run[i], run[i - 1]), sub(run[i + 1], run[i])).abs();
        let ds = (s[i + 1] - s[i - 1]) * 0.5;
        if a > 1e-9 {
            h[i] = (TURN * ds / a).clamp(floor, base);
        }
    }
    const GROWTH: f64 = 0.35;
    for i in 1..n {
        h[i] = h[i].min(h[i - 1] + GROWTH * (s[i] - s[i - 1]));
    }
    for i in (0..n - 1).rev() {
        h[i] = h[i].min(h[i + 1] + GROWTH * (s[i + 1] - s[i]));
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distance_remains_safe_for_extreme_values() {
        assert_eq!(len([3.0, 4.0]), 5.0);
        assert_eq!(len([0.0, 0.0]), 0.0);
        assert!(len([1e300, 1e300]).is_finite());
        assert!(len([1e-300, 1e-300]) > 0.0);
        assert!(len([f64::INFINITY, 0.0]).is_infinite());
    }

    fn circle(n: usize, r: f32, round: bool) -> Vec<[f32; 2]> {
        (0..n)
            .map(|i| {
                let a = i as f32 / n as f32 * std::f32::consts::TAU;
                let p = [100.0 + r * a.cos(), 100.0 + r * a.sin()];
                if round { p.map(f32::round) } else { p }
            })
            .collect()
    }

    fn worst_turn(line: &Fitted) -> f64 {
        (1..line.p.len() - 1)
            .filter(|i| !line.corners.contains(i))
            .map(|i| {
                turn(sub(line.p[i], line.p[i - 1]), sub(line.p[i + 1], line.p[i]))
                    .abs()
                    .to_degrees()
            })
            .fold(0.0, f64::max)
    }

    #[test]
    fn sparse_points_become_smooth_curves() {
        let points = circle(10, 60.0, false);
        let line = resample(&fit(&points, true, Mode::Exact), 4.0, 10_000);
        assert!(line.corners.is_empty() && !line.seam_corner);
        assert!(worst_turn(&line) < 9.0, "{}", worst_turn(&line));
        for p in &line.p {
            assert!((dist(*p, [100.0, 100.0]) - 60.0).abs() < 1.0);
        }
        for q in &points {
            let q = [f64::from(q[0]), f64::from(q[1])];
            let near = line.p.iter().map(|p| dist(*p, q)).fold(f64::MAX, f64::min);
            assert!(near < 1.3, "exact fits pass through their points: {near}");
        }
    }

    #[test]
    fn real_corners_stay_sharp_and_coarse_curves_do_not_become_corners() {
        let ear = [
            [408.0, 412.0],
            [404.0, 370.0],
            [412.0, 318.0],
            [444.0, 350.0],
            [470.0, 386.0],
        ];
        for mode in [Mode::Exact, Mode::Drawn] {
            let line = resample(&fit(&ear, false, mode), 4.0, 10_000);
            assert_eq!(line.corners.len(), 1);
            assert_eq!(line.p[line.corners[0]], [412.0, 318.0]);
        }
        let zigzag = [
            [0.0, 0.0],
            [20.0, 40.0],
            [40.0, 0.0],
            [60.0, 40.0],
            [80.0, 0.0],
        ];
        assert_eq!(fit(&zigzag, false, Mode::Drawn).corners.len(), 3);
        for n in [5, 6, 7, 8, 12] {
            let line = fit(&circle(n, 12.0, false), true, Mode::Drawn);
            assert!(line.corners.is_empty() && !line.seam_corner, "{n}");
        }
        for n in [3, 4] {
            let line = fit(&circle(n, 60.0, false), true, Mode::Drawn);
            assert!(line.seam_corner);
            assert_eq!(line.corners.len(), n - 1);
        }
    }

    #[test]
    fn recorded_input_loses_jitter_but_not_shape() {
        // A circle and a square corner recorded on whole pixels.
        let points = circle(400, 60.0, true);
        let line = resample(&fit(&points, false, Mode::Recorded), 3.0, 10_000);
        assert!(line.corners.is_empty(), "{:?}", line.corners);
        assert!(worst_turn(&line) < 9.0, "{}", worst_turn(&line));
        for p in &line.p {
            assert!((dist(*p, [100.0, 100.0]) - 60.0).abs() < 1.2);
        }
        let mut square: Vec<[f32; 2]> = (0..60).map(|i| [i as f32, 0.0]).collect();
        square.extend((1..60).map(|i| [59.0, i as f32]));
        let line = fit(&square, false, Mode::Recorded);
        assert_eq!(line.corners.len(), 1);
        assert!(dist(line.p[line.corners[0]], [59.0, 0.0]) < 0.01);
        // A small handwriting loop keeps its size.
        let loops = circle(60, 5.0, false);
        let line = fit(&loops, false, Mode::Recorded);
        assert!(line.corners.is_empty());
        for p in &line.p {
            assert!((dist(*p, [100.0, 100.0]) - 5.0).abs() < 0.5);
        }
    }

    #[test]
    fn hostile_points_are_survivable() {
        let cases: Vec<Vec<[f32; 2]>> = vec![
            vec![],
            vec![[1.0, 1.0]],
            vec![[1.0, 1.0]; 9],
            vec![[f32::NAN, 0.0], [f32::INFINITY, 1.0]],
            vec![
                [f32::NAN, 0.0],
                [3.0, 1.0],
                [f32::INFINITY, 1.0],
                [4.0, 4.0],
            ],
            vec![[-1e30, 1e30], [1e30, -1e30], [0.0, 0.0]],
            vec![[0.0, 0.0], [1e-20, 0.0], [0.0, 1e-20]],
            vec![[0.0, 0.0], [10.0, 0.0], [0.0, 0.0], [10.0, 0.0]],
            (0..60_000)
                .map(|i| {
                    [
                        (i as f32 * 12.9898).sin() * 1e6,
                        (i as f32 * 78.233).sin() * 1e6,
                    ]
                })
                .collect(),
        ];
        for points in &cases {
            for closed in [false, true] {
                for mode in [Mode::Exact, Mode::Drawn, Mode::Recorded] {
                    let line = resample(&fit(points, closed, mode), 3.0, 4_000);
                    assert!(line.p.iter().flatten().all(|n| n.is_finite()));
                    assert_eq!(line.p.len(), line.u.len());
                    assert!(line.p.len() < 110_000);
                    assert!(line.u.windows(2).all(|w| w[0] <= w[1]));
                }
            }
        }
    }

    #[test]
    fn many_corners_never_overrun_the_sample_budget() {
        let points: Vec<[f32; 2]> = (0..400)
            .map(|i| [i as f32 * 8.0, if i % 2 == 0 { 0.0 } else { 40.0 }])
            .collect();
        let fitted = fit(&points, false, Mode::Drawn);
        for budget in [16, 32, 127, 512] {
            let sampled = resample(&fitted, 4.0, budget);
            assert!(sampled.p.len() <= budget, "{} > {budget}", sampled.p.len());
            assert_eq!(sampled.p.first(), fitted.p.first());
            assert_eq!(sampled.p.last(), fitted.p.last());
        }
    }

    #[test]
    fn path_joins_are_corners_and_smooth_joins_are_not() {
        let d = "M0 0 C0 20 20 20 20 0 C20 -20 40 -20 40 0 L60 0 L60 40";
        let curves = super::super::path::subpaths(d).unwrap();
        let line = resample(&from_curves(&curves[0], false), 3.0, 10_000);
        let found: Vec<P> = line.corners.iter().map(|&c| line.p[c]).collect();
        assert_eq!(found, [[40.0, 0.0], [60.0, 0.0]]);
        assert!(worst_turn(&line) < 9.0);
    }
}
