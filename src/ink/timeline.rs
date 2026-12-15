//! Replays a set of strokes as a hand would make them: travel, pauses for thought, and speed.
use super::{
    InkStroke,
    hand::{Rng, smooth},
    motion::{glide, hump},
};
use crate::scene::{Brush, Stage};

/// Longest replay built, whatever the recording says.
const LONGEST: f64 = 24.0 * 3_600.0;
/// Pauses are never cut below this share before the hand is made faster.
const LEAST_PAUSE: f64 = 0.35;
/// And never stretched beyond this before the hand is made slower.
const MOST_PAUSE: f64 = 2.0;

/// A stroke to replay, in drawing order.
#[derive(Clone, Copy, Debug)]
pub struct Timed<'a> {
    pub stroke: &'a InkStroke,
    pub brush: Brush,
    /// The caller's index for the stroke's colour.
    pub colour: usize,
    pub stage: Stage,
    /// Strokes of one object share a group.
    pub group: &'a str,
    /// Strokes that belong to one gesture, such as a callout and the parts it links. Between two of
    /// them the pen does not reach for another group, stage, brush or colour.
    pub gesture: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Timeline {
    /// Seconds.
    pub duration: f32,
    /// Seconds the hand would take unhurried.
    pub natural: f32,
    pub stages: Vec<StageRange>,
    tracks: Vec<Track>,
    centre: [f32; 2],
    reach: f32,
}

/// A run of strokes of one stage.
#[derive(Clone, Debug, PartialEq)]
pub struct StageRange {
    pub stage: Stage,
    pub start: f32,
    pub end: f32,
    /// Stroke indices, the last one excluded.
    pub strokes: std::ops::Range<usize>,
}

#[derive(Clone, Debug, PartialEq)]
struct Track {
    /// When the pen left the paper before this stroke, began travelling, touched, and lifted.
    left: f64,
    travel: f64,
    start: f64,
    end: f64,
    bend: f64,
    height: f64,
    /// x, y and seconds from the start of the stroke.
    path: Vec<[f32; 3]>,
    brush: Brush,
    colour: usize,
    stage: Stage,
}

/// Where the pen is at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    /// Strokes `0..finished` are complete.
    pub finished: usize,
    /// The stroke being drawn, when the pen is down.
    pub current: Option<Current>,
    pub x: f32,
    pub y: f32,
    /// 0 on the paper to 1 at its highest.
    pub lift: f32,
    /// Direction of the pen's body from the tip, in radians clockwise from the x axis.
    pub angle: f32,
    /// The brush and colour in hand. They change while the pen is up.
    pub brush: Brush,
    pub colour: usize,
    pub stage: Stage,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Current {
    pub stroke: usize,
    /// The last sample reached.
    pub sample: usize,
    /// Seconds into the stroke at its own pace, for `InkStroke::slice`.
    pub time: f32,
}

/// Fitts's law: time to move the pen to a target a nib's width across.
pub fn travel_seconds(distance: f64) -> f64 {
    0.055 + 0.075 * (distance.max(0.0) / 9.0 + 1.0).log2()
}

/// Lays strokes out in time. `target` is the wanted length in seconds; `None` keeps the hand's own.
pub fn timeline(strokes: &[Timed], target: Option<f32>, seed: &str) -> Timeline {
    let mut rng = Rng::new(seed, 11);
    let drawn: Vec<(usize, &Timed)> = strokes
        .iter()
        .enumerate()
        .filter(|(_, s)| !s.stroke.samples.is_empty())
        .collect();
    let mut tracks: Vec<Track> = Vec::with_capacity(strokes.len());
    let mut now = 0.0f64;
    let mut previous: Option<&Timed> = None;
    for s in strokes {
        let Some(first) = s.stroke.samples.first() else {
            // Keep indices aligned: an empty stroke takes no time.
            tracks.push(Track::empty(now, s));
            continue;
        };
        let (think, travel, height) = match previous {
            None => (0.0, 0.4, 1.0),
            Some(p) => gap(p, s, [first.x, first.y], &mut rng),
        };
        let left = now;
        now += think;
        let begin = now;
        now += travel;
        let start = now;
        now += f64::from(s.stroke.duration.max(0.0)).min(LONGEST);
        tracks.push(Track {
            left,
            travel: begin,
            start,
            end: now,
            bend: rng.range(-0.15, 0.15),
            height,
            path: s.stroke.samples.iter().map(|q| [q.x, q.y, q.t]).collect(),
            brush: s.brush,
            colour: s.colour,
            stage: s.stage,
        });
        previous = Some(s);
    }
    if drawn.is_empty() {
        return Timeline::default();
    }
    // A moment to look at the result.
    let rest = 0.6;
    let natural = now + rest;
    let drawing: f64 = tracks.iter().map(|t| t.end - t.start).sum();
    let pausing = natural - drawing;
    let target = target
        .filter(|t| t.is_finite() && *t > 0.0)
        .map_or(natural.min(LONGEST), |t| f64::from(t).clamp(0.05, LONGEST));
    let pause = ((target - drawing) / pausing).clamp(LEAST_PAUSE, MOST_PAUSE);
    let pace = target / (pausing * pause + drawing).max(1e-9);
    let (mut from, mut to) = (0.0, 0.0);
    for t in &mut tracks {
        let mut step = |until: &mut f64, k: f64| {
            let span = *until - from;
            from = *until;
            to += span * k * pace;
            *until = to;
        };
        step(&mut t.left, pause);
        step(&mut t.travel, pause);
        step(&mut t.start, pause);
        step(&mut t.end, 1.0);
    }
    let mut stages: Vec<StageRange> = Vec::new();
    for (i, t) in tracks.iter().enumerate() {
        match stages.last_mut() {
            Some(r) if r.stage == t.stage => {
                r.end = t.end as f32;
                r.strokes.end = i + 1;
            }
            last => {
                // The pause before a stage belongs to it.
                let start = if last.is_some() { t.left as f32 } else { 0.0 };
                stages.push(StageRange {
                    stage: t.stage,
                    start,
                    end: t.end as f32,
                    strokes: i..i + 1,
                });
            }
        }
    }
    if let Some(last) = stages.last_mut() {
        last.end = target as f32;
    }
    let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for p in tracks.iter().flat_map(|t| &t.path) {
        b = [
            b[0].min(p[0]),
            b[1].min(p[1]),
            b[2].max(p[0]),
            b[3].max(p[1]),
        ];
    }
    Timeline {
        duration: target as f32,
        natural: natural as f32,
        stages,
        tracks,
        centre: [(b[0] + b[2]) * 0.5, (b[1] + b[3]) * 0.5],
        reach: ((b[2] - b[0]).max(b[3] - b[1]) * 0.5).max(1.0),
    }
}

/// Seconds of thought, seconds of travel, and how high the pen goes.
fn gap(a: &Timed, b: &Timed, to: [f32; 2], rng: &mut Rng) -> (f64, f64, f64) {
    let from = a.stroke.samples.last().map_or(to, |s| [s.x, s.y]);
    let distance = f64::from(to[0] - from[0]).hypot(f64::from(to[1] - from[1]));
    // Some pauses are longer than others even when nothing changes.
    let mut think = (-rng.unit().max(1e-6).ln() * 0.11).min(0.6);
    if !(a.gesture && b.gesture) {
        if a.stage != b.stage {
            think += rng.range(0.45, 0.85);
        } else if a.group != b.group {
            think += rng.range(0.14, 0.4);
        }
        // Reaching for another pen.
        if a.brush != b.brush {
            think += rng.range(0.25, 0.45);
        } else if a.colour != b.colour {
            think += rng.range(0.1, 0.25);
        }
    }
    let height = (0.16 + distance / 260.0 + think * 0.8).min(1.0);
    (
        think,
        travel_seconds(distance) * rng.range(0.92, 1.12),
        height,
    )
}

impl Track {
    fn empty(now: f64, s: &Timed) -> Self {
        Track {
            left: now,
            travel: now,
            start: now,
            end: now,
            bend: 0.0,
            height: 0.0,
            path: Vec::new(),
            brush: s.brush,
            colour: s.colour,
            stage: s.stage,
        }
    }

    /// Seconds into the stroke at its own pace.
    fn local(&self, t: f64) -> f64 {
        let own = self.path.last().map_or(0.0, |p| f64::from(p[2]));
        let span = self.end - self.start;
        if span > 0.0 {
            ((t - self.start) / span).clamp(0.0, 1.0) * own
        } else {
            own
        }
    }

    fn place(&self, time: f64) -> ([f32; 2], usize) {
        let n = self.path.partition_point(|p| f64::from(p[2]) <= time);
        match (n.checked_sub(1).map(|i| self.path[i]), self.path.get(n)) {
            (Some(a), Some(b)) => {
                let span = f64::from(b[2] - a[2]);
                let k = if span > 0.0 {
                    ((time - f64::from(a[2])) / span).clamp(0.0, 1.0) as f32
                } else {
                    1.0
                };
                ([a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k], n - 1)
            }
            (Some(a), None) => ([a[0], a[1]], n - 1),
            (None, Some(b)) => ([b[0], b[1]], 0),
            (None, None) => ([0.0, 0.0], 0),
        }
    }
}

impl Timeline {
    /// The same drawing played `factor` times as fast: every time is divided by `factor`, so
    /// strokes, travel and pauses keep their proportions at any speed.
    pub fn scaled(mut self, factor: f32) -> Self {
        let factor = f64::from(factor.max(1e-6));
        let scale = 1.0 / factor;
        self.duration = (f64::from(self.duration) * scale) as f32;
        self.natural = (f64::from(self.natural) * scale) as f32;
        for t in &mut self.tracks {
            t.left *= scale;
            t.travel *= scale;
            t.start *= scale;
            t.end *= scale;
        }
        for stage in &mut self.stages {
            stage.start = (f64::from(stage.start) * scale) as f32;
            stage.end = (f64::from(stage.end) * scale) as f32;
        }
        self
    }

    /// When stroke `i` is drawn, as start and end seconds.
    pub fn stroke(&self, i: usize) -> Option<(f32, f32)> {
        self.tracks.get(i).map(|t| (t.start as f32, t.end as f32))
    }

    pub fn len(&self) -> usize {
        self.tracks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty()
    }

    /// Seconds between the end of each stroke and the start of the next.
    pub fn gaps(&self) -> Vec<f32> {
        let drawn: Vec<&Track> = self.tracks.iter().filter(|t| !t.path.is_empty()).collect();
        drawn
            .windows(2)
            .map(|w| (w[1].start - w[0].end) as f32)
            .collect()
    }

    /// The pen at `t` seconds. Any `t` is valid; outside the replay the pen rests at its ends.
    pub fn at(&self, t: f32) -> Pose {
        let t = if t.is_nan() { 0.0 } else { f64::from(t) };
        let t = t.clamp(0.0, f64::from(self.duration));
        // The first stroke not yet finished.
        let mut next = self.tracks.partition_point(|k| k.end <= t);
        if t >= f64::from(self.duration) {
            next = self.tracks.len();
        }
        let Some(track) = self.tracks.get(next) else {
            return self.resting(t);
        };
        let finished = next;
        if t >= track.start && !track.path.is_empty() {
            let time = track.local(t);
            let (p, sample) = track.place(time);
            return Pose {
                finished,
                current: Some(Current {
                    stroke: next,
                    sample,
                    time: time as f32,
                }),
                ..self.pose(p, 0.0, track, finished)
            };
        }
        // In the air. Empty strokes have nowhere to go, so look past them.
        let to = self.tracks[next..].iter().find(|k| !k.path.is_empty());
        let from = self.tracks[..next]
            .iter()
            .rev()
            .find(|k| !k.path.is_empty());
        let ends = |k: &Track, last: bool| {
            let p = if last { k.path.last() } else { k.path.first() };
            p.map_or([0.0, 0.0], |p| [p[0], p[1]])
        };
        let (Some(to), from) = (to, from) else {
            return self.resting(t);
        };
        let b = ends(to, false);
        let a = match from {
            Some(k) => ends(k, true),
            // The pen comes in from the writing hand's side.
            None => [b[0] + 46.0, b[1] + 58.0],
        };
        let span = to.start - to.travel;
        let k = if span > 0.0 {
            glide((t - to.travel) / span)
        } else {
            1.0
        };
        let d = [f64::from(b[0] - a[0]), f64::from(b[1] - a[1])];
        let arc = (std::f64::consts::PI * k).sin() * to.bend;
        let whole = (to.start - to.left).max(1e-9);
        let x = ((t - to.left) / whole).clamp(0.0, 1.0);
        let lift = if from.is_some() {
            hump(x, (0.09 / whole).clamp(0.18, 0.5)) * to.height
        } else {
            1.0 - smooth(x)
        };
        // A hovering pen is never quite still.
        let sway = (lift * (t * 5.1).sin() * 1.2, lift * (t * 3.7).cos() * 1.2);
        let p = [
            (f64::from(a[0]) + d[0] * k - d[1] * arc + sway.0) as f32,
            (f64::from(a[1]) + d[1] * k + d[0] * arc + sway.1) as f32,
        ];
        // The new pen is in hand once the travelling starts.
        let holding = match from {
            Some(f) if t < to.travel => f,
            _ => to,
        };
        self.pose(p, lift, holding, finished)
    }

    fn resting(&self, t: f64) -> Pose {
        let Some(track) = self.tracks.iter().rev().find(|k| !k.path.is_empty()) else {
            return Pose {
                finished: self.tracks.len(),
                current: None,
                x: 0.0,
                y: 0.0,
                lift: 1.0,
                angle: LEAN,
                brush: Brush::default(),
                colour: 0,
                stage: Stage::default(),
            };
        };
        let p = track.path.last().map_or([0.0, 0.0], |p| [p[0], p[1]]);
        let k = smooth((t - track.end) / 0.45);
        let away = [p[0] + 20.0 * k as f32, p[1] + 26.0 * k as f32];
        self.pose(away, k, track, self.tracks.len())
    }

    fn pose(&self, p: [f32; 2], lift: f64, track: &Track, finished: usize) -> Pose {
        // The forearm pivots near the elbow, so the pen leans with where it is on the page.
        let x = ((p[0] - self.centre[0]) / self.reach).clamp(-1.5, 1.5);
        let y = ((p[1] - self.centre[1]) / self.reach).clamp(-1.5, 1.5);
        Pose {
            finished,
            current: None,
            x: p[0],
            y: p[1],
            lift: lift as f32,
            angle: LEAN + 0.11 * x - 0.07 * y - 0.05 * lift as f32,
            brush: track.brush,
            colour: track.colour,
            stage: track.stage,
        }
    }
}

/// A right-handed pen leans back to the lower right: its body points up and to the right of the tip.
const LEAN: f32 = -0.82;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ink::{StrokeInput, ink, profile};
    use crate::scene::Hand;

    fn strokes() -> Vec<InkStroke> {
        let hand = profile(Hand::Sketch);
        (0..12)
            .map(|i| {
                let x = i as f32 * 60.0;
                let seed = format!("s{i}");
                ink(&StrokeInput {
                    points: &[[x, 0.0], [x + 20.0, 60.0], [x + 10.0, 130.0]],
                    d: None,
                    closed: false,
                    brush: Brush::Ink,
                    hand: &hand,
                    size: 4.0,
                    pressure: &[],
                    tilt: &[],
                    time_ms: &[],
                    seed: &seed,
                    natural: false,
                    smooth: true,
                })
            })
            .collect()
    }

    fn timed(strokes: &[InkStroke]) -> Vec<Timed<'_>> {
        strokes
            .iter()
            .enumerate()
            .map(|(i, stroke)| Timed {
                stroke,
                brush: if i < 8 { Brush::Ink } else { Brush::Marker },
                colour: i / 8,
                stage: if i < 8 { Stage::Contour } else { Stage::Colour },
                group: if i % 4 < 2 { "a" } else { "b" },
                gesture: false,
            })
            .collect()
    }

    #[test]
    fn pauses_give_way_before_the_hand_speeds_up() {
        let strokes = strokes();
        let timed = timed(&strokes);
        let natural = timeline(&timed, None, "x");
        assert_eq!(natural.duration, natural.natural);
        let drawing: f32 = strokes.iter().map(|s| s.duration).sum();
        let span = |t: &Timeline, i| t.stroke(i).map(|(a, b)| b - a).unwrap();
        // A little shorter: only pauses shrink.
        let pauses = natural.duration - drawing;
        let shorter = timeline(&timed, Some(drawing + pauses * 0.6), "x");
        assert!((shorter.duration - (drawing + pauses * 0.6)).abs() < 1e-3);
        for (i, stroke) in strokes.iter().enumerate() {
            assert!((span(&shorter, i) - stroke.duration).abs() < 1e-3);
        }
        // Much shorter: the hand speeds up too.
        let quick = timeline(&timed, Some(drawing * 0.3), "x");
        assert!((quick.duration - drawing * 0.3).abs() < 1e-3);
        assert!(span(&quick, 0) < strokes[0].duration * 0.4);
        // Longer: pauses first, then the hand.
        let slow = timeline(&timed, Some(natural.duration * 4.0), "x");
        assert!((slow.duration / natural.duration - 4.0).abs() < 1e-3);
        assert!(timeline(&timed, Some(f32::NAN), "x").duration == natural.duration);
    }

    #[test]
    fn stages_cover_the_replay_and_pauses_vary() {
        let strokes = strokes();
        let t = timeline(&timed(&strokes), Some(10.0), "x");
        assert_eq!(t.stages.len(), 2);
        assert_eq!(t.stages[0].strokes, 0..8);
        assert_eq!(t.stages[1].strokes, 8..12);
        assert_eq!(t.stages[0].start, 0.0);
        assert_eq!(t.stages[1].end, 10.0);
        let gaps = t.gaps();
        assert_eq!(gaps.len(), 11);
        assert!(
            gaps[7] > gaps[0] * 2.0,
            "a new stage takes thought: {gaps:?}"
        );
        assert_eq!(t, timeline(&timed(&strokes), Some(10.0), "x"));
    }

    #[test]
    fn the_pen_moves_continuously_and_finishes_every_stroke() {
        let strokes = strokes();
        let t = timeline(&timed(&strokes), Some(12.0), "x");
        let mut last = t.at(0.0);
        assert_eq!((last.finished, last.current), (0, None));
        assert!(last.lift > 0.9);
        let mut seen = vec![false; strokes.len()];
        for i in 1..=2_400 {
            let time = i as f32 / 200.0;
            let pose = t.at(time);
            assert!(pose.finished >= last.finished && pose.finished <= strokes.len());
            let step = (pose.x - last.x).hypot(pose.y - last.y);
            assert!(step < 30.0, "{time}: jumped {step}");
            assert!((pose.angle - last.angle).abs() < 0.2);
            assert!((0.0..=1.0).contains(&pose.lift));
            assert!((pose.lift - last.lift).abs() < 0.35, "{time}");
            if let Some(c) = pose.current {
                assert_eq!(c.stroke, pose.finished);
                assert_eq!(pose.lift, 0.0);
                seen[c.stroke] = true;
                let here = strokes[c.stroke].at(c.time).unwrap();
                assert!((here.x - pose.x).hypot(here.y - pose.y) < 0.01);
                assert!(c.sample < strokes[c.stroke].samples.len());
            }
            last = pose;
        }
        assert!(seen.iter().all(|s| *s));
        assert_eq!(t.at(12.0).finished, strokes.len());
        assert_eq!(t.at(1e9).finished, strokes.len());
        assert_eq!(t.at(f32::NAN).finished, 0);
    }

    #[test]
    fn empty_and_odd_input_is_fine() {
        assert_eq!(timeline(&[], None, "x").at(1.0).finished, 0);
        let empty = InkStroke::default();
        let strokes = strokes();
        let mut list = timed(&strokes);
        list.insert(
            3,
            Timed {
                stroke: &empty,
                ..list[0]
            },
        );
        list.push(Timed {
            stroke: &empty,
            ..list[0]
        });
        let t = timeline(&list, Some(5.0), "x");
        assert_eq!(t.len(), 14);
        for i in 0..500 {
            let pose = t.at(i as f32 / 100.0);
            assert!(pose.x.is_finite() && pose.y.is_finite());
            assert!(pose.current.is_none_or(|c| c.stroke != 3));
        }
        assert_eq!(t.at(5.0).finished, 14);
    }
}
