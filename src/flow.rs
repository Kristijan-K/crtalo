//! Animated particles along connectors. Pure: positions are a function of the path, the flow
//! settings and the flow's local time, so the editor, presentation, replay and video all agree.
use crate::geometry::Point;
use crate::scene::{Flow, FlowDirection, FlowLook};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

/// The most particles one connector may draw in a frame.
pub const MAX_PARTICLES: usize = 400;

/// When a connector's flow is running at document time `t`, and its local flow time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FlowClock<'a> {
    /// The editor: flow time is simply `t` (seconds since the editor started animating), ignoring
    /// the connector's scenes and delay.
    Always,
    /// Presentations and scene replays: `(scene id, start, end)` for every scene on the timeline.
    Scenes { starts: &'a [(String, f32, f32)] },
    /// Document replays: seconds at which this connector finished being drawn.
    DrawnAt(f32),
    /// Document replays keyed by connector id: each connector starts once its own pen reveal
    /// has finished (missing or hidden connectors start at zero), then waits its `delay`.
    Replay { drawn_at: &'a HashMap<String, f32> },
}

/// A connector's visible shaft, prepared for binary-search lookup along its length.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FlowPath {
    pub points: Vec<Point>,
    pub cumulative: Vec<f32>,
    pub length: f32,
}

impl FlowPath {
    pub fn new(shaft: &[Point]) -> Self {
        let points = shaft.to_vec();
        let mut cumulative = Vec::with_capacity(points.len());
        let mut length = 0.0_f32;
        for (index, point) in points.iter().enumerate() {
            if index > 0 {
                let previous = points[index - 1];
                let distance = (point[0] - previous[0]).hypot(point[1] - previous[1]);
                if distance.is_finite() && distance > 0.0 {
                    length += distance;
                }
            }
            cumulative.push(length);
        }
        let length = if length.is_finite() { length } else { 0.0 };
        Self {
            points,
            cumulative,
            length,
        }
    }

    /// The point and tangent angle (radians) `s` world units along the path.
    pub fn at(&self, s: f32) -> (Point, f32) {
        if self.points.is_empty() {
            return ([0.0, 0.0], 0.0);
        }
        if self.points.len() == 1 || self.length <= 0.0 || !self.length.is_finite() {
            return (self.points[0], 0.0);
        }
        let s = if s.is_finite() {
            s.clamp(0.0, self.length)
        } else {
            0.0
        };
        if s >= self.length {
            let end = *self.points.last().unwrap_or(&[0.0, 0.0]);
            return (end, self.angle_before(self.points.len() - 1));
        }
        let hi = self.cumulative.partition_point(|&c| c <= s);
        if hi == 0 {
            return (self.points[0], self.angle_after(0));
        }
        if hi >= self.points.len() {
            let end = *self.points.last().unwrap_or(&[0.0, 0.0]);
            return (end, self.angle_before(self.points.len() - 1));
        }
        let lo = hi - 1;
        let span = self.cumulative[hi] - self.cumulative[lo];
        let a = self.points[lo];
        let b = self.points[hi];
        if span <= 0.0 {
            return (a, 0.0);
        }
        let k = ((s - self.cumulative[lo]) / span).clamp(0.0, 1.0);
        let point = [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k];
        let angle = (b[1] - a[1]).atan2(b[0] - a[0]);
        (point, angle)
    }

    fn angle_after(&self, start: usize) -> f32 {
        for index in start..self.points.len().saturating_sub(1) {
            let a = self.points[index];
            let b = self.points[index + 1];
            if a != b {
                return (b[1] - a[1]).atan2(b[0] - a[0]);
            }
        }
        0.0
    }

    fn angle_before(&self, end: usize) -> f32 {
        for index in (1..=end.min(self.points.len().saturating_sub(1))).rev() {
            let a = self.points[index - 1];
            let b = self.points[index];
            if a != b {
                return (b[1] - a[1]).atan2(b[0] - a[0]);
            }
        }
        0.0
    }
}

/// One particle (or the short segment of a dash) at one instant.
#[derive(Clone, Debug, PartialEq)]
pub struct Particle {
    pub at: Point,
    pub angle: f32,
    pub radius: f32,
    pub alpha: f32,
    pub dash: Option<(Point, Point)>,
}

/// The particles of one connector at `seconds` of flow time (time since this flow started).
/// Deterministic; never allocates more than MAX_PARTICLES.
pub fn particles(path: &FlowPath, flow: &Flow, stroke_width: f32, seconds: f32) -> Vec<Particle> {
    if path.length <= 0.0 || !path.length.is_finite() || path.points.len() < 2 {
        return Vec::new();
    }
    let speed = if flow.speed.is_finite() && flow.speed > 0.0 {
        flow.speed
    } else {
        0.0
    };
    let stroke_width = if stroke_width.is_finite() && stroke_width > 0.0 {
        stroke_width
    } else {
        0.0
    };
    let radius = flow.size.max(0.0) * stroke_width / 2.0;

    if flow.look == FlowLook::Pulse {
        let period = path.length / speed.max(f32::EPSILON);
        let cycle = period + 0.4;
        let local = if seconds.is_finite() {
            seconds.rem_euclid(cycle)
        } else {
            0.0
        };
        let s = if local <= period {
            (local / period).clamp(0.0, 1.0) * path.length
        } else {
            path.length
        };
        let spacing = flow.spacing.max(0.001);
        let (at, angle) = path.at(s);
        return vec![Particle {
            at,
            angle,
            radius,
            alpha: fade(s, path.length, spacing),
            dash: None,
        }];
    }

    let streams = if flow.direction == FlowDirection::Both {
        2
    } else {
        1
    };
    let per_particle = if flow.look == FlowLook::Comet { 5 } else { 1 };
    let base_cap = (MAX_PARTICLES / (streams * per_particle)).max(1) as f32;
    let configured_spacing = if flow.spacing.is_finite() && flow.spacing > 0.0 {
        flow.spacing
    } else {
        36.0
    };
    // Raise spacing when the connector is so long and the spacing so small that the count would
    // pass MAX_PARTICLES.
    let spacing = configured_spacing.max(path.length / base_cap);
    let phase = if seconds.is_finite() {
        (seconds * speed).rem_euclid(spacing)
    } else {
        0.0
    };
    let mut out = Vec::with_capacity(per_particle.min(MAX_PARTICLES));
    for stream in 0..streams {
        let offset = if stream == 0 { 0.0 } else { spacing * 0.5 };
        let stream_phase = (phase + offset).rem_euclid(spacing);
        let reverse = flow.direction == FlowDirection::Reverse
            || (flow.direction == FlowDirection::Both && stream == 1);
        let sign = if reverse { -1.0 } else { 1.0 };
        let mut k = 0_u32;
        loop {
            let s = stream_phase + k as f32 * spacing;
            if s >= path.length {
                break;
            }
            let coord = if reverse { path.length - s } else { s };
            let (point, angle) = path.at(coord);
            let alpha = fade(coord, path.length, spacing);
            match flow.look {
                FlowLook::Dots => {
                    out.push(Particle {
                        at: point,
                        angle,
                        radius,
                        alpha,
                        dash: None,
                    });
                }
                FlowLook::Comet => {
                    out.push(Particle {
                        at: point,
                        angle,
                        radius,
                        alpha,
                        dash: None,
                    });
                    let step = spacing * 0.06;
                    for tail in 1..=4 {
                        let tail_coord = coord - sign * step * tail as f32;
                        if tail_coord < 0.0 || tail_coord > path.length {
                            continue;
                        }
                        let (tail_at, tail_angle) = path.at(tail_coord);
                        let tail_alpha = match tail {
                            1 => 0.8,
                            2 => 0.8 - (0.65 / 3.0),
                            3 => 0.8 - (0.65 / 3.0) * 2.0,
                            _ => 0.15,
                        };
                        out.push(Particle {
                            at: tail_at,
                            angle: tail_angle,
                            radius,
                            alpha: tail_alpha * fade(tail_coord, path.length, spacing),
                            dash: None,
                        });
                    }
                }
                FlowLook::Dashes => {
                    let dash_len = spacing * 0.45;
                    let end_coord = (coord + sign * dash_len).clamp(0.0, path.length);
                    let (end, _) = path.at(end_coord);
                    out.push(Particle {
                        at: point,
                        angle,
                        radius,
                        alpha,
                        dash: Some((point, end)),
                    });
                }
                FlowLook::Pulse => unreachable!(),
            }
            if out.len() >= MAX_PARTICLES {
                break;
            }
            k += 1;
        }
        if out.len() >= MAX_PARTICLES {
            break;
        }
    }
    out.truncate(MAX_PARTICLES);
    out
}

fn fade(coord: f32, length: f32, spacing: f32) -> f32 {
    let half = (spacing * 0.5).max(f32::EPSILON);
    let from_start = coord.max(0.0);
    let from_end = (length - coord).max(0.0);
    (from_start.min(from_end) / half).clamp(0.0, 1.0)
}

/// When a connector's flow is running at document time `t`, and its local flow time.
pub fn flow_time(flow: &Flow, clock: &FlowClock, t: f32) -> Option<f32> {
    flow_time_at(None, flow, clock, t)
}

/// Like [`flow_time`], naming the connector whose flow is sampled. A [`FlowClock::Replay`] uses
/// the connector's own reveal time from its plan; other clocks ignore the id.
pub fn flow_time_for(id: &str, flow: &Flow, clock: &FlowClock, t: f32) -> Option<f32> {
    flow_time_at(Some(id), flow, clock, t)
}

fn flow_time_at(id: Option<&str>, flow: &Flow, clock: &FlowClock, t: f32) -> Option<f32> {
    match clock {
        FlowClock::Always => Some(t),
        FlowClock::DrawnAt(drawn_at) => {
            let start = drawn_at + flow.delay;
            (t >= start).then_some(t - start)
        }
        FlowClock::Replay { drawn_at } => {
            let drawn = id.and_then(|id| drawn_at.get(id).copied()).unwrap_or(0.0);
            let start = drawn + flow.delay;
            (t >= start).then_some(t - start)
        }
        FlowClock::Scenes { starts } => {
            if flow.scenes.is_empty() {
                let start = flow.delay;
                return (t >= start).then_some(t - start);
            }
            let current = starts.iter().find(|(id, start, end)| {
                flow.scenes.iter().any(|scene| scene == id) && t >= *start && t < *end
            });
            current.and_then(|(_, start, _)| {
                let begin = *start + flow.delay;
                (t >= begin).then_some(t - begin)
            })
        }
    }
}

/// A stable hash of everything in a flow that changes what is drawn (never time).
pub fn hash_flow(flow: &Flow, state: &mut impl Hasher) {
    flow.look.name().hash(state);
    flow.speed.to_bits().hash(state);
    flow.spacing.to_bits().hash(state);
    flow.direction.name().hash(state);
    flow.color.hash(state);
    flow.size.to_bits().hash(state);
    flow.scenes.hash(state);
    flow.delay.to_bits().hash(state);
}

/// Hashes an optional flow, with a tag so absence differs from any present flow.
pub fn hash_optional_flow(flow: Option<&Flow>, state: &mut impl Hasher) {
    match flow {
        Some(flow) => {
            true.hash(state);
            hash_flow(flow, state);
        }
        None => false.hash(state),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Flow, FlowDirection, FlowLook};

    fn elbow() -> FlowPath {
        FlowPath::new(&[[0.0, 0.0], [100.0, 0.0], [100.0, 100.0]])
    }

    fn flow(spacing: f32) -> Flow {
        Flow {
            spacing,
            ..Flow::default()
        }
    }

    #[test]
    fn particles_are_spaced_evenly_along_an_elbow_path() {
        let path = elbow();
        assert_eq!(path.length, 200.0);
        let particles = particles(&path, &flow(40.0), 2.0, 0.0);
        let positions: Vec<Point> = particles
            .iter()
            .filter(|p| p.alpha > 0.0)
            .map(|p| p.at)
            .collect();
        assert_eq!(positions.len(), 4);
        assert!((positions[0][0] - 40.0).abs() < 0.01);
        assert!((positions[1][0] - 80.0).abs() < 0.01);
        assert!((positions[2][0] - 100.0).abs() < 0.01 && (positions[2][1] - 20.0).abs() < 0.01);
        assert!((positions[3][0] - 100.0).abs() < 0.01 && (positions[3][1] - 60.0).abs() < 0.01);
        // A particle on the vertical leg points down (angle pi/2).
        let last = particles.last().unwrap();
        assert!((last.at[0] - 100.0).abs() < 0.01);
        assert!((last.angle - std::f32::consts::FRAC_PI_2).abs() < 0.01);
    }

    #[test]
    fn particles_never_pass_the_arrowhead() {
        let path = FlowPath::new(&[[0.0, 0.0], [90.0, 0.0]]);
        let flow = Flow {
            look: FlowLook::Dashes,
            ..Flow::default()
        };
        for step in 0..100 {
            let t = step as f32 * 0.137;
            for particle in particles(&path, &flow, 2.0, t) {
                assert!(particle.at[0] >= -0.001 && particle.at[0] <= 90.001);
                if let Some((start, end)) = particle.dash {
                    assert!(start[0] >= -0.001 && start[0] <= 90.001);
                    assert!(end[0] >= -0.001 && end[0] <= 90.001);
                }
            }
        }
    }

    #[test]
    fn reverse_mirrors_forward() {
        let path = elbow();
        let forward = Flow {
            direction: FlowDirection::Forward,
            ..flow(30.0)
        };
        let reverse = Flow {
            direction: FlowDirection::Reverse,
            ..forward.clone()
        };
        let fwd = particles(&path, &forward, 2.0, 1.25);
        let rev = particles(&path, &reverse, 2.0, 1.25);
        assert_eq!(fwd.len(), rev.len());
        for (f, r) in fwd.iter().zip(rev.iter()) {
            // Distance along the elbow path of the forward particle.
            let coord = if f.at[1] <= 0.0 {
                f.at[0]
            } else {
                100.0 + f.at[1]
            };
            let mirrored = path.at(path.length - coord).0;
            assert!((mirrored[0] - r.at[0]).abs() < 0.01);
            assert!((mirrored[1] - r.at[1]).abs() < 0.01);
        }
    }

    #[test]
    fn phase_is_continuous_across_a_segment_boundary() {
        let path = FlowPath::new(&[[0.0, 0.0], [500.0, 0.0]]);
        let flow = flow(36.0);
        let before: Vec<Point> = particles(&path, &flow, 2.0, 9.9999)
            .into_iter()
            .filter(|p| p.alpha > 0.0)
            .map(|p| p.at)
            .collect();
        let after: Vec<Point> = particles(&path, &flow, 2.0, 10.0)
            .into_iter()
            .filter(|p| p.alpha > 0.0)
            .map(|p| p.at)
            .collect();
        assert_eq!(before.len(), after.len());
        for (a, b) in before.iter().zip(after.iter()) {
            assert!((a[0] - b[0]).abs() < 0.05, "{a:?} vs {b:?}");
        }
    }

    #[test]
    fn the_particle_count_is_capped() {
        let path = FlowPath::new(&[[0.0, 0.0], [1_000_000.0, 0.0]]);
        for look in [FlowLook::Dots, FlowLook::Dashes, FlowLook::Comet] {
            for direction in [FlowDirection::Forward, FlowDirection::Both] {
                let flow = Flow {
                    look,
                    direction,
                    spacing: 8.0,
                    ..Flow::default()
                };
                let out = particles(&path, &flow, 2.0, 0.3);
                assert!(out.len() <= MAX_PARTICLES, "{}", out.len());
                assert!(!out.is_empty());
            }
        }
        let mut pulse = flow(36.0);
        pulse.look = FlowLook::Pulse;
        assert_eq!(particles(&path, &pulse, 2.0, 1.0).len(), 1);
    }

    #[test]
    fn a_zero_length_path_has_no_particles() {
        let path = FlowPath::new(&[[5.0, 5.0], [5.0, 5.0]]);
        assert_eq!(path.length, 0.0);
        assert!(particles(&path, &flow(36.0), 2.0, 1.0).is_empty());
        assert!(particles(&FlowPath::new(&[]), &flow(36.0), 2.0, 1.0).is_empty());
    }

    #[test]
    fn flow_time_waits_for_its_scene_and_delay() {
        let starts = vec![("s1".to_string(), 0.0, 2.0), ("s2".to_string(), 2.0, 5.0)];
        let clock = FlowClock::Scenes { starts: &starts };
        let mut flow = flow(36.0);
        flow.scenes = vec!["s2".into()];
        flow.delay = 0.5;
        assert_eq!(flow_time(&flow, &clock, 1.0), None);
        assert_eq!(flow_time(&flow, &clock, 2.2), None);
        assert_eq!(flow_time(&flow, &clock, 3.0), Some(0.5));
        assert_eq!(flow_time(&flow, &clock, 5.5), None);
        flow.scenes.clear();
        assert_eq!(flow_time(&flow, &clock, 1.0), Some(0.5));
        assert_eq!(flow_time(&flow, &FlowClock::DrawnAt(2.0), 2.25), None);
        assert_eq!(flow_time(&flow, &FlowClock::DrawnAt(2.0), 3.0), Some(0.5));
        assert_eq!(flow_time(&flow, &FlowClock::Always, 1.0), Some(1.0));
    }

    #[test]
    fn replay_clock_waits_for_each_connectors_own_reveal() {
        let mut drawn = HashMap::new();
        drawn.insert("first".to_string(), 1.0);
        drawn.insert("second".to_string(), 3.0);
        let clock = FlowClock::Replay { drawn_at: &drawn };
        let mut flow = flow(36.0);
        flow.delay = 0.5;
        assert_eq!(flow_time_for("first", &flow, &clock, 1.25), None);
        assert_eq!(flow_time_for("first", &flow, &clock, 1.5), Some(0.0));
        assert_eq!(flow_time_for("first", &flow, &clock, 2.0), Some(0.5));
        assert_eq!(flow_time_for("second", &flow, &clock, 2.0), None);
        assert_eq!(flow_time_for("second", &flow, &clock, 3.5), Some(0.0));
        // A connector with no recorded reveal starts at delay from the beginning.
        assert_eq!(flow_time_for("missing", &flow, &clock, 0.25), None);
        assert_eq!(flow_time_for("missing", &flow, &clock, 0.5), Some(0.0));
    }

    #[test]
    fn pulse_traverses_then_pauses() {
        let path = FlowPath::new(&[[0.0, 0.0], [90.0, 0.0]]);
        let mut flow = flow(36.0);
        flow.look = FlowLook::Pulse;
        flow.speed = 90.0;
        let quarter = particles(&path, &flow, 2.0, 0.25);
        assert_eq!(quarter.len(), 1);
        assert!((quarter[0].at[0] - 22.5).abs() < 0.01);
        let paused = particles(&path, &flow, 2.0, 1.2);
        assert_eq!(paused.len(), 1);
        assert!((paused[0].at[0] - 90.0).abs() < 0.01);
        let again = particles(&path, &flow, 2.0, 1.4 + 0.25);
        assert!((again[0].at[0] - 22.5).abs() < 0.01);
    }

    #[test]
    fn flow_hash_changes_with_its_settings_but_not_time() {
        use std::collections::hash_map::DefaultHasher;
        let hash = |flow: &Flow| {
            let mut h = DefaultHasher::new();
            hash_flow(flow, &mut h);
            h.finish()
        };
        let base = flow(36.0);
        let mut changed = base.clone();
        changed.delay = 1.0;
        assert_ne!(hash(&base), hash(&changed));
        assert_eq!(hash(&base), hash(&base.clone()));
    }
}
