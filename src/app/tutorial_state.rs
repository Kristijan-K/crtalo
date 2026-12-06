//! Window-local navigation for the tutorial library. It is not part of a drawing.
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
