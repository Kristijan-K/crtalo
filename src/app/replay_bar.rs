//! The replay bar: plays the drawing back as a hand would have made it. While it is open the
//! canvas shows the replay and editing is off (Modal::Replay). A drawing with scenes or frames
//! plays with the camera moving from scene to scene, until the person pans or zooms; Follow
//! takes the camera back.
use super::{AppState, Modal};
use crate::camera::viewport_for;
use crate::ink::timeline::StageRange;
use crate::replay::{self, ReplayPace};
use crate::scene::{Document, Viewport};
use crate::scene_frame;
use crate::scene_plan::{Rest, ScenePlan, Style};
use crate::scenes;
use std::time::Instant;

/// The pace a replay is drawn at, as a multiplier of natural hand pace.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Speed {
    /// Half speed.
    Half,
    /// The hand's own unhurried pace.
    #[default]
    One,
    /// One and a half times natural pace.
    OneHalf,
    /// Twice natural pace.
    Two,
    /// Four times natural pace.
    Four,
    /// Eight times natural pace.
    Eight,
    /// Ten times natural pace.
    Ten,
}

impl Speed {
    pub const ALL: [Speed; 7] = [
        Speed::Half,
        Speed::One,
        Speed::OneHalf,
        Speed::Two,
        Speed::Four,
        Speed::Eight,
        Speed::Ten,
    ];

    /// The drawing speed multiplier: 1 is natural pace, 2 twice as fast, 0.5 half speed.
    pub fn multiplier(self) -> f32 {
        match self {
            Speed::Half => 0.5,
            Speed::One => 1.0,
            Speed::OneHalf => 1.5,
            Speed::Two => 2.0,
            Speed::Four => 4.0,
            Speed::Eight => 8.0,
            Speed::Ten => 10.0,
        }
    }

    /// The nearest live replay preset to a saved presentation pace. Drawings may store any pace
    /// in their 0.25–4 range, while this replay control intentionally offers a small preset set.
    pub fn nearest(multiplier: f32) -> Self {
        Self::ALL
            .into_iter()
            .min_by(|a, b| {
                (a.multiplier() - multiplier)
                    .abs()
                    .total_cmp(&(b.multiplier() - multiplier).abs())
            })
            .unwrap_or_default()
    }
}

/// The replay being shown. The document is a copy taken when it was opened.
pub struct ReplayBar {
    pub document: Document,
    /// Seconds into the replay.
    pub position: f32,
    pub duration: f32,
    pub playing: bool,
    pub speed: Speed,
    /// Whether the replay cursor (pencil) is visible. Independent of stroke animation.
    pub show_tip: bool,
    /// Whether the pen draws each scene, or the finished drawing is shown on slides. Session only.
    pub style: Style,
    /// A hold that replaces every scene's own, in seconds: the hold after drawing in Draw, or the
    /// time on screen in Slides. None keeps each scene's default.
    pub scene_hold: Option<f32>,
    pub stages: Vec<StageRange>,
    /// The moment at `position`, shown on the canvas.
    pub frame: Document,
    /// The scenes the camera follows, when the replay is of a whole drawing with scenes or frames.
    pub scene_plan: Option<ScenePlan>,
    /// Whether the camera follows the scenes. Panning or zooming stops it; Follow resumes it.
    pub following: bool,

    last: Option<Instant>,
    prepared: replay::ReplayPlan,
    mine: Option<crate::ink::HandProfile>,
    dark: bool,
    /// The canvas the camera fits, in pixels. None for a replay that does not follow scenes.
    canvas: Option<[f32; 2]>,
    /// The viewport the camera last left alone. A different one means the person has moved the view.
    baseline: Viewport,
    /// The viewport the person had when the replay opened, which closing the replay restores.
    original: Viewport,
}

impl ReplayBar {
    /// A replay of `document` in Draw style. With `canvas`, a drawing with scenes or frames follows
    /// them, fitted to that canvas; without it the replay keeps one camera.
    fn new(
        document: Document,
        speed: Speed,
        scene_hold: Option<f32>,
        mine: Option<crate::ink::HandProfile>,
        dark: bool,
        canvas: Option<[f32; 2]>,
    ) -> Self {
        Self::build(document, speed, scene_hold, mine, dark, canvas, Style::Draw)
    }

    fn build(
        document: Document,
        speed: Speed,
        scene_hold: Option<f32>,
        mine: Option<crate::ink::HandProfile>,
        dark: bool,
        canvas: Option<[f32; 2]>,
        style: Style,
    ) -> Self {
        let count = scenes::scenes(&document).len();
        let pace = ReplayPace::Speed(speed.multiplier());
        let scene_plan = canvas.filter(|_| count > 0).and_then(|canvas| {
            ScenePlan::new(
                &document,
                pace,
                scene_hold,
                mine.as_ref(),
                dark,
                canvas[0] / canvas[1],
                canvas[0],
                Rest::Overview,
                style,
                &Default::default(),
            )
        });
        let prepared =
            replay::ReplayPlan::only_themed_pace(&document, pace, mine.as_ref(), None, dark);
        let (duration, stages) = match &scene_plan {
            Some(plan) => (plan.duration(), Vec::new()),
            None => prepared.schedule().unwrap_or_default(),
        };
        let mut bar = Self {
            document,
            position: 0.0,
            duration,
            playing: false,
            speed,
            show_tip: true,
            style,
            scene_hold,
            stages,
            frame: Document::default(),
            following: scene_plan.is_some(),
            scene_plan,
            last: None,
            prepared,
            mine,
            dark,
            canvas,
            baseline: Viewport::default(),
            original: Viewport::default(),
        };
        bar.frame = bar.moment(0.0);
        bar
    }

    /// The drawing as it looks at `seconds`: the scene replay's moment when it follows scenes.
    fn moment(&self, seconds: f32) -> Document {
        match (&self.scene_plan, self.canvas) {
            (Some(plan), Some(canvas)) => {
                scene_frame::frame(plan, &self.document, seconds, canvas, self.show_tip, None)
            }
            _ => self.prepared.moment(&self.document, seconds, self.show_tip),
        }
    }

    /// Moves to `seconds` and redraws the frame there.
    pub fn seek(&mut self, seconds: f32) {
        self.position = seconds.clamp(0.0, self.duration);
        self.frame = self.moment(self.position);
    }

    /// Advances the replay by `dt` seconds while it plays; stops at the end.
    pub fn advance(&mut self, dt: f32) {
        if !self.playing {
            return;
        }
        let next = self.position + dt.max(0.0);
        if next >= self.duration {
            self.playing = false;
            self.seek(self.duration);
        } else {
            self.seek(next);
        }
    }

    /// Changes the pace and keeps the same place in the drawing.
    pub fn set_speed(&mut self, speed: Speed) {
        self.rebuild(speed, self.style, self.scene_hold);
    }

    /// Shows or hides the pencil without changing the replayed stroke frames.
    pub fn set_show_tip(&mut self, show_tip: bool) {
        self.show_tip = show_tip;
        self.seek(self.position);
    }

    /// Replaces every scene's hold, or restores their own holds with None. Keeps the place.
    pub fn set_hold(&mut self, hold: Option<f32>) {
        self.rebuild(self.speed, self.style, hold);
    }

    /// The range a hold may take: 0 to 30 seconds after drawing in Draw, and 0.5 to 120 seconds on
    /// screen in Slides.
    pub fn hold_range(&self) -> (f32, f32) {
        match self.style {
            Style::Draw => (0.0, scenes::MAX_HOLD),
            Style::Slides => (scenes::MIN_SHOW_FOR, scenes::MAX_SHOW_FOR),
        }
    }

    /// Switches between drawing each scene and showing the finished drawing on slides. The scene
    /// the replay is in stays the one it is in, from its start; each scene's own times apply again,
    /// since a hold after drawing means nothing as a time on screen.
    pub fn set_style(&mut self, style: Style) {
        if style == self.style {
            return;
        }
        let scene = self
            .scene_starts()
            .into_iter()
            .rev()
            .find(|(_, start)| *start <= self.position + 1e-3)
            .map(|(index, _)| index);
        self.rebuild(self.speed, style, None);
        if let Some(index) = scene
            && let Some(&(_, start)) = self.scene_starts().iter().find(|(i, _)| *i == index)
        {
            self.seek(start);
        }
    }

    fn rebuild(&mut self, speed: Speed, style: Style, hold: Option<f32>) {
        let fraction = if self.duration > 0.0 {
            self.position / self.duration
        } else {
            0.0
        };
        let fresh = ReplayBar::build(
            self.document.clone(),
            speed,
            hold,
            self.mine,
            self.dark,
            self.canvas,
            style,
        );
        self.speed = speed;
        self.style = style;
        self.scene_hold = hold;
        self.duration = fresh.duration;
        self.stages = fresh.stages;
        self.prepared = fresh.prepared;
        self.scene_plan = fresh.scene_plan;
        self.following = self.following && self.scene_plan.is_some();
        self.seek(fraction * self.duration);
    }

    /// The viewport the camera gives at this position, fitted to `canvas`, while the replay follows
    /// the scenes. None when it does not follow them.
    pub fn followed_viewport(&self, canvas: [f32; 2]) -> Option<Viewport> {
        let plan = self.scene_plan.as_ref().filter(|_| self.following)?;
        Some(viewport_for(plan.at(self.position).camera, canvas))
    }

    /// The connector-flow and element-effect frame clock for the replay at its current position.
    pub(crate) fn flow_frame(&self) -> crate::render::FlowFrame<'_> {
        let (clock, effect_clock) = match &self.scene_plan {
            Some(plan) => (
                crate::flow::FlowClock::Scenes {
                    starts: plan.flow_starts(),
                },
                crate::effects::EffectClock::Scenes {
                    starts: plan.flow_starts(),
                    clicked_at: super::empty_clicked_at(),
                },
            ),
            None => (
                crate::flow::FlowClock::Replay {
                    drawn_at: self.prepared.drawn_at(),
                },
                crate::effects::EffectClock::Replay {
                    drawn_at: self.prepared.drawn_at(),
                },
            ),
        };
        crate::render::FlowFrame {
            seconds: self.position,
            clock,
            highlights: &[],
            effect_clock: Some(effect_clock),
            triggered_flows: None,
        }
    }

    /// The video time each scene's camera move starts, in scene order. Empty without scenes.
    pub fn scene_starts(&self) -> Vec<(usize, f32)> {
        self.scene_plan
            .as_ref()
            .map_or_else(Vec::new, ScenePlan::scene_starts)
    }
}

impl AppState {
    /// Opens the replay of `document` (a part of the drawing), playing from the start. A part
    /// keeps one camera: it is one slide.
    pub(super) fn open_replay_document(&mut self, document: Document, speed: Speed) {
        let mut bar = ReplayBar::new(document, speed, None, self.mine_hand, self.dark.get(), None);
        bar.playing = true;
        bar.last = Some(Instant::now());
        bar.original = self.store.document.viewport.clone();
        bar.baseline = bar.original.clone();
        self.replay_bar = Some(bar);
        self.modal = Modal::Replay;
        self.status = "Replaying the slide".into();
    }

    /// Opens the replay of the current drawing, playing from the start. A drawing with scenes or
    /// frames follows them.
    pub fn open_replay(&mut self) {
        if self.gesture.is_some() || self.working_jobs() > 0 || self.modal != Modal::None {
            return;
        }
        let mut bar = ReplayBar::new(
            self.store.document.clone(),
            Speed::One,
            None,
            self.mine_hand,
            self.dark.get(),
            Some(self.canvas_size),
        );
        bar.playing = true;
        bar.last = Some(Instant::now());
        bar.original = self.store.document.viewport.clone();
        bar.baseline = bar.original.clone();
        self.replay_bar = Some(bar);
        self.modal = Modal::Replay;
        self.status = "Replaying the drawing".into();
    }

    /// Closes the replay and puts back the viewport the person had. The document is never changed.
    pub fn close_replay(&mut self) {
        if let Some(bar) = self.replay_bar.take() {
            self.store.document.viewport = bar.original;
            self.camera.snap_tile_zoom(&self.store.document.viewport);
            self.modal = Modal::None;
            self.status = "Replay closed".into();
        }
    }

    pub fn toggle_replay(&mut self) {
        let Some(bar) = self.replay_bar.as_mut() else {
            return;
        };
        if !bar.playing && bar.position >= bar.duration {
            bar.seek(0.0);
        }
        bar.playing = !bar.playing;
        bar.last = Some(Instant::now());
    }

    pub fn seek_replay(&mut self, seconds: f32) {
        if let Some(bar) = self.replay_bar.as_mut() {
            bar.seek(seconds);
        }
    }

    pub fn set_replay_speed(&mut self, speed: Speed) {
        if let Some(bar) = self.replay_bar.as_mut() {
            bar.set_speed(speed);
        }
    }

    pub fn set_replay_show_tip(&mut self, show_tip: bool) {
        if let Some(bar) = self.replay_bar.as_mut() {
            bar.set_show_tip(show_tip);
        }
    }

    /// Replaces every scene's hold (Draw) or time on screen (Slides), or restores their own with
    /// None. The value is kept within the range of the current style.
    pub fn set_replay_hold(&mut self, hold: Option<f32>) {
        if let Some(bar) = self.replay_bar.as_mut() {
            let (low, high) = bar.hold_range();
            bar.set_hold(hold.map(|h| h.clamp(low, high)));
        }
    }

    /// Lengthens (steps +1) or shortens (-1) the hold from the current value, where an automatic
    /// one starts from the scene default (Draw) or the drawing's slide time (Slides). Draw moves
    /// by half a second and Slides by a second; both keep to half seconds and stay in range.
    pub fn step_replay_hold(&mut self, steps: i32) {
        let Some(bar) = self.replay_bar.as_ref() else {
            return;
        };
        if steps == 0 || bar.scene_plan.is_none() {
            return;
        }
        let (low, high) = bar.hold_range();
        let (default, step) = match bar.style {
            Style::Draw => (scenes::DEFAULT_HOLD, 0.5),
            Style::Slides => (
                scenes::slide_default(&bar.document).unwrap_or(scenes::DEFAULT_SHOW_FOR),
                1.0,
            ),
        };
        let current = bar.scene_hold.unwrap_or(default);
        let next = (current + step * steps as f32).clamp(low, high);
        self.set_replay_hold(Some((next * 2.0).round() / 2.0));
    }

    /// Switches the replay between Draw and Slides, keeping the scene it is in. Session only.
    pub fn set_replay_style(&mut self, style: Style) {
        if let Some(bar) = self
            .replay_bar
            .as_mut()
            .filter(|bar| bar.scene_plan.is_some())
        {
            bar.set_style(style);
        }
    }

    /// Takes the camera back after the person has panned or zoomed.
    pub fn resume_replay_follow(&mut self) {
        let viewport = self.store.document.viewport.clone();
        if let Some(bar) = self
            .replay_bar
            .as_mut()
            .filter(|bar| bar.scene_plan.is_some())
        {
            bar.following = true;
            bar.baseline = viewport;
        }
    }

    /// Moves to the start of the scene at `index` (0-based). Scenes past the last are ignored.
    pub fn jump_to_scene(&mut self, index: usize) {
        let Some(bar) = self.replay_bar.as_mut() else {
            return;
        };
        let starts = bar.scene_starts();
        if let Some(&(_, start)) = starts.get(index) {
            bar.seek(start);
        }
    }

    /// Moves to the next scene's start (`step` above 0) or the previous one (below 0).
    pub fn step_scene(&mut self, step: i32) {
        let Some(bar) = self.replay_bar.as_mut() else {
            return;
        };
        let starts = bar.scene_starts();
        let target = if step > 0 {
            starts.iter().find(|(_, t)| *t > bar.position + 1e-3)
        } else {
            starts.iter().rev().find(|(_, t)| *t < bar.position - 1e-3)
        };
        if let Some(&(_, t)) = target {
            bar.seek(t);
        }
    }

    /// Moves the replay on by the time since the last frame, while it plays. Panning or zooming
    /// the view stops the camera following the scenes, whether or not the replay is playing.
    pub(super) fn tick_replay(&mut self) -> bool {
        let mut changed = false;
        if let Some(bar) = self.replay_bar.as_mut()
            && bar.following
            && self.store.document.viewport != bar.baseline
        {
            bar.following = false;
            changed = true;
        }
        let Some(bar) = self.replay_bar.as_mut() else {
            return changed;
        };
        if !bar.playing {
            return changed;
        }
        let now = Instant::now();
        let dt = bar
            .last
            .map_or(0.0, |last| now.duration_since(last).as_secs_f32());
        bar.last = Some(now);
        bar.advance(dt);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Element;

    fn stroked() -> Document {
        let mut doc = Document::default();
        let mut e = Element::new("freehand", 100.0, 100.0);
        e.points = vec![[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]];
        doc.elements.push(e);
        doc
    }

    #[test]
    fn playing_advances_to_the_end_then_stops() {
        let mut bar = ReplayBar::new(stroked(), Speed::One, None, None, false, None);
        assert!(bar.duration > 0.0);
        bar.playing = true;
        bar.advance(bar.duration / 2.0);
        assert!((bar.position - bar.duration / 2.0).abs() < 1e-3);
        bar.advance(bar.duration);
        assert_eq!(bar.position, bar.duration);
        assert!(!bar.playing);
    }

    #[test]
    fn the_frame_is_the_moment_at_the_position_and_the_last_is_the_drawing() {
        let doc = stroked();
        let mut bar = ReplayBar::new(doc.clone(), Speed::One, None, None, false, None);
        bar.seek(bar.duration * 0.5);
        assert_eq!(bar.frame, replay::moment(&doc, bar.position, None, true));
        bar.seek(bar.duration);
        assert_eq!(bar.frame, doc);
    }

    #[test]
    fn a_faster_pace_is_shorter_and_keeps_the_place_in_the_drawing() {
        let mut bar = ReplayBar::new(stroked(), Speed::One, None, None, false, None);
        let natural = bar.duration;
        bar.seek(bar.duration / 2.0);
        bar.set_speed(Speed::Two);
        assert!((bar.duration - natural / 2.0).abs() < 1e-3);
        assert!((bar.position / bar.duration - 0.5).abs() < 1e-3);
        bar.set_speed(Speed::Four);
        assert!((bar.duration - natural / 4.0).abs() < 1e-3);
    }

    #[test]
    fn calibrated_hand_is_used_for_replay_and_survives_speed_changes() {
        let mut doc = stroked();
        doc.elements[0].hand = Some(crate::scene::Hand::Mine);
        let taught = crate::ink::HandProfile {
            wobble: 3.2,
            ..crate::ink::profile(crate::scene::Hand::Sketch)
        };
        let mut bar = ReplayBar::new(doc.clone(), Speed::One, None, Some(taught), false, None);
        bar.seek(3.0);
        assert_eq!(
            bar.frame,
            replay::moment_with(&doc, 3.0, None, true, Some(&taught))
        );
        bar.set_speed(Speed::Two);
        let slow = replay::ReplayPlan::paced(&doc, ReplayPace::Speed(2.0), Some(&taught), false);
        assert_eq!(bar.frame, slow.moment(&doc, bar.position, true));
    }

    /// Three scenes side by side, each with a box in it.
    fn three_scenes() -> Document {
        use crate::scene::{SceneSettings, Transition};
        let scene = |id: &str, order: u32, x: f32| {
            let mut e = Element::new("scene", x, 0.0);
            e.id = id.into();
            e.x = x;
            e.y = 0.0;
            e.w = 400.0;
            e.h = 250.0;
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
        };
        let shape = |id: &str, x: f32| {
            let mut e = Element::new("rect", x, 50.0);
            e.id = id.into();
            e.x = x;
            e.y = 50.0;
            e.w = 100.0;
            e.h = 80.0;
            e
        };
        Document {
            elements: vec![
                scene("s1", 1, 0.0),
                shape("a", 50.0),
                scene("s2", 2, 1000.0),
                shape("b", 1050.0),
                scene("s3", 3, 2000.0),
                shape("c", 2050.0),
            ],
            ..Default::default()
        }
    }

    const CANVAS: [f32; 2] = [640.0, 400.0];

    /// The app with the three-scene drawing open in the replay, at a 640 by 400 canvas.
    fn open_scenes() -> AppState {
        let mut s = crate::app::tests::state();
        s.store = crate::scene::Store::new(three_scenes()).unwrap();
        s.canvas_size = CANVAS;
        s.open_replay();
        s
    }

    fn open_scenes_with_stroke() -> AppState {
        let mut document = three_scenes();
        let mut stroke = stroked();
        document.elements.push(stroke.elements.remove(0));
        let mut s = crate::app::tests::state();
        s.store = crate::scene::Store::new(document).unwrap();
        s.canvas_size = CANVAS;
        s.open_replay();
        s
    }

    fn position(s: &AppState) -> f32 {
        s.replay_bar.as_ref().expect("a replay").position
    }

    #[test]
    fn a_scene_replay_follows_the_camera_and_fits_the_canvas() {
        let mut s = open_scenes();
        let t = s.replay_bar.as_ref().unwrap().scene_starts()[1].1 + 0.5;
        s.seek_replay(t);
        let bar = s.replay_bar.as_ref().unwrap();
        let camera = bar.scene_plan.as_ref().unwrap().at(bar.position).camera;
        assert_eq!(s.drawn_viewport(CANVAS), viewport_for(camera, CANVAS));
    }

    #[test]
    fn panning_stops_the_camera_and_follow_resumes_it() {
        let mut s = open_scenes();
        s.seek_replay(2.0);
        s.store.document.viewport.pan_x += 40.0;
        s.tick_replay();
        assert!(!s.replay_bar.as_ref().unwrap().following);
        assert_eq!(s.drawn_viewport(CANVAS), s.store.document.viewport);
        s.resume_replay_follow();
        let bar = s.replay_bar.as_ref().unwrap();
        assert!(bar.following);
        let camera = bar.scene_plan.as_ref().unwrap().at(bar.position).camera;
        assert_eq!(s.drawn_viewport(CANVAS), viewport_for(camera, CANVAS));
    }

    #[test]
    fn closing_the_replay_restores_the_viewport_the_person_had() {
        let mut s = open_scenes();
        let original = s.store.document.viewport.clone();
        s.store.document.viewport.zoom *= 1.5;
        s.tick_replay();
        s.close_replay();
        assert_eq!(s.store.document.viewport, original);
        assert!(s.replay_bar.is_none());
    }

    #[test]
    fn bracket_keys_and_scene_jumps_go_to_the_scene_starts() {
        let mut s = open_scenes();
        let starts: Vec<f32> = s
            .replay_bar
            .as_ref()
            .unwrap()
            .scene_starts()
            .iter()
            .map(|(_, t)| *t)
            .collect();
        assert_eq!(starts.len(), 3);
        s.step_scene(1);
        assert_eq!(position(&s), starts[1]);
        s.step_scene(1);
        assert_eq!(position(&s), starts[2]);
        s.step_scene(-1);
        assert_eq!(position(&s), starts[1]);
        s.jump_to_scene(0);
        assert_eq!(position(&s), starts[0]);
        s.jump_to_scene(9);
        assert_eq!(position(&s), starts[0], "a scene past the last is ignored");
    }

    #[test]
    fn every_speed_has_its_natural_pace_multiplier() {
        assert_eq!(Speed::Half.multiplier(), 0.5);
        assert_eq!(Speed::One.multiplier(), 1.0);
        assert_eq!(Speed::OneHalf.multiplier(), 1.5);
        assert_eq!(Speed::Two.multiplier(), 2.0);
        assert_eq!(Speed::Four.multiplier(), 4.0);
        assert_eq!(Speed::Eight.multiplier(), 8.0);
        assert_eq!(Speed::Ten.multiplier(), 10.0);
        assert_eq!(Speed::ALL.len(), 7);
    }

    #[test]
    fn hiding_the_pencil_keeps_the_animated_frame_and_setting_across_rebuilds() {
        let mut bar = ReplayBar::new(stroked(), Speed::One, None, None, false, None);
        bar.seek(bar.duration * 0.35);
        let drawn = bar.frame.clone();
        assert!(
            drawn
                .elements
                .iter()
                .any(|e| e.id.starts_with("crtalo-replay-tool-"))
        );
        bar.set_show_tip(false);
        let hidden = &bar.frame;
        assert!(
            !hidden
                .elements
                .iter()
                .any(|e| e.id.starts_with("crtalo-replay-tool-"))
        );
        assert!(
            hidden
                .elements
                .iter()
                .any(|e| e.id.starts_with("crtalo-replay-0-")),
            "stroke reveal continues without the pencil"
        );
        bar.set_speed(Speed::Ten);
        assert!(!bar.show_tip);
        assert!(
            !bar.frame
                .elements
                .iter()
                .any(|e| e.id.starts_with("crtalo-replay-tool-"))
        );
    }

    #[test]
    fn scene_replay_seek_hold_and_style_rebuilds_keep_pencil_visibility() {
        let mut s = open_scenes_with_stroke();
        let first = s.replay_bar.as_ref().unwrap().scene_starts()[0].1;
        let duration = s.replay_bar.as_ref().unwrap().duration;
        // Find an actual scene-animation frame with a cursor. Fixed offsets can land in a pen-up
        // travel or scene-transition gap, where neither visibility setting paints a tip.
        let tip_time = (0..1000)
            .find_map(|i| {
                let t = first + (duration - first) * i as f32 / 1000.0;
                s.seek_replay(t);
                s.replay_bar
                    .as_ref()
                    .unwrap()
                    .frame
                    .elements
                    .iter()
                    .any(|e| e.id.starts_with("crtalo-replay-tool-"))
                    .then_some(t)
            })
            .expect("scene animation has a moment with a visible pencil");

        s.set_replay_show_tip(false);
        let no_pencil = |s: &AppState| {
            !s.replay_bar
                .as_ref()
                .unwrap()
                .frame
                .elements
                .iter()
                .any(|e| e.id.starts_with("crtalo-replay-tool-"))
        };
        assert!(no_pencil(&s), "scene_frame hides the cursor when requested");
        s.seek_replay(tip_time);
        assert!(no_pencil(&s), "seeking keeps the hidden-cursor setting");
        s.set_replay_hold(Some(2.0));
        assert!(no_pencil(&s), "rebuilding for a hold keeps the setting");
        s.set_replay_style(Style::Slides);
        assert!(no_pencil(&s), "switching to Slides keeps the setting");
        s.set_replay_style(Style::Draw);
        assert!(no_pencil(&s), "switching back to Draw keeps the setting");
        s.seek_replay(tip_time);
        s.set_replay_show_tip(true);
        assert!(
            s.replay_bar
                .as_ref()
                .unwrap()
                .frame
                .elements
                .iter()
                .any(|e| e.id.starts_with("crtalo-replay-tool-")),
            "the pencil can be shown again"
        );
    }

    #[test]
    fn saved_intro_speed_selects_nearest_live_replay_preset() {
        assert_eq!(Speed::nearest(0.5), Speed::Half);
        assert_eq!(Speed::nearest(1.0), Speed::One);
        assert_eq!(Speed::nearest(2.0), Speed::Two);
        assert_eq!(Speed::nearest(3.8), Speed::Four);
    }

    #[test]
    fn a_scene_replay_speed_and_hold_change_its_length_and_keep_the_place() {
        let mut s = open_scenes();
        let natural = s.replay_bar.as_ref().unwrap().duration;
        s.set_replay_speed(Speed::Two);
        let fast = s.replay_bar.as_ref().unwrap().duration;
        assert!(fast < natural, "2x is shorter: {fast} < {natural}");
        s.step_replay_hold(1);
        assert_eq!(s.replay_bar.as_ref().unwrap().scene_hold, Some(1.0));
        let held = s.replay_bar.as_ref().unwrap().duration;
        assert!(held > fast, "a longer hold adds time");
        s.set_replay_hold(None);
        assert_eq!(s.replay_bar.as_ref().unwrap().scene_hold, None);
        assert!((s.replay_bar.as_ref().unwrap().duration - fast).abs() < 1e-3);
    }

    #[test]
    fn a_drawing_without_scenes_keeps_one_camera() {
        let mut s = crate::app::tests::state();
        s.canvas_size = CANVAS;
        s.open_replay();
        let bar = s.replay_bar.as_ref().unwrap();
        assert!(bar.scene_plan.is_none());
        assert!(bar.followed_viewport(CANVAS).is_none());
    }
}
