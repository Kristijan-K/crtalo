//! The numbers that tell a drawn line from a plotted one. Targets are in docs/next/design.md.
use super::{InkStroke, Timeline, fit, motion};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Metrics {
    /// Median turn at a sample, in degrees. A person's line is under 2.
    pub turn: f32,
    /// Largest turn at any sample that is not a marked corner, in degrees. Should be under 15.
    pub worst_turn: f32,
    /// Slope of log speed against log curvature on curved strokes. A person's is about -0.33.
    pub speed_slope: f32,
    /// Variation of the time between strokes, as a coefficient. Above 0.3 is human.
    pub gap_variation: f32,
    /// Mean variation of width within a stroke, as a coefficient.
    pub width_variation: f32,
}

/// Measures finished strokes and their replay.
pub fn metrics(strokes: &[InkStroke], timeline: &Timeline) -> Metrics {
    let mut turns: Vec<f32> = Vec::new();
    let mut worst = 0.0f64;
    let mut widths = Vec::new();
    let (mut xx, mut xy) = (0.0f64, 0.0f64);
    for stroke in strokes {
        let p: Vec<fit::P> = stroke
            .samples
            .iter()
            .map(|s| [f64::from(s.x), f64::from(s.y)])
            .collect();
        let s = fit::lengths(&p);
        let total = s.last().copied().unwrap_or(0.0);
        if p.len() < 3 || total < 1e-6 {
            continue;
        }
        let mut corner = vec![false; p.len()];
        for &c in &stroke.corners {
            if let Some(c) = corner.get_mut(c as usize) {
                *c = true;
            }
        }
        for i in 1..p.len() - 1 {
            let up = (i - 1..=i + 1).any(|k| stroke.samples[k].width <= 0.0);
            if corner[i] || up {
                continue;
            }
            let (a, b) = (fit::sub(p[i], p[i - 1]), fit::sub(p[i + 1], p[i]));
            if fit::len(a) < 1e-5 || fit::len(b) < 1e-5 {
                continue;
            }
            let turn = fit::turn(a, b).abs().to_degrees();
            turns.push(turn as f32);
            worst = worst.max(turn);
        }
        let w: Vec<f64> = stroke
            .samples
            .iter()
            .map(|s| f64::from(s.width))
            .filter(|w| *w > 0.0)
            .collect();
        if total > 20.0 {
            widths.push(variation(&w));
        }
        // Speed against curvature, away from the ends where the hand is starting or stopping.
        if total > 60.0 && stroke.samples.iter().all(|s| s.width > 0.0) {
            let bend = motion::curvature(&p, &s);
            let mut points = Vec::new();
            for i in 1..p.len() - 1 {
                let dt = f64::from(stroke.samples[i + 1].t - stroke.samples[i - 1].t);
                let along = s[i] / total;
                if dt > 1e-6
                    && (0.2..0.8).contains(&along)
                    && (1e-3..0.4).contains(&bend[i])
                {
                    let v = (s[i + 1] - s[i - 1]) / dt;
                    // Weighted by length, since samples crowd into curves.
                    points.push((bend[i].ln(), v.ln(), s[i + 1] - s[i - 1]));
                }
            }
            let weight: f64 = points.iter().map(|p| p.2).sum();
            if weight > 20.0 {
                let mean = |f: fn(&(f64, f64, f64)) -> f64| {
                    points.iter().map(|p| f(p) * p.2).sum::<f64>() / weight
                };
                let (mx, my) = (mean(|p| p.0), mean(|p| p.1));
                for (x, y, w) in points {
                    xx += (x - mx) * (x - mx) * w;
                    xy += (x - mx) * (y - my) * w;
                }
            }
        }
    }
    let gaps: Vec<f64> = timeline.gaps().into_iter().map(f64::from).collect();
    Metrics {
        turn: if turns.is_empty() {
            0.0
        } else {
            let middle = turns.len() / 2;
            *turns.select_nth_unstable_by(middle, f32::total_cmp).1
        },
        worst_turn: worst as f32,
        speed_slope: if xx > 1e-9 { (xy / xx) as f32 } else { 0.0 },
        gap_variation: variation(&gaps) as f32,
        width_variation: if widths.is_empty() {
            0.0
        } else {
            (widths.iter().sum::<f64>() / widths.len() as f64) as f32
        },
    }
}

/// Standard deviation over mean.
fn variation(values: &[f64]) -> f64 {
    let n = values.len() as f64;
    if n < 2.0 {
        return 0.0;
    }
    let mean = values.iter().sum::<f64>() / n;
    if mean.abs() < 1e-9 {
        return 0.0;
    }
    (values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n).sqrt() / mean
}
