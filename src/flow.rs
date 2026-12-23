//! Animated particles along connectors. Pure: positions are a function of the path, the flow
//! settings and the flow's local time, so the editor, presentation, replay and video all agree.
use crate::geometry::Point;
use crate::scene::{Effect, Flow, FlowDirection, FlowLook};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

/// The most particles one connector may draw in a frame.
pub const MAX_PARTICLES: usize = 400;
/// The most primitives one connector may draw in a frame.
pub const MAX_FLOW_PRIMITIVES: usize = 400;
/// The most vertices one connector may emit in a frame.
pub const MAX_FLOW_VERTICES: usize = 4_096;

/// Number of polygon segments used to approximate a circle primitive.
const CIRCLE_SEGMENTS: usize = 10;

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

    /// Sample a polyline along the path from `s0` to `s1` (in world arc-length units), preserving
    /// intermediate vertices so elbow corners remain crisp. Handles both `s0 <= s1` and `s0 > s1`.
    pub fn sample_polyline(&self, s0: f32, s1: f32, step: f32) -> Vec<Point> {
        if self.points.is_empty() || self.length <= 0.0 || !self.length.is_finite() {
            return Vec::new();
        }
        let s0 = if s0.is_finite() {
            s0.clamp(0.0, self.length)
        } else {
            0.0
        };
        let s1 = if s1.is_finite() {
            s1.clamp(0.0, self.length)
        } else {
            0.0
        };
        if (s1 - s0).abs() <= 1e-5 {
            return vec![self.at(s0).0];
        }
        let (lo_s, hi_s, reversed) = if s0 <= s1 {
            (s0, s1, false)
        } else {
            (s1, s0, true)
        };
        let step = if step.is_finite() && step > 0.0 {
            step
        } else {
            f32::INFINITY
        };
        // Collect strictly increasing stops in [lo_s, hi_s] including original vertices.
        let mut stops = vec![lo_s];
        for (idx, &c) in self.cumulative.iter().enumerate() {
            if c > lo_s + 1e-4 && c < hi_s - 1e-4 && idx < self.points.len() {
                stops.push(c);
            }
        }
        stops.push(hi_s);

        let mut out: Vec<Point> = Vec::with_capacity(stops.len());
        let push_unique = |vec: &mut Vec<Point>, p: Point| {
            if let Some(last) = vec.last()
                && (last[0] - p[0]).hypot(last[1] - p[1]) <= 1e-4
            {
                return;
            }
            vec.push(p);
        };

        for pair in stops.windows(2) {
            let a_s = pair[0];
            let b_s = pair[1];
            push_unique(&mut out, self.at(a_s).0);
            let span = b_s - a_s;
            if span > step {
                let segments = ((span / step).ceil() as usize).min(64);
                for k in 1..segments {
                    let s = a_s + span * (k as f32 / segments as f32);
                    push_unique(&mut out, self.at(s).0);
                }
            }
        }
        push_unique(&mut out, self.at(hi_s).0);

        if reversed {
            out.reverse();
        }
        out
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

/// A single draw primitive produced by the flow or effect engines in world coordinates.
#[derive(Clone, Debug, PartialEq)]
pub enum FlowPrimitive {
    /// Filled disc in world coordinates.
    Circle {
        at: Point,
        radius: f32,
        alpha: f32,
        t_color: f32,
    },
    /// Round-capped polyline following the curve (world coords).
    Polyline {
        points: Vec<Point>,
        width: f32,
        alpha: f32,
        t_color: f32,
    },
    /// Filled closed polygon (used for tapered beams & variable-width surges).
    Polygon {
        points: Vec<Point>,
        alpha: f32,
        t_color: f32,
    },
}

fn primitive_vertices(primitive: &FlowPrimitive) -> usize {
    match primitive {
        FlowPrimitive::Circle { .. } => CIRCLE_SEGMENTS,
        FlowPrimitive::Polyline { points, .. } | FlowPrimitive::Polygon { points, .. } => {
            points.len()
        }
    }
}

/// Sinusoidal thickness multiplier from `flow.width_pulse` (`0.0..=1.0`).
/// At `1.0`, modulates smoothly within `[0.5, 1.5]`.
pub fn width_scale(flow: &Flow, coord: f32, seconds: f32) -> f32 {
    if !flow.width_pulse.is_finite() || flow.width_pulse <= 0.0 {
        return 1.0;
    }
    let seconds = if seconds.is_finite() { seconds } else { 0.0 };
    let coord = if coord.is_finite() { coord } else { 0.0 };
    let phase = seconds * std::f32::consts::TAU * 1.5 - coord * 0.03;
    1.0 + 0.5 * flow.width_pulse.clamp(0.0, 1.0) * phase.sin()
}

fn t_color_at(coord: f32, length: f32) -> f32 {
    if length <= 0.0 || !length.is_finite() || !coord.is_finite() {
        0.0
    } else {
        (coord / length).clamp(0.0, 1.0)
    }
}

/// Build a closed variable-width ribbon polygon centered at `coord` along `path`.
fn surge_polygon(
    path: &FlowPath,
    flow: &Flow,
    coord: f32,
    spacing: f32,
    stroke_width: f32,
    base_size: f32,
    seconds: f32,
) -> Option<Vec<Point>> {
    const SAMPLES: usize = 12;
    let wave_len = (spacing * 0.85).min(path.length);
    let half = wave_len * 0.5;
    let s_start = (coord - half).max(0.0);
    let s_end = (coord + half).min(path.length);
    if s_end - s_start <= 0.01 {
        return None;
    }
    let min_w = stroke_width * 0.25;
    let mut left = Vec::with_capacity(SAMPLES);
    let mut right = Vec::with_capacity(SAMPLES);
    for i in 0..SAMPLES {
        let u = i as f32 / (SAMPLES - 1) as f32;
        let s = s_start + (s_end - s_start) * u;
        let (p, angle) = path.at(s);
        let r = (base_size * width_scale(flow, s, seconds)).max(0.0);
        let w = min_w + (r - min_w).max(0.0) * (u * std::f32::consts::PI).sin().powi(2);
        let nx = -angle.sin() * w;
        let ny = angle.cos() * w;
        left.push([p[0] + nx, p[1] + ny]);
        right.push([p[0] - nx, p[1] - ny]);
    }
    left.extend(right.into_iter().rev());
    Some(left)
}

/// Build a curve-following tapered needle polygon along `spine` (tail at index 0, head at last).
fn beam_polygon(spine: &[Point], head_radius: f32, width_mult: f32) -> Option<Vec<Point>> {
    if spine.len() < 2 || !head_radius.is_finite() || head_radius <= 0.0 {
        return None;
    }
    let mut cum = Vec::with_capacity(spine.len());
    let mut total = 0.0_f32;
    cum.push(0.0);
    for pair in spine.windows(2) {
        let d = (pair[1][0] - pair[0][0]).hypot(pair[1][1] - pair[0][1]);
        total += if d.is_finite() { d } else { 0.0 };
        cum.push(total);
    }
    if total <= 0.01 {
        return None;
    }
    let mut left = Vec::with_capacity(spine.len() + 3);
    let mut right = Vec::with_capacity(spine.len());
    let mut head_angle = 0.0_f32;
    for i in 0..spine.len() {
        let u = (cum[i] / total).clamp(0.0, 1.0);
        let w = head_radius * width_mult * u.powf(1.35);
        let (dx, dy) = if i == 0 {
            (spine[1][0] - spine[0][0], spine[1][1] - spine[0][1])
        } else if i + 1 == spine.len() {
            (
                spine[i][0] - spine[i - 1][0],
                spine[i][1] - spine[i - 1][1],
            )
        } else {
            let ax = spine[i][0] - spine[i - 1][0];
            let ay = spine[i][1] - spine[i - 1][1];
            let al = ax.hypot(ay).max(f32::EPSILON);
            let bx = spine[i + 1][0] - spine[i][0];
            let by = spine[i + 1][1] - spine[i][1];
            let bl = bx.hypot(by).max(f32::EPSILON);
            (ax / al + bx / bl, ay / al + by / bl)
        };
        let len = dx.hypot(dy);
        let angle = if len > f32::EPSILON {
            dy.atan2(dx)
        } else {
            head_angle
        };
        if i + 1 == spine.len() {
            head_angle = angle;
        }
        let nx = -angle.sin() * w;
        let ny = angle.cos() * w;
        let p = spine[i];
        left.push([p[0] + nx, p[1] + ny]);
        right.push([p[0] - nx, p[1] - ny]);
    }
    // Rounded head cap (3 semicircle points from left side around tip to right side).
    let head = *spine.last().unwrap();
    let r = head_radius * width_mult;
    for step in 1..=3 {
        let frac = step as f32 / 4.0;
        let cap_angle = head_angle + std::f32::consts::FRAC_PI_2 - std::f32::consts::PI * frac;
        left.push([
            head[0] + cap_angle.cos() * r,
            head[1] + cap_angle.sin() * r,
        ]);
    }
    left.extend(right.into_iter().rev());
    Some(left)
}

/// The draw primitives of one connector at `seconds` of flow time.
/// Deterministic; bounded by `MAX_FLOW_PRIMITIVES` and `MAX_FLOW_VERTICES`.
pub fn primitives(
    path: &FlowPath,
    flow: &Flow,
    stroke_width: f32,
    seconds: f32,
) -> Vec<FlowPrimitive> {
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
    let base_size = flow.size.max(0.0) * stroke_width / 2.0;
    let base_r = |coord: f32| (base_size * width_scale(flow, coord, seconds)).max(0.0);
    let configured_spacing = if flow.spacing.is_finite() && flow.spacing > 0.0 {
        flow.spacing
    } else {
        36.0
    };
    let streams = if flow.direction == FlowDirection::Both {
        2
    } else {
        1
    };

    let mut out: Vec<FlowPrimitive> = Vec::new();
    let mut vertices = 0usize;
    let mut push = |prim: FlowPrimitive| -> bool {
        let v = primitive_vertices(&prim);
        if v == 0 || out.len() >= MAX_FLOW_PRIMITIVES || vertices + v > MAX_FLOW_VERTICES {
            return false;
        }
        vertices += v;
        out.push(prim);
        true
    };

    match flow.look {
        FlowLook::Pulse | FlowLook::Glow => {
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
            for stream in 0..streams {
                let reverse = flow.direction == FlowDirection::Reverse
                    || (flow.direction == FlowDirection::Both && stream == 1);
                let coord = if reverse { path.length - s } else { s };
                let (at, _) = path.at(coord);
                let edge_fade = fade(coord, path.length, configured_spacing);
                let r = base_r(coord);
                let tc = t_color_at(coord, path.length);
                if flow.look == FlowLook::Pulse {
                    push(FlowPrimitive::Circle {
                        at,
                        radius: r,
                        alpha: edge_fade,
                        t_color: tc,
                    });
                } else {
                    push(FlowPrimitive::Circle {
                        at,
                        radius: r * 2.4,
                        alpha: 0.16 * edge_fade,
                        t_color: tc,
                    });
                    push(FlowPrimitive::Circle {
                        at,
                        radius: r * 1.55,
                        alpha: 0.35 * edge_fade,
                        t_color: tc,
                    });
                    push(FlowPrimitive::Circle {
                        at,
                        radius: r * 0.95,
                        alpha: 0.95 * edge_fade,
                        t_color: tc,
                    });
                }
            }
            return out;
        }
        FlowLook::Tracer => {
            let period = path.length / speed.max(f32::EPSILON);
            let cycle = period + 0.35;
            let local = if seconds.is_finite() {
                seconds.rem_euclid(cycle)
            } else {
                0.0
            };
            if local > period {
                return out;
            }
            let seg = (path.length * 0.35).clamp(24.0, 220.0);
            let h = (local / period).clamp(0.0, 1.0) * (path.length + seg);
            let t = h - seg;
            let s0 = t.max(0.0);
            let s1 = h.min(path.length);
            if s1 - s0 <= 0.01 {
                return out;
            }
            for stream in 0..streams {
                let reverse = flow.direction == FlowDirection::Reverse
                    || (flow.direction == FlowDirection::Both && stream == 1);
                let (c0, c1) = if reverse {
                    (path.length - s0, path.length - s1)
                } else {
                    (s0, s1)
                };
                let pts = path.sample_polyline(c0, c1, 8.0);
                if pts.len() < 2 {
                    continue;
                }
                let mid = (c0 + c1) * 0.5;
                let r = base_r(mid);
                let tc = t_color_at(c1, path.length);
                push(FlowPrimitive::Polyline {
                    points: pts.clone(),
                    width: (r * 1.3).max(0.5),
                    alpha: 0.45,
                    t_color: tc,
                });
                push(FlowPrimitive::Polyline {
                    points: pts,
                    width: (r * 0.75).max(0.5),
                    alpha: 1.0,
                    t_color: tc,
                });
            }
            return out;
        }
        FlowLook::Dots
        | FlowLook::Dashes
        | FlowLook::Comet
        | FlowLook::Surge
        | FlowLook::Beam
        | FlowLook::Chevrons => {}
    }

    let (prims_per_item, est_verts_per_item) = match flow.look {
        FlowLook::Dots => (1, CIRCLE_SEGMENTS),
        FlowLook::Dashes => (1, 10),
        FlowLook::Comet => (5, 5 * CIRCLE_SEGMENTS),
        FlowLook::Surge => (1, 24),
        FlowLook::Beam => (2, 52),
        FlowLook::Chevrons => (1, 3),
        FlowLook::Pulse | FlowLook::Tracer | FlowLook::Glow => unreachable!(),
    };
    let item_cap = (MAX_FLOW_PRIMITIVES / (streams * prims_per_item)).max(1);
    let vert_cap = (MAX_FLOW_VERTICES / (streams * est_verts_per_item)).max(1);
    let base_cap = item_cap.min(vert_cap) as f32;
    let spacing = configured_spacing.max(path.length / base_cap);
    let phase = if seconds.is_finite() {
        (seconds * speed).rem_euclid(spacing)
    } else {
        0.0
    };

    for stream in 0..streams {
        let offset = if stream == 0 { 0.0 } else { spacing * 0.5 };
        let stream_phase = (phase + offset).rem_euclid(spacing);
        let reverse = flow.direction == FlowDirection::Reverse
            || (flow.direction == FlowDirection::Both && stream == 1);
        let sign = if reverse { -1.0 } else { 1.0 };
        let mut k = 0_u32;
        let mut keep_going = true;
        loop {
            let s = stream_phase + k as f32 * spacing;
            if s >= path.length {
                break;
            }
            let coord = if reverse { path.length - s } else { s };
            let (point, angle) = path.at(coord);
            let alpha = fade(coord, path.length, spacing);
            let tc = t_color_at(coord, path.length);
            let ok = match flow.look {
                FlowLook::Dots => push(FlowPrimitive::Circle {
                    at: point,
                    radius: base_r(coord),
                    alpha,
                    t_color: tc,
                }),
                FlowLook::Dashes => {
                    let dash_len = spacing * 0.45;
                    let end_coord = (coord + sign * dash_len).clamp(0.0, path.length);
                    let pts = path.sample_polyline(coord, end_coord, 8.0);
                    if pts.len() >= 2 {
                        push(FlowPrimitive::Polyline {
                            points: pts,
                            width: (base_r(coord) * 2.0).max(0.5),
                            alpha,
                            t_color: tc,
                        })
                    } else {
                        true
                    }
                }
                FlowLook::Comet => {
                    let mut ok = push(FlowPrimitive::Circle {
                        at: point,
                        radius: base_r(coord),
                        alpha,
                        t_color: tc,
                    });
                    let step = spacing * 0.06;
                    for tail in 1..=4 {
                        if !ok {
                            break;
                        }
                        let tail_coord = coord - sign * step * tail as f32;
                        if tail_coord < 0.0 || tail_coord > path.length {
                            continue;
                        }
                        let (tail_at, _) = path.at(tail_coord);
                        let tail_alpha = match tail {
                            1 => 0.8,
                            2 => 0.8 - (0.65 / 3.0),
                            3 => 0.8 - (0.65 / 3.0) * 2.0,
                            _ => 0.15,
                        };
                        ok = push(FlowPrimitive::Circle {
                            at: tail_at,
                            radius: base_r(tail_coord),
                            alpha: tail_alpha * fade(tail_coord, path.length, spacing),
                            t_color: t_color_at(tail_coord, path.length),
                        });
                    }
                    ok
                }
                FlowLook::Surge => {
                    if let Some(points) =
                        surge_polygon(path, flow, coord, spacing, stroke_width, base_size, seconds)
                    {
                        push(FlowPrimitive::Polygon {
                            points,
                            alpha,
                            t_color: tc,
                        })
                    } else {
                        true
                    }
                }
                FlowLook::Beam => {
                    let tail_len = (spacing * 0.65).min(path.length);
                    let tail_coord = (coord - sign * tail_len).clamp(0.0, path.length);
                    let spine = path.sample_polyline(tail_coord, coord, (tail_len / 9.0).max(2.0));
                    let r = base_r(coord);
                    let mut ok = true;
                    if let Some(halo) = beam_polygon(&spine, r, 1.55) {
                        ok = push(FlowPrimitive::Polygon {
                            points: halo,
                            alpha: alpha * 0.28,
                            t_color: tc,
                        });
                    }
                    if ok && let Some(core) = beam_polygon(&spine, r, 1.0) {
                        ok = push(FlowPrimitive::Polygon {
                            points: core,
                            alpha,
                            t_color: tc,
                        });
                    }
                    ok
                }
                FlowLook::Chevrons => {
                    let dir_angle = if reverse {
                        angle + std::f32::consts::PI
                    } else {
                        angle
                    };
                    let arm = (base_r(coord) * 1.4).max(2.0);
                    let wing = 145.0_f32.to_radians();
                    let back_left = [
                        point[0] + (dir_angle + wing).cos() * arm,
                        point[1] + (dir_angle + wing).sin() * arm,
                    ];
                    let back_right = [
                        point[0] + (dir_angle - wing).cos() * arm,
                        point[1] + (dir_angle - wing).sin() * arm,
                    ];
                    push(FlowPrimitive::Polyline {
                        points: vec![back_left, point, back_right],
                        width: (stroke_width * 0.9).max(1.5),
                        alpha,
                        t_color: tc,
                    })
                }
                FlowLook::Pulse | FlowLook::Tracer | FlowLook::Glow => unreachable!(),
            };
            if !ok {
                keep_going = false;
                break;
            }
            k += 1;
        }
        if !keep_going {
            break;
        }
    }
    out
}

/// Seconds since the most recent particle/pulse reached the destination end of `path`,
/// or `None` if the flow has not reached the end yet at local flow time `seconds`.
pub fn since_last_arrival(path_len: f32, flow: &Flow, seconds: f32) -> Option<f32> {
    if !path_len.is_finite() || path_len <= 0.0 || !seconds.is_finite() || seconds < 0.0 {
        return None;
    }
    let speed = if flow.speed.is_finite() && flow.speed > 0.0 {
        flow.speed
    } else {
        return None;
    };
    let period = path_len / speed;
    if seconds < period {
        return None;
    }
    let cycle = match flow.look {
        FlowLook::Pulse | FlowLook::Glow => period + 0.4,
        FlowLook::Tracer => period + 0.35,
        FlowLook::Dots
        | FlowLook::Dashes
        | FlowLook::Comet
        | FlowLook::Surge
        | FlowLook::Beam
        | FlowLook::Chevrons => {
            let spacing = if flow.spacing.is_finite() && flow.spacing > 0.0 {
                flow.spacing
            } else {
                36.0
            };
            spacing / speed
        }
    };
    if !cycle.is_finite() || cycle <= 0.0 {
        return None;
    }
    Some((seconds - period).rem_euclid(cycle))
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
/// Kept as a compatibility shim for existing callers/tests; [`primitives`] is the canonical API.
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
                FlowLook::Pulse
                | FlowLook::Surge
                | FlowLook::Beam
                | FlowLook::Chevrons
                | FlowLook::Tracer
                | FlowLook::Glow => {
                    return Vec::new();
                }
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
    flow.end_color.hash(state);
    flow.width_pulse.to_bits().hash(state);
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

/// A stable hash of everything in an element effect that changes what is drawn (never time).
pub fn hash_effect(effect: &Effect, state: &mut impl Hasher) {
    effect.kind.name().hash(state);
    effect.trigger.name().hash(state);
    effect.speed.to_bits().hash(state);
    effect.intensity.to_bits().hash(state);
    effect.color.hash(state);
    effect.end_color.hash(state);
    effect.scenes.hash(state);
    effect.delay.to_bits().hash(state);
}

/// Hashes an optional element effect, with a tag so absence differs from any present effect.
pub fn hash_optional_effect(effect: Option<&Effect>, state: &mut impl Hasher) {
    match effect {
        Some(effect) => {
            true.hash(state);
            hash_effect(effect, state);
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

    #[test]
    fn surge_ribbon_peaks_at_center_and_tapers_at_ends() {
        let path = FlowPath::new(&[[0.0, 0.0], [200.0, 0.0]]);
        let flow = Flow {
            look: FlowLook::Surge,
            spacing: 120.0,
            size: 4.0,
            speed: 0.0,
            ..Flow::default()
        };
        let prims = primitives(&path, &flow, 2.0, 0.0);
        // Shift time so one wave is fully centered in the interior.
        let flow_mid = Flow {
            speed: 100.0,
            ..flow
        };
        let prims_mid = primitives(&path, &flow_mid, 2.0, 1.0);
        let poly = prims_mid
            .iter()
            .find_map(|p| match p {
                FlowPrimitive::Polygon { points, .. } => Some(points),
                _ => None,
            })
            .expect("surge should emit a polygon");
        assert_eq!(poly.len(), 24);
        assert!(!prims.is_empty());
        // Left half is indices 0..12, reversed right half is 12..24.
        let half_width = |i: usize| (poly[i][1] - poly[23 - i][1]).abs() * 0.5;
        let start_w = half_width(0);
        let end_w = half_width(11);
        let mid_w = half_width(5).max(half_width(6));
        assert!(mid_w > start_w * 2.0, "mid={mid_w} start={start_w}");
        assert!(mid_w > end_w * 2.0, "mid={mid_w} end={end_w}");
        assert!((start_w - 0.5).abs() < 0.01);
        assert!((end_w - 0.5).abs() < 0.01);
    }

    #[test]
    fn beam_follows_an_elbow_corner_without_cutting_across() {
        let path = elbow(); // (0,0) -> (100,0) -> (100,100)
        let flow = Flow {
            look: FlowLook::Beam,
            spacing: 160.0,
            speed: 120.0,
            size: 2.0,
            ..Flow::default()
        };
        // At t = 1.0, head is at s = 120 (on vertical leg), tail spans back across corner (100,0).
        let prims = primitives(&path, &flow, 2.0, 1.0);
        let core = prims
            .iter()
            .filter_map(|p| match p {
                FlowPrimitive::Polygon { points, .. } => Some(points),
                _ => None,
            })
            .last()
            .expect("beam should emit polygons");
        // Every vertex of the beam must stay close to either the horizontal leg (y ≈ 0)
        // or the vertical leg (x ≈ 100), never cutting diagonally through e.g. (50, 50).
        let max_offset = 6.0;
        for p in core {
            let near_h = p[1].abs() <= max_offset;
            let near_v = (p[0] - 100.0).abs() <= max_offset;
            assert!(
                near_h || near_v,
                "beam vertex cut across elbow corner: {p:?}"
            );
        }
    }

    #[test]
    fn chevrons_flip_orientation_on_reverse() {
        let path = FlowPath::new(&[[0.0, 0.0], [200.0, 0.0]]);
        let fwd_flow = Flow {
            look: FlowLook::Chevrons,
            direction: FlowDirection::Forward,
            spacing: 80.0,
            speed: 0.0,
            ..Flow::default()
        };
        let rev_flow = Flow {
            direction: FlowDirection::Reverse,
            ..fwd_flow.clone()
        };
        let fwd = primitives(&path, &fwd_flow, 2.0, 0.0);
        let rev = primitives(&path, &rev_flow, 2.0, 0.0);
        let fwd_pts = match &fwd[0] {
            FlowPrimitive::Polyline { points, .. } => points,
            other => panic!("expected polyline, got {other:?}"),
        };
        let rev_pts = match &rev[0] {
            FlowPrimitive::Polyline { points, .. } => points,
            other => panic!("expected polyline, got {other:?}"),
        };
        assert_eq!(fwd_pts.len(), 3);
        assert_eq!(rev_pts.len(), 3);
        // Forward chevron wings trail behind tip (-x).
        assert!(fwd_pts[0][0] < fwd_pts[1][0] && fwd_pts[2][0] < fwd_pts[1][0]);
        // Reverse chevron wings trail behind tip (+x).
        assert!(rev_pts[0][0] > rev_pts[1][0] && rev_pts[2][0] > rev_pts[1][0]);
    }

    #[test]
    fn tracer_draws_from_start_and_erases_from_tail() {
        let path = FlowPath::new(&[[0.0, 0.0], [200.0, 0.0]]);
        let flow = Flow {
            look: FlowLook::Tracer,
            speed: 200.0, // period = 1.0s, pause = 0.35s, seg = 70
            ..Flow::default()
        };
        // Early: anchored at start, growing forward.
        let early = primitives(&path, &flow, 2.0, 0.15);
        assert_eq!(early.len(), 2);
        let early_pts = match &early[1] {
            FlowPrimitive::Polyline { points, .. } => points,
            other => panic!("expected polyline, got {other:?}"),
        };
        assert!((early_pts.first().unwrap()[0] - 0.0).abs() < 0.01);
        assert!(early_pts.last().unwrap()[0] > 20.0 && early_pts.last().unwrap()[0] < 70.0);

        // Late (near end of period): anchored at end, erasing from tail.
        let late = primitives(&path, &flow, 2.0, 0.9);
        assert_eq!(late.len(), 2);
        let late_pts = match &late[1] {
            FlowPrimitive::Polyline { points, .. } => points,
            other => panic!("expected polyline, got {other:?}"),
        };
        assert!(late_pts.first().unwrap()[0] > 100.0);
        assert!((late_pts.last().unwrap()[0] - 200.0).abs() < 0.01);

        // During pause: empty.
        let paused = primitives(&path, &flow, 2.0, 1.15);
        assert!(paused.is_empty());
    }

    #[test]
    fn glow_emits_three_concentric_layers() {
        let path = FlowPath::new(&[[0.0, 0.0], [100.0, 0.0]]);
        let flow = Flow {
            look: FlowLook::Glow,
            speed: 100.0,
            size: 2.0,
            ..Flow::default()
        };
        let prims = primitives(&path, &flow, 2.0, 0.5);
        assert_eq!(prims.len(), 3);
        let mut radii = Vec::new();
        let mut alphas = Vec::new();
        let mut center = None;
        for p in prims {
            match p {
                FlowPrimitive::Circle {
                    at, radius, alpha, ..
                } => {
                    if let Some(c) = center {
                        assert_eq!(c, at);
                    } else {
                        center = Some(at);
                    }
                    radii.push(radius);
                    alphas.push(alpha);
                }
                other => panic!("expected circle, got {other:?}"),
            }
        }
        // Outer -> mid -> core: radii shrink, alphas grow.
        assert!(radii[0] > radii[1] && radii[1] > radii[2]);
        assert!(alphas[0] < alphas[1] && alphas[1] < alphas[2]);
        assert!((radii[0] / 2.0 - 2.4).abs() < 0.01);
        assert!((radii[1] / 2.0 - 1.55).abs() < 0.01);
        assert!((radii[2] / 2.0 - 0.95).abs() < 0.01);
    }

    #[test]
    fn width_pulse_modulates_radius_within_bounds() {
        let mut flow = flow(36.0);
        flow.width_pulse = 0.0;
        assert_eq!(width_scale(&flow, 50.0, 1.2), 1.0);

        flow.width_pulse = 1.0;
        let mut min_s = f32::INFINITY;
        let mut max_s = f32::NEG_INFINITY;
        for i in 0..200 {
            let s = width_scale(&flow, i as f32 * 3.0, i as f32 * 0.05);
            assert!((0.5 - 1e-5..=1.5 + 1e-5).contains(&s), "out of bounds: {s}");
            min_s = min_s.min(s);
            max_s = max_s.max(s);
        }
        assert!(min_s < 0.6 && max_s > 1.4, "min={min_s} max={max_s}");
    }

    #[test]
    fn since_last_arrival_matches_pulse_period_and_is_continuous() {
        let mut pulse = flow(40.0);
        pulse.look = FlowLook::Pulse;
        pulse.speed = 100.0;
        // path_len = 200 -> period = 2.0, cycle = 2.4
        assert_eq!(since_last_arrival(200.0, &pulse, 1.99), None);
        assert!((since_last_arrival(200.0, &pulse, 2.0).unwrap() - 0.0).abs() < 1e-4);
        assert!((since_last_arrival(200.0, &pulse, 2.5).unwrap() - 0.5).abs() < 1e-4);
        assert!((since_last_arrival(200.0, &pulse, 4.4).unwrap() - 0.0).abs() < 1e-4);

        let mut dots = flow(50.0);
        dots.look = FlowLook::Dots;
        dots.speed = 100.0;
        // path_len = 200 -> first arrival at 2.0, cadence = 0.5
        assert_eq!(since_last_arrival(200.0, &dots, 1.5), None);
        assert!((since_last_arrival(200.0, &dots, 2.0).unwrap() - 0.0).abs() < 1e-4);
        assert!((since_last_arrival(200.0, &dots, 2.25).unwrap() - 0.25).abs() < 1e-4);
        assert!((since_last_arrival(200.0, &dots, 2.75).unwrap() - 0.25).abs() < 1e-4);
    }

    #[test]
    fn vertex_budget_is_never_exceeded() {
        let path = FlowPath::new(&[[0.0, 0.0], [1_000_000.0, 0.0]]);
        let all_looks = [
            FlowLook::Dots,
            FlowLook::Dashes,
            FlowLook::Comet,
            FlowLook::Pulse,
            FlowLook::Surge,
            FlowLook::Beam,
            FlowLook::Chevrons,
            FlowLook::Tracer,
            FlowLook::Glow,
        ];
        for look in all_looks {
            for direction in [FlowDirection::Forward, FlowDirection::Both] {
                let flow = Flow {
                    look,
                    direction,
                    spacing: 4.0,
                    speed: 100.0,
                    ..Flow::default()
                };
                let out = primitives(&path, &flow, 2.0, 0.3);
                assert!(
                    out.len() <= MAX_FLOW_PRIMITIVES,
                    "{look:?}/{direction:?} emitted {} primitives",
                    out.len()
                );
                let verts: usize = out.iter().map(primitive_vertices).sum();
                assert!(
                    verts <= MAX_FLOW_VERTICES,
                    "{look:?}/{direction:?} emitted {verts} vertices"
                );
            }
        }
    }
}
