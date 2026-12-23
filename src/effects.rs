//! Pure element effects engine.
//!
//! Computes Tier A overlay primitives ([`overlay_primitives`]) and Tier B live-element
//! samples ([`trace_sample`], [`boil_seed`], [`breathe_scale`], [`float_offset_y`]) purely
//! from element geometry, [`Effect`] style, incoming flow arrival ages, and clock state.
//! No UI, tile, or mutable runtime state lives here, so editor, presentation, replay, and
//! segmented video exports always produce identical frames.

use crate::flow::{FlowPath, FlowPrimitive, MAX_FLOW_PRIMITIVES, MAX_FLOW_VERTICES};
use crate::geometry::{self, Index, Point};
use crate::scene::{Effect, EffectKind, EffectTrigger, Element};
use std::collections::{HashMap, HashSet};
use std::f32::consts::{FRAC_PI_2, PI, TAU};

/// Approximate vertex count for a circle primitive (mirrors `flow.rs`).
const CIRCLE_SEGMENTS: usize = 10;

/// Precomputed world-space geometry for an element's effects.
#[derive(Clone, Debug)]
pub struct EffectGeometry {
    /// Closed outer contour in world coords (used by Orbit, Ripple, Glow, Sheen, Highlight).
    /// Extracted via `geometry::outline(e, 1.5)` and closed by appending the first point.
    pub outline: FlowPath,
    /// Ordered open/closed strokes in world coords (used by Trace, Vortex, Glow on freehand/lines).
    /// For `freehand`, `line`, and `arrow`: `geometry::paths(index, e)`.
    /// For shapes/rects/ellipses/etc.: `vec![outline.clone()]`.
    pub strokes: Vec<FlowPath>,
    /// Cumulative arc length across all `strokes`.
    pub total_stroke_len: f32,
    /// Axis-aligned world bounds `[min_x, min_y, max_x, max_y]`.
    pub bounds: [f32; 4],
    /// Rotation-aware element centre.
    pub centre: Point,
}

impl EffectGeometry {
    /// Extract effect geometry for `e` in world coordinates.
    pub fn for_element(index: &Index, e: &Element) -> Self {
        let mut outline_pts = geometry::outline(e, 1.5);
        if outline_pts.len() >= 2 {
            let first = outline_pts[0];
            let last = *outline_pts.last().unwrap();
            if (first[0] - last[0]).hypot(first[1] - last[1]) > 1e-4 {
                outline_pts.push(first);
            }
        }
        let outline = FlowPath::new(&outline_pts);

        let strokes: Vec<FlowPath> = if matches!(e.kind.as_str(), "freehand" | "line" | "arrow") {
            geometry::paths(index, e)
                .into_iter()
                .filter(|pts| pts.len() >= 2)
                .map(|pts| FlowPath::new(&pts))
                .collect()
        } else if outline.points.len() >= 2 {
            vec![outline.clone()]
        } else {
            Vec::new()
        };

        let total_stroke_len: f32 = strokes
            .iter()
            .map(|s| if s.length.is_finite() { s.length } else { 0.0 })
            .sum();

        let bounds = geometry::bounds(index, e);
        let centre = geometry::centre(e);

        Self {
            outline,
            strokes,
            total_stroke_len,
            bounds,
            centre,
        }
    }
}

/// Clock source determining when an element effect runs and its local time.
#[derive(Clone, Copy, Debug)]
pub enum EffectClock<'a> {
    /// Editor: `Always` / `Enter` animate from window clock; `Arrival` reads bound connectors;
    /// `Click` plays a preview loop only while the element is selected.
    Editor { selected: &'a HashSet<String> },
    /// Presentation & scene replays.
    Scenes {
        starts: &'a [(String, f32, f32)],
        /// Element id -> presentation seconds when last clicked (for `EffectTrigger::Click`).
        clicked_at: &'a HashMap<String, f32>,
    },
    /// Document replay: starts after the element finishes drawing (`drawn_at`).
    Replay { drawn_at: &'a HashMap<String, f32> },
}

/// Sampled local timing for an active element effect.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectSample {
    /// Local elapsed seconds for this effect.
    pub local_seconds: f32,
    /// Present for one-shot triggers (`Enter`, `Arrival`, one-shot `Click`) in `0.0..=1.0`.
    pub one_shot_progress: Option<f32>,
}

/// Resolve whether `effect` on element `id` is active at time `t`, and return its sample time.
///
/// `incoming_arrivals` holds the `since_last_arrival` values (in seconds, from
/// `crate::flow::since_last_arrival`) for every active incoming bound connector targeting `id`.
pub fn effect_time_for(
    id: &str,
    effect: &Effect,
    incoming_arrivals: &[f32],
    clock: &EffectClock<'_>,
    t: f32,
) -> Option<EffectSample> {
    if !t.is_finite() {
        return None;
    }
    let speed = safe_speed(effect.speed);

    match effect.trigger {
        EffectTrigger::Always => {
            let local = base_local_time(id, effect, clock, t)?;
            Some(EffectSample {
                local_seconds: local,
                one_shot_progress: None,
            })
        }
        EffectTrigger::Enter => {
            let local = base_local_time(id, effect, clock, t)?;
            let dur = 1.0 / speed;
            if local > dur {
                if effect.kind == EffectKind::Trace {
                    Some(EffectSample {
                        local_seconds: dur,
                        one_shot_progress: Some(1.0),
                    })
                } else {
                    None
                }
            } else {
                Some(EffectSample {
                    local_seconds: local,
                    one_shot_progress: Some((local / dur).clamp(0.0, 1.0)),
                })
            }
        }
        EffectTrigger::Arrival => {
            let since = incoming_arrivals
                .iter()
                .copied()
                .filter(|v| v.is_finite() && *v >= 0.0)
                .reduce(f32::min)?;
            let dur = (0.85 / speed).clamp(0.25, 2.5);
            if since <= dur {
                Some(EffectSample {
                    local_seconds: since,
                    one_shot_progress: Some((since / dur).clamp(0.0, 1.0)),
                })
            } else {
                None
            }
        }
        EffectTrigger::Click => match clock {
            EffectClock::Editor { selected } => {
                if !selected.contains(id) {
                    return None;
                }
                let local = t.max(0.0);
                Some(EffectSample {
                    local_seconds: local,
                    one_shot_progress: None,
                })
            }
            EffectClock::Scenes { clicked_at, .. } => {
                let &clicked = clicked_at.get(id)?;
                let age = t - clicked;
                if !age.is_finite() || age < 0.0 {
                    return None;
                }
                if matches!(
                    effect.kind,
                    EffectKind::Ripple | EffectKind::Highlight | EffectKind::Sheen
                ) {
                    let dur = (0.9 / speed).clamp(0.25, 2.5);
                    (age <= dur).then_some(EffectSample {
                        local_seconds: age,
                        one_shot_progress: Some((age / dur).clamp(0.0, 1.0)),
                    })
                } else {
                    Some(EffectSample {
                        local_seconds: age,
                        one_shot_progress: None,
                    })
                }
            }
            EffectClock::Replay { .. } => None,
        },
    }
}

fn base_local_time(id: &str, effect: &Effect, clock: &EffectClock<'_>, t: f32) -> Option<f32> {
    let delay = if effect.delay.is_finite() && effect.delay > 0.0 {
        effect.delay
    } else {
        0.0
    };
    match clock {
        EffectClock::Editor { .. } => (t >= 0.0).then_some(t),
        EffectClock::Replay { drawn_at } => {
            let drawn = drawn_at.get(id).copied().unwrap_or(0.0);
            let start = drawn + delay;
            (t >= start).then_some(t - start)
        }
        EffectClock::Scenes { starts, .. } => {
            if effect.scenes.is_empty() {
                return (t >= delay).then_some(t - delay);
            }
            let current = starts.iter().find(|(scene_id, start, end)| {
                effect.scenes.iter().any(|s| s == scene_id) && t >= *start && t < *end
            });
            current.and_then(|(_, start, _)| {
                let begin = *start + delay;
                (t >= begin).then_some(t - begin)
            })
        }
    }
}

fn safe_speed(speed: f32) -> f32 {
    if speed.is_finite() {
        speed.clamp(0.1, 5.0)
    } else {
        1.0
    }
}

fn safe_intensity(intensity: f32) -> f32 {
    if intensity.is_finite() {
        intensity.clamp(0.1, 2.0)
    } else {
        1.0
    }
}

fn ease_out(u: f32) -> f32 {
    let u = u.clamp(0.0, 1.0);
    1.0 - (1.0 - u) * (1.0 - u)
}

fn ease_in_out(u: f32) -> f32 {
    let u = u.clamp(0.0, 1.0);
    if u < 0.5 {
        2.0 * u * u
    } else {
        1.0 - (-2.0 * u + 2.0).powi(2) * 0.5
    }
}

fn primitive_vertices(primitive: &FlowPrimitive) -> usize {
    match primitive {
        FlowPrimitive::Circle { .. } => CIRCLE_SEGMENTS,
        FlowPrimitive::Polyline { points, .. } | FlowPrimitive::Polygon { points, .. } => {
            points.len()
        }
    }
}

struct Budget {
    out: Vec<FlowPrimitive>,
    vertices: usize,
}

impl Budget {
    fn new() -> Self {
        Self {
            out: Vec::new(),
            vertices: 0,
        }
    }

    fn push(&mut self, prim: FlowPrimitive) -> bool {
        let v = primitive_vertices(&prim);
        if v == 0 || self.out.len() >= MAX_FLOW_PRIMITIVES || self.vertices + v > MAX_FLOW_VERTICES {
            return false;
        }
        self.vertices += v;
        self.out.push(prim);
        true
    }
}

/// Build Tier A overlay primitives for an element effect at `sample`.
///
/// Tier B effects (`Trace`, `Boil`, `Breathe`, `Float`) return an empty `Vec`.
/// Output is always bounded by [`MAX_FLOW_PRIMITIVES`] and [`MAX_FLOW_VERTICES`].
pub fn overlay_primitives(
    geom: &EffectGeometry,
    effect: &Effect,
    stroke_width: f32,
    sample: EffectSample,
) -> Vec<FlowPrimitive> {
    let sw = if stroke_width.is_finite() && stroke_width > 0.0 {
        stroke_width
    } else {
        2.0
    };
    let speed = safe_speed(effect.speed);
    let intensity = safe_intensity(effect.intensity);
    let seconds = if sample.local_seconds.is_finite() {
        sample.local_seconds.max(0.0)
    } else {
        0.0
    };

    let mut budget = Budget::new();
    match effect.kind {
        EffectKind::Orbit => emit_orbit(&mut budget, geom, sw, speed, intensity, seconds, sample),
        EffectKind::Ripple => emit_ripple(&mut budget, geom, intensity, seconds, speed, sample),
        EffectKind::Glow => {
            let b = match sample.one_shot_progress {
                Some(u) => (u.clamp(0.0, 1.0) * PI).sin(),
                None => 0.5 + 0.5 * (seconds * speed * TAU * 0.55).sin(),
            };
            emit_glow_halo(&mut budget, geom, sw, intensity, b);
        }
        EffectKind::Sheen => emit_sheen(&mut budget, geom, speed, intensity, seconds, sample),
        EffectKind::Vortex => emit_vortex(&mut budget, geom, sw, speed, intensity, seconds),
        EffectKind::Highlight => emit_highlight(&mut budget, geom, speed, seconds, sample),
        EffectKind::Trace | EffectKind::Boil | EffectKind::Breathe | EffectKind::Float => {}
    }
    budget.out
}

/// Presentation click pulse helper: 1 expanding `Ripple` ring + 1 brief `Glow` halo
/// for `age` in `0.0..=1.0`.
pub fn pulse_overlay_primitives(geom: &EffectGeometry, age: f32) -> Vec<FlowPrimitive> {
    if !age.is_finite() || !(0.0..=1.0).contains(&age) {
        return Vec::new();
    }
    let mut budget = Budget::new();
    emit_ripple_ring(&mut budget, geom, age, 1.0);
    let b = (age * PI).sin().clamp(0.0, 1.0);
    if b > 0.001 {
        emit_glow_halo(&mut budget, geom, 2.0, 1.0, b);
    }
    budget.out
}

/// Presentation sustained click glow helper: breathing 3-layer `Glow` halo driven by `seconds`.
pub fn glow_overlay_primitives(geom: &EffectGeometry, seconds: f32) -> Vec<FlowPrimitive> {
    let seconds = if seconds.is_finite() {
        seconds.max(0.0)
    } else {
        0.0
    };
    let b = 0.5 + 0.5 * (seconds * TAU * 0.55).sin();
    let mut budget = Budget::new();
    emit_glow_halo(&mut budget, geom, 2.0, 1.0, b);
    budget.out
}

fn emit_orbit(
    budget: &mut Budget,
    geom: &EffectGeometry,
    stroke_width: f32,
    speed: f32,
    intensity: f32,
    seconds: f32,
    sample: EffectSample,
) {
    let outline = &geom.outline;
    if outline.length <= 0.0 || !outline.length.is_finite() || outline.points.len() < 2 {
        return;
    }
    let len = outline.length;
    let fade = sample
        .one_shot_progress
        .map_or(1.0, |u| (u.clamp(0.0, 1.0) * PI).sin().clamp(0.0, 1.0));
    if fade <= 0.001 {
        return;
    }

    // Subtle rim glow around the closed contour.
    budget.push(FlowPrimitive::Polyline {
        points: outline.points.clone(),
        width: (stroke_width * 1.4).max(1.5),
        alpha: 0.14 * fade,
        t_color: 0.0,
    });

    let comet_count = if intensity > 1.3 { 2 } else { 1 };
    let tail_len = (len * 0.22).clamp(16.0, 180.0).min(len * 0.45);
    let head_radius = (stroke_width * (1.1 + 0.4 * intensity)).max(2.0);
    let travel = seconds * speed * 0.45 * len;

    for i in 0..comet_count {
        let head = (travel + i as f32 * 0.5 * len).rem_euclid(len);
        let spine = sample_closed_arc(outline, head - tail_len, head, 12);
        let tc = (head / len).clamp(0.0, 1.0);
        if let Some(halo) = comet_polygon(&spine, head_radius, 1.5) {
            budget.push(FlowPrimitive::Polygon {
                points: halo,
                alpha: 0.28 * fade,
                t_color: tc,
            });
        }
        if let Some(core) = comet_polygon(&spine, head_radius, 1.0) {
            budget.push(FlowPrimitive::Polygon {
                points: core,
                alpha: 0.95 * fade,
                t_color: tc,
            });
        }
    }
}

/// Sample `steps` points along a closed `FlowPath`, wrapping seamlessly modulo `path.length`.
fn sample_closed_arc(path: &FlowPath, s_start: f32, s_end: f32, steps: usize) -> Vec<Point> {
    let len = path.length;
    if len <= 0.0 || steps < 2 {
        return Vec::new();
    }
    let span = s_end - s_start;
    (0..steps)
        .map(|i| {
            let u = i as f32 / (steps - 1) as f32;
            let s = (s_start + span * u).rem_euclid(len);
            path.at(s).0
        })
        .collect()
}

/// Build a curve-following tapered comet polygon along `spine` (tail at index 0, head at last).
fn comet_polygon(spine: &[Point], head_radius: f32, width_mult: f32) -> Option<Vec<Point>> {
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
    let head = *spine.last().unwrap();
    let r = head_radius * width_mult;
    for step in 1..=3 {
        let frac = step as f32 / 4.0;
        let cap_angle = head_angle + FRAC_PI_2 - PI * frac;
        left.push([
            head[0] + cap_angle.cos() * r,
            head[1] + cap_angle.sin() * r,
        ]);
    }
    left.extend(right.into_iter().rev());
    Some(left)
}

fn emit_ripple(
    budget: &mut Budget,
    geom: &EffectGeometry,
    intensity: f32,
    seconds: f32,
    speed: f32,
    sample: EffectSample,
) {
    if let Some(u) = sample.one_shot_progress {
        emit_ripple_ring(budget, geom, u.clamp(0.0, 1.0), intensity);
    } else {
        let period = 1.6 / speed;
        let phase = (seconds / period).rem_euclid(1.0);
        emit_ripple_ring(budget, geom, phase, intensity);
        emit_ripple_ring(budget, geom, (phase + 0.5).rem_euclid(1.0), intensity);
    }
}

fn emit_ripple_ring(budget: &mut Budget, geom: &EffectGeometry, u: f32, intensity: f32) {
    let u = u.clamp(0.0, 1.0);
    let e = ease_out(u);
    let alpha = (1.0 - u).powf(1.5) * 0.75;
    if alpha <= 0.001 {
        return;
    }
    let offset = e * 22.0 * intensity;
    let width = (3.0 - 1.5 * e).max(1.0);

    let pts = &geom.outline.points;
    let n = if pts.len() >= 2 {
        let first = pts[0];
        let last = *pts.last().unwrap();
        if (first[0] - last[0]).hypot(first[1] - last[1]) <= 1e-4 {
            pts.len() - 1
        } else {
            pts.len()
        }
    } else {
        return;
    };
    if n < 3 {
        return;
    }

    let c = geom.centre;
    let mut ring = Vec::with_capacity(n + 1);
    for i in 0..n {
        let prev = pts[(i + n - 1) % n];
        let curr = pts[i];
        let next = pts[(i + 1) % n];

        let e1 = [curr[0] - prev[0], curr[1] - prev[1]];
        let e2 = [next[0] - curr[0], next[1] - curr[1]];
        let l1 = e1[0].hypot(e1[1]);
        let l2 = e2[0].hypot(e2[1]);

        let mut nx = 0.0_f32;
        let mut ny = 0.0_f32;
        if l1 > 1e-4 && l2 > 1e-4 {
            let n1 = [-e1[1] / l1, e1[0] / l1];
            let n2 = [-e2[1] / l2, e2[0] / l2];
            nx = n1[0] + n2[0];
            ny = n1[1] + n2[1];
        }
        let nlen = nx.hypot(ny);
        let (mut dx, mut dy) = if nlen > 1e-4 {
            (nx / nlen, ny / nlen)
        } else {
            let rx = curr[0] - c[0];
            let ry = curr[1] - c[1];
            let rlen = rx.hypot(ry);
            if rlen > 1e-4 {
                (rx / rlen, ry / rlen)
            } else {
                (1.0, 0.0)
            }
        };

        // Ensure outward orientation regardless of polygon winding order.
        let rx = curr[0] - c[0];
        let ry = curr[1] - c[1];
        if dx * rx + dy * ry < 0.0 {
            dx = -dx;
            dy = -dy;
        }

        ring.push([curr[0] + dx * offset, curr[1] + dy * offset]);
    }
    if let Some(&first) = ring.first() {
        ring.push(first);
    }

    budget.push(FlowPrimitive::Polyline {
        points: ring,
        width,
        alpha,
        t_color: u,
    });
}

fn emit_glow_halo(
    budget: &mut Budget,
    geom: &EffectGeometry,
    stroke_width: f32,
    intensity: f32,
    b: f32,
) {
    let b = b.clamp(0.0, 1.0);
    let layers = [
        (
            stroke_width + (14.0 + 8.0 * b) * intensity,
            0.10 + 0.08 * b,
        ),
        (stroke_width + (7.0 + 4.0 * b) * intensity, 0.22 + 0.14 * b),
        (
            stroke_width + (2.5 + 1.5 * b) * intensity,
            0.45 + 0.20 * b,
        ),
    ];

    let paths: Vec<&[Point]> = if !geom.strokes.is_empty() {
        geom.strokes
            .iter()
            .filter(|s| s.points.len() >= 2)
            .map(|s| s.points.as_slice())
            .collect()
    } else if geom.outline.points.len() >= 2 {
        vec![geom.outline.points.as_slice()]
    } else {
        return;
    };

    for (width, alpha) in layers {
        for pts in &paths {
            if !budget.push(FlowPrimitive::Polyline {
                points: pts.to_vec(),
                width: width.max(0.5),
                alpha,
                t_color: 0.0,
            }) {
                return;
            }
        }
    }
}

fn emit_sheen(
    budget: &mut Budget,
    geom: &EffectGeometry,
    speed: f32,
    intensity: f32,
    seconds: f32,
    sample: EffectSample,
) {
    let [x0, y0, x1, y1] = geom.bounds;
    let w = (x1 - x0).max(0.0);
    let h = (y1 - y0).max(0.0);
    if w <= 0.1 || h <= 0.1 || !w.is_finite() || !h.is_finite() {
        return;
    }

    let u = match sample.one_shot_progress {
        Some(p) => p.clamp(0.0, 1.0),
        None => {
            let period = 2.6 / speed;
            let cycle = (seconds / period).rem_euclid(1.0);
            if cycle > 0.45 {
                return;
            }
            cycle / 0.45
        }
    };

    let tilt = 25.0_f32.to_radians().tan();
    let band_w = (0.22 * w * intensity).max(4.0);
    let skew = h * tilt;
    let start_x = x0 - skew * 0.5 - band_w * 0.5;
    let end_x = x1 + skew * 0.5 + band_w * 0.5;
    let xc = start_x + (end_x - start_x) * u;

    // Band quad in CCW/CW order matching polygon clipper.
    let band = vec![
        [xc - band_w * 0.5 + skew * 0.5, y0],
        [xc + band_w * 0.5 + skew * 0.5, y0],
        [xc + band_w * 0.5 - skew * 0.5, y1],
        [xc - band_w * 0.5 - skew * 0.5, y1],
    ];

    let bounds_rect = vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
    let clip_ring = open_ring(&geom.outline.points);
    let clipped = if clip_ring.len() >= 3 && is_convex(&clip_ring) {
        sutherland_hodgman(&band, &clip_ring)
    } else {
        sutherland_hodgman(&band, &bounds_rect)
    };

    if clipped.len() >= 3 {
        budget.push(FlowPrimitive::Polygon {
            points: clipped,
            alpha: 0.22 * intensity.min(1.5),
            t_color: u,
        });
    }
}

fn open_ring(pts: &[Point]) -> Vec<Point> {
    if pts.len() >= 2 {
        let first = pts[0];
        let last = *pts.last().unwrap();
        if (first[0] - last[0]).hypot(first[1] - last[1]) <= 1e-4 {
            return pts[..pts.len() - 1].to_vec();
        }
    }
    pts.to_vec()
}

fn cross(o: Point, a: Point, b: Point) -> f32 {
    (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
}

fn is_convex(poly: &[Point]) -> bool {
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let mut sign = 0.0_f32;
    for i in 0..n {
        let c = cross(poly[i], poly[(i + 1) % n], poly[(i + 2) % n]);
        if c.abs() > 1e-4 {
            if sign == 0.0 {
                sign = c;
            } else if c * sign < 0.0 {
                return false;
            }
        }
    }
    sign != 0.0
}

fn signed_area(poly: &[Point]) -> f32 {
    let n = poly.len();
    if n < 3 {
        return 0.0;
    }
    let mut sum = 0.0_f32;
    for i in 0..n {
        let a = poly[i];
        let b = poly[(i + 1) % n];
        sum += a[0] * b[1] - b[0] * a[1];
    }
    sum * 0.5
}

/// Sutherland–Hodgman convex polygon clipping. Handles either winding order for `clip`.
fn sutherland_hodgman(subject: &[Point], clip: &[Point]) -> Vec<Point> {
    if subject.len() < 3 || clip.len() < 3 {
        return Vec::new();
    }
    let ccw = signed_area(clip) >= 0.0;
    let mut output = subject.to_vec();
    let cn = clip.len();
    for i in 0..cn {
        if output.is_empty() {
            return Vec::new();
        }
        let cp1 = clip[i];
        let cp2 = clip[(i + 1) % cn];
        let input = output;
        output = Vec::with_capacity(input.len() + 1);
        let inside = |p: Point| {
            let c = cross(cp1, cp2, p);
            if ccw { c >= -1e-4 } else { c <= 1e-4 }
        };
        let intersect = |a: Point, b: Point| -> Point {
            let dc = [cp1[0] - cp2[0], cp1[1] - cp2[1]];
            let dp = [a[0] - b[0], a[1] - b[1]];
            let n1 = cp1[0] * cp2[1] - cp1[1] * cp2[0];
            let n2 = a[0] * b[1] - a[1] * b[0];
            let denom = dc[0] * dp[1] - dc[1] * dp[0];
            if denom.abs() <= 1e-6 {
                return a;
            }
            [
                (n1 * dp[0] - n2 * dc[0]) / denom,
                (n1 * dp[1] - n2 * dc[1]) / denom,
            ]
        };
        let mut s = *input.last().unwrap();
        for &e in &input {
            if inside(e) {
                if !inside(s) {
                    output.push(intersect(s, e));
                }
                output.push(e);
            } else if inside(s) {
                output.push(intersect(s, e));
            }
            s = e;
        }
    }
    output
}

fn emit_vortex(
    budget: &mut Budget,
    geom: &EffectGeometry,
    stroke_width: f32,
    speed: f32,
    intensity: f32,
    seconds: f32,
) {
    let total = geom.total_stroke_len;
    if total <= 0.0 || !total.is_finite() || geom.strokes.is_empty() {
        return;
    }
    let win = (total * 0.28).clamp(24.0, 260.0).min(total);
    let head = (seconds * speed * 140.0).rem_euclid(total);
    let width = (stroke_width * (1.2 + 0.8 * intensity)).max(0.5);

    // 4 overlapping sub-segments fading 0.15 -> 0.95.
    const SEGMENTS: usize = 4;
    for i in 0..SEGMENTS {
        let f0 = i as f32 * 0.22;
        let f1 = (f0 + 0.34).min(1.0);
        let alpha = 0.15 + 0.80 * (i as f32 / (SEGMENTS - 1) as f32);
        let seg_start = head - win * (1.0 - f0);
        let seg_end = head - win * (1.0 - f1);
        let s0 = seg_start.rem_euclid(total);
        let s1 = seg_end.rem_euclid(total);
        let t_color = (s1 / total).clamp(0.0, 1.0);

        let ranges: &[(f32, f32)] = if s0 <= s1 {
            &[(s0, s1)]
        } else {
            &[(s0, total), (0.0, s1)]
        };

        for &(r0, r1) in ranges {
            if r1 - r0 <= 0.01 {
                continue;
            }
            for pts in slice_strokes(&geom.strokes, r0, r1) {
                if pts.len() >= 2
                    && !budget.push(FlowPrimitive::Polyline {
                        points: pts,
                        width,
                        alpha,
                        t_color,
                    })
                {
                    return;
                }
            }
        }
    }
}

/// Extract polylines covering global arc-length range `[start, end]` across ordered `strokes`.
fn slice_strokes(strokes: &[FlowPath], start: f32, end: f32) -> Vec<Vec<Point>> {
    let mut out = Vec::new();
    let mut cursor = 0.0_f32;
    for stroke in strokes {
        let len = if stroke.length.is_finite() && stroke.length > 0.0 {
            stroke.length
        } else {
            continue;
        };
        let s_next = cursor + len;
        if s_next > start && cursor < end {
            let lo = (start - cursor).clamp(0.0, len);
            let hi = (end - cursor).clamp(0.0, len);
            if hi - lo > 0.01 {
                let pts = stroke.sample_polyline(lo, hi, 12.0);
                if pts.len() >= 2 {
                    out.push(pts);
                }
            }
        }
        cursor = s_next;
        if cursor >= end {
            break;
        }
    }
    out
}

fn emit_highlight(
    budget: &mut Budget,
    geom: &EffectGeometry,
    speed: f32,
    seconds: f32,
    sample: EffectSample,
) {
    let [x0, y0, x1, y1] = geom.bounds;
    let w = (x1 - x0).max(0.0);
    let h = (y1 - y0).max(0.0);
    if w <= 0.1 || h <= 0.1 || !w.is_finite() || !h.is_finite() {
        return;
    }

    let (wipe, alpha) = match sample.one_shot_progress {
        Some(u) => (ease_out(u), 0.32),
        None => {
            let period = 2.4 / speed;
            let phase = (seconds / period).rem_euclid(1.0);
            if phase < 0.35 {
                (ease_out(phase / 0.35), 0.32)
            } else if phase < 0.75 {
                (1.0, 0.32)
            } else {
                (1.0, 0.32 * (1.0 - (phase - 0.75) / 0.25).clamp(0.0, 1.0))
            }
        }
    };

    let bar_w = w * wipe;
    if bar_w <= 0.1 || alpha <= 0.001 {
        return;
    }
    let bar_h = h * 0.78;
    let y_mid = (y0 + y1) * 0.5;
    let half_h = bar_h * 0.5;

    let rect = vec![
        [x0, y_mid - half_h],
        [x0 + bar_w, y_mid - half_h],
        [x0 + bar_w, y_mid + half_h],
        [x0, y_mid + half_h],
    ];
    budget.push(FlowPrimitive::Polygon {
        points: rect,
        alpha,
        t_color: wipe,
    });
}

// ---------------------------------------------------------------------------
// Tier B live-element helpers
// ---------------------------------------------------------------------------

/// Sampled prefix strokes for [`EffectKind::Trace`].
#[derive(Clone, Debug, PartialEq)]
pub struct TraceSample {
    /// Visible prefix polylines in world coordinates.
    pub strokes: Vec<Vec<Point>>,
    /// Leading pen tip position while drawing (or last emitted point).
    pub tip: Option<Point>,
    /// Opacity multiplier in `0.0..=1.0`.
    pub opacity: f32,
}

/// Compute the self-drawing prefix sample for [`EffectKind::Trace`].
///
/// Cycle phases: draw `0.00..0.65`, hold `0.65..0.85`, fade `0.85..1.00`.
/// For one-shot `Enter` samples, stays fully drawn at `1.0` after `0.65`.
pub fn trace_sample(
    geom: &EffectGeometry,
    effect: &Effect,
    sample: EffectSample,
) -> TraceSample {
    let total = geom.total_stroke_len;
    if total <= 0.0 || !total.is_finite() || geom.strokes.is_empty() {
        return TraceSample {
            strokes: Vec::new(),
            tip: None,
            opacity: 0.0,
        };
    }

    let (p, opacity) = match sample.one_shot_progress {
        Some(u) => {
            let u = u.clamp(0.0, 1.0);
            if u < 0.65 {
                (ease_in_out(u / 0.65), 1.0)
            } else {
                (1.0, 1.0)
            }
        }
        None => {
            let speed = safe_speed(effect.speed);
            let period = (total / (160.0 * speed)).clamp(0.8, 6.0);
            let seconds = if sample.local_seconds.is_finite() {
                sample.local_seconds.max(0.0)
            } else {
                0.0
            };
            let phase = (seconds / period).rem_euclid(1.0);
            if phase < 0.65 {
                (ease_in_out(phase / 0.65), 1.0)
            } else if phase < 0.85 {
                (1.0, 1.0)
            } else {
                (1.0, (1.0 - (phase - 0.85) / 0.15).clamp(0.0, 1.0))
            }
        }
    };

    let target = (p * total).clamp(0.0, total);
    let strokes = if target > 0.0 {
        slice_strokes(&geom.strokes, 0.0, target)
    } else {
        Vec::new()
    };
    let tip = strokes
        .last()
        .and_then(|s| s.last().copied());

    TraceSample {
        strokes,
        tip,
        opacity,
    }
}

/// Deterministic living-ink seed for [`EffectKind::Boil`].
/// Cycles exactly 3 seeds at `6.0 * speed` frames per second.
pub fn boil_seed(base_seed: u64, effect: &Effect, sample: EffectSample) -> u64 {
    let speed = safe_speed(effect.speed);
    let t = if sample.local_seconds.is_finite() && sample.local_seconds >= 0.0 {
        sample.local_seconds
    } else {
        0.0
    };
    let frame_idx = (t * 6.0 * speed).floor() as u64 % 3;
    base_seed.wrapping_add(frame_idx.wrapping_mul(0x9E37_79B9))
}

/// Scale factor for [`EffectKind::Breathe`]: `1.0 + 0.04 * intensity * (0.5 - 0.5 * cos(...))`.
pub fn breathe_scale(effect: &Effect, sample: EffectSample) -> f32 {
    let speed = safe_speed(effect.speed);
    let intensity = safe_intensity(effect.intensity);
    let t = if sample.local_seconds.is_finite() {
        sample.local_seconds
    } else {
        0.0
    };
    1.0 + 0.04 * intensity * (0.5 - 0.5 * (t * speed * TAU * 0.6).cos())
}

/// Vertical hover offset in world units for [`EffectKind::Float`].
pub fn float_offset_y(effect: &Effect, sample: EffectSample) -> f32 {
    let speed = safe_speed(effect.speed);
    let intensity = safe_intensity(effect.intensity);
    let t = if sample.local_seconds.is_finite() {
        sample.local_seconds
    } else {
        0.0
    };
    -(4.0 * intensity) * (t * speed * TAU * 0.45).sin()
}

/// Subtle ease-out pop scale for presentation click pulse (`age` in `0.0..=1.0`).
pub fn pop_scale(age: f32) -> f32 {
    1.0 + 0.035 * (age.clamp(0.0, 1.0) * PI).sin()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Document, Element, Style};

    fn make_rect(id: &str, x: f32, y: f32, w: f32, h: f32, corner_radius: f32) -> Element {
        Element {
            id: id.into(),
            kind: "rectangle".into(),
            x,
            y,
            w,
            h,
            style: Style {
                corner_radius,
                ..Style::default()
            },
            ..Element::default()
        }
    }

    fn make_ellipse(id: &str, x: f32, y: f32, w: f32, h: f32) -> Element {
        Element {
            id: id.into(),
            kind: "ellipse".into(),
            x,
            y,
            w,
            h,
            ..Element::default()
        }
    }

    fn make_spiral(id: &str) -> Element {
        // Two-stroke hand-drawn spiral (polyline with 40 points split into 2 strokes).
        let mut s1 = String::new();
        let mut s2 = String::new();
        for i in 0..20 {
            let a = i as f32 * 0.45;
            let r = 5.0 + i as f32 * 2.5;
            let px = 60.0 + a.cos() * r;
            let py = 60.0 + a.sin() * r;
            if i == 0 {
                s1.push_str(&format!("M {px:.2} {py:.2}"));
            } else {
                s1.push_str(&format!(" L {px:.2} {py:.2}"));
            }
        }
        for i in 20..40 {
            let a = i as f32 * 0.45;
            let r = 5.0 + i as f32 * 2.5;
            let px = 60.0 + a.cos() * r;
            let py = 60.0 + a.sin() * r;
            if i == 20 {
                s2.push_str(&format!("M {px:.2} {py:.2}"));
            } else {
                s2.push_str(&format!(" L {px:.2} {py:.2}"));
            }
        }
        Element {
            id: id.into(),
            kind: "freehand".into(),
            x: 0.0,
            y: 0.0,
            w: 220.0,
            h: 220.0,
            d: Some(format!("{s1} {s2}")),
            ..Element::default()
        }
    }

    fn geom_for(e: Element) -> EffectGeometry {
        let doc = Document {
            elements: vec![e],
            ..Document::default()
        };
        let index = Index::new(&doc);
        EffectGeometry::for_element(&index, &doc.elements[0])
    }

    fn count_vertices(prims: &[FlowPrimitive]) -> usize {
        prims.iter().map(primitive_vertices).sum()
    }

    fn polyline_length(pts: &[Point]) -> f32 {
        pts.windows(2)
            .map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]))
            .sum()
    }

    #[test]
    fn orbit_wraps_smoothly_around_rounded_rect_and_ellipse() {
        let rect_geom = geom_for(make_rect("r", 10.0, 20.0, 120.0, 80.0, 16.0));
        let ellipse_geom = geom_for(make_ellipse("e", 10.0, 20.0, 120.0, 80.0));
        let effect = Effect {
            kind: EffectKind::Orbit,
            speed: 1.0,
            intensity: 1.5, // two opposite comets
            ..Effect::default()
        };

        for geom in [&rect_geom, &ellipse_geom] {
            for step in 0..20 {
                let t = step as f32 * 0.23;
                let sample = EffectSample {
                    local_seconds: t,
                    one_shot_progress: None,
                };
                let prims = overlay_primitives(geom, &effect, 2.0, sample);
                assert!(!prims.is_empty(), "orbit must emit primitives at t={t}");
                assert!(prims.len() <= MAX_FLOW_PRIMITIVES);
                assert!(count_vertices(&prims) <= MAX_FLOW_VERTICES);
                let polys = prims
                    .iter()
                    .filter(|p| matches!(p, FlowPrimitive::Polygon { .. }))
                    .count();
                assert_eq!(polys, 4, "two comets * (halo + core) expected");
                for p in &prims {
                    match p {
                        FlowPrimitive::Polygon { points, alpha, .. } => {
                            assert!(alpha.is_finite() && *alpha > 0.0);
                            for pt in points {
                                assert!(pt[0].is_finite() && pt[1].is_finite());
                            }
                        }
                        FlowPrimitive::Polyline { points, alpha, .. } => {
                            assert!(alpha.is_finite() && *alpha > 0.0);
                            for pt in points {
                                assert!(pt[0].is_finite() && pt[1].is_finite());
                            }
                        }
                        FlowPrimitive::Circle { .. } => {}
                    }
                }
            }
        }
    }

    #[test]
    fn ripple_expands_outward_and_fades_to_zero() {
        let geom = geom_for(make_rect("r", 100.0, 100.0, 100.0, 60.0, 8.0));
        let effect = Effect {
            kind: EffectKind::Ripple,
            trigger: EffectTrigger::Enter,
            intensity: 1.0,
            ..Effect::default()
        };

        let early = overlay_primitives(
            &geom,
            &effect,
            2.0,
            EffectSample {
                local_seconds: 0.1,
                one_shot_progress: Some(0.1),
            },
        );
        let late = overlay_primitives(
            &geom,
            &effect,
            2.0,
            EffectSample {
                local_seconds: 0.9,
                one_shot_progress: Some(0.9),
            },
        );
        let done = overlay_primitives(
            &geom,
            &effect,
            2.0,
            EffectSample {
                local_seconds: 1.0,
                one_shot_progress: Some(1.0),
            },
        );

        let avg_dist = |prims: &[FlowPrimitive]| -> (f32, f32) {
            match &prims[0] {
                FlowPrimitive::Polyline { points, alpha, .. } => {
                    let sum: f32 = points
                        .iter()
                        .map(|p| (p[0] - geom.centre[0]).hypot(p[1] - geom.centre[1]))
                        .sum();
                    (sum / points.len() as f32, *alpha)
                }
                _ => panic!("expected ripple polyline"),
            }
        };

        let (d_early, a_early) = avg_dist(&early);
        let (d_late, a_late) = avg_dist(&late);
        assert!(
            d_late > d_early,
            "ripple should expand outward: early={d_early}, late={d_late}"
        );
        assert!(
            a_late < a_early,
            "ripple should fade out: early={a_early}, late={a_late}"
        );
        assert!(done.is_empty(), "ripple at progress=1.0 should fade to empty");
    }

    #[test]
    fn trace_prefix_length_is_monotonic_on_multi_stroke_spiral() {
        let geom = geom_for(make_spiral("sp"));
        assert_eq!(geom.strokes.len(), 2, "spiral fixture should have 2 strokes");
        assert!(geom.total_stroke_len > 100.0);

        let effect = Effect {
            kind: EffectKind::Trace,
            trigger: EffectTrigger::Enter,
            ..Effect::default()
        };

        let mut prev_len = 0.0_f32;
        for step in 0..=20 {
            let u = step as f32 / 20.0;
            let ts = trace_sample(
                &geom,
                &effect,
                EffectSample {
                    local_seconds: u,
                    one_shot_progress: Some(u),
                },
            );
            let len: f32 = ts.strokes.iter().map(|s| polyline_length(s)).sum();
            assert!(
                len + 1e-2 >= prev_len,
                "trace length must be monotonic: prev={prev_len}, curr={len} at u={u}"
            );
            assert!(ts.opacity == 1.0, "Enter trace stays visible");
            if u >= 0.65 {
                assert!(
                    (len - geom.total_stroke_len).abs() < 1.0,
                    "Enter trace should settle fully drawn"
                );
            }
            if u > 0.0 {
                assert!(ts.tip.is_some());
            }
            prev_len = len;
        }
    }

    #[test]
    fn boil_cycles_exactly_three_deterministic_seeds() {
        let effect = Effect {
            kind: EffectKind::Boil,
            speed: 1.0,
            ..Effect::default()
        };
        let base = 42_u64;
        let mut seen = HashSet::new();
        for frame in 0..12 {
            let t = frame as f32 / 6.0 + 0.01;
            let seed = boil_seed(
                base,
                &effect,
                EffectSample {
                    local_seconds: t,
                    one_shot_progress: None,
                },
            );
            seen.insert(seed);
            // Determinism: calling again yields the exact same seed.
            assert_eq!(
                seed,
                boil_seed(
                    base,
                    &effect,
                    EffectSample {
                        local_seconds: t,
                        one_shot_progress: None,
                    }
                )
            );
        }
        assert_eq!(seen.len(), 3, "boil must cycle exactly 3 distinct seeds");
    }

    #[test]
    fn arrival_trigger_fires_after_incoming_pulse_reaches_target() {
        let effect = Effect {
            kind: EffectKind::Ripple,
            trigger: EffectTrigger::Arrival,
            speed: 1.0,
            ..Effect::default()
        };
        let selected = HashSet::new();
        let clock = EffectClock::Editor {
            selected: &selected,
        };

        // No arrival yet.
        assert!(effect_time_for("node", &effect, &[], &clock, 2.0).is_none());

        // Past burst duration (0.85s at speed=1.0).
        assert!(effect_time_for("node", &effect, &[1.5], &clock, 2.0).is_none());

        // Multiple incoming connectors: picks the most recent (minimum) arrival.
        let sample = effect_time_for("node", &effect, &[1.2, 0.2, 0.5], &clock, 2.0)
            .expect("should fire for 0.2s arrival");
        assert!((sample.local_seconds - 0.2).abs() < 1e-5);
        let progress = sample.one_shot_progress.expect("one-shot progress expected");
        assert!((progress - 0.2 / 0.85).abs() < 1e-4);
    }

    #[test]
    fn sheen_clips_cleanly_inside_element_bounds() {
        let geom = geom_for(make_rect("r", 50.0, 40.0, 140.0, 90.0, 12.0));
        let effect = Effect {
            kind: EffectKind::Sheen,
            intensity: 1.0,
            ..Effect::default()
        };
        let [x0, y0, x1, y1] = geom.bounds;

        let mut saw_polygon = false;
        for step in 0..20 {
            let t = step as f32 * 0.1;
            let prims = overlay_primitives(
                &geom,
                &effect,
                2.0,
                EffectSample {
                    local_seconds: t,
                    one_shot_progress: None,
                },
            );
            for p in prims {
                if let FlowPrimitive::Polygon { points, .. } = p {
                    saw_polygon = true;
                    for pt in points {
                        assert!(
                            pt[0] >= x0 - 0.05 && pt[0] <= x1 + 0.05,
                            "sheen x out of bounds: {} not in [{x0}, {x1}]",
                            pt[0]
                        );
                        assert!(
                            pt[1] >= y0 - 0.05 && pt[1] <= y1 + 0.05,
                            "sheen y out of bounds: {} not in [{y0}, {y1}]",
                            pt[1]
                        );
                    }
                }
            }
        }
        assert!(saw_polygon, "sheen should emit clipped polygons during sweep");
    }

    #[test]
    fn vortex_wraps_across_spiral_end_without_panic() {
        let geom = geom_for(make_spiral("sp"));
        let effect = Effect {
            kind: EffectKind::Vortex,
            speed: 1.5,
            intensity: 1.2,
            ..Effect::default()
        };

        for step in 0..30 {
            let t = step as f32 * 0.25;
            let prims = overlay_primitives(
                &geom,
                &effect,
                2.5,
                EffectSample {
                    local_seconds: t,
                    one_shot_progress: None,
                },
            );
            assert!(!prims.is_empty(), "vortex must emit segments at t={t}");
            assert!(prims.len() <= MAX_FLOW_PRIMITIVES);
            assert!(count_vertices(&prims) <= MAX_FLOW_VERTICES);
            for p in &prims {
                if let FlowPrimitive::Polyline {
                    points,
                    alpha,
                    width,
                    ..
                } = p
                {
                    assert!(points.len() >= 2);
                    assert!(alpha.is_finite() && *alpha >= 0.14 && *alpha <= 1.0);
                    assert!(width.is_finite() && *width > 0.0);
                }
            }
        }
    }

    #[test]
    fn pulse_and_glow_presentation_helpers_emit_valid_primitives() {
        let geom = geom_for(make_rect("r", 0.0, 0.0, 100.0, 60.0, 10.0));

        // Out-of-range pulse age emits nothing.
        assert!(pulse_overlay_primitives(&geom, -0.1).is_empty());
        assert!(pulse_overlay_primitives(&geom, 1.1).is_empty());

        let pulse = pulse_overlay_primitives(&geom, 0.4);
        assert!(pulse.len() >= 4, "pulse should emit ripple + 3 glow layers");
        assert!(pulse.len() <= MAX_FLOW_PRIMITIVES);
        assert!(count_vertices(&pulse) <= MAX_FLOW_VERTICES);

        let glow = glow_overlay_primitives(&geom, 0.7);
        assert_eq!(glow.len(), 3, "glow helper should emit 3 halo layers");
        assert!(count_vertices(&glow) <= MAX_FLOW_VERTICES);

        // Pop scale starts at 1.0, peaks at 1.035, returns to 1.0.
        assert!((pop_scale(0.0) - 1.0).abs() < 1e-5);
        assert!((pop_scale(0.5) - 1.035).abs() < 1e-5);
        assert!((pop_scale(1.0) - 1.0).abs() < 1e-5);
    }
}
