//! What a hand adds to a line: slow drift, a little tremor, overshoot and imperfect closure.
use super::{
    fit::{self, Fitted, P, add, dist, scale, sub, unit},
    profile::Sane,
};

/// Stable across platforms and releases: FNV-1a over the seed, then SplitMix64.
#[derive(Clone, Debug)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: &str, salt: u64) -> Self {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for b in seed.bytes().chain(salt.to_le_bytes()) {
            h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
        Rng(h)
    }

    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// 0 to 1.
    pub fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    pub fn range(&mut self, low: f64, high: f64) -> f64 {
        low + (high - low) * self.unit()
    }

    /// Standard normal, cut off at 2.2 so no stroke has a freak bump.
    pub fn normal(&mut self) -> f64 {
        let r = (-2.0 * self.unit().max(1e-12).ln()).sqrt();
        (r * (std::f64::consts::TAU * self.unit()).cos()).clamp(-2.2, 2.2)
    }
}

/// Smooth noise with unit variance: a cubic B-spline over random values, so even its curvature
/// is continuous.
pub struct Noise {
    values: Vec<f64>,
    step: f64,
}

impl Noise {
    pub fn new(rng: &mut Rng, length: f64, wavelength: f64) -> Self {
        // About two knots a wave. The cap only matters for absurd lengths.
        let step = (wavelength * 0.5).max(length / 20_000.0).max(1e-6);
        let n = (length / step).ceil() as usize + 4;
        Noise {
            values: (0..n).map(|_| rng.normal() * 1.45).collect(),
            step,
        }
    }

    pub fn at(&self, s: f64) -> f64 {
        let x = (s / self.step).max(0.0);
        let i = (x as usize).min(self.values.len() - 4);
        let f = (x - i as f64).clamp(0.0, 1.0);
        let (f2, f3) = (f * f, f * f * f);
        let w = [
            1.0 - 3.0 * f + 3.0 * f2 - f3,
            4.0 - 6.0 * f2 + 3.0 * f3,
            1.0 + 3.0 * f + 3.0 * f2 - 3.0 * f3,
            f3,
        ];
        w.iter()
            .zip(&self.values[i..i + 4])
            .map(|(w, v)| w * v)
            .sum::<f64>()
            / 6.0
    }
}

/// Overshoots open ends and runs closed lines a little past their start.
pub fn extend(line: &Fitted, hand: &Sane, rng: &mut Rng) -> Fitted {
    let mut line = line.clone();
    let s = fit::lengths(&line.p);
    let total = s.last().copied().unwrap_or(0.0);
    let n = line.p.len();
    if n < 2 || total < 1e-6 {
        return line;
    }
    if line.closed && !line.seam_corner {
        let past = (rng.range(0.5, 1.3) * hand.closure).min(total * 0.12);
        if past > 0.1 {
            let mut k = 1;
            while k + 1 < n && s[k] < past {
                line.p.push(line.p[k]);
                line.u.push(line.u[n - 1]);
                k += 1;
            }
            let f = ((past - s[k - 1]) / (s[k] - s[k - 1]).max(1e-9)).clamp(0.0, 1.0);
            line.p.push(fit::mix(line.p[k - 1], line.p[k], f));
            line.u.push(line.u[n - 1]);
        }
        return line;
    }
    // Short marks are placed exactly; long straight ones overrun.
    let room = ((total - 24.0) / 160.0).clamp(0.0, 1.0);
    let before = rng.range(0.1, 0.5) * hand.overshoot * room;
    let after = rng.range(0.25, 1.0) * hand.overshoot * room;
    if after > 0.2 {
        let tail = overrun(&line.p, after);
        let u = line.u[n - 1];
        line.u.extend(tail.iter().map(|_| u));
        line.p.extend(tail);
    }
    if before > 0.2 {
        let mut head: Vec<P> = line.p.iter().rev().copied().collect();
        head = overrun(&head, before);
        let shift = head.len();
        head.reverse();
        let u = vec![line.u[0]; shift];
        head.append(&mut line.p);
        line.p = head;
        line.u.splice(0..0, u);
        for c in &mut line.corners {
            *c += shift;
        }
        if line.closed {
            line.closed = false;
        }
    }
    line
}

/// Carries on past the end, keeping a fading share of its bend.
fn overrun(p: &[P], reach: f64) -> Vec<P> {
    let n = p.len();
    let end = p[n - 1];
    let back = |want: f64| {
        let mut left = want;
        for i in (1..n).rev() {
            let l = dist(p[i], p[i - 1]);
            if l >= left {
                return fit::mix(p[i], p[i - 1], left / l.max(1e-12));
            }
            left -= l;
        }
        p[0]
    };
    let (near, far) = (back(3.0), back(9.0));
    let direction = unit(sub(end, near));
    let bend = (fit::turn(sub(near, far), sub(end, near)) / 6.0).clamp(-0.04, 0.04);
    let steps = (reach / 1.5).ceil().clamp(1.0, 24.0) as usize;
    let step = reach / steps as f64;
    let mut angle = direction[1].atan2(direction[0]);
    let mut at = end;
    (0..steps)
        .map(|i| {
            angle += bend * step * (1.0 - i as f64 / steps as f64);
            at = add(at, [angle.cos() * step, angle.sin() * step]);
            at
        })
        .collect()
}

/// Slow drift. It moves points in the plane rather than across the line, so corners stay corners.
pub fn wobble(line: &mut Fitted, hand: &Sane, rng: &mut Rng) {
    let s = fit::lengths(&line.p);
    let total = s.last().copied().unwrap_or(0.0);
    if total < 1e-6 {
        return;
    }
    let amount = hand.wobble
        * (total / 130.0).min(1.0).powf(0.85)
        * (total / 260.0).max(1.0).powf(0.3).min(2.2);
    if amount < 1e-6 {
        return;
    }
    let (slow, quick) = (
        (total * 0.7).clamp(12.0, 420.0),
        (total * 0.22).clamp(8.0, 95.0),
    );
    let noise: Vec<Noise> = [slow, slow, quick, quick]
        .into_iter()
        .map(|w| Noise::new(rng, total, w))
        .collect();
    let drift = [rng.normal(), rng.normal()].map(|v| v * amount * 0.5);
    for (p, &s) in line.p.iter_mut().zip(&s) {
        // The pen is put down deliberately and lifted less so.
        let settle = |d: f64, least: f64| least + (1.0 - least) * smooth(d / 26.0);
        let hold = settle(s, 0.25) * settle(total - s, 0.6);
        let along = s / total;
        let d = [0, 1].map(|k| {
            (noise[k].at(s) * 0.62 + noise[2 + k].at(s) * 0.26) * amount * hold
                + drift[k] * along * along
        });
        *p = add(*p, d);
    }
}

/// A steady 9 Hz tremor. Being in time rather than distance, it only shows in slow lines.
pub fn tremor(line: &mut Fitted, t: &[f64], hand: &Sane, rng: &mut Rng) {
    let total = t.last().copied().unwrap_or(0.0);
    if hand.tremor <= 0.0 || total <= 0.0 {
        return;
    }
    let length = fit::lengths(&line.p).last().copied().unwrap_or(0.0);
    // Never shake faster than about one wave per dozen pixels: smaller reads as a bad line.
    let period = (1.0 / 9.0f64).max(total * 14.0 / length.max(1e-6));
    let amount = hand.tremor * (length / 80.0).min(1.0);
    let (x, y) = (
        Noise::new(rng, total, period),
        Noise::new(rng, total, period),
    );
    for (p, &t) in line.p.iter_mut().zip(t) {
        *p = add(*p, scale([x.at(t), y.at(t)], amount));
    }
}

pub fn smooth(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn randomness_is_stable_and_well_spread() {
        let mut a = Rng::new("stroke-1", 1);
        assert_eq!(a.next(), Rng::new("stroke-1", 1).next());
        assert_ne!(Rng::new("a", 1).next(), Rng::new("b", 1).next());
        assert_ne!(Rng::new("a", 1).next(), Rng::new("a", 2).next());
        let values: Vec<f64> = (0..4_000).map(|_| a.normal()).collect();
        let mean = values.iter().sum::<f64>() / 4_000.0;
        let deviation =
            (values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / 4_000.0).sqrt();
        assert!(mean.abs() < 0.05 && (deviation - 0.97).abs() < 0.05);
        let noise = Noise::new(&mut a, 10_000.0, 20.0);
        let values: Vec<f64> = (0..20_000).map(|i| noise.at(f64::from(i) * 0.5)).collect();
        let power = values.iter().map(|v| v * v).sum::<f64>() / 20_000.0;
        assert!((power.sqrt() - 1.0).abs() < 0.15, "{power}");
    }
}
