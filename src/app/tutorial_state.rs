//! Window-local navigation for the tutorial library. It is not part of a drawing.
use super::{AppState, Modal};
use crate::replay::{ReplayPace, ReplayPlan};
use crate::scene::Document;
use rune::TextEdit;
use std::path::PathBuf;
use std::time::Instant;

/// How long the finished demonstration stays readable before it starts again.
const LOOP_HOLD: f32 = 0.8;

/// The folder the app keeps recorded tutorial demos in.
pub(crate) fn tutorial_demos_dir() -> PathBuf {
    super::document::app_data().join("tutorial-demos")
}

/// A looping mini-replay of one tutorial's demonstration.
///
/// It owns a real drawing and its prepared replay plan, so the preview animates exactly like the
/// canvas: labels are written, strokes are drawn and finishes are held before looping.
pub struct TutorialDemoPlayer {
    pub tutorial_id: &'static str,
    pub document: Document,
    prepared: ReplayPlan,
    /// The drawing at the current position, ready to render.
    pub frame: Document,
    /// Seconds since the loop began, including the hold at the end.
    pub position: f32,
    /// Seconds of drawing, without the hold.
    pub duration: f32,
    pub playing: bool,
    last: Option<Instant>,
    pub dark: bool,
    /// Whether this demonstration came from a drawing the person recorded.
    pub custom: bool,
}

impl TutorialDemoPlayer {
    fn new(tutorial_id: &'static str, document: Document, custom: bool, dark: bool) -> Self {
        // Start from natural pace, then compress a long demonstration into a comfortable loop.
        let natural =
            ReplayPlan::only_themed_pace(&document, ReplayPace::Speed(1.0), None, None, dark);
        let prepared = match natural.schedule() {
            Some((seconds, _)) if seconds > 8.0 => {
                ReplayPlan::only_themed_pace(&document, ReplayPace::Duration(8.0), None, None, dark)
            }
            _ => natural,
        };
        let duration = prepared.schedule().map_or(0.0, |(seconds, _)| seconds);
        let mut player = Self {
            tutorial_id,
            document,
            prepared,
            frame: Document::default(),
            position: 0.0,
            duration,
            playing: duration > 0.0,
            last: (duration > 0.0).then(Instant::now),
            dark,
            custom,
        };
        player.show(0.0);
        player
    }

    fn total(&self) -> f32 {
        self.duration + LOOP_HOLD
    }

    /// Draw the frame at a position, clamping the hold at the end to the finished drawing.
    fn show(&mut self, position: f32) {
        self.position = position;
        let at = position.min(self.duration).max(0.0);
        self.frame = self.prepared.moment(&self.document, at, true);
    }

    /// Playback progress from 0 to 1; the end hold stays at 100%.
    pub fn progress(&self) -> f32 {
        if self.duration <= 0.0 {
            return 0.0;
        }
        (self.position.min(self.duration) / self.duration).clamp(0.0, 1.0)
    }

    /// Seconds of drawing shown, capped at the drawing's length.
    pub fn elapsed(&self) -> f32 {
        self.position.min(self.duration)
    }

    fn advance(&mut self, dt: f32) {
        if !self.playing {
            return;
        }
        let total = self.total();
        if total <= 0.0 {
            self.playing = false;
            self.last = None;
            return;
        }
        let mut next = self.position + dt.max(0.0);
        if next >= total {
            // Keep any remainder so a slow frame does not shorten the next loop.
            next %= total;
        }
        self.show(next);
    }

    /// Advance the demonstration by a span of seconds. Tests use this instead of waiting.
    #[cfg(test)]
    pub fn advance_for(&mut self, seconds: f32) {
        self.advance(seconds);
    }

    fn tick(&mut self, now: Instant) -> bool {
        if !self.playing {
            return false;
        }
        let dt = self.last.map_or(0.0, |last| {
            now.saturating_duration_since(last).as_secs_f32()
        });
        self.last = Some(now);
        if dt <= 0.0 {
            return false;
        }
        self.advance(dt);
        true
    }

    pub(crate) fn toggle(&mut self, now: Instant) {
        if self.playing {
            self.playing = false;
            self.last = None;
            return;
        }
        if self.position >= self.total() - 1e-4 {
            self.show(0.0);
        }
        self.playing = true;
        self.last = Some(now);
    }

    pub(crate) fn restart(&mut self, now: Instant) {
        self.show(0.0);
        self.playing = self.duration > 0.0;
        self.last = self.playing.then_some(now);
    }
}

pub struct TutorialState {
    pub query: TextEdit,
    pub selected: Option<&'static str>,
    /// The category chip the person picked, or None for every category.
    pub category: Option<&'static str>,
    /// The looping demonstration for the selected tutorial, if one is open.
    pub demo: Option<TutorialDemoPlayer>,
}

impl Default for TutorialState {
    fn default() -> Self {
        Self {
            query: TextEdit::new(""),
            selected: None,
            category: None,
            demo: None,
        }
    }
}

impl TutorialState {
    /// Begin a fresh visit to the library without retaining a focused text field.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Go back to the results without losing the query or category the person was using.
    pub fn back(&mut self) {
        self.selected = None;
        self.demo = None;
    }

    /// Whether the open demonstration is animating.
    pub fn demo_playing(&self) -> bool {
        self.demo.as_ref().is_some_and(|demo| demo.playing)
    }
}

impl AppState {
    /// Open from Help or the idle canvas without disturbing a different active dialog.
    pub fn open_tutorial_library(&mut self) {
        if !matches!(self.modal, Modal::None | Modal::Help) {
            return;
        }
        self.tutorials.reset();
        self.popover = None;
        self.modal = Modal::Tutorials;
    }

    pub fn close_tutorial_library(&mut self) {
        if self.modal == Modal::Tutorials {
            self.tutorials.query.focused = false;
            self.tutorials.demo = None;
            self.modal = Modal::None;
        }
    }

    /// Show a tutorial's steps and start its looping demonstration.
    pub fn select_tutorial(&mut self, id: &'static str) {
        self.tutorials.selected = Some(id);
        self.load_tutorial_demo();
    }

    /// Build the player for the selected tutorial, preferring a recorded demo when there is one.
    fn load_tutorial_demo(&mut self) {
        let Some(id) = self.tutorials.selected else {
            self.tutorials.demo = None;
            return;
        };
        let custom = crate::tutorial_demo::has_custom_demo(id);
        let document = crate::tutorial_demo::demo_document(id);
        self.tutorials.demo = Some(TutorialDemoPlayer::new(
            id,
            document,
            custom,
            self.dark.get(),
        ));
    }

    /// Pause or resume the demonstration.
    pub fn toggle_tutorial_demo_play(&mut self) {
        if let Some(demo) = self.tutorials.demo.as_mut() {
            demo.toggle(Instant::now());
        }
    }

    /// Play the demonstration again from its first frame.
    pub fn restart_tutorial_demo(&mut self) {
        if let Some(demo) = self.tutorials.demo.as_mut() {
            demo.restart(Instant::now());
        }
    }

    /// Save the drawing on the canvas as this tutorial's looping demonstration.
    pub fn record_canvas_as_tutorial_demo(&mut self) {
        let Some(id) = self.tutorials.selected else {
            return;
        };
        if self.store.document.elements.is_empty() {
            self.error = Some("Draw something on the canvas first, then record it.".into());
            return;
        }
        match crate::tutorial_demo::save_demo(id, &self.store.document) {
            Ok(path) => {
                self.error = None;
                self.status = format!("Saved {} as this tutorial's demo", path.display());
                self.load_tutorial_demo();
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// Delete a recorded demonstration and go back to the built-in one.
    pub fn reset_tutorial_demo(&mut self) {
        let Some(id) = self.tutorials.selected else {
            return;
        };
        match crate::tutorial_demo::delete_custom_demo(id) {
            Ok(()) => {
                self.error = None;
                self.status = "Reset to the built-in demo".into();
                self.load_tutorial_demo();
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// Advance the demonstration by the time since the last frame. True when it changed.
    pub fn tick_tutorial_demo(&mut self) -> bool {
        let now = Instant::now();
        self.tutorials
            .demo
            .as_mut()
            .is_some_and(|demo| demo.tick(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{rt_for, state};
    use rune::{Key, KeyEvent, Mods, Runtime};

    fn click(rt: &mut Runtime<AppState>, key: &str) {
        let [x, y, w, h] = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("missing {key}"))
            .rect;
        rt.pointer_down(x + w / 2.0, y + h / 2.0);
        rt.pointer_up(x + w / 2.0, y + h / 2.0);
        rt.frame(0.02);
    }

    fn escape(rt: &mut Runtime<AppState>) {
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        rt.frame(0.02);
    }

    #[test]
    fn back_preserves_search_and_category_and_reset_starts_a_fresh_visit() {
        let mut state = TutorialState {
            query: TextEdit::new("connector"),
            selected: Some("arrows"),
            category: Some("Shapes & connectors"),
            ..TutorialState::default()
        };
        state.back();
        assert_eq!(state.query.text, "connector");
        assert_eq!(state.selected, None);
        assert_eq!(
            state.category,
            Some("Shapes & connectors"),
            "going back to the cards keeps the category filter"
        );

        state.reset();
        assert!(state.query.text.is_empty());
        assert!(!state.query.focused);
        assert_eq!(state.selected, None);
        assert_eq!(state.category, None, "a fresh visit starts on All");
    }

    #[test]
    fn a_tutorial_category_chip_filters_the_cards_and_all_clears_it() {
        let mut rt = rt_for(state());
        rt.frame(0.02);
        click(&mut rt, "help");
        click(&mut rt, "help-tutorials");
        assert_eq!(rt.state.modal, Modal::Tutorials);
        assert_eq!(rt.state.tutorials.category, None);

        let category = "Drawing & ink";
        click(&mut rt, "tutorial-category-drawing-ink");
        assert_eq!(rt.state.tutorials.category, Some(category));

        let cards: Vec<(String, String)> = rt
            .elements()
            .into_iter()
            .filter_map(|e| {
                let key = e.key?;
                let id = key.strip_prefix("tutorial-card-")?.to_owned();
                if id == "s" || id.starts_with("shortcut-") {
                    return None;
                }
                Some((key, id))
            })
            .collect();
        assert!(!cards.is_empty(), "the filtered wall still shows cards");
        for (key, id) in &cards {
            let tutorial = crate::tutorials::find(id)
                .unwrap_or_else(|| panic!("{key} is not a catalogued tutorial"));
            assert_eq!(
                tutorial.category, category,
                "{key} should not show under {category}"
            );
        }

        // The active chip is a toggle: pressing it again shows every category.
        click(&mut rt, "tutorial-category-drawing-ink");
        assert_eq!(rt.state.tutorials.category, None);

        click(&mut rt, "tutorial-category-drawing-ink");
        click(&mut rt, "tutorial-category-all");
        assert_eq!(rt.state.tutorials.category, None);
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("tutorial-card-first-five-minutes")),
            "All brings the whole catalog back"
        );
    }

    #[test]
    fn help_opens_a_searchable_library_without_changing_the_drawing() {
        let mut rt = rt_for(state());
        rt.frame(0.02);
        let before = rt.state.store.document.clone();
        let revision = rt.state.store.revision;

        click(&mut rt, "help");
        assert_eq!(rt.state.modal, Modal::Help);
        click(&mut rt, "help-tutorials");
        assert_eq!(rt.state.modal, Modal::Tutorials);
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("tutorial-search"))
        );

        click(&mut rt, "tutorial-search");
        rt.key(KeyEvent {
            key: Key::Text("redact".into()),
            mods: Mods::default(),
        });
        rt.key(KeyEvent {
            key: Key::Text(" ".into()),
            mods: Mods::default(),
        });
        rt.key(KeyEvent {
            key: Key::Text("picture".into()),
            mods: Mods::default(),
        });
        rt.frame(0.02);
        assert_eq!(rt.state.tutorials.query.text, "redact picture");
        assert!(
            !rt.state.space_held,
            "Space in the search field types a space"
        );
        assert!(
            !rt.elements()
                .iter()
                .any(|e| { e.key.as_deref() == Some("tutorial-card-first-five-minutes") })
        );
        click(&mut rt, "tutorial-card-image-redact");
        assert_eq!(rt.state.tutorials.selected, Some("image-redact"));
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("tutorial-step-0"))
        );
        assert!(
            rt.state.tutorials.demo.is_some(),
            "opening a tutorial starts its demo"
        );

        escape(&mut rt);
        assert_eq!(rt.state.modal, Modal::Tutorials);
        assert_eq!(rt.state.tutorials.selected, None);
        assert!(rt.state.tutorials.demo.is_none());
        assert_eq!(rt.state.tutorials.query.text, "redact picture");
        escape(&mut rt);
        assert_eq!(rt.state.modal, Modal::None);
        assert_eq!(rt.state.store.revision, revision);
        assert_eq!(rt.state.store.document, before);
    }

    #[test]
    fn library_shade_prevents_pen_input_reaching_the_canvas() {
        let mut s = state();
        s.tool = crate::app::Tool::Pen;
        s.open_tutorial_library();
        let mut rt = rt_for(s);
        let before = rt.state.store.document.clone();
        let revision = rt.state.store.revision;

        // The panel starts at x=160: this is over the covered canvas, not a card.
        rt.pointer_down(110.0, 340.0);
        rt.frame(0.02);
        rt.pointer_move(125.0, 380.0);
        rt.frame(0.02);
        rt.pointer_up(125.0, 380.0);
        rt.frame(0.02);

        assert_eq!(rt.state.modal, Modal::Tutorials);
        assert!(rt.state.gesture.is_none());
        assert_eq!(rt.state.store.revision, revision);
        assert_eq!(rt.state.store.document, before);
    }
}
