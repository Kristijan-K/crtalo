//! Inline text editing: the element a label edit targets, and renaming a layer in place.
use super::AppState;
use crate::scene::Element;
use rune::tok::Family;

impl AppState {
    /// The element an open text edit targets: a brand-new label (`draft_text`, positioned at
    /// the cursor) or an existing element's label (`edit_id`).
    pub fn editing_target(&self) -> Option<&Element> {
        self.draft_text.as_deref().or_else(|| {
            self.edit_id
                .as_ref()
                .and_then(|id| self.store.document.elements.iter().find(|e| &e.id == id))
        })
    }

    /// Commits a layer's new name as its label, one undo step.
    pub fn rename_layer(&mut self, id: &str, name: &str) {
        let name = name.trim();
        let mut next = self.store.document.clone();
        if let Some(e) = next.elements.iter_mut().find(|e| e.id == id) {
            if let Some(table) = e.table.as_mut().filter(|t| !t.row_ids.is_empty()) {
                if name.is_empty() || name.len() > 2_000 {
                    self.error = Some("An ERD table needs a title under 2000 characters".into());
                    return;
                }
                if let Some(title) = table.rows.first_mut().and_then(|row| row.first_mut()) {
                    *title = name.to_owned();
                }
            } else {
                e.label = (!name.is_empty()).then(|| name.to_owned());
                if e.kind == "text" {
                    crate::render::text::fit_text_box(e);
                }
            }
        } else {
            return;
        }
        self.commit(next);
    }
}

/// The font family an inline text edit shows while drawing, matching `render::text::Type::at`.
pub fn font_family(font: crate::scene::Font) -> Family {
    use crate::scene::Font;
    match font {
        Font::Sans | Font::Hand => Family::Sans,
        Font::Mono => Family::Mono,
        Font::Serif => {
            Family::Named("Noto Serif, Source Serif 4, Liberation Serif, DejaVu Serif, Georgia")
        }
    }
}
