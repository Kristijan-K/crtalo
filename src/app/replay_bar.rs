//! The replay bar: plays the drawing back as a hand would have made it. While it is open the
//! canvas shows the replay and editing is off (Modal::Replay).
use super::{AppState, Modal};
use crate::ink::timeline::StageRange;
use crate::replay;
use crate::scene::Document;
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

    last: Option<Instant>,
    prepared: replay::ReplayPlan,
    mine: Option<crate::ink::HandProfile>,
    dark: bool,
}

impl ReplayBar {
    fn new(
        document: Document,
        speed: Speed,
        mine: Option<crate::ink::HandProfile>,
        dark: bool,
    ) -> Self {
        let prepared =
            replay::ReplayPlan::only_themed(&document, speed.target(), mine.as_ref(), None, dark);
        let (duration, stages) = prepared.schedule().unwrap_or_default();
        let frame = prepared.moment(&document, 0.0, true);
        Self {
            document,
            position: 0.0,
            duration,
            playing: false,
            speed,
            stages,
            frame,
            last: None,
            prepared,
            mine,
            dark,
        }
    }

    /// Moves to `seconds` and redraws the frame there.
    pub fn seek(&mut self, seconds: f32) {
        self.position = seconds.clamp(0.0, self.duration);
        self.frame = self.prepared.moment(&self.document, self.position, true);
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
        let fresh = ReplayBar::new(self.document.clone(), speed, self.mine, self.dark);
        self.speed = speed;
        self.duration = fresh.duration;
        self.stages = fresh.stages;
        self.prepared = fresh.prepared;
        self.seek(fraction * self.duration);
    }
}

impl AppState {
    /// Opens the replay of `document` (a part of the drawing), playing from the start.
    pub(super) fn open_replay_document(&mut self, document: Document) {
        let mut bar = ReplayBar::new(document, Speed::One, self.mine_hand, self.dark.get());
        bar.playing = true;
        bar.last = Some(Instant::now());
        self.replay_bar = Some(bar);
        self.modal = Modal::Replay;
        self.status = "Replaying the slide".into();
    }

    /// Opens the replay of the current drawing, playing from the start.
    pub fn open_replay(&mut self) {
        if self.gesture.is_some() || self.active_session.is_some() || self.modal != Modal::None {
            return;
        }
        let mut bar = ReplayBar::new(
            self.store.document.clone(),
            Speed::One,
            self.mine_hand,
            self.dark.get(),
        );
        bar.playing = true;
        bar.last = Some(Instant::now());
        self.replay_bar = Some(bar);
        self.modal = Modal::Replay;
        self.status = "Replaying the drawing".into();
    }

    pub fn close_replay(&mut self) {
        if self.replay_bar.take().is_some() {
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

    /// Moves the replay on by the time since the last frame, while it plays.
    pub(super) fn tick_replay(&mut self) -> bool {
        let Some(bar) = self.replay_bar.as_mut() else {
            return false;
        };
        if !bar.playing {
            return false;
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
        let mut bar = ReplayBar::new(stroked(), Speed::One, None, false);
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
        let mut bar = ReplayBar::new(doc.clone(), Speed::One, None, false);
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
        let mut bar = ReplayBar::new(stroked(), Speed::One, None, false);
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
        let mut bar = ReplayBar::new(doc.clone(), Speed::One, Some(taught), false);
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
}
