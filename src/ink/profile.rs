//! The character of a hand, and measuring one from recorded strokes.
use super::fit::{self, P};
use crate::scene::Hand;
use serde::{Deserialize, Serialize};

/// How somebody draws. Lengths are in document pixels.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HandProfile {
    /// Slow drift on a stroke a couple of hundred pixels long.
    pub wobble: f32,
    /// Physiological tremor, visible only in slow lines.
    pub tremor: f32,
    /// Longest overrun at the end of a long stroke.
    pub overshoot: f32,
    /// How far a closed line runs past its start.
    pub closure: f32,
    /// Pixels a second on a gentle 180 px curve.
    pub speed: f32,
    pub taper_in: f32,
    pub taper_out: f32,
    /// How much speed changes the width. 1 is an ordinary pen, 0 a technical one.
    pub pressure: f32,
    /// Lean of upright strokes in degrees, positive to the right.
    pub slant: f32,
}

impl Default for HandProfile {
    fn default() -> Self {
        SKETCH
    }
}

const CLEAN: HandProfile = HandProfile {
    wobble: 0.0,
    tremor: 0.0,
    overshoot: 0.0,
    closure: 0.0,
    speed: 620.0,
    taper_in: 0.0,
    taper_out: 0.0,
    pressure: 0.0,
    slant: 0.0,
};
const CAREFUL: HandProfile = HandProfile {
    wobble: 0.5,
    tremor: 0.1,
    overshoot: 1.5,
    closure: 4.0,
    speed: 430.0,
    taper_in: 10.0,
    taper_out: 15.0,
    pressure: 0.8,
    slant: 2.0,
};
const SKETCH: HandProfile = HandProfile {
    wobble: 1.15,
    tremor: 0.13,
    overshoot: 7.0,
    closure: 10.0,
    speed: 640.0,
    taper_in: 15.0,
    taper_out: 27.0,
    pressure: 1.0,
    slant: 4.0,
};
const LOOSE: HandProfile = HandProfile {
    wobble: 2.2,
    tremor: 0.15,
    overshoot: 15.0,
    closure: 22.0,
    speed: 830.0,
    taper_in: 20.0,
    taper_out: 40.0,
    pressure: 1.25,
    slant: 7.0,
};

/// The built-in hands. `Mine` is the sketch hand until the app has a calibrated one.
pub const fn profile(hand: Hand) -> HandProfile {
    match hand {
        Hand::Clean => CLEAN,
        Hand::Careful => CAREFUL,
        Hand::Sketch | Hand::Mine => SKETCH,
        Hand::Loose => LOOSE,
    }
}

/// A profile with every value finite and in range.
#[derive(Clone, Copy, Debug)]
pub struct Sane {
    pub wobble: f64,
    pub tremor: f64,
    pub overshoot: f64,
    pub closure: f64,
    pub speed: f64,
    pub taper_in: f64,
    pub taper_out: f64,
    pub pressure: f64,
}

impl Sane {
    pub fn is_clean(&self) -> bool {
        self.wobble == 0.0 && self.tremor == 0.0 && self.overshoot == 0.0 && self.pressure == 0.0
    }
}

impl HandProfile {
    /// Draws exact geometry at a constant width.
    pub fn is_clean(&self) -> bool {
        self.sane().is_clean()
    }

    /// The profile as used: saved files and other callers cannot push it out of range.
    pub fn sane(&self) -> Sane {
        let within = |v: f32, low: f64, high: f64, instead: f64| {
            if v.is_finite() {
                f64::from(v).clamp(low, high)
            } else {
                instead
            }
        };
        Sane {
            wobble: within(self.wobble, 0.0, 12.0, 0.0),
            tremor: within(self.tremor, 0.0, 3.0, 0.0),
            overshoot: within(self.overshoot, 0.0, 60.0, 0.0),
            closure: within(self.closure, 0.0, 80.0, 0.0),
            speed: within(self.speed, 40.0, 5_000.0, 640.0),
            taper_in: within(self.taper_in, 0.0, 200.0, 0.0),
            taper_out: within(self.taper_out, 0.0, 200.0, 0.0),
            pressure: within(self.pressure, 0.0, 2.5, 1.0),
        }
    }
}

/// A stroke as recorded from a person.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Recorded {
    pub points: Vec<[f32; 2]>,
    pub pressure: Vec<f32>,
    pub time_ms: Vec<u32>,
}

const MAX_CALIBRATION_STROKES: usize = 64;
const MAX_CALIBRATION_POINTS: usize = 5_000;

/// Measures a hand from a few strokes: lines, curves, a circle, whatever was drawn. Anything that
/// cannot be measured keeps the sketch hand's value.
pub fn calibrate(strokes: &[Recorded]) -> HandProfile {
    let mut hand = SKETCH;
    let measured: Vec<Measured> = strokes
        .iter()
        .take(MAX_CALIBRATION_STROKES)
        .filter_map(measure)
        .collect();
    let set = |target: &mut f32, values: Vec<f64>, low: f64, high: f64| {
        if let Some(v) = middle(values) {
            *target = v.clamp(low, high) as f32;
        }
    };
    let gather =
        |f: fn(&Measured) -> Option<f64>| measured.iter().filter_map(f).collect::<Vec<_>>();
    set(&mut hand.speed, gather(|m| m.speed), 120.0, 2_400.0);
    set(&mut hand.wobble, gather(|m| m.wobble), 0.15, 4.5);
    set(&mut hand.tremor, gather(|m| m.tremor), 0.02, 0.6);
    set(&mut hand.overshoot, gather(|m| m.overshoot), 0.0, 30.0);
    set(&mut hand.closure, gather(|m| m.closure), 0.0, 40.0);
    set(&mut hand.taper_in, gather(|m| m.taper_in), 4.0, 60.0);
    set(&mut hand.taper_out, gather(|m| m.taper_out), 4.0, 80.0);
    set(&mut hand.slant, gather(|m| m.slant), -25.0, 30.0);
    set(&mut hand.pressure, gather(|m| m.pressure), 0.4, 1.8);
    hand
}

#[derive(Default)]
struct Measured {
    speed: Option<f64>,
    wobble: Option<f64>,
    tremor: Option<f64>,
    overshoot: Option<f64>,
    closure: Option<f64>,
    taper_in: Option<f64>,
    taper_out: Option<f64>,
    slant: Option<f64>,
    pressure: Option<f64>,
}

fn measure(stroke: &Recorded) -> Option<Measured> {
    let n = stroke.points.len().min(MAX_CALIBRATION_POINTS);
    let points = &stroke.points[..n];
    let fitted = fit::fit(points, false, fit::Mode::Recorded);
    let raw: Vec<P> = points
        .iter()
        .filter(|q| q[0].is_finite() && q[1].is_finite())
        .map(|q| [f64::from(q[0]), f64::from(q[1])])
        .collect();
    let s = fit::lengths(&fitted.p);
    let total = *s.last()?;
    if fitted.p.len() < 4 || raw.len() < 6 || total < 20.0 {
        return None;
    }
    let mut m = Measured::default();
    let even = resampled(&fitted.p, &s, 2.0);

    // Pace, corrected for long strokes being drawn faster.
    if stroke.time_ms.len() == stroke.points.len() {
        let times = &stroke.time_ms[..n];
        let seconds = f64::from(times[n - 1].saturating_sub(times[0])) / 1_000.0;
        if seconds > 0.02 {
            // The planner's average is below its nominal speed: bends, starts and stops.
            m.speed = Some(total / seconds / (total / 180.0).powf(0.42) * 0.85);
        }
    }

    // Tremor is what smoothing removed, less the rounding of whole-pixel input.
    let off: Vec<f64> = raw
        .iter()
        .step_by(raw.len().div_ceil(400))
        .map(|q| nearest(&fitted.p, *q))
        .collect();
    let rms = (off.iter().map(|d| d * d).sum::<f64>() / off.len() as f64).sqrt();
    let whole = raw.iter().flatten().filter(|v| v.fract() == 0.0).count() * 10 > raw.len() * 18;
    let rounding: f64 = if whole { 0.2 } else { 0.0 };
    m.tremor = Some((rms * rms - rounding * rounding).max(0.0).sqrt());

    // Drift is how far a smooth stroke strays from a much simpler one of the same kind.
    let box_size = extent(&even);
    let (start, end) = (even[0], even[even.len() - 1]);
    let is_loop = total > box_size * 2.2 && fit::dist(start, end) < box_size * 0.3;
    if total > 80.0 && fitted.corners.is_empty() && !is_loop {
        let drift = drift(&even);
        // A broad quadratic absorbs most of the slow drift. Convert its residual
        // to the profile's 200-pixel amplitude; loops cannot be separated from
        // intended curvature reliably, so they do not inform this estimate.
        m.wobble = Some(drift * (200.0 / total).powf(0.5).clamp(0.5, 1.6) * 6.0);
    }

    // A stroke that comes back to where it began shows how the hand closes shapes.
    if is_loop {
        let tail = even.len() * 3 / 4;
        let closest = (tail..even.len())
            .min_by(|&a, &b| fit::dist(even[a], start).total_cmp(&fit::dist(even[b], start)))
            .unwrap_or(even.len() - 1);
        m.closure = Some((even.len() - 1 - closest) as f64 * 2.0);
    } else if total > 60.0 {
        m.overshoot = flick(&even);
    }

    // Pressure, when the device has any.
    if stroke.pressure.len() == stroke.points.len() {
        let p: Vec<f64> = fitted
            .u
            .iter()
            .map(|&u| {
                let v = f64::from(stroke.pressure[(u.max(0.0) as usize).min(n - 1)]);
                if v.is_finite() {
                    v.clamp(0.0, 1.0)
                } else {
                    0.5
                }
            })
            .collect();
        let (low, high) = p
            .iter()
            .fold((1.0f64, 0.0f64), |(l, h), &v| (l.min(v), h.max(v)));
        if high - low > 0.1 {
            let typical = middle(p.clone()).unwrap_or(0.5);
            let full = |v: &f64| *v >= typical * 0.85;
            m.taper_in = p.iter().position(full).map(|i| s[i]);
            m.taper_out = p.iter().rposition(full).map(|i| total - s[i]);
            let mean = p.iter().sum::<f64>() / p.len() as f64;
            let spread =
                (p.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / p.len() as f64).sqrt();
            m.pressure = Some(spread / mean.max(0.05) / 0.2);
        }
    }

    // Lean of the parts that are nearly upright.
    let mut upright = Vec::new();
    for w in even.windows(8).step_by(7) {
        let d = fit::sub(w[7], w[0]);
        let d = if d[1] > 0.0 { fit::scale(d, -1.0) } else { d };
        let lean = d[0].atan2(-d[1]).to_degrees();
        if fit::len(d) > 11.0 && lean.abs() < 32.0 {
            upright.push(lean);
        }
    }
    if upright.len() >= 3 {
        m.slant = middle(upright);
    }
    Some(m)
}

/// A hook or overrun: how much of the end turns away from where the stroke was heading.
fn flick(even: &[P]) -> Option<f64> {
    let n = even.len();
    if n < 20 {
        return None;
    }
    let heading = fit::sub(even[n - 12], even[n - 18]);
    let hooked = (n - 11..n - 1)
        .find(|&i| fit::turn(heading, fit::sub(even[i + 1], even[i])).abs() > 0.6)
        .map_or(0, |i| n - 1 - i);
    // A clean end still overruns a little; a hook adds what it covers.
    Some(2.0 + hooked as f64 * 2.0)
}

/// Root mean square distance from the line to its own broad shape.
fn drift(even: &[P]) -> f64 {
    let n = even.len();
    // A broad fit retains the intended arc but not the hand's slow drift.
    let half = (n / 3).clamp(12, 65);
    let mut total = 0.0;
    let mut count = 0.0;
    for i in (half..n.saturating_sub(half)).step_by(2) {
        let near = &even[i - half..=i + half];
        let broad = cubic_middle(near);
        total += fit::dist(broad, even[i]).powi(2);
        count += 1.0;
    }
    if count > 0.0 {
        (total / count).sqrt()
    } else {
        0.0
    }
}

/// Least squares quadratic through evenly spaced points, at the middle one.
fn cubic_middle(p: &[P]) -> P {
    let half = (p.len() / 2) as f64;
    let (mut m0, mut m2, mut m4) = (0.0, 0.0, 0.0);
    let (mut a, mut b) = ([0.0; 2], [0.0; 2]);
    for (i, q) in p.iter().enumerate() {
        let x2 = ((i as f64 - half) / half).powi(2);
        m0 += 1.0;
        m2 += x2;
        m4 += x2 * x2;
        for k in 0..2 {
            a[k] += q[k];
            b[k] += q[k] * x2;
        }
    }
    let det = m0 * m4 - m2 * m2;
    [0, 1].map(|k| (a[k] * m4 - b[k] * m2) / det)
}

fn resampled(p: &[P], s: &[f64], step: f64) -> Vec<P> {
    let total = s[s.len() - 1];
    let n = ((total / step).round() as usize).clamp(2, 20_000);
    let mut k = 1;
    (0..=n)
        .map(|i| {
            let x = total * i as f64 / n as f64;
            while k + 1 < s.len() && s[k] < x {
                k += 1;
            }
            let span = s[k] - s[k - 1];
            let f = if span > 0.0 {
                (x - s[k - 1]) / span
            } else {
                0.0
            };
            fit::mix(p[k - 1], p[k], f.clamp(0.0, 1.0))
        })
        .collect()
}

fn extent(p: &[P]) -> f64 {
    let x = p.iter().map(|q| q[0]);
    let y = p.iter().map(|q| q[1]);
    let span = |v: &mut dyn Iterator<Item = f64>| {
        let (l, h) = v.fold((f64::MAX, f64::MIN), |(l, h), v| (l.min(v), h.max(v)));
        h - l
    };
    span(&mut x.into_iter()).hypot(span(&mut y.into_iter()))
}

fn nearest(p: &[P], q: P) -> f64 {
    p.windows(2)
        .map(|w| segment_distance(q, w[0], w[1]))
        .fold(f64::MAX, f64::min)
}

/// Distance from a point to a segment.
pub fn segment_distance(q: P, a: P, b: P) -> f64 {
    let d = fit::sub(b, a);
    let l2 = d[0] * d[0] + d[1] * d[1];
    let t = if l2 > 0.0 {
        (((q[0] - a[0]) * d[0] + (q[1] - a[1]) * d[1]) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    fit::dist(q, fit::add(a, fit::scale(d, t)))
}

fn middle(mut values: Vec<f64>) -> Option<f64> {
    values.retain(|v| v.is_finite());
    if values.is_empty() {
        return None;
    }
    values.sort_by(f64::total_cmp);
    let n = values.len();
    Some((values[(n - 1) / 2] + values[n / 2]) * 0.5)
}

/// Recorded input with the points that carry nothing removed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Simplified {
    pub points: Vec<[f32; 2]>,
    pub pressure: Vec<f32>,
    pub time_ms: Vec<u32>,
}

/// Drops points while keeping shape within `tolerance`, pressure within 0.05 and time within 25 ms.
/// Pressure and time are kept only when there is one for every point.
pub fn simplify(
    points: &[[f32; 2]],
    pressure: &[f32],
    time_ms: &[u32],
    tolerance: f32,
) -> Simplified {
    let n = points.len();
    let pressure = if pressure.len() == n { pressure } else { &[] };
    let time_ms = if time_ms.len() == n { time_ms } else { &[] };
    let tolerance = if tolerance.is_finite() {
        f64::from(tolerance).max(1e-3)
    } else {
        0.5
    };
    let good: Vec<usize> = (0..n)
        .filter(|&i| points[i][0].is_finite() && points[i][1].is_finite())
        .collect();
    let at = |i: usize| [f64::from(points[i][0]), f64::from(points[i][1])];
    // Blocks bound the quadratic worst case of the split below.
    const BLOCK: usize = 1_024;
    let mut keep = vec![false; good.len()];
    let mut stack: Vec<(usize, usize)> = Vec::new();
    let mut from = 0;
    while from + 1 < good.len() {
        let to = (from + BLOCK).min(good.len() - 1);
        stack.push((from, to));
        from = to;
    }
    for &(a, b) in &stack {
        keep[a] = true;
        keep[b] = true;
    }
    if good.len() == 1 {
        keep[0] = true;
    }
    while let Some((a, b)) = stack.pop() {
        if b - a < 2 {
            continue;
        }
        let (i, j) = (good[a], good[b]);
        let (p, q) = (at(i), at(j));
        let chord = fit::dist(p, q);
        let mut worst = (0.0, a);
        for (m, &k) in good.iter().enumerate().take(b).skip(a + 1) {
            let here = at(k);
            let mut error = segment_distance(here, p, q) / tolerance;
            // How far along, to compare attributes that vary with distance.
            let f = if chord > 1e-9 {
                (fit::dist(p, here) / chord).clamp(0.0, 1.0)
            } else {
                (m - a) as f64 / (b - a) as f64
            };
            if !pressure.is_empty() {
                let straight = f64::from(pressure[i]) * (1.0 - f) + f64::from(pressure[j]) * f;
                error = error.max((f64::from(pressure[k]) - straight).abs() / 0.05);
            }
            if !time_ms.is_empty() {
                let straight = f64::from(time_ms[i]) * (1.0 - f) + f64::from(time_ms[j]) * f;
                error = error.max((f64::from(time_ms[k]) - straight).abs() / 25.0);
            }
            if error > worst.0 {
                worst = (error, m);
            }
        }
        if worst.0 > 1.0 {
            keep[worst.1] = true;
            stack.push((a, worst.1));
            stack.push((worst.1, b));
        }
    }
    let kept: Vec<usize> = good
        .iter()
        .zip(&keep)
        .filter_map(|(&i, &k)| k.then_some(i))
        .collect();
    Simplified {
        points: kept.iter().map(|&i| points[i]).collect(),
        pressure: if pressure.is_empty() {
            Vec::new()
        } else {
            kept.iter().map(|&i| pressure[i]).collect()
        },
        time_ms: if time_ms.is_empty() {
            Vec::new()
        } else {
            kept.iter().map(|&i| time_ms[i]).collect()
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        ink::{StrokeInput, ink},
        scene::Brush,
    };

    /// Strokes drawn by the engine itself with a known hand.
    fn drawn_by(hand: &HandProfile) -> Vec<Recorded> {
        let circle: Vec<[f32; 2]> = (0..16)
            .map(|i| {
                let a = i as f32 / 16.0 * std::f32::consts::TAU;
                [200.0 + 80.0 * a.cos(), 200.0 + 80.0 * a.sin()]
            })
            .collect();
        let shapes: Vec<(Vec<[f32; 2]>, bool)> = vec![
            (vec![[0.0, 0.0], [320.0, 10.0]], false),
            (vec![[40.0, 300.0], [60.0, 20.0]], false),
            (
                vec![[0.0, 80.0], [80.0, 20.0], [160.0, 80.0], [240.0, 20.0]],
                false,
            ),
            (
                vec![[0.0, 0.0], [90.0, 70.0], [220.0, 90.0], [330.0, 60.0]],
                false,
            ),
            (circle, true),
            (
                vec![[10.0, 200.0], [20.0, 10.0], [40.0, 200.0], [55.0, 10.0]],
                false,
            ),
        ];
        shapes
            .iter()
            .enumerate()
            .map(|(i, (points, closed))| {
                let seed = format!("calibration-{i}");
                let stroke = ink(&StrokeInput {
                    points,
                    d: None,
                    closed: *closed,
                    brush: Brush::Ink,
                    hand,
                    size: 4.0,
                    pressure: &[],
                    tilt: &[],
                    time_ms: &[],
                    seed: &seed,
                    natural: false,
                    smooth: true,
                });
                Recorded {
                    points: stroke.samples.iter().map(|s| [s.x, s.y]).collect(),
                    pressure: stroke.samples.iter().map(|s| s.width / 6.0).collect(),
                    time_ms: stroke
                        .samples
                        .iter()
                        .map(|s| (s.t * 1_000.0) as u32)
                        .collect(),
                }
            })
            .collect()
    }

    #[test]
    fn calibration_tells_hands_apart() {
        let careful = calibrate(&drawn_by(&CAREFUL));
        let sketch = calibrate(&drawn_by(&SKETCH));
        let loose = calibrate(&drawn_by(&LOOSE));
        println!("{careful:?}\n{sketch:?}\n{loose:?}");
        assert!(careful.speed < sketch.speed && sketch.speed < loose.speed);
        assert!(careful.wobble < loose.wobble);
        assert!(careful.closure < loose.closure);
        assert!(careful.taper_out < loose.taper_out);
        for (found, real) in [(careful, CAREFUL), (sketch, SKETCH), (loose, LOOSE)] {
            assert!(
                (found.speed / real.speed - 1.0).abs() < 0.35,
                "{} {}",
                found.speed,
                real.speed
            );
            assert!(found.tremor < 0.4);
        }
    }

    #[test]
    fn calibration_falls_back_and_survives_bad_input() {
        assert_eq!(calibrate(&[]), SKETCH);
        let bad = Recorded {
            points: vec![[f32::NAN, 0.0]; 50],
            pressure: vec![f32::NAN; 50],
            time_ms: vec![5; 50],
        };
        assert_eq!(calibrate(&[bad, Recorded::default()]), SKETCH);
        let odd = Recorded {
            points: (0..100).map(|i| [i as f32 * 3.0, 0.0]).collect(),
            pressure: vec![f32::INFINITY; 100],
            time_ms: (0..100).map(|i| u32::MAX - 100 + i).collect(),
        };
        let hand = calibrate(&[odd]);
        assert!(hand.speed.is_finite() && hand.wobble.is_finite());
    }

    #[test]
    fn profiles_round_trip_and_tolerate_missing_or_wild_fields() {
        let text = serde_json::to_string(&LOOSE).unwrap();
        assert_eq!(serde_json::from_str::<HandProfile>(&text).unwrap(), LOOSE);
        let partial: HandProfile = serde_json::from_str(r#"{"speed":300}"#).unwrap();
        assert_eq!((partial.speed, partial.wobble), (300.0, SKETCH.wobble));
        let wild = HandProfile {
            wobble: f32::NAN,
            speed: -5.0,
            overshoot: f32::INFINITY,
            ..SKETCH
        };
        let sane = wild.sane();
        assert_eq!((sane.wobble, sane.speed, sane.overshoot), (0.0, 40.0, 0.0));
    }

    #[test]
    fn simplify_keeps_shape_time_and_pressure() {
        let n = 3_000;
        let points: Vec<[f32; 2]> = (0..n)
            .map(|i| {
                let x = i as f32 * 0.3;
                [x, (x * 0.02).sin() * 60.0]
            })
            .collect();
        let pressure: Vec<f32> = (0..n)
            .map(|i| 0.5 + 0.4 * (i as f32 * 0.003).sin())
            .collect();
        // A pause in the middle.
        let time: Vec<u32> = (0..n)
            .map(|i| i * 2 + if i > 1_500 { 400 } else { 0 })
            .collect();
        let s = simplify(&points, &pressure, &time, 0.4);
        assert!(s.points.len() < 400, "{}", s.points.len());
        assert_eq!(s.points.len(), s.pressure.len());
        assert_eq!(s.points.len(), s.time_ms.len());
        assert_eq!(s.points[0], points[0]);
        assert_eq!(s.points.last(), points.last());
        assert!(s.time_ms.windows(2).all(|w| w[0] <= w[1]));
        let line: Vec<P> = s
            .points
            .iter()
            .map(|q| [f64::from(q[0]), f64::from(q[1])])
            .collect();
        for q in &points {
            assert!(nearest(&line, [f64::from(q[0]), f64::from(q[1])]) < 0.45);
        }
        let none = simplify(&points, &[0.1], &[1, 2], 0.4);
        assert!(none.pressure.is_empty() && none.time_ms.is_empty());
        assert!(simplify(&[], &[], &[], 1.0).points.is_empty());
        assert_eq!(simplify(&[[1.0, 1.0]], &[], &[], f32::NAN).points.len(), 1);
    }
}
