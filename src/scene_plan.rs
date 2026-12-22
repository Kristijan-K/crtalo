//! Scene replays: the ink is drawn one scene at a time while the camera glides from one numbered
//! area to the next. A scene plan is a list of beats in video time. Each beat moves the camera,
//! draws a stretch of ink, or holds, and the ink is frozen in every beat that does not draw.
use crate::camera::{frame_rect, glide};
use crate::geometry;
use crate::ink::HandProfile;
pub use crate::replay::ReplayPace;
use crate::replay::ReplayPlan;
use crate::scene::{Document, NarrationSettings, Transition};
use crate::scene_frame::NarrationCue;
use crate::scenes::{self, LAST_HOLD, MAX_SPEED, MIN_SPEED, Scene};
use std::collections::{BTreeMap, HashMap};

/// Empty space kept around a scene's frame, as a fraction of its size.
const MARGIN: f32 = 0.06;
/// The most a scene is magnified, so a small scene does not blow its ink up.
const MAX_ZOOM: f32 = 2.0;
/// The least time a scene with ink is given when the replay has a target length.
const LEAST_DRAW: f32 = 1.5;
/// The longest a narrated scene lasts, even when its speech runs longer.
pub const MAX_NARRATED_SCENE: f32 = 300.0;
/// Seconds a scene's caption takes to fade in when its camera move begins and out when the scene
/// is left.
pub const CAPTION_FADE: f32 = 0.25;

/// What happens to the elements that belong to no scene.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Rest {
    /// They are drawn during a closing move to the whole drawing.
    #[default]
    Overview,
    /// They are drawn before the first scene.
    First,
    /// They are not drawn until the final frame.
    Skip,
}

/// What the replay shows: the ink being drawn, or the finished drawing on a slide.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Style {
    /// The pen draws each scene's ink, then the camera holds on it.
    #[default]
    Draw,
    /// The finished drawing is shown from the first frame. The camera glides (or cuts) to each
    /// scene in turn and waits on it for the scene's slide time. Nothing is drawn.
    Slides,
}

/// The state of a scene replay at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneShot {
    /// Seconds into the ink timeline to show.
    pub ink_seconds: f32,
    /// The camera's world rectangle `[left, top, right, bottom]`.
    pub camera: [f32; 4],
    /// The scene the camera is on or moving to, if any.
    pub scene: Option<usize>,
}

/// One stretch of the replay: its camera at each end and the ink it covers.
#[derive(Clone, Debug, PartialEq)]
struct Beat {
    /// Seconds the beat takes apart from its drawing.
    fixed: f32,
    /// Whether the ink is drawn in this beat, so its share of the time is allocated.
    drawn: bool,
    /// Ink seconds at the beat's start and end. Equal when the ink is frozen.
    ink: [f32; 2],
    from: [f32; 4],
    to: [f32; 4],
    scene: Option<usize>,
    /// The scene's own speed multiplier while this beat draws (1 for unassigned ink).
    speed: f32,
    /// Where the beat starts in video time, and how long it lasts.
    start: f32,
    duration: f32,
    /// A slide's time on screen, which the `Duration` pace scales in Slides. Its `fixed` is the
    /// time it takes before scaling. False for moves, and for every beat in Draw.
    slide: bool,
    /// Whether this beat shows a scene that has narration. Narrated slides keep their time when
    /// a Slides replay is scaled to a target duration.
    narrated: bool,
}

/// A scene replay: its scenes in order, its beats, and the ink plan they draw from.
pub struct ScenePlan {
    replay: ReplayPlan,
    scenes: Vec<Scene>,
    beats: Vec<Beat>,
    style: Style,
    /// `(scene id, start, end)` video times for flow scene gating. The last scene's flow runs
    /// until its own hold ends; flows with no scenes run for the whole video.
    flow_starts: Vec<(String, f32, f32)>,
    /// `(scene id, start)` video times where each narrated scene's speech clip starts.
    narration_starts: Vec<(String, f32)>,
    /// Caption cues for burned narration captions. Set by the headless child from its timing file.
    narration_cues: Vec<NarrationCue>,
    /// Whether the narration cues should be drawn into frames.
    narration_burned: bool,
}

impl ScenePlan {
    /// The scene replay of `document`, or None when it has no scenes and no frames. `pace` sets
    /// how fast the ink is drawn and in what total time; `hold_override` replaces every scene's
    /// own hold in Draw, and every slide's time in Slides, when it is Some. `aspect` and
    /// `out_width` describe the output the camera frames for. In Slides `pace` only sets the total
    /// length: see [`ScenePlan::minimum_seconds`] for the shortest length it can make.
    #[allow(clippy::too_many_arguments)] // The output shape and the replay options are separate.
    pub fn new(
        document: &Document,
        pace: ReplayPace,
        hold_override: Option<f32>,
        mine: Option<&HandProfile>,
        dark: bool,
        aspect: f32,
        out_width: f32,
        rest: Rest,
        style: Style,
        narration: &BTreeMap<String, f32>,
    ) -> Option<ScenePlan> {
        let scenes = scenes::scenes(document);
        if scenes.is_empty() {
            return None;
        }
        let assigned = scenes::assign(document, &scenes);
        let offset = u32::from(rest == Rest::First);
        let key: Vec<Option<u32>> = document
            .elements
            .iter()
            .zip(&assigned)
            .map(|(e, scene)| match scene {
                Some(s) => Some(*s as u32 + offset),
                None if rest == Rest::First && e.kind != "scene" => Some(0),
                None => None,
            })
            .collect();
        let replay = ReplayPlan::ordered_themed(document, None, mine, None, dark, &key);
        let spans = ink_spans(&replay.part_spans(), &key);
        let frames: Vec<[f32; 4]> = scenes
            .iter()
            .map(|s| frame_rect(s.rect, aspect, MARGIN, MAX_ZOOM, out_width))
            .collect();
        let whole = geometry::content_bounds(document, |_| true)
            .map(|rect| frame_rect(rect, aspect, MARGIN, MAX_ZOOM, out_width));
        let beats = match style {
            Style::Draw => {
                let overview = whole.filter(|_| rest == Rest::Overview);
                let mut beats =
                    build_beats(&scenes, &frames, &spans, rest, overview, hold_override);
                allocate(&mut beats, pace);
                stretch_narrated_holds(&mut beats, &scenes, narration);
                beats
            }
            Style::Slides => {
                let ink = replay.ink_duration();
                let default = scenes::slide_default(document);
                let mut beats = build_slides(
                    &scenes,
                    &frames,
                    whole,
                    rest,
                    ink,
                    hold_override,
                    default,
                    narration,
                );
                allocate_slides(&mut beats, pace);
                beats
            }
        };
        let flow_starts = scene_flow_starts(&scenes, &beats);
        let lead_in = document
            .meta
            .narration
            .as_ref()
            .map_or(NarrationSettings::default().lead_in, |n| n.lead_in);
        let narration_starts = narration_starts(&scenes, &beats, narration, lead_in);
        Some(ScenePlan {
            replay,
            scenes,
            beats,
            style,
            flow_starts,
            narration_starts,
            narration_cues: Vec::new(),
            narration_burned: false,
        })
    }

    /// Sets the narration caption cues drawn into frames and whether they are burned in.
    pub fn set_narration_captions(&mut self, cues: Vec<NarrationCue>, burned: bool) {
        self.narration_cues = cues;
        self.narration_burned = burned;
    }

    /// The caption cue on screen at `t` seconds, when narration captions are burned in.
    pub fn narration_cue(&self, t: f32) -> Option<&NarrationCue> {
        if !self.narration_burned {
            return None;
        }
        self.narration_cues
            .iter()
            .find(|cue| t >= cue.start && t < cue.end)
    }

    /// Whether burned narration captions are configured, so scene captions can keep clear of them.
    pub fn has_burned_narration(&self) -> bool {
        self.narration_burned && !self.narration_cues.is_empty()
    }

    /// `(scene id, seconds)` where each narrated scene's speech clip begins: after the camera has
    /// arrived and the drawing's lead-in has passed.
    pub fn narration_starts(&self) -> Vec<(String, f32)> {
        self.narration_starts.clone()
    }

    /// `(scene id, start, end)` video times for flow scene gating, one per scene in scene order.
    pub fn flow_starts(&self) -> &[(String, f32, f32)] {
        &self.flow_starts
    }

    /// Seconds the replay lasts.
    pub fn duration(&self) -> f32 {
        self.beats.last().map_or(0.0, |b| b.start + b.duration)
    }

    /// The shortest replay this plan can make. In Slides that is every glide plus
    /// `MIN_SHOW_FOR` for each slide; asking for a shorter `Duration` makes the plan longer than
    /// asked. In Draw the length is set by the ink, so there is no minimum and this is 0.
    pub fn minimum_seconds(&self) -> f32 {
        match self.style {
            Style::Draw => 0.0,
            Style::Slides => self
                .beats
                .iter()
                .map(|b| {
                    if b.slide {
                        scenes::MIN_SHOW_FOR
                    } else {
                        b.fixed
                    }
                })
                .sum(),
        }
    }

    /// Checks that a replay of `seconds` can be made by this plan. Only Slides has a minimum, so
    /// this fails only for a Slides plan asked for less than [`ScenePlan::minimum_seconds`]. The
    /// message names the shortest length that works.
    pub fn check_seconds(&self, seconds: f32) -> Result<(), String> {
        let least = self.minimum_seconds();
        if seconds + 1e-3 >= least {
            return Ok(());
        }
        let shortest = (least * 10.0).ceil() / 10.0;
        Err(format!(
            "Slides with {} scenes need at least {shortest:.1} seconds: the camera moves take that long and each slide stays at least {} s. Ask for {shortest:.1} seconds or more.",
            self.scenes.len(),
            scenes::MIN_SHOW_FOR,
        ))
    }

    /// The scenes in replay order, as the plan numbers them.
    pub fn scenes(&self) -> &[Scene] {
        &self.scenes
    }

    /// The ink and camera at `t` seconds of video. At and after the end, the whole drawing is shown.
    pub fn at(&self, t: f32) -> SceneShot {
        let Some(last) = self.beats.last() else {
            return SceneShot {
                ink_seconds: 0.0,
                camera: [0.0; 4],
                scene: None,
            };
        };
        if t >= self.duration() {
            return SceneShot {
                ink_seconds: self.replay.ink_duration(),
                camera: last.to,
                scene: last.scene,
            };
        }
        let index = self
            .beats
            .partition_point(|b| b.start <= t.max(0.0))
            .saturating_sub(1);
        let beat = &self.beats[index];
        let u = if beat.duration > 0.0 {
            ((t - beat.start) / beat.duration).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let camera = if beat.from == beat.to {
            beat.from
        } else {
            glide(beat.from, beat.to, u)
        };
        SceneShot {
            ink_seconds: beat.ink[0] + (beat.ink[1] - beat.ink[0]) * u,
            camera,
            scene: beat.scene,
        }
    }

    /// The video time each scene's camera move begins, as (scene index, seconds), in scene order.
    /// The first scene, which starts framed, begins when its drawing does.
    pub fn scene_starts(&self) -> Vec<(usize, f32)> {
        (0..self.scenes.len())
            .filter_map(|i| {
                self.beats
                    .iter()
                    .find(|b| b.scene == Some(i))
                    .map(|b| (i, b.start))
            })
            .collect()
    }

    /// The scene a caption names at `t` seconds of video, and how opaque the caption is (0 to 1).
    /// The caption is on from the scene's move until the camera leaves it, and fades over
    /// `CAPTION_FADE` at each end. None while the camera is on no scene (the closing overview).
    pub fn caption(&self, t: f32) -> Option<(usize, f32)> {
        let index = self
            .beats
            .partition_point(|b| b.start <= t.max(0.0))
            .saturating_sub(1);
        let scene = self.beats.get(index)?.scene?;
        let mut first = index;
        while first > 0 && self.beats[first - 1].scene == Some(scene) {
            first -= 1;
        }
        let mut last = index;
        while last + 1 < self.beats.len() && self.beats[last + 1].scene == Some(scene) {
            last += 1;
        }
        let begin = self.beats[first].start;
        let end = self.beats[last].start + self.beats[last].duration;
        let alpha = ((t - begin) / CAPTION_FADE).min((end - t) / CAPTION_FADE);
        Some((scene, alpha.clamp(0.0, 1.0)))
    }

    /// The drawing as it looks at `t` seconds of video. The final frame is the whole drawing.
    pub fn moment(&self, document: &Document, t: f32, show_tip: bool) -> Document {
        self.replay
            .moment(document, self.at(t).ink_seconds, show_tip)
    }
}

/// The video time each scene is on screen, for flow scene gating and delays.
fn scene_flow_starts(scenes: &[Scene], beats: &[Beat]) -> Vec<(String, f32, f32)> {
    let spans: Vec<(usize, f32, f32)> = scenes
        .iter()
        .enumerate()
        .filter_map(|(index, _)| {
            let mut own = beats.iter().filter(|beat| beat.scene == Some(index));
            let first = own.next()?;
            let end = own
                .map(|beat| beat.start + beat.duration)
                .fold(first.start + first.duration, f32::max);
            Some((index, first.start, end))
        })
        .collect();
    spans
        .iter()
        .enumerate()
        .map(|(position, &(index, start, end))| {
            let until = spans.get(position + 1).map_or(end, |&(_, next, _)| next);
            (scenes[index].id.clone(), start, until)
        })
        .collect()
}

/// The ink seconds each key's parts cover, as (first start, last end).
fn ink_spans(parts: &[(usize, f32, f32)], key: &[Option<u32>]) -> HashMap<Option<u32>, (f32, f32)> {
    let mut spans: HashMap<Option<u32>, (f32, f32)> = HashMap::new();
    for &(source, start, end) in parts {
        let k = key.get(source).copied().flatten();
        let span = spans.entry(k).or_insert((start, end));
        span.0 = span.0.min(start);
        span.1 = span.1.max(end);
    }
    spans
}

/// Lays out the beats in order: for each scene, a move to it, the ink drawn in it and a hold.
/// Elements with no scene are drawn first (`Rest::First`) or in the closing overview.
fn build_beats(
    scenes: &[Scene],
    frames: &[[f32; 4]],
    spans: &HashMap<Option<u32>, (f32, f32)>,
    rest: Rest,
    overview: Option<[f32; 4]>,
    hold_override: Option<f32>,
) -> Vec<Beat> {
    let mut beats = Vec::new();
    let mut ink = 0.0f32;
    let offset = u32::from(rest == Rest::First);
    let last = scenes.len() - 1;
    if rest == Rest::First
        && let Some(&(a, b)) = spans.get(&Some(0))
    {
        // Ink before the first scene is not part of any scene, so it keeps the global pace.
        beats.push(Beat::draw(frames[0], Some(0), 1.0, a, b));
        ink = b;
    }
    for (i, scene) in scenes.iter().enumerate() {
        let camera = frames[i];
        if i > 0 {
            let from = frames[i - 1];
            let fixed = match scene.transition {
                Transition::Cut | Transition::Slide | Transition::Fade => 0.0,
                Transition::Glide => move_seconds(from, camera),
            };
            beats.push(Beat::frozen(fixed, from, camera, Some(i), ink));
        }
        if let Some(&(a, b)) = spans.get(&Some(i as u32 + offset)) {
            beats.push(Beat::draw(
                camera,
                Some(i),
                scene.speed.unwrap_or(1.0),
                a,
                b,
            ));
            ink = b;
        }
        let hold = scene.effective_hold(hold_override, i == last && overview.is_none());
        beats.push(Beat::frozen(hold, camera, camera, Some(i), ink));
    }
    if let Some(whole) = overview {
        let from = frames[last];
        let fixed = move_seconds(from, whole);
        match spans.get(&None) {
            Some(&(a, b)) => {
                beats.push(Beat {
                    fixed,
                    drawn: true,
                    ink: [a, b],
                    from,
                    to: whole,
                    scene: None,
                    speed: 1.0,
                    start: 0.0,
                    duration: 0.0,
                    slide: false,
                    narrated: false,
                });
                ink = b;
            }
            None => beats.push(Beat::frozen(fixed, from, whole, None, ink)),
        }
        beats.push(Beat::frozen(LAST_HOLD, whole, whole, None, ink));
    }
    beats
}

impl Beat {
    /// A beat that draws ink from `a` to `b` with the camera on `camera`, at the scene's speed.
    fn draw(camera: [f32; 4], scene: Option<usize>, speed: f32, a: f32, b: f32) -> Beat {
        Beat {
            fixed: 0.0,
            drawn: true,
            ink: [a, b],
            from: camera,
            to: camera,
            scene,
            speed,
            start: 0.0,
            duration: 0.0,
            slide: false,
            narrated: false,
        }
    }

    /// A beat with no ink drawn: the camera moves or holds while the ink stays at `ink`.
    fn frozen(fixed: f32, from: [f32; 4], to: [f32; 4], scene: Option<usize>, ink: f32) -> Beat {
        Beat {
            fixed,
            drawn: false,
            ink: [ink, ink],
            from,
            to,
            scene,
            speed: 1.0,
            start: 0.0,
            duration: 0.0,
            slide: false,
            narrated: false,
        }
    }

    /// A slide: the camera holds on `camera` for `seconds` with the finished drawing shown.
    fn slide(camera: [f32; 4], scene: Option<usize>, ink: f32, seconds: f32) -> Beat {
        Beat {
            slide: true,
            ..Beat::frozen(seconds, camera, camera, scene, ink)
        }
    }
}

/// Lays out the slides in order: an opening slide on the whole drawing (`Rest::First`), then for
/// each scene a glide (or cut) to it and its slide. Every beat shows the finished drawing, so the
/// ink is `ink` throughout. A closing glide to the whole drawing and its slide follow the last
/// scene when `rest` is `Overview`.
#[allow(clippy::too_many_arguments)]
fn build_slides(
    scenes: &[Scene],
    frames: &[[f32; 4]],
    whole: Option<[f32; 4]>,
    rest: Rest,
    ink: f32,
    hold_override: Option<f32>,
    drawing_default: Option<f32>,
    narration: &BTreeMap<String, f32>,
) -> Vec<Beat> {
    let mut beats = Vec::new();
    let other = |own: Option<f32>| scenes::slide_seconds(own, hold_override, drawing_default);
    let mut at: Option<[f32; 4]> = None;
    if rest == Rest::First
        && let Some(whole) = whole
    {
        beats.push(Beat::slide(whole, None, ink, other(None)));
        at = Some(whole);
    }
    for (i, scene) in scenes.iter().enumerate() {
        let camera = frames[i];
        if let Some(from) = at {
            let fixed = match scene.transition {
                Transition::Cut | Transition::Slide | Transition::Fade => 0.0,
                Transition::Glide => move_seconds(from, camera),
            };
            beats.push(Beat::frozen(fixed, from, camera, Some(i), ink));
        }
        let spoken = narration.get(&scene.id).copied().filter(|s| s.is_finite());
        let mut seconds = other(scene.show_for);
        let narrated = spoken.is_some();
        if let Some(seconds_needed) = spoken {
            seconds = seconds.max(seconds_needed.clamp(0.0, MAX_NARRATED_SCENE));
        }
        let mut slide = Beat::slide(camera, Some(i), ink, seconds);
        slide.narrated = narrated;
        beats.push(slide);
        at = Some(camera);
    }
    if let (Rest::Overview, Some(whole), Some(from)) = (rest, whole, at) {
        let fixed = move_seconds(from, whole);
        beats.push(Beat::frozen(fixed, from, whole, None, ink));
        beats.push(Beat::slide(whole, None, ink, other(None)));
    }
    beats
}

/// Sets each slide's time on screen and each beat's start. Moves keep their exact time. With a
/// `Duration`, the time left after the moves is shared between the slides in proportion to their
/// own times, each kept at `MIN_SHOW_FOR` or more. `Speed` does not change a slide, since nothing
/// is drawn; a plan asked for less than its minimum is made at the minimum (see `check_seconds`).
fn allocate_slides(beats: &mut [Beat], pace: ReplayPace) {
    if let ReplayPace::Duration(target) = pace {
        let moves: f32 = beats.iter().filter(|b| !b.slide).map(|b| b.fixed).sum();
        let narrated: f32 = beats
            .iter()
            .filter(|b| b.slide && b.narrated)
            .map(|b| b.fixed)
            .sum();
        let slides: Vec<usize> = (0..beats.len())
            .filter(|&i| beats[i].slide && !beats[i].narrated)
            .collect();
        let weights: Vec<f32> = slides.iter().map(|&i| beats[i].fixed).collect();
        if !slides.is_empty() {
            for (i, seconds) in slides.into_iter().zip(share(
                target - moves - narrated,
                &weights,
                scenes::MIN_SHOW_FOR,
            )) {
                beats[i].fixed = seconds;
            }
        }
    }
    let mut start = 0.0;
    for beat in beats.iter_mut() {
        beat.start = start;
        beat.duration = beat.fixed;
        start += beat.duration;
    }
}

/// Seconds for the camera to glide between two frames, longer for a longer move.
fn move_seconds(from: [f32; 4], to: [f32; 4]) -> f32 {
    let (x0, y0) = ((from[0] + from[2]) / 2.0, (from[1] + from[3]) / 2.0);
    let (x1, y1) = ((to[0] + to[2]) / 2.0, (to[1] + to[3]) / 2.0);
    let width = (to[2] - to[0]).max(1.0);
    let distance = (x1 - x0).hypot(y1 - y0);
    (0.5 + 0.2 * (1.0 + distance / width).ln()).clamp(0.5, 1.1)
}

/// Sets each beat's duration and start. At a speed, each drawn beat takes its natural ink time
/// divided by the pace (and the scene's own speed); the fixed moves and holds stay exact. With a
/// duration, the time left after the fixed parts is shared between the drawn beats in proportion
/// to their natural time weighted by their scene's speed, each getting at least `LEAST_DRAW`.
fn allocate(beats: &mut [Beat], pace: ReplayPace) {
    let natural: Vec<f32> = beats
        .iter()
        .map(|b| {
            if b.drawn {
                (b.ink[1] - b.ink[0]).max(0.0)
            } else {
                0.0
            }
        })
        .collect();
    let mut draws = natural.clone();
    match pace {
        ReplayPace::Speed(speed) => {
            let global = speed.clamp(MIN_SPEED, MAX_SPEED);
            for (beat, draw) in beats.iter().zip(draws.iter_mut()) {
                if beat.drawn {
                    let pace = (global * beat.speed).clamp(MIN_SPEED, MAX_SPEED);
                    *draw /= pace;
                }
            }
        }
        ReplayPace::Duration(target) => {
            let fixed: f32 = beats.iter().map(|b| b.fixed).sum();
            let avail = target - fixed;
            let drawn: Vec<usize> = (0..beats.len()).filter(|&i| natural[i] > 0.0).collect();
            if drawn.is_empty() {
                // Nothing to draw: the closing beat holds for the rest of the target.
                if let Some(last) = beats.last_mut() {
                    last.fixed += avail.max(0.0);
                }
            } else {
                // A faster scene is given proportionally less of the target time.
                let weights: Vec<f32> = drawn
                    .iter()
                    .map(|&i| natural[i] / beats[i].speed.clamp(MIN_SPEED, MAX_SPEED))
                    .collect();
                let shares = share(avail, &weights, LEAST_DRAW);
                draws = vec![0.0; beats.len()];
                for (&i, share) in drawn.iter().zip(shares) {
                    draws[i] = share;
                }
            }
        }
    }
    let mut start = 0.0;
    for (beat, draw) in beats.iter_mut().zip(draws) {
        beat.start = start;
        beat.duration = beat.fixed + if beat.drawn { draw } else { 0.0 };
        start += beat.duration;
    }
}

/// Extends each narrated scene's hold in Draw so the scene lasts at least its speech, capped at
/// `MAX_NARRATED_SCENE`. The drawing's own time is kept when it is already longer than the speech.
fn stretch_narrated_holds(beats: &mut [Beat], scenes: &[Scene], narration: &BTreeMap<String, f32>) {
    for (i, scene) in scenes.iter().enumerate() {
        let Some(&spoken) = narration.get(&scene.id) else {
            continue;
        };
        if !spoken.is_finite() || spoken <= 0.0 {
            continue;
        }
        let Some(first) = beats.iter().position(|b| b.scene == Some(i)) else {
            continue;
        };
        let Some(hold) = beats
            .iter()
            .rposition(|b| b.scene == Some(i) && !b.drawn && !b.slide)
        else {
            continue;
        };
        let span: f32 = beats[first..=hold].iter().map(|b| b.duration).sum();
        let wanted = spoken.min(MAX_NARRATED_SCENE);
        if span < wanted {
            let extra = wanted - span;
            beats[hold].fixed += extra;
            beats[hold].duration += extra;
            for beat in beats.iter_mut().skip(hold + 1) {
                beat.start += extra;
            }
        }
    }
}

/// Each narrated scene's clip start: when the camera has arrived (after its move) plus the
/// drawing's lead-in. Scenes without narration are omitted.
fn narration_starts(
    scenes: &[Scene],
    beats: &[Beat],
    narration: &BTreeMap<String, f32>,
    lead_in: f32,
) -> Vec<(String, f32)> {
    let lead_in = lead_in.clamp(0.0, 5.0);
    scenes
        .iter()
        .enumerate()
        .filter_map(|(i, scene)| {
            narration.get(&scene.id)?;
            let first = beats.iter().find(|b| b.scene == Some(i))?;
            let moving = !first.drawn && !first.slide && first.from != first.to;
            let arrived = first.start + if moving { first.duration } else { 0.0 };
            Some((scene.id.clone(), arrived + lead_in))
        })
        .collect()
}

/// The sentence shown instead of a requested length when narration makes the video longer.
pub fn narration_minimum_note(requested: f32, actual: f32) -> Option<String> {
    let (requested, actual) = (requested.round(), actual.round());
    if actual > requested {
        Some(format!(
            "Narration needs {actual:.0} s; the video is {actual:.0} s, not {requested:.0} s."
        ))
    } else {
        None
    }
}

/// Shares `avail` seconds between weights in proportion, with each at least `floor`, where
/// the total can afford it. Shares that the floor lifts are fixed and the rest re-shared.
fn share(avail: f32, weights: &[f32], floor: f32) -> Vec<f32> {
    let n = weights.len();
    let mut floored = vec![false; n];
    let budget = |floored: &[bool]| {
        let lifted = floored.iter().filter(|f| **f).count() as f32;
        (avail - lifted * floor).max(0.0)
    };
    loop {
        let free: f32 = (0..n).filter(|&i| !floored[i]).map(|i| weights[i]).sum();
        if free <= 0.0 {
            break;
        }
        let low: Vec<usize> = (0..n)
            .filter(|&i| !floored[i] && budget(&floored) * weights[i] / free < floor)
            .collect();
        if low.is_empty() {
            break;
        }
        for i in low {
            floored[i] = true;
        }
    }
    let free: f32 = (0..n).filter(|&i| !floored[i]).map(|i| weights[i]).sum();
    let budget = budget(&floored);
    (0..n)
        .map(|i| {
            if floored[i] || free <= 0.0 {
                floor
            } else {
                budget * weights[i] / free
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Element, SceneSettings, SlideSettings};

    const ASPECT: f32 = 1.6;
    const OUT: f32 = 1280.0;

    fn shape(id: &str, x: f32, y: f32, w: f32, h: f32) -> Element {
        let mut e = Element::new("rect", x, y);
        e.id = id.into();
        e.x = x;
        e.y = y;
        e.w = w;
        e.h = h;
        e
    }

    fn scene(id: &str, order: u32, x: f32, y: f32, w: f32, h: f32) -> Element {
        let mut e = shape(id, x, y, w, h);
        e.kind = "scene".into();
        e.scene = Some(SceneSettings {
            order,
            hold: None,
            speed: None,
            transition: Transition::Glide,
            show_for: None,
            notes: None,
            narration: None,
        });
        e
    }

    fn doc(elements: Vec<Element>) -> Document {
        Document {
            elements,
            ..Default::default()
        }
    }

    /// Two scenes side by side, each with two boxes in it, and a box in neither.
    fn two_scenes() -> Document {
        doc(vec![
            scene("s1", 1, 0.0, 0.0, 400.0, 300.0),
            shape("a", 50.0, 50.0, 100.0, 80.0),
            shape("b", 200.0, 50.0, 100.0, 80.0),
            scene("s2", 2, 1000.0, 0.0, 400.0, 300.0),
            shape("c", 1100.0, 50.0, 100.0, 80.0),
        ])
    }

    fn plan_of(d: &Document, target: Option<f32>) -> ScenePlan {
        let pace = target.map_or(ReplayPace::Speed(1.0), ReplayPace::Duration);
        ScenePlan::new(
            d,
            pace,
            None,
            None,
            false,
            ASPECT,
            OUT,
            Rest::Overview,
            Style::Draw,
            &BTreeMap::new(),
        )
        .expect("scenes")
    }

    fn plan_at(d: &Document, speed: f32, hold: Option<f32>) -> ScenePlan {
        ScenePlan::new(
            d,
            ReplayPace::Speed(speed),
            hold,
            None,
            false,
            ASPECT,
            OUT,
            Rest::Overview,
            Style::Draw,
            &BTreeMap::new(),
        )
        .expect("scenes")
    }

    fn drawn_ids(d: &Document, plan: &ScenePlan, t: f32) -> Vec<String> {
        plan.moment(d, t, false)
            .elements
            .iter()
            .map(|e| e.id.clone())
            .collect()
    }

    fn draw_beat(plan: &ScenePlan, scene: usize) -> Beat {
        plan.beats
            .iter()
            .find(|b| b.drawn && b.scene == Some(scene))
            .cloned()
            .expect("a drawn beat for the scene")
    }

    #[test]
    fn a_document_with_no_scenes_or_frames_has_no_scene_plan() {
        let d = doc(vec![shape("a", 0.0, 0.0, 10.0, 10.0)]);
        assert!(
            ScenePlan::new(
                &d,
                ReplayPace::Speed(1.0),
                None,
                None,
                false,
                ASPECT,
                OUT,
                Rest::Overview,
                Style::Draw,
                &BTreeMap::new(),
            )
            .is_none()
        );
    }

    #[test]
    fn the_duration_equals_the_target_when_one_is_given() {
        let plan = plan_of(&two_scenes(), Some(30.0));
        assert!((plan.duration() - 30.0).abs() < 1e-3, "{}", plan.duration());
        let natural = plan_of(&two_scenes(), None);
        assert!(natural.duration() > 0.0);
    }

    #[test]
    fn the_scene_starts_are_the_video_times_each_move_begins() {
        let plan = plan_of(&two_scenes(), Some(30.0));
        let starts = plan.scene_starts();
        assert_eq!(starts.len(), 2);
        assert_eq!(starts[0].0, 0);
        assert_eq!(starts[0].1, 0.0);
        assert_eq!(starts[1].0, 1);
        assert!(starts[1].1 > 0.0 && starts[1].1 < plan.duration());
    }

    #[test]
    fn the_ink_is_frozen_during_moves_and_holds() {
        let plan = plan_of(&two_scenes(), Some(30.0));
        let mut frozen = 0;
        for beat in plan.beats.iter().filter(|b| !b.drawn && b.duration > 0.0) {
            frozen += 1;
            for k in 0..10 {
                let t = beat.start + beat.duration * k as f32 / 10.0;
                let ink = plan.at(t).ink_seconds;
                assert!((ink - beat.ink[0]).abs() < 1e-5, "ink moved at {t}: {ink}");
            }
        }
        assert!(frozen >= 3, "moves and holds expected, found {frozen}");
    }

    #[test]
    fn each_scene_finishes_drawing_inside_its_draw_segment() {
        let d = two_scenes();
        let plan = plan_of(&d, Some(30.0));
        let assigned = scenes::assign(&d, plan.scenes());
        for scene in 0..2 {
            let beat = draw_beat(&plan, scene);
            let draw_end = beat.start + beat.duration;
            let finished = plan.at(draw_end).ink_seconds;
            for (source, _, end) in plan.replay.part_spans() {
                if assigned[source] == Some(scene) {
                    assert!(
                        end <= finished + 1e-3,
                        "{source} ends at {end} after {finished}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_camera_at_mid_draw_is_the_scene_frame() {
        let d = two_scenes();
        let plan = plan_of(&d, Some(30.0));
        let beat = draw_beat(&plan, 0);
        let mid = beat.start + beat.duration / 2.0;
        let frame = frame_rect(plan.scenes()[0].rect, ASPECT, MARGIN, MAX_ZOOM, OUT);
        let camera = plan.at(mid).camera;
        for k in 0..4 {
            assert!(
                (camera[k] - frame[k]).abs() < 1e-2,
                "{camera:?} vs {frame:?}"
            );
        }
    }

    #[test]
    fn a_connector_between_scenes_two_and_four_is_not_drawn_before_scene_four() {
        let mut link = Element::new("arrow", 0.0, 0.0);
        link.id = "link".into();
        link.bindings = Some(crate::scene::Bindings {
            start_id: Some("a".into()),
            end_id: Some("b".into()),
            ..Default::default()
        });
        let d = doc(vec![
            scene("s1", 1, 0.0, 0.0, 400.0, 300.0),
            scene("s2", 2, 1000.0, 0.0, 400.0, 300.0),
            shape("a", 1050.0, 50.0, 100.0, 80.0),
            scene("s3", 3, 2000.0, 0.0, 400.0, 300.0),
            scene("s4", 4, 3000.0, 0.0, 400.0, 300.0),
            shape("b", 3050.0, 50.0, 100.0, 80.0),
            link,
        ]);
        let plan = plan_of(&d, Some(40.0));
        let fourth = draw_beat(&plan, 3);
        let mut t = 0.0;
        while t < fourth.start {
            assert!(
                !drawn_ids(&d, &plan, t).contains(&"link".to_string()),
                "at {t}"
            );
            t += 0.25;
        }
        assert!(drawn_ids(&d, &plan, plan.duration()).contains(&"link".to_string()));
    }

    #[test]
    fn a_scene_nested_in_scene_one_draws_no_ink() {
        let d = doc(vec![
            scene("outer", 1, 0.0, 0.0, 1000.0, 1000.0),
            shape("a", 50.0, 50.0, 100.0, 80.0),
            scene("inner", 2, 100.0, 100.0, 50.0, 50.0),
        ]);
        let plan = plan_of(&d, Some(20.0));
        // The inner scene is the second in order, so it is scene index 1.
        assert_eq!(plan.scenes()[1].id, "inner");
        assert!(plan.beats.iter().all(|b| !(b.drawn && b.scene == Some(1))));
    }

    #[test]
    fn the_overview_draws_unassigned_elements_only_after_the_last_scene() {
        let mut d = two_scenes();
        d.elements.push(shape("far", 5000.0, 5000.0, 100.0, 80.0));
        let plan = plan_of(&d, Some(40.0));
        let overview = plan
            .beats
            .iter()
            .find(|b| b.drawn && b.scene.is_none())
            .expect("an overview beat that draws the rest")
            .clone();
        assert!(!drawn_ids(&d, &plan, overview.start).contains(&"far".to_string()));
        assert!(drawn_ids(&d, &plan, plan.duration()).contains(&"far".to_string()));
    }

    #[test]
    fn a_move_takes_longer_the_farther_it_goes() {
        let frame = [0.0, 0.0, 100.0, 100.0];
        assert!((move_seconds(frame, frame) - 0.5).abs() < 1e-6);
        let far = [10_000.0, 0.0, 10_100.0, 100.0];
        assert!((move_seconds(frame, far) - 1.1).abs() < 1e-6);
    }

    #[test]
    fn a_caption_names_the_scene_on_screen_and_fades_in_and_out() {
        let mut d = two_scenes();
        // A box in no scene is drawn in the closing overview, which names no scene.
        d.elements.push(shape("far", 5000.0, 5000.0, 100.0, 80.0));
        let plan = plan_of(&d, Some(40.0));
        let first = draw_beat(&plan, 0);
        assert_eq!(
            plan.caption(first.start + first.duration / 2.0)
                .map(|c| c.0),
            Some(0)
        );
        let (_, start) = plan.scene_starts()[1];
        let at_start = plan.caption(start).expect("scene two is named");
        assert_eq!(at_start.0, 1);
        assert!(at_start.1 < 0.01, "fades in from nothing: {at_start:?}");
        let later = plan.caption(start + 0.5).expect("still on screen");
        assert!((later.1 - 1.0).abs() < 1e-6);
        let overview = plan
            .beats
            .iter()
            .find(|b| b.drawn && b.scene.is_none())
            .expect("an overview")
            .clone();
        assert_eq!(plan.caption(overview.start + 0.1), None);
    }

    fn hold_beat(plan: &ScenePlan, scene: usize) -> Beat {
        plan.beats
            .iter()
            .find(|b| !b.drawn && b.scene == Some(scene) && b.from == b.to)
            .cloned()
            .expect("a hold beat for the scene")
    }

    #[test]
    fn speed_scales_the_drawing_and_keeps_holds_and_moves_exact() {
        let d = two_scenes();
        let natural = plan_at(&d, 1.0, None);
        let fast = plan_at(&d, 2.0, None);
        let slow = plan_at(&d, 0.5, None);
        for scene in 0..2 {
            let (a, b, c) = (
                draw_beat(&natural, scene).duration,
                draw_beat(&fast, scene).duration,
                draw_beat(&slow, scene).duration,
            );
            assert!((b - a / 2.0).abs() < 1e-3, "{b} vs {a}");
            assert!((c - a * 2.0).abs() < 1e-3, "{c} vs {a}");
            assert!(
                (hold_beat(&fast, scene).duration - hold_beat(&natural, scene).duration).abs()
                    < 1e-6
            );
        }
        let fixed = |p: &ScenePlan| -> f32 {
            p.beats
                .iter()
                .filter(|b| !b.drawn)
                .map(|b| b.duration)
                .sum()
        };
        assert!(
            (fixed(&natural) - fixed(&fast)).abs() < 1e-3,
            "holds and moves stay in seconds"
        );
        let draws =
            |p: &ScenePlan| -> f32 { p.beats.iter().filter(|b| b.drawn).map(|b| b.duration).sum() };
        assert!((fast.duration() - (fixed(&fast) + draws(&natural) / 2.0)).abs() < 1e-3);
    }

    #[test]
    fn a_scene_speed_multiplies_the_global_speed() {
        let mut d = two_scenes();
        d.elements[0].scene.as_mut().unwrap().speed = Some(2.0);
        let one = plan_at(&d, 1.0, None);
        let two = plan_at(&d, 2.0, None);
        let natural = plan_at(&two_scenes(), 1.0, None);
        let first = draw_beat(&one, 0).duration;
        let second = draw_beat(&one, 1).duration;
        assert!((first - draw_beat(&natural, 0).duration / 2.0).abs() < 1e-3);
        assert!((second - draw_beat(&natural, 1).duration).abs() < 1e-3);
        assert!((draw_beat(&two, 0).duration - first / 2.0).abs() < 1e-3);
        assert!((draw_beat(&two, 1).duration - second / 2.0).abs() < 1e-3);
    }

    #[test]
    fn a_hold_override_beats_every_scene_hold() {
        let mut d = two_scenes();
        let holds = [3.0, 4.0];
        let mut next = holds.into_iter();
        for e in &mut d.elements {
            if let Some(scene) = e.scene.as_mut()
                && let Some(hold) = next.next()
            {
                scene.hold = Some(hold);
            }
        }
        let plan = plan_at(&d, 1.0, Some(1.0));
        for scene in 0..2 {
            assert!((hold_beat(&plan, scene).duration - 1.0).abs() < 1e-6);
        }
    }

    #[test]
    fn per_scene_holds_are_used_and_the_last_scene_keeps_its_own() {
        let mut d = two_scenes();
        let holds = [3.0, 4.0];
        let mut next = holds.into_iter();
        for e in &mut d.elements {
            if let Some(scene) = e.scene.as_mut()
                && let Some(hold) = next.next()
            {
                scene.hold = Some(hold);
            }
        }
        let overview = plan_at(&d, 1.0, None);
        assert!((hold_beat(&overview, 0).duration - 3.0).abs() < 1e-6);
        assert!((hold_beat(&overview, 1).duration - 4.0).abs() < 1e-6);
        // Without a closing overview the last scene used to ignore its own hold.
        let no_overview = ScenePlan::new(
            &d,
            ReplayPace::Speed(1.0),
            None,
            None,
            false,
            ASPECT,
            OUT,
            Rest::Skip,
            Style::Draw,
            &BTreeMap::new(),
        )
        .expect("scenes");
        assert!((hold_beat(&no_overview, 1).duration - 4.0).abs() < 1e-6);
    }

    #[test]
    fn a_last_scene_with_no_hold_or_overview_uses_the_last_hold() {
        let d = two_scenes();
        let plan = ScenePlan::new(
            &d,
            ReplayPace::Speed(1.0),
            None,
            None,
            false,
            ASPECT,
            OUT,
            Rest::Skip,
            Style::Draw,
            &BTreeMap::new(),
        )
        .expect("scenes");
        assert!((hold_beat(&plan, 1).duration - LAST_HOLD).abs() < 1e-6);
    }

    #[test]
    fn a_duration_weights_scene_speeds_and_keeps_the_target() {
        let mut d = two_scenes();
        d.elements[0].scene.as_mut().unwrap().speed = Some(2.0);
        let plan = plan_of(&d, Some(30.0));
        assert!((plan.duration() - 30.0).abs() < 1e-3);
        let one = plan_of(&two_scenes(), Some(30.0));
        assert!(
            draw_beat(&plan, 0).duration < draw_beat(&one, 0).duration,
            "the faster scene gets less drawing time"
        );
    }

    #[test]
    fn the_ink_is_frozen_during_holds_at_any_speed() {
        for speed in [0.5, 1.0, 2.0] {
            let plan = plan_at(&two_scenes(), speed, None);
            for beat in plan.beats.iter().filter(|b| !b.drawn && b.duration > 0.0) {
                for k in 0..5 {
                    let t = beat.start + beat.duration * k as f32 / 5.0;
                    let ink = plan.at(t).ink_seconds;
                    assert!((ink - beat.ink[0]).abs() < 1e-5, "at {t} speed {speed}");
                }
            }
        }
    }

    #[test]
    fn a_cut_transition_takes_no_time_to_move() {
        let mut d = two_scenes();
        d.elements[3].scene.as_mut().unwrap().transition = Transition::Cut;
        let plan = plan_of(&d, Some(30.0));
        let move_into_two = plan
            .beats
            .iter()
            .find(|b| !b.drawn && b.scene == Some(1) && b.from != b.to)
            .expect("the move into scene two");
        assert_eq!(move_into_two.duration, 0.0);
    }

    fn slides_of(d: &Document, pace: ReplayPace, hold: Option<f32>, rest: Rest) -> ScenePlan {
        ScenePlan::new(
            d,
            pace,
            hold,
            None,
            false,
            ASPECT,
            OUT,
            rest,
            Style::Slides,
            &BTreeMap::new(),
        )
        .expect("scenes")
    }

    /// The beats that show a slide: each one is a hold on a frame, in order.
    fn slide_beats(plan: &ScenePlan) -> Vec<Beat> {
        plan.beats.iter().filter(|b| b.slide).cloned().collect()
    }

    /// Seconds the camera spends moving in the plan, which a slideshow never scales.
    fn moves_total(plan: &ScenePlan) -> f32 {
        plan.beats
            .iter()
            .filter(|b| !b.slide)
            .map(|b| b.duration)
            .sum()
    }

    fn slide_times(plan: &ScenePlan) -> Vec<f32> {
        slide_beats(plan).iter().map(|b| b.duration).collect()
    }

    #[test]
    fn a_slideshow_never_shows_partial_ink() {
        let mut d = two_scenes();
        d.elements.push(shape("far", 5000.0, 5000.0, 100.0, 80.0));
        for rest in [Rest::Overview, Rest::First, Rest::Skip] {
            for pace in [
                ReplayPace::Speed(1.0),
                ReplayPace::Speed(0.5),
                ReplayPace::Duration(30.0),
            ] {
                let plan = slides_of(&d, pace, None, rest);
                let whole = plan.replay.ink_duration();
                assert!(whole > 0.0);
                let mut t = -0.5;
                while t <= plan.duration() + 0.5 {
                    let ink = plan.at(t).ink_seconds;
                    assert!(
                        (ink - whole).abs() < 1e-5,
                        "{rest:?} {pace:?} at {t}: {ink} of {whole}"
                    );
                    t += 0.05;
                }
            }
        }
        // The same plan drawn with the pen does show partial ink, so the check above can fail.
        let drawn = plan_of(&d, Some(30.0));
        assert!(drawn.at(0.1).ink_seconds < drawn.replay.ink_duration());
    }

    #[test]
    fn every_frame_of_a_slideshow_is_the_finished_drawing() {
        let mut d = two_scenes();
        d.elements.push(shape("far", 5000.0, 5000.0, 100.0, 80.0));
        let plan = slides_of(&d, ReplayPace::Speed(1.0), None, Rest::Overview);
        let finished = drawn_ids(&d, &plan, plan.duration());
        assert!(finished.contains(&"far".to_string()));
        let mut t = 0.0;
        while t < plan.duration() {
            assert_eq!(drawn_ids(&d, &plan, t), finished, "at {t}");
            t += 0.25;
        }
    }

    #[test]
    fn a_slideshow_lasts_its_moves_plus_each_slide_time() {
        let mut d = two_scenes();
        d.elements[0].scene.as_mut().unwrap().show_for = Some(3.0);
        d.elements[3].scene.as_mut().unwrap().show_for = Some(6.0);
        let plan = slides_of(&d, ReplayPace::Speed(1.0), None, Rest::Skip);
        assert_eq!(plan.style, Style::Slides);
        assert_eq!(slide_times(&plan).len(), 2);
        assert!((slide_times(&plan)[0] - 3.0).abs() < 1e-5);
        assert!((slide_times(&plan)[1] - 6.0).abs() < 1e-5);
        assert!(
            moves_total(&plan) > 0.0,
            "the glide into scene two takes time"
        );
        let expected = moves_total(&plan) + 9.0;
        assert!(
            (plan.duration() - expected).abs() < 1e-3,
            "{}",
            plan.duration()
        );
    }

    #[test]
    fn a_cut_in_a_slideshow_takes_no_time_to_move() {
        let mut d = two_scenes();
        d.elements[3].scene.as_mut().unwrap().transition = Transition::Cut;
        let plan = slides_of(&d, ReplayPace::Speed(1.0), None, Rest::Overview);
        let into_two = plan
            .beats
            .iter()
            .find(|b| !b.slide && b.scene == Some(1))
            .expect("the move into scene two");
        assert_eq!(into_two.duration, 0.0);
        assert!(
            into_two.from != into_two.to,
            "it is a real move, which a cut skips"
        );
    }

    #[test]
    fn the_rest_decides_the_opening_and_closing_slides() {
        let d = two_scenes();
        // First: the whole drawing is the opening slide, then the glide to scene one.
        let first = slides_of(&d, ReplayPace::Speed(1.0), None, Rest::First);
        assert!(first.beats[0].slide && first.beats[0].scene.is_none());
        assert_eq!(first.beats[1].scene, Some(0));
        assert!(!first.beats[1].slide);
        assert_eq!(slide_beats(&first).len(), 3, "whole, scene one, scene two");

        // Overview: scene one opens framed, and the plan closes on the whole drawing.
        let overview = slides_of(&d, ReplayPace::Speed(1.0), None, Rest::Overview);
        assert!(overview.beats[0].slide && overview.beats[0].scene == Some(0));
        assert_eq!(overview.beats[0].start, 0.0);
        let last = overview.beats.last().unwrap();
        assert!(last.slide && last.scene.is_none());
        let before = &overview.beats[overview.beats.len() - 2];
        assert!(!before.slide && before.scene.is_none(), "a closing glide");
        assert_eq!(before.to, last.from);
        assert_eq!(
            slide_beats(&overview).len(),
            3,
            "scene one, scene two, overview"
        );

        // Skip: no overview, so the plan ends on the last scene.
        let skip = slides_of(&d, ReplayPace::Speed(1.0), None, Rest::Skip);
        assert_eq!(slide_beats(&skip).len(), 2);
        assert!(skip.beats.iter().all(|b| b.scene.is_some()));
        assert_eq!(skip.beats.last().unwrap().scene, Some(1));
    }

    #[test]
    fn a_slide_time_comes_from_the_scene_then_the_drawing_then_five_seconds() {
        let mut d = two_scenes();
        d.elements[0].scene.as_mut().unwrap().show_for = Some(1.0);
        d.meta.slides = Some(SlideSettings {
            show_for: Some(4.0),
            ..Default::default()
        });
        let plan = slides_of(&d, ReplayPace::Speed(1.0), None, Rest::Overview);
        // Scene one has its own time; scene two and the overview take the drawing's.
        assert_eq!(slide_times(&plan).len(), 3);
        assert!((slide_times(&plan)[0] - 1.0).abs() < 1e-5);
        assert!((slide_times(&plan)[1] - 4.0).abs() < 1e-5);
        assert!((slide_times(&plan)[2] - 4.0).abs() < 1e-5);
        // With no drawing default, the five-second default applies.
        d.meta.slides = None;
        let bare = slides_of(&d, ReplayPace::Speed(1.0), None, Rest::Overview);
        assert!((slide_times(&bare)[1] - 5.0).abs() < 1e-5);
    }

    #[test]
    fn scene_hold_is_the_time_on_screen_in_a_slideshow() {
        let mut d = two_scenes();
        d.elements[0].scene.as_mut().unwrap().show_for = Some(9.0);
        let plan = slides_of(&d, ReplayPace::Speed(1.0), Some(2.0), Rest::Skip);
        assert_eq!(slide_times(&plan), vec![2.0, 2.0]);
    }

    #[test]
    fn a_drawing_keeps_its_hold_and_ignores_slide_times() {
        let mut d = two_scenes();
        d.elements[0].scene.as_mut().unwrap().show_for = Some(30.0);
        d.meta.slides = Some(SlideSettings {
            show_for: Some(30.0),
            ..Default::default()
        });
        let plan = plan_at(&d, 1.0, None);
        assert!((hold_beat(&plan, 0).duration - scenes::DEFAULT_HOLD).abs() < 1e-6);
    }

    #[test]
    fn speed_does_not_change_a_slideshow() {
        let d = two_scenes();
        let natural = slides_of(&d, ReplayPace::Speed(1.0), None, Rest::Overview);
        let fast = slides_of(&d, ReplayPace::Speed(4.0), None, Rest::Overview);
        assert!((natural.duration() - fast.duration()).abs() < 1e-6);
    }

    #[test]
    fn a_slideshow_asked_for_a_length_scales_its_slides_to_it() {
        let mut d = two_scenes();
        d.elements[0].scene.as_mut().unwrap().show_for = Some(2.0);
        d.elements[3].scene.as_mut().unwrap().show_for = Some(6.0);
        let natural = slides_of(&d, ReplayPace::Speed(1.0), None, Rest::Overview);
        let plan = slides_of(&d, ReplayPace::Duration(40.0), None, Rest::Overview);
        assert!((plan.duration() - 40.0).abs() < 1e-3, "{}", plan.duration());
        let times = slide_times(&plan);
        // Proportional to 2 : 6 (the overview takes the five-second default).
        assert!((times[1] / times[0] - 3.0).abs() < 1e-3, "{times:?}");
        assert!((moves_total(&plan) - moves_total(&natural)).abs() < 1e-3);
    }

    #[test]
    fn no_slide_is_scaled_below_half_a_second() {
        let mut d = two_scenes();
        d.elements[0].scene.as_mut().unwrap().show_for = Some(0.5);
        d.elements[3].scene.as_mut().unwrap().show_for = Some(10.0);
        let moves = moves_total(&slides_of(&d, ReplayPace::Speed(1.0), None, Rest::Skip));
        // Proportionally the first slide would get 2 × 0.5 / 10.5 s, under the floor.
        let target = moves + 2.0;
        let plan = slides_of(&d, ReplayPace::Duration(target), None, Rest::Skip);
        assert!(
            (plan.duration() - target).abs() < 1e-3,
            "{}",
            plan.duration()
        );
        let times = slide_times(&plan);
        assert!((times[0] - 0.5).abs() < 1e-4, "{times:?}");
        assert!((times[1] - 1.5).abs() < 1e-3, "{times:?}");
        assert!(times.iter().all(|t| *t >= 0.5 - 1e-6));
    }

    #[test]
    fn a_slideshow_asked_for_less_than_its_minimum_is_reported() {
        let d = two_scenes();
        let natural = slides_of(&d, ReplayPace::Speed(1.0), None, Rest::Overview);
        // Three slides (two scenes and the overview) at half a second each, plus the moves.
        let least = natural.minimum_seconds();
        assert!((least - (moves_total(&natural) + 3.0 * scenes::MIN_SHOW_FOR)).abs() < 1e-4);
        assert!(natural.check_seconds(least).is_ok());
        assert!(natural.check_seconds(least + 10.0).is_ok());
        let error = natural.check_seconds(least - 0.5).unwrap_err();
        let shortest = (least * 10.0).ceil() / 10.0;
        assert!(error.contains(&format!("{shortest:.1} seconds")), "{error}");
        assert!(error.contains("need at least"), "{error}");
        // The plan cannot shorten below its minimum, so a shorter ask makes the minimum.
        let short = slides_of(&d, ReplayPace::Duration(least - 0.5), None, Rest::Overview);
        assert!((short.duration() - least).abs() < 1e-3);
        // A drawing paced by the ink has no minimum.
        assert!(plan_of(&d, Some(0.5)).check_seconds(0.5).is_ok());
    }

    #[test]
    fn a_caption_names_the_scene_a_slide_shows() {
        let d = two_scenes();
        let plan = slides_of(&d, ReplayPace::Speed(1.0), None, Rest::Overview);
        let (_, start) = plan.scene_starts()[1];
        assert_eq!(plan.caption(start + 0.5).map(|c| c.0), Some(1));
    }

    fn narration_map(entries: &[(&str, f32)]) -> BTreeMap<String, f32> {
        entries
            .iter()
            .map(|(id, seconds)| ((*id).to_owned(), *seconds))
            .collect()
    }

    fn narrated_plan(
        d: &Document,
        pace: ReplayPace,
        rest: Rest,
        style: Style,
        narration: &BTreeMap<String, f32>,
    ) -> ScenePlan {
        ScenePlan::new(
            d, pace, None, None, false, ASPECT, OUT, rest, style, narration,
        )
        .expect("scenes")
    }

    fn scene_span(plan: &ScenePlan, scene: usize) -> f32 {
        plan.beats
            .iter()
            .filter(|b| b.scene == Some(scene))
            .map(|b| b.duration)
            .sum()
    }

    #[test]
    fn a_narrated_hold_is_stretched_to_the_speech() {
        let d = two_scenes();
        let plain = plan_at(&d, 1.0, None);
        let narration = narration_map(&[("s1", 6.0)]);
        let plan = narrated_plan(
            &d,
            ReplayPace::Speed(1.0),
            Rest::Overview,
            Style::Draw,
            &narration,
        );
        assert!(
            scene_span(&plan, 0) >= 6.0 - 1e-4,
            "scene one lasts {}",
            scene_span(&plan, 0)
        );
        assert!(
            hold_beat(&plan, 0).duration > hold_beat(&plain, 0).duration,
            "the hold was extended"
        );
        assert!(
            (draw_beat(&plan, 0).duration - draw_beat(&plain, 0).duration).abs() < 1e-5,
            "the drawing keeps its own time"
        );
        // A speech shorter than the scene's own time does not shorten it.
        let short = narration_map(&[("s1", 0.1)]);
        let unchanged = narrated_plan(
            &d,
            ReplayPace::Speed(1.0),
            Rest::Overview,
            Style::Draw,
            &short,
        );
        assert!((unchanged.duration() - plain.duration()).abs() < 1e-4);
        // The longest narrated scene is capped at MAX_NARRATED_SCENE seconds.
        let endless = narration_map(&[("s1", 500.0)]);
        let capped = narrated_plan(
            &d,
            ReplayPace::Speed(1.0),
            Rest::Overview,
            Style::Draw,
            &endless,
        );
        assert!(
            (scene_span(&capped, 0) - MAX_NARRATED_SCENE).abs() < 1e-3,
            "{}",
            scene_span(&capped, 0)
        );
    }

    #[test]
    fn a_narrated_slide_lasts_at_least_its_speech() {
        let mut d = two_scenes();
        d.elements[0].scene.as_mut().unwrap().show_for = Some(12.0);
        let narration = narration_map(&[("s1", 9.0), ("s2", 4.0)]);
        let plan = narrated_plan(
            &d,
            ReplayPace::Speed(1.0),
            Rest::Overview,
            Style::Slides,
            &narration,
        );
        let times = slide_times(&plan);
        // Scene one already stays 12 s; scene two is stretched from 5 s to its 4 s speech? No:
        // its default 5 s is longer than 4 s, so it keeps 5 s.
        assert!((times[0] - 12.0).abs() < 1e-4, "{times:?}");
        assert!((times[1] - 5.0).abs() < 1e-4, "{times:?}");
        // Longer speech extends the slide, and a target duration leaves narrated slides fixed.
        let long = narration_map(&[("s2", 9.0)]);
        let natural = narrated_plan(
            &d,
            ReplayPace::Speed(1.0),
            Rest::Overview,
            Style::Slides,
            &long,
        );
        assert!((slide_times(&natural)[1] - 9.0).abs() < 1e-4);
        let both = narration_map(&[("s1", 6.5), ("s2", 9.0)]);
        let scaled = narrated_plan(
            &d,
            ReplayPace::Duration(60.0),
            Rest::Overview,
            Style::Slides,
            &both,
        );
        assert!((slide_times(&scaled)[0] - 12.0).abs() < 1e-4);
        assert!((slide_times(&scaled)[1] - 9.0).abs() < 1e-4);
        assert!(
            (scaled.duration() - 60.0).abs() < 1e-3,
            "{}",
            scaled.duration()
        );
    }

    #[test]
    fn seconds_is_a_minimum_when_narration_is_longer() {
        let d = two_scenes();
        let narration = narration_map(&[("s1", 25.0)]);
        let plan = narrated_plan(
            &d,
            ReplayPace::Duration(10.0),
            Rest::Overview,
            Style::Draw,
            &narration,
        );
        assert!(
            plan.duration() >= 25.0,
            "the video is longer instead of cutting the speech: {}",
            plan.duration()
        );
        let note = narration_minimum_note(10.0, plan.duration()).expect("a note");
        assert!(note.contains("Narration needs"), "{note}");
        assert!(note.contains("not 10 s"), "{note}");
        assert_eq!(narration_minimum_note(30.0, plan.duration()), None);
        // A duration that already gives the speech room is unchanged.
        let roomy = narrated_plan(
            &d,
            ReplayPace::Duration(80.0),
            Rest::Overview,
            Style::Draw,
            &narration,
        );
        assert!(
            (roomy.duration() - 80.0).abs() < 1e-3,
            "{}",
            roomy.duration()
        );
    }

    #[test]
    fn narration_starts_after_the_camera_arrives() {
        let mut d = two_scenes();
        d.meta.narration = Some(crate::scene::NarrationSettings {
            lead_in: 0.7,
            ..Default::default()
        });
        let narration = narration_map(&[("s1", 3.0), ("s2", 3.0)]);
        let plan = narrated_plan(
            &d,
            ReplayPace::Speed(1.0),
            Rest::Overview,
            Style::Draw,
            &narration,
        );
        let starts = plan.narration_starts();
        assert_eq!(starts.len(), 2);
        assert_eq!(starts[0].0, "s1");
        assert!((starts[0].1 - 0.7).abs() < 1e-4, "{:?}", starts[0]);
        let move_into_two = plan
            .beats
            .iter()
            .find(|b| b.scene == Some(1))
            .expect("the move into scene two");
        assert!(move_into_two.duration > 0.0);
        let expected = move_into_two.start + move_into_two.duration + 0.7;
        assert!(
            (starts[1].1 - expected).abs() < 1e-4,
            "{} vs {} (move start {} duration {})",
            starts[1].1,
            expected,
            move_into_two.start,
            move_into_two.duration
        );
        assert!(starts[1].1 > move_into_two.start);
        // Slides also start speech after the glide arrives, not while it moves.
        let slides = narrated_plan(
            &d,
            ReplayPace::Speed(1.0),
            Rest::Overview,
            Style::Slides,
            &narration,
        );
        let slide_starts = slides.narration_starts();
        let glide = slides
            .beats
            .iter()
            .find(|b| b.scene == Some(1))
            .expect("the glide into scene two");
        assert!((slide_starts[1].1 - (glide.start + glide.duration + 0.7)).abs() < 1e-4);
    }
}
