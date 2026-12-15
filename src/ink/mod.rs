//! Turns sparse strokes into hand-drawn ones. Pure and deterministic: see docs/next/contract.md.
//!
//! ```text
//! points or d -> fit (smooth, corners kept) -> hand (wobble, overshoot) -> motion (time) -> brush (width)
//! ```
//!
//! Everything random is seeded from `StrokeInput::seed`, normally the element ID, so the same
//! element always looks the same. No function here panics on any input, and every one does a
//! bounded amount of work.
#![allow(dead_code)]

pub mod brush;
pub mod fill;
pub mod fit;
pub mod hand;
pub mod letter;
pub mod metrics;
pub mod motion;
pub mod outline;
pub mod path;
pub mod profile;
pub mod timeline;

#[cfg(test)]
mod proof;

#[allow(unused_imports)]
pub use self::{
    brush::{BrushLook, MARKER_FILL, Nib, Segment, look},
    fill::{Hatch, HatchStyle, hatch, marker_size, region, solid},
    letter::{LetterStroke, Lettering, letter, letter_slanted, measure, wrap},
    metrics::{Metrics, metrics},
    outline::{Head, Shape, arrowhead, outline},
    path::{Subpath, flatten},
    profile::{HandProfile, Recorded, Simplified, calibrate, profile, simplify},
    timeline::{Current, Pose, StageRange, Timed, Timeline, timeline},
};

use crate::scene::Brush;
use fit::Fitted;
use hand::Rng;

/// Most samples one stroke may have, whatever its length.
pub const MAX_SAMPLES: usize = 32_768;

/// One stroke as the document stores it.
#[derive(Clone, Copy, Debug)]
pub struct StrokeInput<'a> {
    pub points: &'a [[f32; 2]],
    /// SVG path data, used instead of `points` when present.
    pub d: Option<&'a str>,
    pub closed: bool,
    pub brush: Brush,
    pub hand: &'a HandProfile,
    /// Nominal line width.
    pub size: f32,
    /// Recorded pressure per point, or empty.
    pub pressure: &'a [f32],
    /// Recorded pen tilt per point, each axis from -1 to 1, or empty.
    pub tilt: &'a [[f32; 2]],
    /// Recorded milliseconds per point, or empty.
    pub time_ms: &'a [u32],
    pub seed: &'a str,
    /// Recorded by a person: smoothed only, with its own timing and pressure.
    pub natural: bool,
    /// Whether a recorded stroke is path-smoothed (`true` = Catmull-Rom fit, `false` = raw polyline).
    pub smooth: bool,
}

/// One point of a drawn line. `t` is seconds from the start of the stroke and never decreases.
/// A zero width means the pen is up: several subpaths in one `d` are joined by such samples.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sample {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub t: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct InkStroke {
    pub samples: Vec<Sample>,
    /// Seconds.
    pub duration: f32,
    /// Indices of samples that are intended corners, where the direction may jump.
    pub corners: Vec<u32>,
}

/// Draws one stroke.
pub fn ink(input: &StrokeInput) -> InkStroke {
    let fitted = match input.d {
        Some(d) => match path::subpaths(d) {
            Ok(subpaths) => subpaths
                .into_iter()
                .map(|s| fit::from_curves(&s, input.closed))
                .collect(),
            Err(_) => vec![fit::fit(input.points, input.closed, mode(input))],
        },
        None => vec![fit::fit(input.points, input.closed, mode(input))],
    };
    let mut rng = Rng::new(input.seed, 1);
    let mut out = InkStroke::default();
    let mut budget = MAX_SAMPLES;
    let parts = fitted.len().max(1);
    for (i, part) in fitted.iter().enumerate() {
        if budget < 8 {
            break;
        }
        let allowance = (budget / (parts - i).clamp(1, 8)).max(8);
        let drawn = trace(input, part, &mut rng, allowance);
        if drawn.samples.is_empty() {
            continue;
        }
        budget = budget.saturating_sub(drawn.samples.len() + 2);
        join(&mut out, drawn);
    }
    out
}

/// How much the fit may move the points it was given.
fn mode(input: &StrokeInput) -> fit::Mode {
    if input.natural && !input.smooth {
        fit::Mode::Raw
    } else if input.natural {
        fit::Mode::Recorded
    } else if input.hand.is_clean() {
        fit::Mode::Exact
    } else {
        fit::Mode::Drawn
    }
}

/// Adds a subpath after a pen-up move.
fn join(out: &mut InkStroke, next: InkStroke) {
    let (Some(&last), Some(&first)) = (out.samples.last(), next.samples.first()) else {
        *out = next;
        return;
    };
    let gap = (f64::from(first.x - last.x)).hypot(f64::from(first.y - last.y));
    let start = out.duration + timeline::travel_seconds(gap) as f32;
    for s in [
        Sample {
            width: 0.0,
            t: out.duration,
            ..last
        },
        Sample {
            width: 0.0,
            t: start,
            ..first
        },
    ] {
        out.samples.push(s);
    }
    let offset = out.samples.len() as u32;
    out.corners.extend(next.corners.iter().map(|c| c + offset));
    out.samples.extend(next.samples.iter().map(|s| Sample {
        t: s.t + start,
        ..*s
    }));
    out.duration = start + next.duration;
}

fn trace(input: &StrokeInput, fitted: &Fitted, rng: &mut Rng, allowance: usize) -> InkStroke {
    let size = if input.size.is_finite() {
        f64::from(input.size).clamp(0.05, 1_000.0)
    } else {
        1.0
    };
    let hand = input.hand.sane();
    if fitted.p.is_empty() {
        return InkStroke::default();
    }
    if fitted.p.len() == 1 {
        return dot(input, fitted.p[0], size, &hand, rng);
    }
    let still = input.natural || hand.is_clean();
    let extended = if still {
        fitted.clone()
    } else {
        hand::extend(fitted, &hand, rng)
    };
    let mut line = fit::resample(&extended, size, allowance);
    if !still {
        hand::wobble(&mut line, &hand, rng);
    }
    let recorded = if input.d.is_none() {
        motion::recorded_time(&line, input.points.len(), input.time_ms)
    } else {
        None
    };
    let moves = recorded.unwrap_or_else(|| motion::plan(&line, &hand, input.brush, rng));
    if !still {
        hand::tremor(&mut line, &moves.t, &hand, rng);
    }
    let pressure = if input.d.is_none() {
        motion::recorded_pressure(&line, input.points.len(), input.pressure)
    } else {
        None
    };
    let tilt = if input.d.is_none() {
        motion::recorded_tilt(&line, input.points.len(), input.tilt)
    } else {
        None
    };
    let widths = brush::widths(
        &line,
        &moves,
        pressure.as_deref(),
        tilt.as_deref(),
        &hand,
        input.brush,
        size,
        input.natural,
        rng,
    );
    let samples: Vec<Sample> = line
        .p
        .iter()
        .zip(&widths)
        .zip(&moves.t)
        .map(|((p, &width), &t)| Sample {
            x: p[0] as f32,
            y: p[1] as f32,
            width: width as f32,
            t: t as f32,
        })
        .collect();
    InkStroke {
        duration: samples.last().map_or(0.0, |s| s.t),
        corners: line.corners.iter().map(|&c| c as u32).collect(),
        samples,
    }
}

/// A touch of the pen: a dab about a quarter of the nib long.
fn dot(
    input: &StrokeInput,
    p: fit::P,
    size: f64,
    hand: &profile::Sane,
    rng: &mut Rng,
) -> InkStroke {
    if input.natural || hand.is_clean() {
        let width = input
            .pressure
            .first()
            .copied()
            .filter(|p| input.natural && p.is_finite())
            .map_or(size, |p| brush::recorded_dot_width(input.brush, size, p));
        let sample = Sample {
            x: p[0] as f32,
            y: p[1] as f32,
            width: width as f32,
            t: 0.0,
        };
        return InkStroke {
            samples: vec![sample, Sample { t: 0.06, ..sample }],
            duration: 0.06,
            corners: Vec::new(),
        };
    }
    let reach = size * rng.range(0.15, 0.3);
    let angle = rng.range(0.5, 1.1);
    let width = size * rng.range(0.94, 1.08);
    let seconds = rng.range(0.05, 0.085);
    let sample = |k: f64| Sample {
        x: (p[0] + (k - 0.5) * reach * angle.cos()) as f32,
        y: (p[1] + (k - 0.5) * reach * angle.sin()) as f32,
        width: width as f32,
        t: (k * seconds) as f32,
    };
    InkStroke {
        samples: vec![sample(0.0), sample(0.5), sample(1.0)],
        duration: seconds as f32,
        corners: Vec::new(),
    }
}

impl InkStroke {
    /// `[min x, min y, max x, max y]` of the painted line, or `None` when nothing is drawn.
    pub fn bounds(&self) -> Option<[f32; 4]> {
        let mut b: Option<[f32; 4]> = None;
        for s in self.samples.iter().filter(|s| s.width > 0.0) {
            let r = s.width / 2.0;
            let next = [s.x - r, s.y - r, s.x + r, s.y + r];
            b = Some(b.map_or(next, |b| {
                [
                    b[0].min(next[0]),
                    b[1].min(next[1]),
                    b[2].max(next[2]),
                    b[3].max(next[3]),
                ]
            }));
        }
        b
    }

    /// The part drawn during the first `t` seconds.
    pub fn slice(&self, t: f32) -> InkStroke {
        if t.is_nan() || t >= self.duration {
            return self.clone();
        }
        let n = self.samples.partition_point(|s| s.t <= t);
        let mut samples = self.samples[..n].to_vec();
        if n > 0
            && let Some(next) = self.samples.get(n)
        {
            let tip = between(&self.samples[n - 1], next, t);
            if tip.t > self.samples[n - 1].t {
                samples.push(tip);
            }
        }
        InkStroke {
            duration: if n == 0 { 0.0 } else { t.max(0.0) },
            corners: self
                .corners
                .iter()
                .copied()
                .filter(|&c| (c as usize) < n)
                .collect(),
            samples,
        }
    }

    /// Where the nib is `t` seconds into the stroke.
    pub fn at(&self, t: f32) -> Option<Sample> {
        let last = *self.samples.last()?;
        if t.is_nan() || t >= last.t {
            return Some(last);
        }
        let n = self.samples.partition_point(|s| s.t <= t);
        if n == 0 {
            return self.samples.first().copied();
        }
        Some(between(&self.samples[n - 1], &self.samples[n], t))
    }

    /// Length of the drawn line in document units.
    pub fn length(&self) -> f32 {
        self.samples
            .windows(2)
            .filter(|w| w[0].width > 0.0 && w[1].width > 0.0)
            .map(|w| (w[1].x - w[0].x).hypot(w[1].y - w[0].y))
            .sum()
    }
}

fn between(a: &Sample, b: &Sample, t: f32) -> Sample {
    let span = b.t - a.t;
    let k = if span > 0.0 {
        ((t - a.t) / span).clamp(0.0, 1.0)
    } else {
        1.0
    };
    Sample {
        x: a.x + (b.x - a.x) * k,
        y: a.y + (b.y - a.y) * k,
        width: a.width + (b.width - a.width) * k,
        t: a.t + span * k,
    }
}
