//! How each tool marks the paper.
use super::{
    InkStroke, Sample,
    fit::{self, Fitted},
    hand::{Noise, Rng, smooth},
    motion::Moves,
    profile::Sane,
};
use crate::scene::Brush;

/// The shape of the tip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Nib {
    Round,
    /// Flat ended, `angle` degrees clockwise from horizontal, `thickness` as a share of width.
    Chisel {
        angle: f32,
        thickness: f32,
    },
}

/// What a renderer needs to know about a brush.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BrushLook {
    /// Applied once to a whole stroke on light paper, on top of the element's own opacity. At 1.0
    /// the stroke covers whatever is under it.
    pub opacity: f32,
    /// The same on dark paper. Only the highlighter differs from `opacity`: a colour that is
    /// see-through on white needs to be a little stronger to show on a dark page.
    pub dark_opacity: f32,
    /// How much paper texture shows through, 0 to 1.
    pub grain: f32,
    pub nib: Nib,
    /// Narrowest and widest line as a share of the nominal size.
    pub width: [f32; 2],
}

impl BrushLook {
    /// The opacity a stroke is painted with on the paper of the given look.
    pub const fn opacity_on(&self, dark: bool) -> f32 {
        if dark {
            self.dark_opacity
        } else {
            self.opacity
        }
    }
}

/// The Ink tool. Opaque and grainless, so a line drawn later covers the one under it.
pub const INK: BrushLook = BrushLook {
    opacity: 1.0,
    dark_opacity: 1.0,
    grain: 0.0,
    nib: Nib::Round,
    width: [0.26, 1.14],
};
pub const PENCIL: BrushLook = BrushLook {
    opacity: 0.42,
    dark_opacity: 0.42,
    grain: 0.55,
    nib: Nib::Round,
    width: [0.42, 1.15],
};
/// The Marker tool: a flat, even felt-tip line. Opaque like the ink, drawn in order.
pub const MARKER: BrushLook = BrushLook {
    opacity: 1.0,
    dark_opacity: 1.0,
    grain: 0.0,
    nib: Nib::Round,
    width: [0.88, 1.05],
};
/// The Highlighter tool: a see-through chisel that is always painted behind the ink.
pub const HIGHLIGHTER: BrushLook = BrushLook {
    opacity: 0.40,
    dark_opacity: 0.60,
    grain: 0.0,
    nib: Nib::Chisel {
        angle: 100.0,
        thickness: 0.5,
    },
    width: [0.5, 1.0],
};
/// The translucent colour of a marker fill's passes. It is not a stroke: the marker stroke is
/// opaque now, but a fill keeps the see-through felt that builds up where passes overlap and
/// leaves paper showing between them. The width is the marker's, which the passes are cut with.
pub const MARKER_FILL: BrushLook = BrushLook {
    opacity: 0.6,
    dark_opacity: 0.6,
    grain: 0.14,
    nib: Nib::Round,
    width: [0.88, 1.05],
};

/// The look of a brush. Retired brushes keep their look: `Brush::Brush` is the Ink.
pub const fn look(brush: Brush) -> BrushLook {
    match brush {
        Brush::Ink | Brush::Brush => INK,
        Brush::Pencil => PENCIL,
        Brush::Marker => MARKER,
        Brush::Highlighter => HIGHLIGHTER,
    }
}

/// How a brush answers the hand.
struct Response {
    /// How much slowing down fattens the line.
    speed: f64,
    /// Width at a tapered end, as a share of full pressure.
    tip: f64,
    /// Taper length compared with the hand's.
    taper: f64,
    /// Unevenness along the stroke.
    vary: f64,
    gamma: f64,
}

const fn response(brush: Brush) -> Response {
    match brush {
        Brush::Ink | Brush::Brush => Response {
            speed: 0.17,
            tip: 0.2,
            taper: 1.0,
            vary: 0.05,
            gamma: 1.0,
        },
        Brush::Pencil => Response {
            speed: 0.12,
            tip: 0.45,
            taper: 0.6,
            vary: 0.07,
            gamma: 1.0,
        },
        Brush::Marker => Response {
            speed: 0.1,
            tip: 1.0,
            taper: 0.0,
            vary: 0.05,
            gamma: 1.0,
        },
        Brush::Highlighter => Response {
            speed: 0.0,
            tip: 1.0,
            taper: 0.0,
            vary: 0.0,
            gamma: 1.0,
        },
    }
}

/// A recorded tap has no direction or speed, but its pressure still matters.
pub(super) fn recorded_dot_width(brush: Brush, size: f64, pressure: f32) -> f64 {
    let p = f64::from(pressure).clamp(0.0, 1.0);
    let [least, most] = look(brush).width.map(f64::from);
    size * (0.2 + 1.05 * p.powf(0.8))
        .powf(response(brush).gamma)
        .clamp(least, most)
}

/// Stroke-level opacity multiplier for Pencil from recorded stylus pressure.
///
/// Returns `1.0` when no pressure was recorded (legacy/mouse strokes stay unchanged).
/// Otherwise maps median pressure `0.0..=1.0` to `0.62..=1.55`, keeping effective
/// Pencil opacity (`0.42 * factor`) in `[0.26, 0.65]` without per-vertex alpha variation.
pub fn pencil_opacity_factor(pressure: &[f32]) -> f32 {
    if pressure.is_empty() {
        return 1.0;
    }
    let mut vals: Vec<f32> = pressure
        .iter()
        .copied()
        .filter(|p| p.is_finite())
        .map(|p| p.clamp(0.0, 1.0))
        .collect();
    if vals.is_empty() {
        return 1.0;
    }
    vals.sort_by(f32::total_cmp);
    let mid = vals.len() / 2;
    let p_med = if vals.len().is_multiple_of(2) {
        (vals[mid - 1] + vals[mid]) * 0.5
    } else {
        vals[mid]
    };
    (0.62 + 0.93 * p_med).clamp(0.62, 1.55)
}

/// How much a leaning pen widens a stroke, at a lean from 0 to 1. Only the round nibs of the pencil and
/// the brush spread as they tilt; every other nib keeps its width.
fn lean_widen(brush: Brush, lean: f64) -> f64 {
    match brush {
        Brush::Pencil => 1.0 + 0.35 * lean,
        _ => 1.0,
    }
}

/// Line width at each sample.
#[allow(clippy::too_many_arguments)] // One call site; a struct would only rename these.
pub fn widths(
    line: &Fitted,
    moves: &Moves,
    pressure: Option<&[f64]>,
    tilt: Option<&[f64]>,
    hand: &Sane,
    brush: Brush,
    size: f64,
    natural: bool,
    rng: &mut Rng,
) -> Vec<f64> {
    let look = look(brush);
    let [least, most] = look.width.map(f64::from);
    let answer = response(brush);
    let s = fit::lengths(&line.p);
    let total = s.last().copied().unwrap_or(0.0);
    let n = line.p.len();
    let clean = hand.is_clean() && !natural;
    let vary = Noise::new(rng, total, (total * 0.3).clamp(14.0, 70.0));
    let typical = median(&moves.v).max(1e-6);
    // Tapers scale with the nib and leave the middle of a short stroke at full weight.
    let reach = |taper: f64| {
        if taper <= 0.0 {
            return 0.0;
        }
        let thick = (size / 4.5).clamp(0.25, 2.5).powf(0.8);
        let share = 0.32;
        (taper * thick * answer.taper).min(total * share)
    };
    let (mut into, mut out) = (reach(hand.taper_in), reach(hand.taper_out));
    // A tap or a tiny mark (a dot, a comma, the short strokes of punctuation) is too short for its
    // ends to taper away to almost nothing: the whole thing would all but vanish. The shorter a
    // stroke is next to its own nominal width, the closer its ends stay to full strength.
    let short = (total / (size * 2.2).max(1e-6)).clamp(0.0, 1.0);
    let mut tip = answer.tip + (1.0 - answer.tip) * (1.0 - short);
    if natural {
        // A person's own pressure already tapers; with a mouse only the very tips do.
        let k = if pressure.is_some() { 0.25 } else { 0.55 };
        into *= k;
        out *= k;
        tip = tip.max(0.35);
    }
    let closed = line.closed;
    if let Nib::Chisel { angle, thickness } = look.nib {
        let across: Vec<f64> = (0..n)
            .map(|i| size * chisel(&line.p, i, angle, thickness))
            .collect();
        // A flat nib swings round a corner rather than jumping.
        return averaged(&across, &s, size * 0.45);
    }
    (0..n)
        .map(|i| {
            // Without a recorded tilt the nib keeps its width exactly.
            let widen = tilt.map_or(1.0, |t| lean_widen(brush, t[i]));
            if clean {
                return size * widen;
            }
            let ramp = |d: f64, reach: f64| {
                if reach <= 0.0 {
                    return 1.0;
                }
                let x = (d / reach).clamp(0.0, 1.0);
                tip + (1.0 - tip) * (x * (2.0 - x)).powf(0.75)
            };
            // Where a closed line meets itself the tips overlap, so they taper less.
            let soften = |x: f64| if closed { 0.35 + 0.65 * x } else { x };
            let ends = soften(ramp(s[i], into)) * soften(ramp(total - s[i], out));
            let force = match pressure {
                Some(p) => 0.2 + 1.05 * p[i].powf(0.8),
                None => {
                    let slow = -(moves.v[i].max(1e-6) / typical).ln();
                    1.0 + answer.speed * hand.pressure * slow.clamp(-0.9, 1.1)
                }
            };
            let uneven = if natural {
                1.0
            } else {
                1.0 + answer.vary * hand.pressure * vary.at(s[i])
            };
            // The taper is not affected by the pen also being slow there.
            let force = if pressure.is_none() && answer.taper > 0.0 {
                let near_in = if into > 0.0 { smooth(s[i] / into) } else { 1.0 };
                let near_out = if out > 0.0 {
                    smooth((total - s[i]) / out)
                } else {
                    1.0
                };
                let near = near_in.min(near_out);
                1.0 + (force - 1.0) * near
            } else {
                force
            };
            let full = (force * uneven * ends).max(0.0).powf(answer.gamma);
            size * full.clamp(least, most) * widen
        })
        .collect()
}

/// Running mean over `reach` each way along the line.
fn averaged(values: &[f64], s: &[f64], reach: f64) -> Vec<f64> {
    let (mut a, mut b, mut sum) = (0, 0, 0.0);
    (0..values.len())
        .map(|i| {
            while b < values.len() && s[b] <= s[i] + reach {
                sum += values[b];
                b += 1;
            }
            while a < i && s[a] < s[i] - reach {
                sum -= values[a];
                a += 1;
            }
            sum / (b - a).max(1) as f64
        })
        .collect()
}

/// Width of a flat nib for the direction of travel at sample `i`.
fn chisel(p: &[fit::P], i: usize, angle: f32, thickness: f32) -> f64 {
    let (a, b) = (i.saturating_sub(3), (i + 3).min(p.len() - 1));
    let d = fit::unit(fit::sub(p[b], p[a]));
    let nib = f64::from(angle).to_radians();
    let across = (d[0] * nib.sin() - d[1] * nib.cos()).abs();
    let along = (d[0] * nib.cos() + d[1] * nib.sin()).abs();
    (across * across + (f64::from(thickness) * along).powi(2)).sqrt()
}

fn median(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut v = values.to_vec();
    let middle = v.len() / 2;
    *v.select_nth_unstable_by(middle, f64::total_cmp).1
}

/// A stretch of the line drawn at one width. Draw with round caps and joins.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Segment {
    pub points: Vec<[f32; 2]>,
    pub width: f32,
}

impl InkStroke {
    /// Constant-width polylines no more than `tolerance` away from the true edge of the line.
    /// Neighbours share a point and differ by at most twice `tolerance` in width, so steps do not
    /// show. A tenth of a screen pixel is a good tolerance; `0.0` picks one from the width.
    pub fn segments(&self, tolerance: f32) -> Vec<Segment> {
        let widest = self.samples.iter().map(|s| s.width).fold(0.0, f32::max);
        let tolerance = if tolerance > 0.0 && tolerance.is_finite() {
            tolerance
        } else {
            (widest * 0.04).max(0.12)
        };
        let mut out = Vec::new();
        let mut start = 0;
        while start < self.samples.len() {
            if self.samples[start].width <= 0.0 {
                start += 1;
                continue;
            }
            let end = self.samples[start..]
                .iter()
                .position(|s| s.width <= 0.0)
                .map_or(self.samples.len(), |n| start + n);
            runs(&self.samples[start..end], tolerance, &mut out);
            start = end;
        }
        out
    }

    /// The painted area as one polygon for the nonzero rule, with round caps. Pen-up moves are
    /// zero-width bridges that paint nothing here, but the polygon walks through them: prefer
    /// [`InkStroke::outlines`], which keeps each run of ink apart.
    pub fn outline_polygon(&self) -> Vec<[f32; 2]> {
        outline(&self.samples)
    }

    /// Like [`InkStroke::outline_polygon`], with an optional minimum simplification tolerance
    /// `min_tol` in world units (`0.0` keeps full detail).
    pub fn outline_polygon_lod(&self, min_tol: f32) -> Vec<[f32; 2]> {
        outline_with_tolerance(&self.samples, min_tol)
    }

    /// One polygon per run of ink between pen-up moves, each with round caps. Painting them
    /// separately means no bridge can draw a line across the gap between two strokes.
    pub fn outlines(&self) -> Vec<Vec<[f32; 2]>> {
        self.outlines_lod(0.0, None)
    }

    /// Like [`InkStroke::outlines`], with an optional minimum simplification tolerance `min_tol`
    /// (in world units, `0.0` for full detail) and optional arc-length chunking
    /// `chunk = Some((threshold, chunk_len))`. Runs longer than `threshold` are split into
    /// overlapping `chunk_len` pieces (sharing 1 segment / 2 samples at each join) so spatial
    /// tiles can cull off-tile portions of long opaque strokes without visual seams.
    pub fn outlines_lod(&self, min_tol: f32, chunk: Option<(f32, f32)>) -> Vec<Vec<[f32; 2]>> {
        let mut out = Vec::new();
        for run in self
            .samples
            .split(|s| s.width <= 0.0)
            .filter(|r| !r.is_empty())
        {
            match chunk {
                Some((threshold, chunk_len)) if threshold > 0.0 && chunk_len > 0.0 => {
                    chunked_run_outlines(run, min_tol, threshold, chunk_len, &mut out);
                }
                _ => {
                    let polygon = outline_with_tolerance(run, min_tol);
                    if polygon.len() >= 3 {
                        out.push(polygon);
                    }
                }
            }
        }
        out
    }
}

/// Splits a single pen-down sample run longer than `threshold` into overlapping `chunk_len`
/// outlines so tiles can AABB-cull pieces wholly outside a tile.
fn chunked_run_outlines(
    run: &[Sample],
    min_tol: f32,
    threshold: f32,
    chunk_len: f32,
    out: &mut Vec<Vec<[f32; 2]>>,
) {
    let total: f32 = run
        .windows(2)
        .map(|w| (w[1].x - w[0].x).hypot(w[1].y - w[0].y))
        .sum();
    if !total.is_finite() || total <= threshold || run.len() < 4 {
        let polygon = outline_with_tolerance(run, min_tol);
        if polygon.len() >= 3 {
            out.push(polygon);
        }
        return;
    }
    let min_tail = (chunk_len * 0.3).max(40.0);
    let mut start = 0usize;
    let mut remaining = total;
    while start < run.len() {
        let mut acc = 0.0_f32;
        let mut end = start;
        while end + 1 < run.len() {
            let seg = (run[end + 1].x - run[end].x).hypot(run[end + 1].y - run[end].y);
            acc += seg;
            end += 1;
            if acc >= chunk_len && end + 1 < run.len() && (remaining - acc) > min_tail {
                break;
            }
        }
        let polygon = outline_with_tolerance(&run[start..=end], min_tol);
        if polygon.len() >= 3 {
            out.push(polygon);
        }
        if end + 1 >= run.len() {
            break;
        }
        // Share 1 segment (2 samples) between adjacent opaque chunks so round caps and tangents
        // overlap seamlessly with zero gap; guard against single-segment spans > chunk_len.
        let next_start = if end >= start + 2 { end - 1 } else { end };
        let overlap_seg = if next_start < end {
            (run[end].x - run[next_start].x).hypot(run[end].y - run[next_start].y)
        } else {
            0.0
        };
        remaining = (remaining - acc + overlap_seg).max(0.0);
        start = next_start;
    }
}

fn runs(samples: &[Sample], tolerance: f32, out: &mut Vec<Segment>) {
    let mut i = 0;
    while i < samples.len() {
        let (mut low, mut high) = (samples[i].width, samples[i].width);
        let mut j = i + 1;
        while j < samples.len() {
            let w = samples[j].width;
            let (l, h) = (low.min(w), high.max(w));
            if h - l > 2.0 * tolerance && j > i + 1 {
                break;
            }
            (low, high) = (l, h);
            j += 1;
        }
        let run = &samples[i..j];
        // The width error and centre-line error are independent. Using only 60%
        // of the width budget here needlessly multiplies the number of pieces.
        let mut points = thinned(run, (f64::from(tolerance) * 0.95).min(0.18));
        if points.len() == 1 {
            points.push(points[0]);
        }
        out.push(Segment {
            points,
            width: (low + high) * 0.5,
        });
        if j >= samples.len() {
            break;
        }
        // Runs share their end point so the line is unbroken.
        i = j - 1;
    }
}

/// Fewest points within `tolerance` of the polyline, walking greedily. Linear for real strokes.
fn thinned(run: &[Sample], tolerance: f64) -> Vec<[f32; 2]> {
    let p: Vec<[f64; 2]> = run
        .iter()
        .map(|s| [f64::from(s.x), f64::from(s.y)])
        .collect();
    let mut out = Vec::new();
    let Some(&first) = run.first() else {
        return out;
    };
    out.push([first.x, first.y]);
    let mut from = 0;
    while from + 1 < p.len() {
        let mut to = from + 1;
        while to + 1 < p.len() && to - from < 48 {
            let next = to + 1;
            let fits = (from + 1..next)
                .all(|k| super::profile::segment_distance(p[k], p[from], p[next]) <= tolerance);
            if !fits {
                break;
            }
            to = next;
        }
        out.push([run[to].x, run[to].y]);
        from = to;
    }
    out
}

/// Walks one side of the line, round the end, and back up the other.
///
/// Every piece it is built from (a trapezoid per sample pair, a fan per join, two caps) has the
/// same winding, so the nonzero union has no holes even where the line is tighter than its width.
fn outline(samples: &[Sample]) -> Vec<[f32; 2]> {
    outline_with_tolerance(samples, 0.0)
}

fn outline_with_tolerance(samples: &[Sample], min_tol: f32) -> Vec<[f32; 2]> {
    let p: Vec<([f64; 2], f64)> = samples
        .iter()
        .map(|s| {
            (
                [f64::from(s.x), f64::from(s.y)],
                f64::from(s.width.max(0.0)) * 0.5,
            )
        })
        .collect();
    // Drop points too close together to have a direction, unless the width jumps.
    let mut line: Vec<([f64; 2], f64)> = Vec::with_capacity(p.len());
    for q in p {
        match line.last() {
            Some(l) if fit::dist(l.0, q.0) < 1e-6 && (l.1 > 0.0) == (q.1 > 0.0) => {
                if let Some(l) = line.last_mut() {
                    l.1 = l.1.max(q.1);
                }
            }
            _ => line.push(q),
        }
    }
    let Some(&(first, r0)) = line.first() else {
        return Vec::new();
    };
    let min_tol = if min_tol.is_finite() && min_tol > 0.0 {
        min_tol
    } else {
        0.0
    };
    let arc_err = f64::from(min_tol).max(0.10);
    if line.len() == 1 || line.iter().all(|q| fit::dist(q.0, first) < 1e-6) {
        let r = line.iter().map(|q| q.1).fold(r0, f64::max);
        let mut out = Vec::new();
        arc(&mut out, first, r, 0.0, std::f64::consts::TAU, arc_err);
        return out;
    }
    let max_r = line.iter().map(|q| q.1).fold(0.0_f64, f64::max);
    let tol = ((max_r * 0.06).clamp(0.02, 0.16) as f32).max(min_tol);
    let mut right = Vec::with_capacity(line.len() + 16);
    side(&line, arc_err, &mut right);
    line.reverse();
    let mut left = Vec::with_capacity(line.len() + 16);
    side(&line, arc_err, &mut left);
    let mut out = simplify_open(&right, tol);
    out.extend(simplify_open(&left, tol));
    out
}

/// Iterative Douglas-Peucker simplification of an open polyline, preserving both endpoints.
pub fn simplify_open(pts: &[[f32; 2]], tol: f32) -> Vec<[f32; 2]> {
    let n = pts.len();
    if n <= 2 || !tol.is_finite() || tol <= 0.0 {
        return pts.to_vec();
    }
    let tol_sq = f64::from(tol) * f64::from(tol);
    let mut keep = vec![false; n];
    keep[0] = true;
    keep[n - 1] = true;
    let mut stack = Vec::with_capacity(64);
    stack.push((0usize, n - 1));
    while let Some((a, b)) = stack.pop() {
        if b <= a + 1 {
            continue;
        }
        let pa = [f64::from(pts[a][0]), f64::from(pts[a][1])];
        let pb = [f64::from(pts[b][0]), f64::from(pts[b][1])];
        let dx = pb[0] - pa[0];
        let dy = pb[1] - pa[1];
        let len_sq = dx * dx + dy * dy;
        let mut best_i = a;
        let mut best_d = -1.0_f64;
        for (i, p) in pts.iter().enumerate().take(b).skip(a + 1) {
            let px = f64::from(p[0]) - pa[0];
            let py = f64::from(p[1]) - pa[1];
            let d = if len_sq <= 1e-18 {
                px * px + py * py
            } else {
                let t = ((px * dx + py * dy) / len_sq).clamp(0.0, 1.0);
                let ex = px - t * dx;
                let ey = py - t * dy;
                ex * ex + ey * ey
            };
            if d > best_d {
                best_d = d;
                best_i = i;
            }
        }
        if best_d > tol_sq && best_i > a && best_i < b {
            keep[best_i] = true;
            stack.push((a, best_i));
            stack.push((best_i, b));
        }
    }
    let mut out = Vec::with_capacity(n / 4 + 4);
    for (i, &p) in pts.iter().enumerate() {
        if keep[i] {
            out.push(p);
        }
    }
    out
}

/// Simplifies a closed polygon ring within `tol`, keeping at least three vertices when possible.
pub fn simplify_ring(pts: &[[f32; 2]], tol: f32) -> Vec<[f32; 2]> {
    let n = pts.len();
    if n <= 4 || !tol.is_finite() || tol <= 0.0 {
        return pts.to_vec();
    }
    // Split the ring at the vertex farthest from vertex 0 so both halves simplify cleanly.
    let p0 = pts[0];
    let mut split = n / 2;
    let mut best = -1.0_f64;
    for (i, &p) in pts.iter().enumerate().skip(1) {
        let dx = f64::from(p[0] - p0[0]);
        let dy = f64::from(p[1] - p0[1]);
        let d = dx * dx + dy * dy;
        if d > best {
            best = d;
            split = i;
        }
    }
    if split == 0 || split >= n {
        return pts.to_vec();
    }
    let mut first_half = simplify_open(&pts[..=split], tol);
    let mut second_in = Vec::with_capacity(n - split + 1);
    second_in.extend_from_slice(&pts[split..]);
    second_in.push(p0);
    let second_half = simplify_open(&second_in, tol);
    if second_half.len() > 2 {
        first_half.extend_from_slice(&second_half[1..second_half.len() - 1]);
    }
    if first_half.len() >= 3 {
        first_half
    } else {
        pts.to_vec()
    }
}

/// The right-hand side of the line, ending with a half-turn cap.
fn side(line: &[([f64; 2], f64)], arc_err: f64, out: &mut Vec<[f32; 2]>) {
    let n = line.len();
    let heading: Vec<f64> = {
        let mut last = 0.0;
        let mut h: Vec<f64> = line
            .windows(2)
            .map(|w| {
                let d = fit::sub(w[1].0, w[0].0);
                if fit::len(d) > 1e-9 {
                    last = d[1].atan2(d[0]);
                }
                last
            })
            .collect();
        // Zero-length first pieces take the first real direction.
        if let Some(k) = line
            .windows(2)
            .position(|w| fit::dist(w[0].0, w[1].0) > 1e-9)
        {
            let d = h[k];
            h[..k].iter_mut().for_each(|x| *x = d);
        }
        h
    };
    let half = std::f64::consts::FRAC_PI_2;
    let put = |out: &mut Vec<[f32; 2]>, c: [f64; 2], r: f64, a: f64| {
        out.push([(c[0] + r * a.cos()) as f32, (c[1] + r * a.sin()) as f32]);
    };
    for i in 0..n {
        let (c, r) = line[i];
        if r <= 0.0 {
            out.push([c[0] as f32, c[1] as f32]);
            continue;
        }
        if i == 0 {
            put(out, c, r, heading[0] - half);
            continue;
        }
        if i == n - 1 || line[i + 1].1 <= 0.0 {
            // A round cap. At a pen-up the rest of the circle is drawn on the way back.
            let a = heading[i - 1];
            arc(out, c, r, a - half, a + half, arc_err);
            if i != n - 1 {
                out.push([c[0] as f32, c[1] as f32]);
            }
            continue;
        }
        if line[i - 1].1 <= 0.0 {
            out.push([c[0] as f32, c[1] as f32]);
            put(out, c, r, heading[i] - half);
            continue;
        }
        let (a, b) = (heading[i - 1], heading[i]);
        let mut change = (b - a) % std::f64::consts::TAU;
        if change > std::f64::consts::PI {
            change -= std::f64::consts::TAU;
        } else if change < -std::f64::consts::PI {
            change += std::f64::consts::TAU;
        }
        let short = fit::dist(c, line[i - 1].0).min(fit::dist(c, line[i + 1].0));
        if change.abs() < 0.35 && change.abs() * r < short * 0.7 {
            put(out, c, r, a + change * 0.5 - half);
        } else if change > 0.0 {
            // Outside of the bend on this side: sweep round it.
            arc(out, c, r, a - half, a + change - half, arc_err);
        } else {
            // Inside: pivot on the line itself so no piece turns over.
            put(out, c, r, a - half);
            out.push([c[0] as f32, c[1] as f32]);
            put(out, c, r, b - half);
        }
    }
}

fn arc(out: &mut Vec<[f32; 2]>, c: [f64; 2], r: f64, from: f64, to: f64, arc_err: f64) {
    let max_step = if arc_err > 0.11 { 1.05 } else { 0.85 };
    let step = (2.0 * (1.0 - arc_err / r.max(0.20)).clamp(-1.0, 1.0).acos()).clamp(0.20, max_step);
    let n = ((to - from).abs() / step).ceil().clamp(1.0, 32.0) as usize;
    for i in 0..=n {
        let a = from + (to - from) * i as f64 / n as f64;
        out.push([(c[0] + r * a.cos()) as f32, (c[1] + r * a.sin()) as f32]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ink_and_marker_are_opaque_and_grainless_on_either_paper() {
        for brush in [Brush::Ink, Brush::Marker] {
            let look = look(brush);
            assert_eq!(look.opacity, 1.0, "{brush:?}");
            assert_eq!(look.dark_opacity, 1.0, "{brush:?}");
            assert_eq!(look.grain, 0.0, "{brush:?}");
        }
    }

    #[test]
    fn only_the_pencil_and_the_highlighter_let_what_is_under_them_show() {
        assert!(look(Brush::Pencil).opacity < 1.0);
        assert!(look(Brush::Highlighter).opacity < 1.0);
        assert_eq!(look(Brush::Pencil).opacity_on(true), 0.42);
        assert_eq!(look(Brush::Pencil).opacity_on(false), 0.42);
    }

    #[test]
    fn the_highlighter_is_a_little_stronger_on_dark_paper() {
        let highlighter = look(Brush::Highlighter);
        assert_eq!(highlighter.opacity_on(false), 0.40);
        assert_eq!(highlighter.opacity_on(true), 0.60);
    }

    #[test]
    fn the_retired_brush_is_drawn_exactly_as_ink() {
        assert_eq!(look(Brush::Brush), look(Brush::Ink));
        for lean in [0.0, 0.5, 1.0] {
            assert_eq!(lean_widen(Brush::Brush, lean), lean_widen(Brush::Ink, lean));
        }
        let (a, b) = (response(Brush::Brush), response(Brush::Ink));
        assert_eq!(
            (a.speed, a.tip, a.taper, a.vary, a.gamma),
            (b.speed, b.tip, b.taper, b.vary, b.gamma)
        );
    }

    #[test]
    fn the_marker_fill_keeps_the_translucent_felt_of_the_old_marker() {
        assert_eq!(MARKER_FILL.opacity, 0.6);
        assert_eq!(MARKER_FILL.grain, 0.14);
        assert_eq!(MARKER_FILL.width, look(Brush::Marker).width);
    }

    #[test]
    fn the_retired_brush_still_loads_but_is_not_offered() {
        assert!(!Brush::OFFERED.contains(&Brush::Brush));
        assert_eq!(
            serde_json::from_str::<Brush>("\"brush\"").unwrap(),
            Brush::Brush
        );
        assert_eq!(
            Brush::OFFERED,
            &[Brush::Ink, Brush::Pencil, Brush::Marker, Brush::Highlighter]
        );
    }

    #[test]
    fn the_retired_brush_paints_the_same_outline_as_ink() {
        use super::super::{StrokeInput, ink as paint_ink, profile};
        let hand = profile(crate::scene::Hand::Sketch);
        let points: Vec<[f32; 2]> = (0..40)
            .map(|i| [i as f32 * 6.0, (i as f32 * 0.4).sin() * 20.0])
            .collect();
        let outline = |brush| {
            paint_ink(&StrokeInput {
                points: &points,
                d: None,
                closed: false,
                brush,
                hand: &hand,
                size: 5.0,
                pressure: &[],
                tilt: &[],
                time_ms: &[],
                seed: "retired",
                natural: false,
                smooth: true,
            })
            .outline_polygon()
        };
        assert_eq!(outline(Brush::Brush), outline(Brush::Ink));
    }

    #[test]
    fn pencil_opacity_factor_scales_with_pressure_and_keeps_legacy_unchanged() {
        assert_eq!(pencil_opacity_factor(&[]), 1.0);
        assert_eq!(pencil_opacity_factor(&[f32::NAN]), 1.0);
        let light = pencil_opacity_factor(&[0.0, 0.1, 0.15]);
        let medium = pencil_opacity_factor(&[0.45, 0.5]);
        let heavy = pencil_opacity_factor(&[0.9, 1.0]);
        assert!((0.62..1.0).contains(&light), "light={light}");
        assert!((medium - 1.0).abs() < 0.15, "medium={medium}");
        assert!(heavy > 1.0 && heavy <= 1.55, "heavy={heavy}");
    }

    #[test]
    fn raw_mode_and_clean_hand_preserve_corners_without_endpoint_pinch() {
        use super::super::{StrokeInput, ink as paint_ink, profile};
        let points = [[0.0, 0.0], [40.0, 0.0], [40.0, 40.0]];
        let raw = paint_ink(&StrokeInput {
            points: &points,
            d: None,
            closed: false,
            brush: Brush::Ink,
            hand: &profile(crate::scene::Hand::Clean),
            size: 4.0,
            pressure: &[],
            tilt: &[],
            time_ms: &[0, 50, 100],
            seed: "raw",
            natural: true,
            smooth: false,
        });
        assert!(
            raw.samples
                .iter()
                .any(|s| (s.x - 40.0).abs() < 1e-3 && s.y.abs() < 1e-3),
            "raw mode keeps the exact 90-degree corner vertex"
        );
        assert!(
            (raw.samples[0].width - raw.samples[raw.samples.len() / 2].width).abs() < 1e-3,
            "Hand::Clean with taper_in=0 does not pinch the start sample"
        );
    }
}
