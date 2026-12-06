//! Window-local navigation for the tutorial library. It is not part of a drawing.
use super::{AppState, Modal};
use rune::TextEdit;

pub struct TutorialState {
    pub query: TextEdit,
    pub selected: Option<&'static str>,
}

impl Default for TutorialState {
    fn default() -> Self {
        Self {
            query: TextEdit::new(""),
            selected: None,
        }
    }
}

impl TutorialState {
    /// Begin a fresh visit to the library without retaining a focused text field.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Go back to the results without losing the query the person was using.
    pub fn back(&mut self) {
        self.selected = None;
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
            self.modal = Modal::None;
        }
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
    fn back_preserves_search_and_reset_starts_a_fresh_visit() {
        let mut state = TutorialState::default();
        state.query = TextEdit::new("connector");
        state.selected = Some("arrows");
        state.back();
        assert_eq!(state.query.text, "connector");
        assert_eq!(state.selected, None);

        state.reset();
        assert!(state.query.text.is_empty());
        assert!(!state.query.focused);
        assert_eq!(state.selected, None);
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

        escape(&mut rt);
        assert_eq!(rt.state.modal, Modal::Tutorials);
        assert_eq!(rt.state.tutorials.selected, None);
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
