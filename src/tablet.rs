//! Pen pressure, tilt and the eraser end. Rune reports none of these, so with `OPENDRAW_PRESSURE=1` and an
//! X server (XWayland for a tablet), XInput2 raw events supply them. Pressure and tilt are kept with their
//! arrival time and a pen stroke takes the nearest one for each of its points. The eraser end of a pen is a
//! device of its own: while its tip is down, pointer gestures erase. Off by default, and inert without a pen.
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// A sample this close to a point, in time, belongs to that point.
const MATCH: Duration = Duration::from_millis(40);
/// Samples older than this are dropped, so the buffers stay small.
#[cfg(any(target_os = "linux", test))]
const KEEP: Duration = Duration::from_secs(5);

static PRESSURE: Mutex<Vec<(Instant, f32)>> = Mutex::new(Vec::new());
static TILT: Mutex<Vec<(Instant, [f32; 2])>> = Mutex::new(Vec::new());
/// Whether the eraser end's tip is down, as the last eraser event said.
static ERASER_DOWN: AtomicBool = AtomicBool::new(false);

#[cfg(test)]
thread_local! {
    /// Lets one test say the eraser is down without changing the state that other tests share.
    static ERASER_FOR_TEST: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Whether the environment asked for pressure, tilt and the eraser end. Only Linux reads them, through
/// XInput2, so every other platform reports false and never starts the reader.
#[cfg(target_os = "linux")]
pub fn enabled() -> bool {
    std::env::var_os("OPENDRAW_PRESSURE").is_some_and(|v| v == "1")
}

/// Whether the environment asked for pressure, tilt and the eraser end. Always false off Linux, where no
/// reader exists for them.
#[cfg(not(target_os = "linux"))]
pub fn enabled() -> bool {
    false
}

/// Whether the eraser end of a pen is touching the tablet. Always false without a pen's eraser end.
pub fn eraser_down() -> bool {
    #[cfg(test)]
    if let Some(down) = ERASER_FOR_TEST.with(std::cell::Cell::get) {
        return down;
    }
    ERASER_DOWN.load(Ordering::Relaxed)
}

#[cfg(test)]
pub fn set_eraser_for_test(down: Option<bool>) {
    ERASER_FOR_TEST.with(|c| c.set(down));
}

/// The value for each point, matched by time: one per point, or none when any point has no sample
/// near it (a partial match would put values on the wrong points).
pub fn match_samples<T: Copy>(times: &[Instant], samples: &[(Instant, T)]) -> Vec<T> {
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
            Some(&(when, value)) if gap(when, at) <= MATCH => out.push(value),
            _ => return Vec::new(),
        }
    }
    out
}

fn gap(a: Instant, b: Instant) -> Duration {
    if a > b { a - b } else { b - a }
}

/// The pressure a sample keeps: clamped to 0 to 1. A value that is not finite keeps nothing.
#[cfg(any(target_os = "linux", test))]
fn pressure_value(pressure: f32) -> Option<f32> {
    pressure.is_finite().then(|| pressure.clamp(0.0, 1.0))
}

/// The tilt a sample keeps: each axis clamped to -1 to 1. Any value that is not finite keeps nothing.
#[cfg(any(target_os = "linux", test))]
fn tilt_value(tilt: [f32; 2]) -> Option<[f32; 2]> {
    tilt.iter()
        .all(|c| c.is_finite())
        .then(|| tilt.map(|c| c.clamp(-1.0, 1.0)))
}

#[cfg(any(target_os = "linux", test))]
fn push<T>(samples: &mut Vec<(Instant, T)>, at: Instant, value: T) {
    samples.retain(|(when, _)| at.saturating_duration_since(*when) <= KEEP);
    samples.push((at, value));
}

/// Keeps a pressure sample from the pen.
#[cfg(target_os = "linux")]
pub fn record(at: Instant, pressure: f32) {
    if let (Some(value), Ok(mut samples)) = (pressure_value(pressure), PRESSURE.lock()) {
        push(&mut samples, at, value);
    }
}

/// Keeps a tilt sample from the pen.
#[cfg(target_os = "linux")]
pub fn record_tilt(at: Instant, tilt: [f32; 2]) {
    if let (Some(value), Ok(mut samples)) = (tilt_value(tilt), TILT.lock()) {
        push(&mut samples, at, value);
    }
}

/// The pressure for a stroke's points, from the samples recorded so far.
pub fn pressure_for(times: &[Instant]) -> Vec<f32> {
    let Ok(samples) = PRESSURE.lock() else {
        return Vec::new();
    };
    match_samples(times, &samples)
}

/// The tilt for a stroke's points, from the samples recorded so far. Empty when the tablet never
/// reported tilt for them, so no tilt is invented.
pub fn tilt_for(times: &[Instant]) -> Vec<[f32; 2]> {
    let Ok(samples) = TILT.lock() else {
        return Vec::new();
    };
    match_samples(times, &samples)
}

/// Where a valuator reads from the device's values, given the valuator mask (one bit per axis, 32 to
/// a word) and the values present, in axis order.
#[cfg(any(target_os = "linux", test))]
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
#[cfg(any(target_os = "linux", test))]
pub fn normalise(value: f64, min: f64, max: f64) -> Option<f32> {
    if max.partial_cmp(&min) != Some(std::cmp::Ordering::Greater) || !value.is_finite() {
        return None;
    }
    Some(((value - min) / (max - min)).clamp(0.0, 1.0) as f32)
}

/// A tilt value scaled to -1 to 1, where 0 is upright.
#[cfg(any(target_os = "linux", test))]
pub fn normalise_tilt(value: f64, min: f64, max: f64) -> Option<f32> {
    normalise(value, min, max).map(|t| t * 2.0 - 1.0)
}

/// One axis of an XInput2 device: its number in an event's axis order, and its range.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg(any(target_os = "linux", test))]
pub struct Axis {
    pub number: u16,
    pub min: f64,
    pub max: f64,
}

/// One valuator of an XInput2 device, named by its label atom.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg(any(target_os = "linux", test))]
pub struct Valuator {
    pub label: u32,
    pub axis: Axis,
}

/// An XInput2 device as the pen needs it: its id, its name and its valuators.
#[derive(Clone, Debug, PartialEq)]
#[cfg(any(target_os = "linux", test))]
pub struct Device {
    pub id: u16,
    pub name: String,
    pub valuators: Vec<Valuator>,
}

/// The label atoms of the valuators the pen reports. Atom 0 means the server has no such label.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg(any(target_os = "linux", test))]
pub struct Labels {
    pub pressure: u32,
    pub tilt_x: u32,
    pub tilt_y: u32,
}

/// The pen's tip: its pressure axis, and its tilt axes when the tablet reports both.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg(any(target_os = "linux", test))]
pub struct PenDevice {
    pub id: u16,
    pub pressure: Axis,
    pub tilt: Option<[Axis; 2]>,
}

/// The eraser end of a pen: its device, and its pressure axis when it has one.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg(any(target_os = "linux", test))]
pub struct EraserDevice {
    pub id: u16,
    pub pressure: Option<Axis>,
}

/// The pen and eraser devices among the server's devices.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg(any(target_os = "linux", test))]
pub struct Found {
    pub pen: Option<PenDevice>,
    pub eraser: Option<EraserDevice>,
}

/// Whether an XInput2 device is the eraser end of a pen. The Wacom driver names it "<tablet> Pen
/// eraser", so the name is what identifies it; the Wacom tool-type property is not read.
#[cfg(any(target_os = "linux", test))]
pub fn is_eraser(name: &str) -> bool {
    name.to_ascii_lowercase().contains("eraser")
}

/// Finds the pen (the first device that is not an eraser and has a pressure axis) and the eraser (the
/// first device named as one). Tilt is only taken when both of its axes are there.
#[cfg(any(target_os = "linux", test))]
pub fn find_devices(devices: &[Device], labels: Labels) -> Found {
    let pen = devices
        .iter()
        .filter(|d| !is_eraser(&d.name))
        .find_map(|d| {
            let pressure = axis(d, labels.pressure)?;
            let tilt = match (axis(d, labels.tilt_x), axis(d, labels.tilt_y)) {
                (Some(x), Some(y)) => Some([x, y]),
                _ => None,
            };
            Some(PenDevice {
                id: d.id,
                pressure,
                tilt,
            })
        });
    let eraser = devices
        .iter()
        .find(|d| is_eraser(&d.name))
        .map(|d| EraserDevice {
            id: d.id,
            pressure: axis(d, labels.pressure),
        });
    Found { pen, eraser }
}

/// The axis a device has for a label, when the label exists and the range is not empty.
#[cfg(any(target_os = "linux", test))]
fn axis(device: &Device, label: u32) -> Option<Axis> {
    if label == 0 {
        return None;
    }
    device
        .valuators
        .iter()
        .find(|v| v.label == label && v.axis.max > v.axis.min)
        .map(|v| v.axis)
}

/// What one raw motion event says about the pen: its pressure and tilt, where its mask has them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg(any(target_os = "linux", test))]
pub struct Reading {
    pub pressure: Option<f32>,
    pub tilt: Option<[f32; 2]>,
}

/// Reads the pen's pressure and tilt from a raw motion event's valuator mask and values.
#[cfg(any(target_os = "linux", test))]
pub fn read_pen(pen: &PenDevice, mask: &[u32], values: &[f64]) -> Reading {
    let pressure = scaled(mask, values, pen.pressure);
    let tilt = pen.tilt.and_then(|[x, y]| {
        let tilt_x = signed(mask, values, x)?;
        let tilt_y = signed(mask, values, y)?;
        Some([tilt_x, tilt_y])
    });
    Reading { pressure, tilt }
}

/// Whether the eraser end's tip is down, from its pressure. None when it reports no pressure.
#[cfg(any(target_os = "linux", test))]
pub fn eraser_touching(eraser: &EraserDevice, mask: &[u32], values: &[f64]) -> Option<bool> {
    let pressure = scaled(mask, values, eraser.pressure?)?;
    Some(pressure > 0.0)
}

#[cfg(any(target_os = "linux", test))]
fn scaled(mask: &[u32], values: &[f64], axis: Axis) -> Option<f32> {
    let raw = axis_value(mask, values, u32::from(axis.number))?;
    normalise(raw, axis.min, axis.max)
}

#[cfg(any(target_os = "linux", test))]
fn signed(mask: &[u32], values: &[f64], axis: Axis) -> Option<f32> {
    let raw = axis_value(mask, values, u32::from(axis.number))?;
    normalise_tilt(raw, axis.min, axis.max)
}

/// Starts reading the pen and its eraser end from X11 on a thread. Returns false when there is no X
/// server, or no pen and no eraser; the app then runs exactly as before.
#[cfg(target_os = "linux")]
pub fn start() -> bool {
    use x11rb::connection::Connection;
    use x11rb::protocol::Event;
    use x11rb::protocol::xinput::{self, ConnectionExt as _};

    let Ok((conn, screen)) = x11rb::connect(None) else {
        return false;
    };
    let root = conn.setup().roots[screen].root;
    let labels = Labels {
        pressure: atom(&conn, b"Abs Pressure"),
        tilt_x: atom(&conn, b"Abs Tilt X"),
        tilt_y: atom(&conn, b"Abs Tilt Y"),
    };
    let Ok(Ok(reply)) = conn
        .xinput_xi_query_device(xinput::Device::ALL)
        .map(|c| c.reply())
    else {
        return false;
    };
    let devices: Vec<Device> = reply
        .infos
        .iter()
        .map(|info| Device {
            id: info.deviceid,
            name: String::from_utf8_lossy(&info.name).into_owned(),
            valuators: info
                .classes
                .iter()
                .filter_map(|class| match &class.data {
                    xinput::DeviceClassData::Valuator(v) => Some(Valuator {
                        label: v.label,
                        axis: Axis {
                            number: v.number,
                            min: fixed(&v.min),
                            max: fixed(&v.max),
                        },
                    }),
                    _ => None,
                })
                .collect(),
        })
        .collect();
    let found = find_devices(&devices, labels);
    if found.pen.is_none() && found.eraser.is_none() {
        return false;
    }
    // Raw motion carries the pen's axes; raw button events say when the eraser tip goes down.
    let wanted = u32::from(xinput::XIEventMask::RAW_MOTION)
        | u32::from(xinput::XIEventMask::RAW_BUTTON_PRESS)
        | u32::from(xinput::XIEventMask::RAW_BUTTON_RELEASE);
    let mask = xinput::EventMask {
        deviceid: xinput::Device::ALL.into(),
        mask: vec![xinput::XIEventMask::from(wanted)],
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
    let (pen, eraser) = (found.pen, found.eraser);
    std::thread::spawn(move || {
        while let Ok(event) = conn.wait_for_event() {
            let now = Instant::now();
            match event {
                Event::XinputRawMotion(motion) => {
                    let values: Vec<f64> = motion.axisvalues.iter().map(fixed).collect();
                    if let Some(pen) = pen.filter(|p| p.id == motion.deviceid) {
                        let reading = read_pen(&pen, &motion.valuator_mask, &values);
                        if let Some(pressure) = reading.pressure {
                            record(now, pressure);
                        }
                        if let Some(tilt) = reading.tilt {
                            record_tilt(now, tilt);
                        }
                    } else if let Some(eraser) = eraser.filter(|e| e.id == motion.deviceid)
                        && let Some(down) = eraser_touching(&eraser, &motion.valuator_mask, &values)
                    {
                        ERASER_DOWN.store(down, Ordering::Relaxed);
                    }
                }
                Event::XinputRawButtonPress(button)
                    if eraser.is_some_and(|e| e.id == button.deviceid) =>
                {
                    ERASER_DOWN.store(true, Ordering::Relaxed);
                }
                Event::XinputRawButtonRelease(button)
                    if eraser.is_some_and(|e| e.id == button.deviceid) =>
                {
                    ERASER_DOWN.store(false, Ordering::Relaxed);
                }
                _ => {}
            }
        }
        // The connection is gone, so no release will come: the eraser is no longer known to be down.
        ERASER_DOWN.store(false, Ordering::Relaxed);
    });
    true
}

/// Off Linux there is no XInput2 to read, so the reader never starts and the app runs as before.
#[cfg(not(target_os = "linux"))]
pub fn start() -> bool {
    false
}

/// The server's id for an atom name, or 0 when it cannot be had.
#[cfg(target_os = "linux")]
fn atom(conn: &x11rb::rust_connection::RustConnection, name: &[u8]) -> u32 {
    use x11rb::protocol::xproto::ConnectionExt as _;
    conn.intern_atom(false, name)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .map_or(0, |reply| reply.atom)
}

#[cfg(target_os = "linux")]
fn fixed(value: &x11rb::protocol::xinput::Fp3232) -> f64 {
    f64::from(value.integral) + f64::from(value.frac) / 4_294_967_296.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(base: Instant, ms: u64) -> Instant {
        base + Duration::from_millis(ms)
    }

    fn axis(number: u16, min: f64, max: f64) -> Axis {
        Axis { number, min, max }
    }

    fn valuator(label: u32, number: u16, min: f64, max: f64) -> Valuator {
        Valuator {
            label,
            axis: axis(number, min, max),
        }
    }

    const LABELS: Labels = Labels {
        pressure: 10,
        tilt_x: 11,
        tilt_y: 12,
    };

    #[test]
    fn points_take_the_pressure_of_the_nearest_sample_in_time() {
        let base = Instant::now();
        let samples = [
            (at(base, 10), 0.2),
            (at(base, 20), 0.5),
            (at(base, 30), 0.9),
        ];
        let points = [at(base, 9), at(base, 21), at(base, 29)];
        assert_eq!(match_samples(&points, &samples), vec![0.2, 0.5, 0.9]);
    }

    #[test]
    fn a_point_without_a_sample_nearby_means_no_value_at_all() {
        let base = Instant::now();
        let samples = [(at(base, 10), 0.2)];
        assert!(match_samples(&[at(base, 11), at(base, 500)], &samples).is_empty());
        assert!(
            match_samples(&[at(base, 11)], &[] as &[(Instant, f32)]).is_empty(),
            "no samples, no pressure"
        );
        assert!(match_samples(&[], &samples).is_empty());
    }

    #[test]
    fn samples_are_matched_whatever_order_they_arrive_in() {
        let base = Instant::now();
        let samples = [(at(base, 30), 0.9), (at(base, 10), 0.2)];
        assert_eq!(match_samples(&[at(base, 12)], &samples), vec![0.2]);
    }

    #[test]
    fn tilt_is_matched_to_points_like_pressure_and_is_never_invented() {
        let base = Instant::now();
        let samples = [(at(base, 10), [0.5, -0.25]), (at(base, 20), [0.0, 1.0])];
        assert_eq!(
            match_samples(&[at(base, 9), at(base, 21)], &samples),
            vec![[0.5, -0.25], [0.0, 1.0]]
        );
        assert!(
            match_samples(&[at(base, 9)], &[] as &[(Instant, [f32; 2])]).is_empty(),
            "no tilt reported, no tilt"
        );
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
    fn tilt_scales_to_minus_one_to_one_with_upright_at_zero() {
        assert_eq!(normalise_tilt(-90.0, -90.0, 90.0), Some(-1.0));
        assert_eq!(normalise_tilt(0.0, -90.0, 90.0), Some(0.0));
        assert_eq!(normalise_tilt(90.0, -90.0, 90.0), Some(1.0));
        assert_eq!(normalise_tilt(400.0, -90.0, 90.0), Some(1.0), "clamped");
        assert_eq!(normalise_tilt(f64::NAN, -90.0, 90.0), None);
    }

    #[test]
    fn samples_are_clamped_and_old_ones_dropped() {
        assert_eq!(pressure_value(1.7), Some(1.0));
        assert_eq!(pressure_value(f32::NAN), None, "NaN is refused");
        assert_eq!(tilt_value([2.0, -3.0]), Some([1.0, -1.0]));
        assert_eq!(tilt_value([f32::INFINITY, 0.0]), None);
        let base = Instant::now();
        let mut samples = vec![(base, 1.0)];
        let later = base + KEEP + Duration::from_millis(1);
        push(&mut samples, later, 0.3);
        assert_eq!(samples, vec![(later, 0.3)], "the old sample is dropped");
    }

    /// A stylus with pressure, tilt and an unlabelled valuator, an eraser end with pressure, and a
    /// mouse with nothing the pen needs.
    fn tablet() -> Vec<Device> {
        vec![
            Device {
                id: 2,
                name: "Wacom Intuos Pro Pen stylus".into(),
                valuators: vec![
                    valuator(10, 0, 0.0, 2047.0),
                    valuator(11, 2, -90.0, 90.0),
                    valuator(12, 3, -90.0, 90.0),
                    valuator(0, 4, 0.0, 9.0),
                ],
            },
            Device {
                id: 3,
                name: "Wacom Intuos Pro Pen eraser".into(),
                valuators: vec![valuator(10, 0, 0.0, 2047.0)],
            },
            Device {
                id: 4,
                name: "Logitech Mouse".into(),
                valuators: vec![valuator(20, 0, 0.0, 100.0)],
            },
        ]
    }

    #[test]
    fn the_pen_has_pressure_and_tilt_and_the_eraser_is_a_device_of_its_own() {
        let found = find_devices(&tablet(), LABELS);
        let pen = found.pen.expect("the stylus has a pressure axis");
        assert_eq!(pen.id, 2);
        assert_eq!(pen.pressure, axis(0, 0.0, 2047.0));
        assert_eq!(pen.tilt, Some([axis(2, -90.0, 90.0), axis(3, -90.0, 90.0)]));
        let eraser = found.eraser.expect("the eraser is named as one");
        assert_eq!(eraser.id, 3);
        assert_eq!(eraser.pressure, Some(axis(0, 0.0, 2047.0)));
    }

    #[test]
    fn the_pen_is_never_the_eraser_even_when_the_eraser_is_listed_first() {
        let mut devices = tablet();
        devices.swap(0, 1);
        let found = find_devices(&devices, LABELS);
        assert_eq!(found.pen.map(|p| p.id), Some(2));
        assert_eq!(found.eraser.map(|e| e.id), Some(3));
    }

    #[test]
    fn tilt_is_taken_only_when_both_axes_exist() {
        let mut devices = tablet();
        devices[0].valuators.retain(|v| v.label != 12);
        let pen = find_devices(&devices, LABELS)
            .pen
            .expect("pressure is there");
        assert_eq!(pen.tilt, None, "one tilt axis is no tilt");
    }

    #[test]
    fn a_tablet_without_tilt_or_eraser_reports_only_what_it_has() {
        let devices = vec![Device {
            id: 7,
            name: "Pen".into(),
            valuators: vec![valuator(10, 0, 0.0, 100.0)],
        }];
        let found = find_devices(&devices, LABELS);
        assert_eq!(found.pen.map(|p| p.tilt), Some(None));
        assert_eq!(found.eraser, None, "no eraser device, no eraser end");
    }

    #[test]
    fn nothing_found_when_no_device_has_a_pressure_or_eraser_axis() {
        assert_eq!(find_devices(&[], LABELS), Found::default());
        let mouse = [tablet().remove(2)];
        assert_eq!(find_devices(&mouse, LABELS), Found::default());
        assert_eq!(
            find_devices(
                &tablet(),
                Labels {
                    pressure: 0,
                    ..LABELS
                }
            )
            .pen,
            None,
            "atom 0 is no label"
        );
    }

    #[test]
    fn eraser_names_are_recognised_whatever_their_case() {
        assert!(is_eraser("Wacom Intuos Pro Pen eraser"));
        assert!(is_eraser("HUION PEN ERASER"));
        assert!(!is_eraser("Wacom Intuos Pro Pen stylus"));
        assert!(!is_eraser(""));
    }

    #[test]
    fn a_pen_motion_gives_its_pressure_and_tilt_where_the_mask_has_them() {
        let pen = find_devices(&tablet(), LABELS).pen.expect("pen");
        // Axes 0 (pressure), 2 and 3 (tilt) are present; the values come in that order.
        let mask = [0b1101];
        let values = [1023.5, 45.0, -90.0];
        let reading = read_pen(&pen, &mask, &values);
        assert!((reading.pressure.expect("pressure") - 0.5).abs() < 1e-3);
        assert_eq!(reading.tilt, Some([0.5, -1.0]));
    }

    #[test]
    fn a_motion_without_tilt_in_its_mask_reports_none_not_zero() {
        let pen = find_devices(&tablet(), LABELS).pen.expect("pen");
        let reading = read_pen(&pen, &[0b1], &[2047.0]);
        assert_eq!(reading.pressure, Some(1.0));
        assert_eq!(reading.tilt, None, "tilt is never invented");
    }

    #[test]
    fn the_eraser_is_down_while_its_pressure_is_above_zero() {
        let eraser = find_devices(&tablet(), LABELS).eraser.expect("eraser");
        assert_eq!(eraser_touching(&eraser, &[0b1], &[0.0]), Some(false));
        assert_eq!(eraser_touching(&eraser, &[0b1], &[300.0]), Some(true));
        let no_pressure = EraserDevice {
            id: 3,
            pressure: None,
        };
        assert_eq!(
            eraser_touching(&no_pressure, &[0b1], &[300.0]),
            None,
            "without a pressure axis, the button events decide"
        );
    }

    #[test]
    fn the_eraser_is_inert_without_a_pen_or_its_eraser_end() {
        assert!(!eraser_down(), "nothing has pressed the eraser");
        set_eraser_for_test(Some(true));
        assert!(eraser_down());
        set_eraser_for_test(None);
        assert!(!eraser_down());
    }
}
