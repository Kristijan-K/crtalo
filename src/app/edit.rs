//! Inserting, deleting, styling and text edits, each one undoable commit.
use super::{AppState, Modal, Tool};
use crate::scene::Author;
use rune::TextEdit;

impl AppState {
    pub fn insert(&mut self, kind: &str) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let [x, y] = self.cursor_world();
        let mut element = self.defaults.element(kind, x, y);
        element.author = Some(Author::User);
        let id = element.id.clone();
        let mut next = self.store.document.clone();
        next.elements.push(element);
        crate::architecture::adopt(&mut next, std::slice::from_ref(&id));
        self.commit(next);
        self.selected = vec![id];
        self.tool = Tool::Select;
    }

    /// Insert independent lanes as one undoable operation. Each lane can subsequently be
    /// renamed, resized, moved or duplicated, with its own content.
    pub fn insert_lanes(&mut self, orientation: crate::scene::LaneOrientation) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let [x, y] = self.cursor_world();
        let mut next = self.store.document.clone();
        let mut ids = Vec::new();
        for i in 0..3 {
            let (cx, cy) = match orientation {
                crate::scene::LaneOrientation::Horizontal => (x, y + (i as f32 - 1.0) * 150.0),
                crate::scene::LaneOrientation::Vertical => (x + (i as f32 - 1.0) * 200.0, y),
            };
            let mut lane =
                crate::architecture::lane(cx, cy, orientation, &format!("Lane {}", i + 1));
            lane.author = Some(Author::User);
            ids.push(lane.id.clone());
            next.elements.push(lane);
        }
        self.commit(next);
        self.selected = ids;
        self.tool = Tool::Select;
    }

    /// Inserts a timeline at the centre of the view, selects it and opens its source to edit.
    pub fn insert_timeline(&mut self) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let [x, y] = self.screen_to_world(self.canvas_size[0] * 0.5, self.canvas_size[1] * 0.5);
        let mut e = crate::scene::Element::new("timeline", x, y);
        e.author = Some(Author::User);
        let id = e.id.clone();
        let source = e
            .timeline
            .as_ref()
            .map(|t| t.text.clone())
            .unwrap_or_default();
        let mut next = self.store.document.clone();
        next.elements.push(e);
        self.commit(next);
        self.selected = vec![id.clone()];
        self.tool = Tool::Select;
        self.edit_id = Some(id);
        self.draft_text = None;
        self.edit = TextEdit::new(source);
        self.edit.focused = true;
        self.modal = Modal::Text;
    }

    pub fn insert_erd(&mut self) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let [x, y] = self.cursor_world();
        let fields = vec![
            crate::architecture::Field {
                name: "id".into(),
                field_type: "uuid".into(),
                key: "PK".into(),
                ..Default::default()
            },
            crate::architecture::Field {
                name: "name".into(),
                field_type: "text".into(),
                ..Default::default()
            },
        ];
        let Ok(mut e) = crate::architecture::erd("Entity", &fields, x, y) else {
            return;
        };
        e.author = Some(Author::User);
        let id = e.id.clone();
        let mut next = self.store.document.clone();
        next.elements.push(e);
        crate::architecture::adopt(&mut next, std::slice::from_ref(&id));
        self.commit(next);
        self.selected = vec![id];
        self.tool = Tool::Select;
    }

    /// Inserts a Markdown note in the middle of the window and opens its source for editing.
    pub fn insert_markdown(&mut self) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let [x, y] = self.screen_to_world(self.canvas_size[0] / 2.0, self.canvas_size[1] / 2.0);
        let source = "# Title\n\nWrite **markdown** here.".to_owned();
        let mut e = self.defaults.element("markdown", x, y);
        e.markdown = Some(crate::scene::MarkdownData {
            text: source.clone(),
            plain: false,
        });
        e.author = Some(Author::User);
        let id = e.id.clone();
        let mut next = self.store.document.clone();
        next.elements.push(e);
        self.commit(next);
        self.selected = vec![id.clone()];
        self.tool = Tool::Select;
        self.edit_id = Some(id);
        self.draft_text = None;
        self.edit = TextEdit::new(source);
        self.edit.focused = true;
        self.modal = Modal::Text;
    }

    pub fn open_text(&mut self) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let [x, y] = self.cursor_world();
        let mut e = self.defaults.element("text", x, y);
        e.author = Some(Author::User);
        self.edit_id = None;
        self.draft_text = Some(e);
        self.edit = TextEdit::new("");
        self.edit.focused = true;
        self.modal = Modal::Text;
    }

    pub fn finish_text(&mut self, cancel: bool) {
        let id = self.edit_id.clone();
        let draft = self.draft_text.clone();
        let mut next = self.store.document.clone();
        if !cancel {
            let value = self.edit.text.trim().to_owned();
            // A Markdown card keeps its source as typed, indentation included.
            let source = self.edit.text.clone();
            if let Some(mut e) = draft.filter(|_| !value.is_empty()) {
                e.label = Some(value.clone());
                let id = e.id.clone();
                next.elements.push(e);
                super::annotate::adopt(&mut next, std::slice::from_ref(&id));
            } else if let Some(id) = id {
                let timeline = next
                    .elements
                    .iter()
                    .find(|e| e.id == id)
                    .is_some_and(|e| e.kind == "timeline");
                let erd = next
                    .elements
                    .iter()
                    .find(|e| e.id == id)
                    .and_then(crate::architecture::editor_text)
                    .is_some();
                if timeline {
                    // A timeline that does not parse keeps its editor open, showing why.
                    if let Err(error) = crate::timeline::parse(&value) {
                        self.error = Some(error);
                        return;
                    }
                    if let Some(timeline) = next
                        .elements
                        .iter_mut()
                        .find(|e| e.id == id)
                        .and_then(|e| e.timeline.as_mut())
                    {
                        timeline.text = value.clone();
                    }
                    self.error = None;
                } else if erd {
                    let result = next
                        .elements
                        .iter()
                        .find(|e| e.id == id)
                        .ok_or_else(|| "The table no longer exists".to_owned())
                        .and_then(|e| crate::architecture::parse_editor(e, &value))
                        .and_then(|(title, fields)| {
                            crate::architecture::update_erd(&mut next, &id, &title, &fields)
                        });
                    if let Err(error) = result {
                        self.error = Some(error);
                        return;
                    }
                    self.error = None;
                } else if let Some(e) = next.elements.iter_mut().find(|e| e.id == id) {
                    // Code and ordinary tables reparse their source; a refused edit keeps the
                    // editor open with the reason, and nothing is committed.
                    if e.code.is_some() {
                        let edit = crate::content::CodeEdit {
                            text: Some(source.clone()),
                            ..Default::default()
                        };
                        if let Err(error) = crate::content::set_code(e, &edit) {
                            self.error = Some(error);
                            return;
                        }
                        self.error = None;
                    } else if e.table.as_ref().is_some_and(|t| t.row_ids.is_empty()) {
                        if let Err(error) = crate::content::set_table_source(e, &source) {
                            self.error = Some(error);
                            return;
                        }
                        self.error = None;
                    } else {
                        match e.markdown.as_mut() {
                            Some(markdown) => markdown.text = source,
                            None => e.label = (!value.is_empty()).then_some(value),
                        }
                    }
                } else {
                    self.error = Some(
                        "The edited element no longer exists; copy the text before cancelling."
                            .into(),
                    );
                    return;
                }
            }
            if let Err(e) = next.validate() {
                self.error = Some(format!("Text could not be saved: {e}"));
                return;
            }
            if let Some(e) = self
                .draft_text
                .as_ref()
                .filter(|_| !self.edit.text.trim().is_empty())
            {
                self.selected = vec![e.id.clone()];
            } else if let Some(id) = &self.edit_id {
                self.selected = vec![id.clone()];
            }
            self.commit(next);
        }
        self.edit_id = None;
        self.draft_text = None;
        self.modal = Modal::None;
        self.edit.focused = false;
    }

    pub fn undo(&mut self, redo: bool) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        // The chooser refers to the paste's state; moving through history ends it.
        self.paste_choice = None;
        let changed = if redo {
            self.store.redo()
        } else {
            self.store.undo()
        };
        if changed {
            self.selected.clear();
            self.preview = None;
            self.queue_save();
        }
    }

    pub fn delete_selected(&mut self) {
        if self.selected.is_empty() || self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let mut next = self.store.document.clone();
        let marks = super::annotate::with_marks(&self.store.document, &self.selected);
        let ids = super::annotate::with_pins(&self.store.document, &marks);
        let deleted: std::collections::HashSet<&str> = ids.iter().map(String::as_str).collect();
        next.elements.retain(|e| !ids.contains(&e.id));
        for e in &mut next.elements {
            crate::scene::detach_deleted(&self.store.document, e, &deleted);
        }
        self.commit(next);
        self.selected.clear();
    }

    // set_fill lives in app/style.rs (falls back to Defaults with nothing selected, syncs the
    // hex field, and tracks it in Recent colours).
}
