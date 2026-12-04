//! When the pen is where. Speed follows curvature by the two-thirds power law, starts and stops
//! gently, and long strokes are drawn faster than short ones.
use super::{
    fit::{self, Fitted, sub, turn},
    hand::{Noise, Rng, smooth},
    profile::Sane,
};
use crate::scene::Brush;

/// Seconds and speed at each sample.
#[derive(Clone, Debug, Default)]
pub struct Moves {
    pub t: Vec<f64>,
    pub v: Vec<f64>,
}

/// Speed falls with the cube root of curvature.
const POWER: f64 = -1.0 / 3.0;
/// Curvature drawn at the hand's base speed: a 125 pixel radius.
const REFERENCE: f64 = 0.008;
/// Curvature below this is straight to a hand.
const FLOOR: f64 = 0.000_6;
/// Longest single stroke kept from a recording, in seconds.
const LONGEST: f64 = 600.0;

/// Curvature at each point, measured over the few pixels a hand plans ahead.
pub fn curvature(p: &[[f64; 2]], s: &[f64]) -> Vec<f64> {
    let n = p.len();
    let total = s.last().copied().unwrap_or(0.0);
    if n < 3 || total <= 0.0 {
        return vec![0.0; n];
    }
    let reach = (total * 0.045).min(9.0).max(total / n as f64);
    // Heading of each piece, unwrapped, and where its middle is.
    let mut heading = Vec::with_capacity(n - 1);
    let mut middle = Vec::with_capacity(n - 1);
    let mut angle = 0.0;
    let mut previous: Option<[f64; 2]> = None;
    for i in 1..n {
        let d = sub(p[i], p[i - 1]);
        if fit::len(d) > 0.0 {
            angle = match previous {
                Some(q) => angle + turn(q, d),
                None => d[1].atan2(d[0]),
            };
            previous = Some(d);
        }
        heading.push(angle);
        middle.push((s[i] + s[i - 1]) * 0.5);
    }
    let (mut a, mut b) = (0usize, 0usize);
    let look = |x: f64, cursor: &mut usize| -> f64 {
        while *cursor + 2 < middle.len() && middle[*cursor + 1] < x {
            *cursor += 1;
        }
        let i = *cursor;
        if middle.len() < 2 {
            return heading[0];
        }
        let span = middle[i + 1] - middle[i];
        let f = if span > 0.0 {
            ((x - middle[i]) / span).clamp(0.0, 1.0)
        } else {
            0.0
        };
        heading[i] + (heading[i + 1] - heading[i]) * f
    };
    let first = middle[0];
    let last = middle[middle.len() - 1];
    s.iter()
        .map(|&x| {
            let (low, high) = ((x - reach).max(first), (x + reach).min(last));
            let change = look(high, &mut b) - look(low, &mut a);
            change.abs() / (high - low).max(1e-9)
        })
        .collect()
}

/// Plans the movement of a stroke that has no recorded timing.
pub fn plan(line: &Fitted, hand: &Sane, brush: Brush, rng: &mut Rng) -> Moves {
    let s = fit::lengths(&line.p);
    let total = s.last().copied().unwrap_or(0.0);
    let n = line.p.len();
    if n < 2 || total <= 0.0 {
        return Moves {
            t: vec![0.0; n],
            v: vec![0.0; n],
        };
    }
    let pace = match brush {
        Brush::Marker | Brush::Highlighter => 1.35,
        Brush::Pencil => 1.12,
        Brush::Ink => 1.0,
        Brush::Brush => 0.9,
    };
    // Isochrony: a stroke ten times longer takes about four times as long.
    let base = (hand.speed * pace * (total.max(4.0) / 180.0).powf(0.42)).clamp(30.0, 6_000.0);
    let ramp = (total * 0.4).min(52.0);
    let vary = Noise::new(rng, total, (total * 0.4).clamp(20.0, 160.0));
    let v: Vec<f64> = curvature(&line.p, &s)
        .iter()
        .zip(&s)
        .map(|(&k, &s)| {
            let law = ((k + FLOOR) / REFERENCE).powf(POWER).min(2.6);
            let edge = bell(s / ramp).min(bell((total - s) / (ramp * 1.15)));
            (base * law * edge * (1.0 + 0.05 * vary.at(s))).clamp(6.0, 9_000.0)
        })
        .collect();
    let mut t = Vec::with_capacity(n);
    let mut now = 0.0;
    t.push(0.0);
    for i in 1..n {
        now += (s[i] - s[i - 1]) * 2.0 / (v[i] + v[i - 1]);
        t.push(now);
    }
    // Even a tick takes a moment, and nothing takes forever.
    let wanted = now.clamp(0.04, LONGEST);
    if now > 0.0 && wanted != now {
        let k = wanted / now;
        t.iter_mut().for_each(|t| *t *= k);
    }
    Moves { t, v }
}

/// Speed at the ends of a stroke as a share of cruising speed, close to a minimum-jerk start.
fn bell(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    0.14 + 0.86 * (1.0 - (1.0 - x) * (1.0 - x)).powf(0.8)
}

/// Timing as recorded, or `None` when there is none worth using.
pub fn recorded_time(line: &Fitted, points: usize, time_ms: &[u32]) -> Option<Moves> {
    let (first, last) = (*time_ms.first()?, *time_ms.last()?);
    if time_ms.len() != points || points < 2 || last <= first {
        return None;
    }
    let s = fit::lengths(&line.p);
    let mut t: Vec<f64> = Vec::with_capacity(line.u.len());
    let mut latest = 0.0f64;
    for &u in &line.u {
        let i = (u.max(0.0) as usize).min(points - 2);
        let f = (u - i as f64).clamp(0.0, 1.0);
        let a = f64::from(time_ms[i].saturating_sub(first));
        let b = f64::from(time_ms[i + 1].saturating_sub(first));
        latest = latest.max((a + (b - a) * f) / 1_000.0);
        t.push(latest);
    }
    let whole = latest;
    if whole <= 0.0 {
        return None;
    }
    if whole > LONGEST {
        t.iter_mut().for_each(|t| *t *= LONGEST / whole);
    }
    // Speed over a short window: pointer events are too coarse to difference directly.
    let n = t.len();
    let window = (0.03f64).min(t[n - 1] * 0.2).max(1e-4);
    let (mut a, mut b) = (0usize, 0usize);
    let v = (0..n)
        .map(|i| {
            while a < i && t[i] - t[a] > window {
                a += 1;
            }
            b = b.max(i);
            while b + 1 < n && t[b] - t[i] < window {
                b += 1;
            }
            let dt = t[b] - t[a];
            if dt > 0.0 { (s[b] - s[a]) / dt } else { 0.0 }
        })
        .collect();
    Some(Moves { t, v })
}

/// How far the pen leans at each sample of the line, from 0 (upright or no tilt) to 1 (flat), from the
/// recorded tilt. `None` if no valid tilt was recorded, so an absent tilt never widens a stroke.
pub fn recorded_tilt(line: &Fitted, points: usize, tilt: &[[f32; 2]]) -> Option<Vec<f64>> {
    if tilt.len() != points || points < 2 {
        return None;
    }
    let lean = |i: usize| {
        let [x, y] = tilt[i.min(points - 1)].map(f64::from);
        let lean = x.hypot(y);
        if lean.is_finite() {
            lean.clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    Some(
        line.u
            .iter()
            .map(|&u| {
                let i = (u.max(0.0) as usize).min(points - 2);
                let f = (u - i as f64).clamp(0.0, 1.0);
                lean(i) + (lean(i + 1) - lean(i)) * f
            })
            .collect(),
    )
}

/// Pressure as recorded and lightly smoothed, or `None` if no valid pressure was recorded.
pub fn recorded_pressure(line: &Fitted, points: usize, pressure: &[f32]) -> Option<Vec<f64>> {
    if pressure.len() != points || points < 2 {
        return None;
    }
    if !pressure.iter().any(|p| p.is_finite()) {
        return None;
    }
    let clean = |i: usize| {
        let p = f64::from(pressure[i.min(points - 1)]);
        if p.is_finite() {
            p.clamp(0.0, 1.0)
        } else {
            0.5
        }
    };
    let raw: Vec<f64> = line
        .u
        .iter()
        .map(|&u| {
            let i = (u.max(0.0) as usize).min(points - 2);
            let f = (u - i as f64).clamp(0.0, 1.0);
            clean(i) + (clean(i + 1) - clean(i)) * f
        })
        .collect();
    let n = raw.len();
    Some(
        (0..n)
            .map(|i| {
                let (a, b) = (i.saturating_sub(2), (i + 2).min(n - 1));
                raw[a..=b].iter().sum::<f64>() / (b - a + 1) as f64
            })
            .collect(),
    )
}

/// Minimum-jerk progress from 0 to 1.
pub fn glide(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * x * (10.0 - 15.0 * x + 6.0 * x * x)
}

/// A pulse that rises and falls: 0 at both ends, 1 in between.
pub fn hump(x: f64, edge: f64) -> f64 {
    smooth(x / edge).min(smooth((1.0 - x) / edge))
}
