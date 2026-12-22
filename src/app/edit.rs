//! Inserting, deleting, styling and text edits, each one undoable commit.
use super::{AppState, Modal, Tool};
use crate::scene::{Author, Element};
use rune::TextEdit;

/// The source text of `e` that has its own editor: an ERD table's field lines, a timeline's
/// source, or a Markdown card's text. A label is not a source: double-click still edits one,
/// but the Edit command leaves plain labels to that gesture.
pub fn source_of(e: &Element) -> Option<String> {
    crate::uml::class::editor_text(e)
        .or_else(|| crate::architecture::editor_text(e))
        .or_else(|| {
            crate::source_element::of(e)
                .and_then(|kind| kind.source(e))
                .map(str::to_owned)
        })
        .or_else(|| e.markdown.as_ref().map(|m| m.text.clone()))
        .or_else(|| e.code.as_ref().map(|c| c.text.clone()))
        .or_else(|| {
            e.table
                .as_ref()
                .filter(|t| t.row_ids.is_empty())
                .map(crate::content::table_source)
        })
}

/// Whether `e` has a source editor, without copying its source. The style panel asks this
/// every frame a source-bearing element is selected.
pub fn has_source(e: &Element) -> bool {
    e.table
        .as_ref()
        .is_some_and(|t| !t.row_ids.is_empty() && t.rows.first().is_some_and(|r| !r.is_empty()))
        || crate::source_element::of(e).is_some_and(|kind| kind.source(e).is_some())
        || e.uml_class.is_some()
        || e.markdown.is_some()
        || e.code.is_some()
        || e.table.as_ref().is_some_and(|t| t.row_ids.is_empty())
}

impl AppState {
    /// The first selected element with a source editor, and that source.
    fn selected_source(&self) -> Option<(String, String)> {
        self.selected.iter().find_map(|id| {
            let e = self.store.document.elements.iter().find(|e| &e.id == id)?;
            if e.locked {
                return None;
            }
            source_of(e).map(|text| (id.clone(), text))
        })
    }

    /// Whether Edit text would open an editor for the selection.
    pub fn can_edit_source(&self) -> bool {
        self.selected.iter().any(|id| {
            self.store
                .document
                .elements
                .iter()
                .find(|e| &e.id == id)
                .is_some_and(|e| !e.locked && has_source(e))
        })
    }

    /// Open the editor for the selected timeline, ERD table or Markdown card, exactly as a
    /// double-click does. Returns whether it opened.
    pub fn edit_selected_source(&mut self) -> bool {
        if self.gesture.is_some() || self.modal != Modal::None {
            return false;
        }
        if let Some(table) = self.selected_ordinary_table() {
            if table.locked {
                return false;
            }
            let id = table.id.clone();
            self.open_table_cell(&id, 0, 0);
            return self.modal == Modal::Table;
        }
        let Some((id, source)) = self.selected_source() else {
            return false;
        };
        self.begin_source_edit(id, source);
        true
    }

    /// Open the inline label editor for a single selected unlocked label-bearing element
    /// (such as a pack shape, box, diamond, ellipse, sticky, frame, lane, text or connector).
    pub fn edit_selected_label(&mut self) -> bool {
        if self.gesture.is_some() || self.modal != Modal::None || self.selected.len() != 1 {
            return false;
        }
        let id = self.selected[0].clone();
        let Some(e) = self.store.document.elements.iter().find(|e| e.id == id) else {
            return false;
        };
        if e.locked || has_source(e) || e.kind == "image" || e.kind == "scene" {
            return false;
        }
        let value = e.label.clone().unwrap_or_default();
        self.begin_source_edit(id, value);
        true
    }

    /// Put the text editor on `id`, holding `source`. A double-click and the Edit command
    /// share this, so both save through `finish_text` the same way.
    pub(super) fn begin_source_edit(&mut self, id: String, source: String) {
        self.edit_id = Some(id);
        self.edit_connector_label = None;
        self.draft_text = None;
        self.edit = TextEdit::new(source);
        self.edit.focused = true;
        self.modal = Modal::Text;
    }

    /// Opens the inline editor on one of a connector's end labels.
    pub(super) fn begin_connector_label_edit(
        &mut self,
        id: String,
        end: super::ConnectorLabelEnd,
        text: String,
    ) {
        self.edit_id = Some(id);
        self.edit_connector_label = Some(end);
        self.draft_text = None;
        self.edit = TextEdit::new(text);
        self.edit.focused = true;
        self.modal = Modal::Text;
    }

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
        if kind == "frame" {
            crate::architecture::adopt_children_into_frame(&mut next, &id);
        }
        self.commit(next);
        self.selected = vec![id];
        self.tool = Tool::Select;
    }

    /// Insert independent lanes as one undoable operation. Each lane can subsequently be
    /// renamed, resized, moved or duplicated, with its own content.
    pub fn insert_lanes(&mut self, orientation: crate::scene::LaneOrientation, count: usize) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        if !(1..=50).contains(&count) {
            return;
        }
        let [x, y] = self.cursor_world();
        let mut next = self.store.document.clone();
        let mut ids = Vec::new();
        for i in 0..count {
            let offset = i as f32 - (count - 1) as f32 / 2.0;
            let (cx, cy) = match orientation {
                crate::scene::LaneOrientation::Horizontal => (x, y + offset * 150.0),
                crate::scene::LaneOrientation::Vertical => (x + offset * 200.0, y),
            };
            let mut lane =
                crate::architecture::lane(cx, cy, orientation, &format!("Lane {}", i + 1));
            lane.author = Some(Author::User);
            ids.push(lane.id.clone());
            next.elements.push(lane);
        }
        if self.commit(next) {
            self.selected = ids;
            self.tool = Tool::Select;
        }
    }

    /// Insert a swimlane directly above or below (left or right of) the selected lane, in its stack,
    /// as one undo step. The lanes after it move along with their contents. The new lane is selected.
    pub fn insert_lane_beside(&mut self, after: bool) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let [id] = self.selected.as_slice() else {
            return;
        };
        let id = id.clone();
        let mut next = self.store.document.clone();
        match crate::architecture::insert_lane(&mut next, &id, after, Author::User) {
            Ok(new_id) => {
                self.commit(next);
                self.selected = vec![new_id];
            }
            Err(error) => self.error = Some(error),
        }
    }

    /// Move the selected swimlane one place up or left (`later` false) or down or right, as one
    /// undo step. Its contents and the lane it passes over move with it.
    pub fn move_lane(&mut self, later: bool) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let [id] = self.selected.as_slice() else {
            return;
        };
        let id = id.clone();
        let index = match crate::architecture::stack_position(&self.store.document, &id) {
            Ok((index, _)) => index,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        let target = if later {
            index + 1
        } else {
            index.saturating_sub(1)
        };
        let mut next = self.store.document.clone();
        match crate::architecture::reorder_lane(&mut next, &id, target) {
            Ok(()) => {
                if next != self.store.document {
                    self.commit(next);
                }
            }
            Err(error) => self.error = Some(error),
        }
    }

    /// Inserts a timeline at the pointer, selects it and opens its source to edit.
    pub fn insert_timeline(&mut self) {
        self.insert_timeline_with_counts(3, 2);
    }

    /// The familiar example is kept for the default; custom counts start an editable template.
    pub fn insert_timeline_with_counts(&mut self, lanes: usize, tracks: usize) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        if !(1..=crate::timeline::MAX_LANES).contains(&lanes)
            || !(1..=crate::timeline::MAX_TRACKS).contains(&tracks)
        {
            return;
        }
        let [x, y] = self.cursor_world();
        let mut e = crate::scene::Element::new("timeline", x, y);
        if (lanes, tracks) != (3, 2) {
            let mut source = String::from("timeline\n");
            for i in 1..=lanes {
                source.push_str(&format!("lane lane{i} Lane {i}\n"));
            }
            let colours = ["#e03131", "#1971c2", "#2f9e44", "#f08c00", "#7048e8"];
            for i in 1..=tracks {
                source.push_str(&format!(
                    "track track{i} {} Track {i}\n",
                    colours[(i - 1) % colours.len()]
                ));
            }
            for i in 1..=tracks {
                source.push_str(&format!(
                    "2000 start track{i} lane{} Start\n",
                    (i - 1) % lanes + 1
                ));
            }
            source.push_str("2020 event track1 Milestone\n");
            e.timeline.as_mut().expect("timeline data").text = source;
        }
        e.author = Some(Author::User);
        let id = e.id.clone();
        let source = e
            .timeline
            .as_ref()
            .map(|t| t.text.clone())
            .unwrap_or_default();
        let mut next = self.store.document.clone();
        next.elements.push(e);
        if self.commit(next) {
            self.selected = vec![id.clone()];
            self.tool = Tool::Select;
            self.edit_id = Some(id);
            self.draft_text = None;
            self.edit = TextEdit::new(source);
            self.edit.focused = true;
            self.modal = Modal::Text;
        }
    }

    pub fn insert_erd(&mut self) {
        self.insert_erd_with_fields(2);
    }

    pub fn insert_erd_with_fields(&mut self, count: usize) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        if count > 199 {
            return;
        }
        let [x, y] = self.cursor_world();
        let fields: Vec<_> = (0..count)
            .map(|i| match i {
                0 => crate::architecture::Field {
                    name: "id".into(),
                    field_type: "uuid".into(),
                    key: "PK".into(),
                    ..Default::default()
                },
                1 => crate::architecture::Field {
                    name: "name".into(),
                    field_type: "text".into(),
                    ..Default::default()
                },
                _ => crate::architecture::Field {
                    name: format!("field_{}", i + 1),
                    ..Default::default()
                },
            })
            .collect();
        let Ok(mut e) = crate::architecture::erd("Entity", &fields, x, y) else {
            return;
        };
        e.author = Some(Author::User);
        let id = e.id.clone();
        let mut next = self.store.document.clone();
        next.elements.push(e);
        crate::architecture::adopt(&mut next, std::slice::from_ref(&id));
        if self.commit(next) {
            self.selected = vec![id];
            self.tool = Tool::Select;
        }
    }

    /// An ordinary editable grid; the first of `rows` rows is its header.
    pub fn insert_table(&mut self, rows: usize, columns: usize) {
        if self.gesture.is_some()
            || self.modal != Modal::None
            || !(1..=100).contains(&rows)
            || !(1..=20).contains(&columns)
        {
            return;
        }
        let [mut x, mut y] = self.cursor_world();
        let mut e = self.defaults.element("table", x, y);
        e.w = (columns as f32 * 120.0).max(360.0);
        e.h = (rows as f32 * 34.0).max(160.0);
        // If a single container shape with usable interior space is selected, fit the table
        // cleanly inside its interior rect and adopt it as a child.
        let mut host_id = None;
        if let [sel_id] = self.selected.as_slice()
            && let Some(host) = self.store.document.elements.iter().find(|h| h.id == *sel_id)
            && let Some(ir) = crate::geometry::interior_rect(host)
        {
            let pad = 8.0_f32.min(ir[2] * 0.06).min(ir[3] * 0.06);
            let avail_w = (ir[2] - 2.0 * pad).max(40.0);
            let avail_h = (ir[3] - 2.0 * pad).max(24.0);
            if e.w > avail_w {
                e.w = avail_w;
            }
            if e.h > avail_h {
                e.h = avail_h;
            }
            x = host.x + ir[0] + ir[2] * 0.5;
            y = host.y + ir[1] + ir[3] * 0.5;
            host_id = Some(host.id.clone());
        }
        e.x = x - e.w / 2.0;
        e.y = y - e.h / 2.0;
        e.parent = host_id;
        let mut cells = vec![vec![String::new(); columns]; rows];
        for (i, header) in cells[0].iter_mut().enumerate() {
            *header = format!("Column {}", i + 1);
        }
        e.table.as_mut().expect("table data").rows = cells;
        e.author = Some(Author::User);
        let id = e.id.clone();
        let mut next = self.store.document.clone();
        next.elements.push(e);
        if next.elements.last().is_some_and(|el| el.parent.is_none()) {
            crate::architecture::adopt(&mut next, std::slice::from_ref(&id));
        }
        if self.commit(next) {
            self.selected = vec![id];
            self.tool = Tool::Select;
        }
    }

    /// Inserts a Markdown note at the pointer and opens its source for editing.
    pub fn insert_markdown(&mut self) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let [x, y] = self.cursor_world();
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
        self.draft_text = Some(Box::new(e));
        self.edit = TextEdit::new("");
        self.edit.focused = true;
        self.modal = Modal::Text;
    }

    pub fn finish_text(&mut self, cancel: bool) {
        if self.uml.inline_member.is_some() {
            self.finish_uml_member_edit(cancel);
            return;
        }
        if self.uml.inline_message.is_some() {
            self.finish_sequence_label(cancel);
            return;
        }
        let id = self.edit_id.clone();
        let draft = self.draft_text.clone();
        // The charts linked to the edited element that read now; an edit must not stop them reading.
        let reading = id
            .as_deref()
            .map(|id| crate::chart_source::reading_links(&self.store.document, id))
            .unwrap_or_default();
        let mut next = self.store.document.clone();
        if !cancel {
            let value = self.edit.text.trim().to_owned();
            // A Markdown card keeps its source as typed, indentation included.
            let source = self.edit.text.clone();
            if let Some(mut e) = draft.filter(|_| !value.is_empty()) {
                e.label = Some(value.clone());
                if e.kind == "text" {
                    crate::render::text::fit_new_text_box(e.as_mut());
                }
                let id = e.id.clone();
                next.elements.push(*e);
                super::annotate::adopt(&mut next, std::slice::from_ref(&id));
                crate::architecture::adopt(&mut next, std::slice::from_ref(&id));
            } else if let Some(id) = id {
                let connector_end = self.edit_connector_label;
                let source_kind = next
                    .elements
                    .iter()
                    .find(|e| e.id == id)
                    .and_then(|e| {
                        crate::source_element::of(e).filter(|kind| kind.source(e).is_some())
                    });
                let erd = next
                    .elements
                    .iter()
                    .find(|e| e.id == id)
                    .and_then(crate::architecture::editor_text)
                    .is_some();
                let uml = next
                    .elements
                    .iter()
                    .find(|e| e.id == id)
                    .is_some_and(|e| e.kind == "uml_class");
                if let Some(end) = connector_end {
                    if value.chars().count() > 200 {
                        self.error =
                            Some("A connector end label can be at most 200 characters".into());
                        return;
                    }
                    let Some(e) = next.elements.iter_mut().find(|e| e.id == id) else {
                        self.error = Some(
                            "The edited connector no longer exists; copy the text before cancelling."
                                .into(),
                        );
                        return;
                    };
                    let extras = e
                        .connector
                        .get_or_insert_with(crate::scene::ConnectorExtras::default);
                    match end {
                        super::ConnectorLabelEnd::Start => {
                            extras.start_label = (!value.is_empty()).then(|| value.clone());
                        }
                        super::ConnectorLabelEnd::End => {
                            extras.end_label = (!value.is_empty()).then(|| value.clone());
                        }
                    }
                    if extras.is_empty() {
                        e.connector = None;
                    }
                    self.error = None;
                } else if uml {
                    if let Err(error) = crate::uml::class::apply_editor(&mut next, &id, &source) {
                        self.error = Some(error);
                        return;
                    }
                    self.error = None;
                } else if let Some(kind) = source_kind {
                    // A source that does not parse keeps its editor open, showing why.
                    let Some(at) = next.elements.iter().position(|e| e.id == id) else {
                        self.error = Some(
                            "The edited element no longer exists; copy the text before cancelling."
                                .into(),
                        );
                        return;
                    };
                    let before_marks =
                        matches!(kind.kind(), "diagram" | "uml_sequence").then(|| {
                            let ctx = crate::source_element::Ctx::new(Some(&next), false);
                            kind.mark_ids(&next.elements[at], &ctx)
                        });
                    if let Err(error) = kind.set_source(&mut next.elements[at], source.clone()) {
                        self.error = Some(error.full());
                        return;
                    }
                    if let Some(before) = before_marks {
                        let after = {
                            let ctx = crate::source_element::Ctx::new(Some(&next), false);
                            kind.mark_ids(&next.elements[at], &ctx)
                        };
                        let checked = if kind.kind() == "uml_sequence" {
                            crate::uml::sequence::check_removed_marks(&next, &id, &before, &after)
                        } else {
                            crate::diagram::check_removed_marks(&next, &id, &before, &after)
                        };
                        if let Err(error) = checked {
                            self.error = Some(error);
                            return;
                        }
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
                            None => {
                                e.label = (!value.is_empty()).then_some(value);
                                if e.kind == "text" {
                                    crate::render::text::fit_text_box(e);
                                }
                            }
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
            // An ordinary table's edit that would stop a linked chart reading is refused, as a grid edit is.
            if let Some(table) = self.edit_id.as_deref()
                && let Err(error) = crate::chart_source::check_links(&next, table, &reading)
            {
                self.error = Some(error);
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
        self.edit_connector_label = None;
        self.draft_text = None;
        self.modal = Modal::None;
        self.edit.focused = false;
        self.diagram_source_closed();
        self.uml_sequence_source_closed();
    }

    pub fn undo(&mut self, redo: bool) {
        if self.gesture.is_some() || self.modal != Modal::None || self.merge.is_some() {
            return;
        }
        if self.collab_undo(redo) {
            return;
        }
        // Moving through history may not change what an AI job owns or is working on (design §4).
        let target = if redo {
            self.store.redo_target()
        } else {
            self.store.undo_target()
        }
        .cloned();
        if let Some(target) = target
            && let Some(message) = self.claim_refusal(&self.store.document, &target)
        {
            self.error = Some(message);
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
        self.delete_selected_inner(true);
    }

    /// Deletes only the selected outer container elements, detaching any contained children so
    /// they stay on the canvas (bound to `Shift+Delete` / `Shift+Backspace`).
    pub fn delete_selected_shell_only(&mut self) {
        self.delete_selected_inner(false);
    }

    fn delete_selected_inner(&mut self, include_descendants: bool) {
        if self.selected.is_empty() || self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let mut next = self.store.document.clone();
        let base = if include_descendants {
            super::selection::with_descendants(&self.store.document, &self.selected)
        } else {
            self.selected.clone()
        };
        let marks = super::annotate::with_marks(&self.store.document, &base);
        let ids = super::annotate::with_pins(&self.store.document, &marks);
        let deleted: std::collections::HashSet<&str> = ids.iter().map(String::as_str).collect();
        if let Err(error) = crate::chart_source::check_unlinks(&self.store.document, &deleted) {
            self.error = Some(error);
            return;
        }
        next.elements.retain(|e| !ids.contains(&e.id));
        for e in &mut next.elements {
            if let Some(parent) = e.parent.as_deref()
                && deleted.contains(parent)
            {
                e.parent = None;
            }
            if let Err(error) = crate::scene::detach_deleted(&self.store.document, e, &deleted) {
                self.error = Some(error);
                return;
            }
        }
        self.commit(next);
        self.selected.clear();
    }

    // set_fill lives in app/style.rs (falls back to Defaults with nothing selected, syncs the
    // hex field, and tracks it in Recent colours).
}

#[cfg(test)]
mod lane_tests {
    use crate::app::tests::state;
    use crate::scene::{Element, LaneOrientation};

    fn band(id: &str, x: f32, y: f32) -> Element {
        let mut e = crate::architecture::lane(x, y, LaneOrientation::Horizontal, id);
        (e.id, e.x, e.y, e.w, e.h) = (id.into(), x, y, 400.0, 100.0);
        e
    }

    fn y_of(s: &crate::app::AppState, id: &str) -> f32 {
        s.store
            .document
            .elements
            .iter()
            .find(|e| e.id == id)
            .unwrap()
            .y
    }

    #[test]
    fn moving_and_inserting_lanes_are_one_undo_step_each_and_carry_contents() {
        let mut s = state();
        let mut doc = s.store.document.clone();
        doc.elements.push(band("a", 0.0, 0.0));
        doc.elements.push(band("b", 0.0, 110.0));
        let mut kid = Element::new("rect", 20.0, 120.0);
        (kid.x, kid.y, kid.id) = (20.0, 120.0, "b_kid".into());
        kid.parent = Some("b".into());
        doc.elements.push(kid);
        s.store.document = doc;
        let start = s.store.revision;

        s.selected = vec!["b".into()];
        s.move_lane(false);
        assert_eq!(y_of(&s, "b"), 0.0);
        assert_eq!(y_of(&s, "a"), 110.0);
        assert_eq!(y_of(&s, "b_kid"), 10.0, "the child moved with its lane");
        assert_eq!(s.store.revision, start + 1);
        s.undo(false);
        assert_eq!(y_of(&s, "b"), 110.0, "one undo restores the order");
        assert_eq!(y_of(&s, "b_kid"), 120.0);

        s.selected = vec!["a".into()];
        s.insert_lane_beside(true);
        assert_eq!(
            s.store
                .document
                .elements
                .iter()
                .filter(|e| e.kind == "lane")
                .count(),
            3
        );
        assert_eq!(s.selected.len(), 1, "the new lane is selected");
        assert_eq!(
            s.store.revision,
            start + 3,
            "move, undo, insert: undo also advances the revision"
        );
        s.undo(false);
        assert_eq!(
            s.store
                .document
                .elements
                .iter()
                .filter(|e| e.kind == "lane")
                .count(),
            2
        );
    }

    #[test]
    fn lane_commands_do_nothing_for_a_locked_stack_and_say_why() {
        let mut s = state();
        let mut doc = s.store.document.clone();
        doc.elements.push(band("a", 0.0, 0.0));
        let mut b = band("b", 0.0, 110.0);
        b.locked = true;
        doc.elements.push(b);
        s.store.document = doc;
        let before = s.store.document.clone();
        s.selected = vec!["a".into()];
        s.move_lane(true);
        assert_eq!(s.store.document, before);
        assert!(s.error.is_some());
    }
}
