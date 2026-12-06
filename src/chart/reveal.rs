//! How a chart's parts are drawn as its replay reveals them. A part with a window is drawn from its
//! start to its end: a line is traced along its length, a box grows out of its edge and an area is cut
//! off at its head. The pen tip is at that head, so the replay's stretches follow the same path that
//! `shape_at` draws.
use super::layout::{Grow, Part, Plan, Reveal, Shape};
use crate::geometry::Point;

/// Points along a box's edge as it grows, less one. The pen follows the edge at this many steps.
const STEPS: usize = 24;

/// The longest chord the pen may cut across a line, in document units. Between two points the pen moves
/// in a straight line, so a short chord stays on the edge it follows, corners included.
const CHORD: f32 = 2.0;

/// One stretch of a chart's replay: the pen travels along `path` (in the element's coordinates) from
/// `from` to `to` seconds of the replay.
#[derive(Clone, Debug, PartialEq)]
pub struct Stretch {
    pub from: f32,
    pub to: f32,
    /// Where the pen is at each point, in the element's coordinates.
    pub path: Vec<Point>,
    /// The share of the stretch's duration at which the pen is at each point of `path`. Ascending,
    /// from 0 to 1.
    pub shares: Vec<f32>,
}

/// The stretches of a plan's replay, in order. A part with a window of its own is a stretch, unless an
/// earlier stretch covers its time. The pen rests at the last place between stretches, so the
/// stretches cover the whole replay from its first second to its last.
pub fn stretches(plan: &Plan) -> Vec<Stretch> {
    let mut parts: Vec<&Part> = plan.parts.iter().filter(|p| p.end > p.start).collect();
    parts.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut out: Vec<Stretch> = Vec::new();
    let mut covered = 0.0_f32;
    for part in parts {
        if part.start < covered {
            continue;
        }
        let (path, shares) = path(part);
        if part.start > covered {
            let at = rest_point(&out, &path);
            out.push(rest(covered, part.start, at));
        }
        covered = part.end;
        out.push(Stretch {
            from: part.start,
            to: part.end,
            path,
            shares,
        });
    }
    if !out.is_empty() && covered < plan.seconds() {
        let at = rest_point(&out, &[]);
        out.push(rest(covered, plan.seconds(), at));
    }
    out
}

/// A stretch in which the pen rests at `at`.
fn rest(from: f32, to: f32, at: Point) -> Stretch {
    Stretch {
        from,
        to,
        path: vec![at, at],
        shares: vec![0.0, 1.0],
    }
}

/// Where the pen rests between stretches: where the last one ended, or where the next one starts.
fn rest_point(out: &[Stretch], next: &[Point]) -> Point {
    out.last()
        .and_then(|s| s.path.last().copied())
        .or_else(|| next.first().copied())
        .unwrap_or([0.0, 0.0])
}

/// The part as it is drawn `t` seconds into the chart's replay. None while none of it is drawn yet.
pub fn shape_at(part: &Part, t: f32) -> Option<Shape> {
    let u = share(part, t)?;
    let mut shape = part.shape.clone();
    match (&part.reveal, &mut shape) {
        (Reveal::Trace, Shape::Poly { points, .. }) if u < 1.0 => *points = prefix(points, u),
        (Reveal::Sweep(top), Shape::Poly { points, .. }) if u < 1.0 => {
            *points = clip_left(points, head_on(top, u)[0]);
        }
        (Reveal::Rise(grow), Shape::Box { rect, .. }) => {
            *rect = grown(*rect, *grow, ease(u));
            if rect[2] - rect[0] <= 0.0 || rect[3] - rect[1] <= 0.0 {
                return None;
            }
        }
        _ => {}
    }
    Some(shape)
}

/// How far through its window a part is at `t` seconds: None before it starts, 1 once it is complete.
/// A part with no window of its own is complete the moment it starts.
fn share(part: &Part, t: f32) -> Option<f32> {
    if t < part.start {
        return None;
    }
    if part.end <= part.start || t >= part.end {
        return Some(1.0);
    }
    Some((t - part.start) / (part.end - part.start))
}

/// Where the pen is over a part's window, and the share of the window at each point. A line is followed
/// along its own vertices; a box's edge is sampled at even shares of its growth.
fn path(part: &Part) -> (Vec<Point>, Vec<f32>) {
    match (&part.reveal, &part.shape) {
        (Reveal::Trace, Shape::Poly { points, .. }) => along(points),
        (Reveal::Sweep(top), _) => along(top),
        _ => (0..=STEPS)
            .map(|k| {
                let u = k as f32 / STEPS as f32;
                (head_at(part, u), u)
            })
            .unzip(),
    }
}

/// The pen's path along a line: its vertices, with points between them so no chord is longer than
/// `CHORD`. A point's share is its place along the length, so the pen keeps a steady pace.
fn along(points: &[Point]) -> (Vec<Point>, Vec<f32>) {
    let first = points.first().copied().unwrap_or([0.0, 0.0]);
    let total = length(points);
    if total <= 0.0 {
        return (vec![first, first], vec![0.0, 1.0]);
    }
    let mut path = vec![first];
    let mut shares = vec![0.0];
    let mut walked = 0.0;
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let seg = distance(a, b);
        let pieces = (seg / CHORD).ceil().max(1.0) as usize;
        for k in 1..=pieces {
            let f = k as f32 / pieces as f32;
            path.push(if k == pieces {
                b
            } else {
                [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f]
            });
            shares.push((walked + seg * f) / total);
        }
        walked += seg;
    }
    if let Some(last) = shares.last_mut() {
        *last = 1.0;
    }
    (path, shares)
}

/// The head of a part a share `u` of the way through its window.
fn head_at(part: &Part, u: f32) -> Point {
    match (&part.reveal, &part.shape) {
        (Reveal::Trace, Shape::Poly { points, .. }) => head_on(points, u),
        (Reveal::Sweep(top), _) => head_on(top, u),
        (Reveal::Rise(grow), Shape::Box { rect, .. }) => edge_point(*rect, *grow, ease(u)),
        _ => location(&part.shape),
    }
}

/// Ease-out: a bar rises quickly and settles on its height.
fn ease(u: f32) -> f32 {
    1.0 - (1.0 - u.clamp(0.0, 1.0)).powi(2)
}

/// The rectangle of a box after `f` of it has grown out of its `grow` edge.
fn grown([l, t, r, b]: [f32; 4], grow: Grow, f: f32) -> [f32; 4] {
    match grow {
        Grow::Up => [l, b - (b - t) * f, r, b],
        Grow::Down => [l, t, r, t + (b - t) * f],
        Grow::Right => [l, t, l + (r - l) * f, b],
        Grow::Left => [r - (r - l) * f, t, r, b],
    }
}

/// The midpoint of the edge that is moving, as a box grows: where the pen is while it rises.
fn edge_point(rect: [f32; 4], grow: Grow, f: f32) -> Point {
    let [l, t, r, b] = grown(rect, grow, f);
    match grow {
        Grow::Up => [(l + r) / 2.0, t],
        Grow::Down => [(l + r) / 2.0, b],
        Grow::Right => [r, (t + b) / 2.0],
        Grow::Left => [l, (t + b) / 2.0],
    }
}

/// Where a shape that does not grow sits: a dot's centre, a box's or label's middle, a line's start.
fn location(shape: &Shape) -> Point {
    match shape {
        Shape::Dot { centre, .. } => *centre,
        Shape::Box { rect, .. } | Shape::Backdrop { rect } | Shape::Text { rect, .. } => {
            [(rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0]
        }
        Shape::Poly { points, .. } => points.first().copied().unwrap_or([0.0, 0.0]),
    }
}

/// The point a share `u` of the way along a line, by its length.
fn head_on(points: &[Point], u: f32) -> Point {
    prefix(points, u).last().copied().unwrap_or([0.0, 0.0])
}

/// The points of a line from its first point up to the point a share `u` of the way along its length.
fn prefix(points: &[Point], u: f32) -> Vec<Point> {
    let Some(&first) = points.first() else {
        return Vec::new();
    };
    if u >= 1.0 {
        return points.to_vec();
    }
    let target = length(points) * u.max(0.0);
    let mut out = vec![first];
    let mut walked = 0.0;
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let seg = distance(a, b);
        if walked + seg >= target {
            let f = if seg > 0.0 {
                (target - walked) / seg
            } else {
                0.0
            };
            out.push([a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f]);
            return out;
        }
        walked += seg;
        out.push(b);
    }
    out
}

/// The length of a line through its points.
fn length(points: &[Point]) -> f32 {
    points
        .windows(2)
        .map(|pair| distance(pair[0], pair[1]))
        .sum()
}

fn distance(a: Point, b: Point) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// The part of a closed outline that lies left of `x`, cut along the vertical line at `x`.
fn clip_left(points: &[Point], x: f32) -> Vec<Point> {
    let mut out = Vec::new();
    for (i, &a) in points.iter().enumerate() {
        let b = points[(i + 1) % points.len()];
        let (a_in, b_in) = (a[0] <= x, b[0] <= x);
        if a_in {
            out.push(a);
        }
        if a_in != b_in {
            let f = (x - a[0]) / (b[0] - a[0]);
            out.push([x, a[1] + (b[1] - a[1]) * f]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(start: f32, end: f32, reveal: Reveal, shape: Shape) -> Part {
        Part {
            start,
            end,
            reveal,
            shape,
        }
    }

    fn line() -> Shape {
        Shape::Poly {
            points: vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]],
            closed: false,
            stroke: "#000000".into(),
            width: 1.0,
            dash: crate::scene::Dash::Solid,
            fill: None,
        }
    }

    #[test]
    fn a_traced_line_ends_at_the_pen_and_is_whole_at_its_end() {
        let p = part(1.0, 3.0, Reveal::Trace, line());
        assert!(shape_at(&p, 0.5).is_none());
        let Some(Shape::Poly { points, .. }) = shape_at(&p, 2.0) else {
            panic!("a traced line");
        };
        // Halfway along a length of 20 is the corner, so the head is there.
        assert_eq!(points.last().copied(), Some([10.0, 0.0]));
        assert_eq!(head_at(&p, 0.5), [10.0, 0.0]);
        assert_eq!(shape_at(&p, 3.0), Some(line()));
    }

    #[test]
    fn a_bar_rises_from_its_baseline_with_ease_out() {
        let rect = [0.0, 0.0, 10.0, 100.0];
        let p = part(
            0.0,
            1.0,
            Reveal::Rise(Grow::Up),
            Shape::Box {
                rect,
                colour: "#000000".into(),
                fill: crate::scene::FillStyle::Solid,
            },
        );
        let height = |t: f32| match shape_at(&p, t) {
            Some(Shape::Box { rect, .. }) => rect[3] - rect[1],
            _ => 0.0,
        };
        assert_eq!(height(0.0), 0.0);
        assert!(
            height(0.5) > 50.0,
            "ease-out is ahead of linear at the middle"
        );
        assert_eq!(height(1.0), 100.0);
        // The baseline stays put while the top rises.
        let Some(Shape::Box { rect, .. }) = shape_at(&p, 0.3) else {
            panic!("a rising bar");
        };
        assert_eq!(rect[3], 100.0);
        assert_eq!(head_at(&p, 0.5), [5.0, 100.0 - height(0.5)]);
    }

    #[test]
    fn a_sweep_is_cut_at_the_head_on_its_top_edge() {
        let top = vec![[0.0, 10.0], [10.0, 10.0], [20.0, 10.0]];
        let outline = vec![[0.0, 10.0], [20.0, 10.0], [20.0, 50.0], [0.0, 50.0]];
        let p = part(
            0.0,
            1.0,
            Reveal::Sweep(top),
            Shape::Poly {
                points: outline,
                closed: true,
                stroke: "#000000".into(),
                width: 1.0,
                dash: crate::scene::Dash::Solid,
                fill: None,
            },
        );
        let Some(Shape::Poly { points, .. }) = shape_at(&p, 0.5) else {
            panic!("a swept area");
        };
        assert!(points.iter().all(|q| q[0] <= 10.0 + 1e-4), "{points:?}");
    }

    #[test]
    fn stretches_cover_the_replay_in_order_with_rests_between_parts() {
        let plan = Plan {
            parts: vec![
                part(0.0, 0.6, Reveal::Trace, line()),
                part(
                    1.0,
                    1.25,
                    Reveal::Pop,
                    Shape::Dot {
                        centre: [5.0, 5.0],
                        radius: 2.0,
                        colour: "#000000".into(),
                    },
                ),
                part(
                    1.25,
                    1.25,
                    Reveal::Pop,
                    Shape::Dot {
                        centre: [9.0, 9.0],
                        radius: 2.0,
                        colour: "#000000".into(),
                    },
                ),
            ],
            datums: Vec::new(),
            axes: 0.6,
            data: 1.0,
            labels: 0.4,
            ..Plan::default()
        };
        let out = stretches(&plan);
        assert_eq!(out.first().map(|s| s.from), Some(0.0));
        assert_eq!(out.last().map(|s| s.to), Some(2.0));
        for pair in out.windows(2) {
            assert_eq!(pair[0].to, pair[1].from, "stretches are contiguous");
            assert!(pair[0].to > pair[0].from);
        }
        // The rest between 0.6 s and 1 s holds the pen where the line ended.
        assert_eq!(out[1].path, vec![[10.0, 10.0], [10.0, 10.0]]);
    }

    /// The pen is drawn by the ink engine, which moves in straight lines between the samples it is
    /// given. Along a zigzag, its nib must stay on the end of the line `shape_at` draws, at every moment
    /// of the replay, not merely near the stroke's own samples.
    #[test]
    fn the_pen_stays_on_the_end_of_a_zigzag_line_at_every_moment() {
        use crate::ink;
        let zigzag = vec![
            [0.0, 0.0],
            [300.0, 400.0],
            [40.0, 380.0],
            [520.0, 60.0],
            [90.0, 300.0],
            [600.0, 20.0],
        ];
        let p = part(
            0.0,
            5.0,
            Reveal::Trace,
            Shape::Poly {
                points: zigzag,
                closed: false,
                stroke: "#000000".into(),
                width: 1.0,
                dash: crate::scene::Dash::Solid,
                fill: None,
            },
        );
        let plan = Plan {
            parts: vec![p.clone()],
            datums: Vec::new(),
            axes: 0.0,
            data: 5.0,
            labels: 0.0,
            ..Plan::default()
        };
        let out = stretches(&plan);
        assert_eq!(out.len(), 1, "one stretch for the one line");
        let stretch = &out[0];
        let duration = stretch.to - stretch.from;
        let stroke = ink::InkStroke {
            samples: stretch
                .path
                .iter()
                .zip(&stretch.shares)
                .map(|(q, share)| ink::Sample {
                    x: q[0],
                    y: q[1],
                    width: 2.0,
                    t: duration * share,
                })
                .collect(),
            duration,
            corners: Vec::new(),
        };
        let frames = 2000;
        let mut worst = 0.0_f32;
        for k in 0..=frames {
            let local = duration * k as f32 / frames as f32;
            let nib = stroke.at(local).expect("the pen is down");
            let Some(Shape::Poly { points, .. }) = shape_at(&p, stretch.from + local) else {
                panic!("a traced line");
            };
            let head = points.last().copied().expect("a head");
            worst = worst.max((nib.x - head[0]).hypot(nib.y - head[1]));
        }
        assert!(worst < 0.5, "the nib is {worst} units from the line's end");
    }
}
