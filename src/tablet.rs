//! Pen pressure. Rune reports no pressure, so with `OPENDRAW_PRESSURE=1` and an X server (XWayland
//! for a tablet), XInput2 raw motion events supply it: they are kept with their arrival time and a
//! pen stroke takes the nearest one for each of its points. Off by default.
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// A sample this close to a point, in time, is that point's pressure.
const MATCH: Duration = Duration::from_millis(40);
/// Samples older than this are dropped, so the buffer stays small.
const KEEP: Duration = Duration::from_secs(5);

static SAMPLES: Mutex<Vec<(Instant, f32)>> = Mutex::new(Vec::new());

/// Whether the environment asked for pressure.
pub fn enabled() -> bool {
    std::env::var_os("OPENDRAW_PRESSURE").is_some_and(|v| v == "1")
}

/// The pressure of each point, matched by time: one value per point, or none when any point has
/// no sample near it (a partial match would put pressure on the wrong points).
pub fn match_pressure(times: &[Instant], samples: &[(Instant, f32)]) -> Vec<f32> {
    if samples.is_empty() {
        return Vec::new();
    }
    let mut sorted = samples.to_vec();
    sorted.sort_by_key(|s| s.0);
    let mut out = Vec::with_capacity(times.len());
    for &at in times {
        let next = sorted.partition_point(|s| s.0 < at);
        let near = [next.checked_sub(1), Some(next)]
            .into_iter()
            .flatten()
            .filter_map(|i| sorted.get(i))
            .min_by_key(|s| gap(s.0, at));
        match near {
            Some(&(when, pressure)) if gap(when, at) <= MATCH => out.push(pressure),
            _ => return Vec::new(),
        }
    }
    out
}

fn gap(a: Instant, b: Instant) -> Duration {
    if a > b { a - b } else { b - a }
}

/// Keeps a pressure sample from the pen, clamped to 0 to 1.
pub fn record(at: Instant, pressure: f32) {
    if let Ok(mut samples) = SAMPLES.lock() {
        push(&mut samples, at, pressure);
    }
}

fn push(samples: &mut Vec<(Instant, f32)>, at: Instant, pressure: f32) {
    if !pressure.is_finite() {
        return;
    }
    samples.retain(|(when, _)| at.saturating_duration_since(*when) <= KEEP);
    samples.push((at, pressure.clamp(0.0, 1.0)));
}

/// The pressure for a stroke's points, from the samples recorded so far.
pub fn pressure_for(times: &[Instant]) -> Vec<f32> {
    let Ok(samples) = SAMPLES.lock() else {
        return Vec::new();
    };
    match_pressure(times, &samples)
}

/// Where a pressure valuator reads from the device's values, given the valuator mask (one bit
/// per axis, 32 to a word) and the values present, in axis order.
pub fn axis_value(mask: &[u32], values: &[f64], axis: u32) -> Option<f64> {
    let word = *mask.get(axis as usize / 32)?;
    let bit = axis % 32;
    if word & (1 << bit) == 0 {
        return None;
    }
    let before: u32 = mask
        .iter()
        .take(axis as usize / 32)
        .map(|w| w.count_ones())
        .sum();
    let within = (word & ((1u32 << bit) - 1)).count_ones();
    values.get((before + within) as usize).copied()
}

/// A device value scaled to 0 to 1 between its range.
pub fn normalise(value: f64, min: f64, max: f64) -> Option<f32> {
    if max.partial_cmp(&min) != Some(std::cmp::Ordering::Greater) || !value.is_finite() {
        return None;
    }
    Some(((value - min) / (max - min)).clamp(0.0, 1.0) as f32)
}

/// Starts reading pen pressure from X11 on a thread. Returns false when there is no X server or no
/// tablet with a pressure axis; the app then runs exactly as before.
pub fn start() -> bool {
    use x11rb::connection::Connection;
    use x11rb::protocol::Event;
    use x11rb::protocol::xinput::{self, ConnectionExt as _};
    use x11rb::protocol::xproto::ConnectionExt as _;

    let Ok((conn, screen)) = x11rb::connect(None) else {
        return false;
    };
    let root = conn.setup().roots[screen].root;
    let Ok(Ok(atom)) = conn.intern_atom(false, b"Abs Pressure").map(|c| c.reply()) else {
        return false;
    };
    let Ok(reply) = conn
        .xinput_xi_query_device(xinput::Device::ALL)
        .map(|c| c.reply())
    else {
        return false;
    };
    let Ok(reply) = reply else {
        return false;
    };
    // The pen: a device with a valuator labelled as pressure.
    let mut found = None;
    for info in &reply.infos {
        for class in &info.classes {
            if let xinput::DeviceClassData::Valuator(v) = &class.data
                && v.label == atom.atom
                && fixed(&v.max) > fixed(&v.min)
            {
                found = Some((info.deviceid, v.number, fixed(&v.min), fixed(&v.max)));
            }
        }
        if found.is_some() {
            break;
        }
    }
    let Some((device, axis, min, max)) = found else {
        return false;
    };
    let mask = xinput::EventMask {
        deviceid: xinput::Device::ALL.into(),
        mask: vec![xinput::XIEventMask::RAW_MOTION],
    };
    if conn
        .xinput_xi_select_events(root, &[mask])
        .map(|c| c.check())
        .ok()
        .and_then(Result::ok)
        .is_none()
    {
        return false;
    }
    let _ = conn.flush();
    std::thread::spawn(move || {
        while let Ok(event) = conn.wait_for_event() {
            let Event::XinputRawMotion(motion) = event else {
                continue;
            };
            if motion.deviceid != device {
                continue;
            }
            let values: Vec<f64> = motion.axisvalues.iter().map(fixed).collect();
            let Some(raw) = axis_value(&motion.valuator_mask, &values, u32::from(axis)) else {
                continue;
            };
            if let Some(pressure) = normalise(raw, min, max) {
                record(Instant::now(), pressure);
            }
        }
    });
    true
}

fn fixed(value: &x11rb::protocol::xinput::Fp3232) -> f64 {
    f64::from(value.integral) + f64::from(value.frac) / 4_294_967_296.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(base: Instant, ms: u64) -> Instant {
        base + Duration::from_millis(ms)
    }

    #[test]
    fn points_take_the_pressure_of_the_nearest_sample_in_time() {
        let base = Instant::now();
        let samples = [
            (at(base, 10), 0.2),
            (at(base, 20), 0.5),
            (at(base, 30), 0.9),
        ];
        let points = [at(base, 9), at(base, 21), at(base, 29)];
        assert_eq!(match_pressure(&points, &samples), vec![0.2, 0.5, 0.9]);
    }

    #[test]
    fn a_point_without_a_sample_nearby_means_no_pressure_at_all() {
        let base = Instant::now();
        let samples = [(at(base, 10), 0.2)];
        assert!(match_pressure(&[at(base, 11), at(base, 500)], &samples).is_empty());
        assert!(
            match_pressure(&[at(base, 11)], &[]).is_empty(),
            "no samples, no pressure"
        );
        assert!(match_pressure(&[], &samples).is_empty());
    }

    #[test]
    fn samples_are_matched_whatever_order_they_arrive_in() {
        let base = Instant::now();
        let samples = [(at(base, 30), 0.9), (at(base, 10), 0.2)];
        assert_eq!(match_pressure(&[at(base, 12)], &samples), vec![0.2]);
    }

    #[test]
    fn valuator_values_follow_the_mask_and_scale_to_the_range() {
        // Axes 0 and 2 are present; axis 2 is the second value.
        let mask = [0b101];
        let values = [10.0, 77.0];
        assert_eq!(axis_value(&mask, &values, 0), Some(10.0));
        assert_eq!(axis_value(&mask, &values, 2), Some(77.0));
        assert_eq!(axis_value(&mask, &values, 1), None);
        assert_eq!(
            axis_value(&[0, 1 << 4], &[3.0], 36),
            Some(3.0),
            "second word"
        );
        assert_eq!(normalise(5.0, 0.0, 10.0), Some(0.5));
        assert_eq!(normalise(20.0, 0.0, 10.0), Some(1.0));
        assert_eq!(normalise(1.0, 4.0, 4.0), None, "an empty range");
    }

    #[test]
    fn samples_are_clamped_and_old_ones_dropped() {
        let base = Instant::now();
        let mut samples = Vec::new();
        push(&mut samples, base, 1.7);
        push(&mut samples, base, f32::NAN);
        assert_eq!(samples, vec![(base, 1.0)], "clamped, and NaN is refused");
        let later = base + KEEP + Duration::from_millis(1);
        push(&mut samples, later, 0.3);
        assert_eq!(samples, vec![(later, 0.3)], "the old sample is dropped");
    }
}
