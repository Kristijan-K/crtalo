//! The replay bar: plays the drawing back as a hand would have made it. While it is open the
//! canvas shows the replay and editing is off (Modal::Replay). A drawing with scenes or frames
//! plays with the camera moving from scene to scene, until the person pans or zooms; Follow
//! takes the camera back.
use super::{AppState, Modal};
use crate::camera::viewport_for;
use crate::export::spec;
use crate::ink::timeline::StageRange;
use crate::replay;
use crate::scene::{Document, Viewport};
use crate::scene_frame;
use crate::scene_plan::{Rest, ScenePlan};
use crate::scenes;
use std::time::Instant;

/// The pace a replay is drawn at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Speed {
    /// The hand's own unhurried pace.
    Natural,
    /// The usual replay length, 8 seconds.
    One,
    /// Half that.
    Two,
}

impl Speed {
    pub const ALL: [Speed; 3] = [Speed::Natural, Speed::One, Speed::Two];

    /// The wanted length in seconds; None for the hand's own pace.
    pub fn target(self) -> Option<f32> {
        match self {
            Speed::Natural => None,
            Speed::One => Some(8.0),
            Speed::Two => Some(4.0),
        }
    }

    /// The wanted length in seconds for a replay that follows `scenes` scenes: four seconds for
    /// each scene and two more, from 8 to the longest scene replay. `Two` is half of that.
    pub fn scene_target(self, scenes: usize) -> Option<f32> {
        let one = (4.0 * scenes as f32 + 2.0).clamp(8.0, spec::MAX_SCENE_SECONDS as f32);
        match self {
            Speed::Natural => None,
            Speed::One => Some(one),
            Speed::Two => Some(one / 2.0),
        }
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
    /// A replay of `document`. With `canvas`, a drawing with scenes or frames follows them,
    /// fitted to that canvas; without it the replay keeps one camera.
    fn new(
        document: Document,
        speed: Speed,
        mine: Option<crate::ink::HandProfile>,
        dark: bool,
        canvas: Option<[f32; 2]>,
    ) -> Self {
        let count = scenes::scenes(&document).len();
        let scene_plan = canvas.filter(|_| count > 0).and_then(|canvas| {
            ScenePlan::new(
                &document,
                speed.scene_target(count),
                mine.as_ref(),
                dark,
                canvas[0] / canvas[1],
                canvas[0],
                Rest::Overview,
            )
        });
        let prepared =
            replay::ReplayPlan::only_themed(&document, speed.target(), mine.as_ref(), None, dark);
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
                scene_frame::frame(plan, &self.document, seconds, canvas, true, None)
            }
            _ => self.prepared.moment(&self.document, seconds, true),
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
        let fraction = if self.duration > 0.0 {
            self.position / self.duration
        } else {
            0.0
        };
        let fresh = ReplayBar::new(
            self.document.clone(),
            speed,
            self.mine,
            self.dark,
            self.canvas,
        );
        self.speed = speed;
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
    pub(super) fn open_replay_document(&mut self, document: Document) {
        let mut bar = ReplayBar::new(document, Speed::One, self.mine_hand, self.dark.get(), None);
        bar.playing = true;
        bar.last = Some(Instant::now());
        self.replay_bar = Some(bar);
        self.modal = Modal::Replay;
        self.status = "Replaying the slide".into();
    }

    /// Opens the replay of the current drawing, playing from the start. A drawing with scenes or
    /// frames follows them.
    pub fn open_replay(&mut self) {
        if self.gesture.is_some() || self.active_session.is_some() || self.modal != Modal::None {
            return;
        }
        let mut bar = ReplayBar::new(
            self.store.document.clone(),
            Speed::One,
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
        let mut bar = ReplayBar::new(stroked(), Speed::One, None, false, None);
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
        let mut bar = ReplayBar::new(doc.clone(), Speed::One, None, false, None);
        bar.seek(bar.duration * 0.5);
        assert_eq!(
            bar.frame,
            replay::moment(&doc, bar.position, Speed::One.target(), true)
        );
        bar.seek(bar.duration);
        assert_eq!(bar.frame, doc);
    }

    #[test]
    fn a_faster_pace_is_shorter_and_keeps_the_place_in_the_drawing() {
        let mut bar = ReplayBar::new(stroked(), Speed::One, None, false, None);
        bar.seek(bar.duration / 2.0);
        bar.set_speed(Speed::Two);
        assert!(bar.duration < 8.0);
        assert!((bar.position / bar.duration - 0.5).abs() < 1e-3);
    }

    #[test]
    fn calibrated_hand_is_used_for_replay_and_survives_speed_changes() {
        let mut doc = stroked();
        doc.elements[0].hand = Some(crate::scene::Hand::Mine);
        let taught = crate::ink::HandProfile {
            wobble: 3.2,
            ..crate::ink::profile(crate::scene::Hand::Sketch)
        };
        let mut bar = ReplayBar::new(doc.clone(), Speed::One, Some(taught), false, None);
        bar.seek(3.0);
        assert_eq!(
            bar.frame,
            replay::moment_with(&doc, 3.0, Speed::One.target(), true, Some(&taught))
        );
        bar.set_speed(Speed::Two);
        assert_eq!(
            bar.frame,
            replay::moment_with(&doc, bar.position, Speed::Two.target(), true, Some(&taught))
        );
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
                transition: Transition::Glide,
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
    fn a_scene_replay_is_longer_with_more_scenes_up_to_three_minutes() {
        assert_eq!(Speed::One.scene_target(3), Some(14.0));
        assert_eq!(Speed::One.scene_target(1), Some(8.0));
        assert_eq!(Speed::One.scene_target(60), Some(180.0));
        assert_eq!(Speed::Two.scene_target(3), Some(7.0));
        assert_eq!(Speed::Natural.scene_target(3), None);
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
