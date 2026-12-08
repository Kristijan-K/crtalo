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
    width: [0.5, 1.05],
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
        let thick = (size / 4.5).clamp(0.25, 2.5).powf(0.8);
        let share = 0.32;
        (taper * thick * answer.taper).min(total * share).max(1e-6)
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
                let near = smooth(s[i] / into).min(smooth((total - s[i]) / out));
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

    /// One polygon per run of ink between pen-up moves, each with round caps. Painting them
    /// separately means no bridge can draw a line across the gap between two strokes.
    pub fn outlines(&self) -> Vec<Vec<[f32; 2]>> {
        self.samples
            .split(|s| s.width <= 0.0)
            .filter(|run| !run.is_empty())
            .map(outline)
            .filter(|polygon| polygon.len() >= 3)
            .collect()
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
    if line.len() == 1 || line.iter().all(|q| fit::dist(q.0, first) < 1e-6) {
        let r = line.iter().map(|q| q.1).fold(r0, f64::max);
        let mut out = Vec::new();
        arc(&mut out, first, r, 0.0, std::f64::consts::TAU);
        return out;
    }
    let mut out = Vec::with_capacity(line.len() * 2 + 32);
    side(&line, &mut out);
    line.reverse();
    side(&line, &mut out);
    out
}

/// The right-hand side of the line, ending with a half-turn cap.
fn side(line: &[([f64; 2], f64)], out: &mut Vec<[f32; 2]>) {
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
            arc(out, c, r, a - half, a + half);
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
            arc(out, c, r, a - half, a + change - half);
        } else {
            // Inside: pivot on the line itself so no piece turns over.
            put(out, c, r, a - half);
            out.push([c[0] as f32, c[1] as f32]);
            put(out, c, r, b - half);
        }
    }
}

fn arc(out: &mut Vec<[f32; 2]>, c: [f64; 2], r: f64, from: f64, to: f64) {
    let step = (2.0 * (1.0 - 0.04 / r.max(0.08)).clamp(-1.0, 1.0).acos()).clamp(0.12, 0.8);
    let n = ((to - from).abs() / step).ceil().clamp(1.0, 64.0) as usize;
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
            })
            .outline_polygon()
        };
        assert_eq!(outline(Brush::Brush), outline(Brush::Ink));
    }
}
