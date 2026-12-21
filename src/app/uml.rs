//! UML class and sequence editing state and commands: the class bar's add/set-kind actions,
//! inline member row editing, the sequence bar's participant/message/autonumber actions,
//! message reorder and label editing, the source modal's live preview, and the `/ y` Insert
//! submenu.
use super::{AppState, Modal};
use crate::scene::{ClassKind, Element, Member};
use rune::TextEdit;
use std::time::{Duration, Instant};

/// How long after the last keystroke the sequence source modal previews the edited source.
pub const SEQUENCE_PREVIEW_DEBOUNCE: Duration = Duration::from_millis(250);

/// An inline editor open on one member row of a class.
pub struct InlineMember {
    pub class_id: String,
    pub member_id: String,
    pub text: TextEdit,
}

/// What the sequence inline label editor is editing: one existing message's label, or the label
/// of a new message being added through the bar's **+ Message** control.
#[derive(Clone, Debug, PartialEq)]
pub enum SequenceLabelTarget {
    /// A 1-based message index.
    Existing(usize),
    NewMessage {
        from: String,
        to: String,
    },
}

/// The inline editor open on one message label (or on a new message's label).
pub struct InlineSequenceLabel {
    pub sequence_id: String,
    pub target: SequenceLabelTarget,
    pub text: TextEdit,
    /// World point where a new message's label editor opens.
    pub at: [f32; 2],
}

/// The bar's **+ Message** picker state: waiting for a click on a lifeline. `from` is `None`
/// until the first pick, then the sender's participant id while the recipient is chosen.
pub struct PendingSequenceMessage {
    pub sequence_id: String,
    pub from: Option<String>,
}

/// Window state for UML class and sequence editing. Never saved or undone.
#[derive(Default)]
pub struct UmlUi {
    pub inline_member: Option<InlineMember>,
    /// The `/` menu's UML submenu is open (after `y`).
    pub submenu_open: bool,
    /// The sequence bar's + Message lifeline picker.
    pub sequence_add: Option<PendingSequenceMessage>,
    /// The inline label editor for one message (existing or new).
    pub inline_message: Option<InlineSequenceLabel>,
    /// Pending debounced source preview while the text modal edits a sequence.
    pub sequence_preview_due: Option<Instant>,
    /// The sequence source text last tried for preview.
    pub sequence_preview_rendered: Option<String>,
    /// Parse error from the last sequence preview attempt, shown in the modal.
    pub sequence_preview_error: Option<String>,
    /// Whether the current provisional preview document is ours to clear.
    pub sequence_preview_active: bool,
}

impl AppState {
    /// The single selected UML class, if exactly one is selected.
    pub fn selected_uml_class(&self) -> Option<&Element> {
        let id = self.selected.first().filter(|_| self.selected.len() == 1)?;
        self.store
            .document
            .elements
            .iter()
            .find(|e| &e.id == id && e.kind == "uml_class" && e.uml_class.is_some())
    }

    fn selected_uml_class_id(&self) -> Result<String, String> {
        let e = self
            .selected_uml_class()
            .ok_or_else(|| "Select one UML class to edit it.".to_owned())?;
        if e.locked {
            return Err("This class is locked; unlock it first.".to_owned());
        }
        Ok(e.id.clone())
    }

    fn find_member_mut<'a>(
        data: &'a mut crate::scene::UmlClassData,
        id: &str,
    ) -> Option<&'a mut Member> {
        data.attributes
            .iter_mut()
            .chain(data.operations.iter_mut())
            .chain(data.literals.iter_mut())
            .find(|m| m.id == id)
    }

    /// Adds an attribute or operation to the selected class as one undo step.
    pub fn uml_add_member(&mut self, operation: bool) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let id = match self.selected_uml_class_id() {
            Ok(id) => id,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        let mut next = self.store.document.clone();
        let Some(e) = next.elements.iter_mut().find(|e| e.id == id) else {
            return;
        };
        let Some(data) = e.uml_class.as_mut() else {
            return;
        };
        let placeholder = if operation {
            "+ newOperation(): void"
        } else {
            "- newAttribute: Type"
        };
        if data.member_count() >= crate::uml::class::MAX_MEMBERS {
            self.error = Some(format!(
                "A class can have at most {} members.",
                crate::uml::class::MAX_MEMBERS
            ));
            return;
        }
        let member = crate::uml::class::new_member(data, placeholder);
        if operation {
            data.operations.push(member);
        } else {
            data.attributes.push(member);
        }
        crate::uml::class::sync_height(e);
        if let Err(error) = next.validate() {
            self.error = Some(format!("Class could not be saved: {error}"));
            return;
        }
        if self.commit(next) {
            self.error = None;
            self.selected = vec![id];
            self.tool = super::Tool::Select;
        }
    }

    /// Changes the selected class's kind as one undo step.
    pub fn uml_set_kind(&mut self, kind: ClassKind) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let id = match self.selected_uml_class_id() {
            Ok(id) => id,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        let mut next = self.store.document.clone();
        let Some(e) = next.elements.iter_mut().find(|e| e.id == id) else {
            return;
        };
        let Some(data) = e.uml_class.as_mut() else {
            return;
        };
        if data.kind == kind {
            return;
        }
        data.kind = kind;
        crate::uml::class::sync_height(e);
        if let Err(error) = next.validate() {
            self.error = Some(format!("Class could not be saved: {error}"));
            return;
        }
        if self.commit(next) {
            self.error = None;
        }
    }

    /// Opens an inline editor on one member row of class `id`.
    pub fn begin_uml_member_edit(&mut self, id: &str, member_id: &str) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let Some(e) = self
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == id && e.kind == "uml_class")
        else {
            return;
        };
        if e.locked || e.hidden {
            return;
        }
        let Some(member) = e
            .uml_class
            .as_ref()
            .and_then(|data| data.members().find(|m| m.id == member_id))
            .cloned()
        else {
            return;
        };
        self.selected = vec![id.to_owned()];
        self.context_menu = None;
        self.popover = None;
        self.error = None;
        self.edit_id = Some(id.to_owned());
        self.edit_connector_label = None;
        self.draft_text = None;
        self.edit = TextEdit::new(member.text.clone());
        self.edit.focused = false;
        self.uml.inline_member = Some(InlineMember {
            class_id: id.to_owned(),
            member_id: member_id.to_owned(),
            text: TextEdit::new(member.text),
        });
        if let Some(inline) = self.uml.inline_member.as_mut() {
            inline.text.focused = true;
        }
        self.modal = Modal::Text;
    }

    /// Saves or cancels the open inline member edit, as one undo step on save.
    pub(crate) fn finish_uml_member_edit(&mut self, cancel: bool) {
        let Some(inline) = self.uml.inline_member.take() else {
            return;
        };
        if !cancel {
            let mut next = self.store.document.clone();
            let Some(e) = next
                .elements
                .iter_mut()
                .find(|e| e.id == inline.class_id && e.kind == "uml_class")
            else {
                self.error = Some("The class no longer exists.".into());
                self.uml.inline_member = Some(inline);
                return;
            };
            let Some(data) = e.uml_class.as_mut() else {
                self.error = Some("This element is not a UML class.".into());
                self.uml.inline_member = Some(inline);
                return;
            };
            let text = inline.text.text.trim().to_owned();
            if text.chars().count() > crate::uml::class::MAX_MEMBER_CHARS {
                self.error = Some(format!(
                    "A member may have at most {} characters.",
                    crate::uml::class::MAX_MEMBER_CHARS
                ));
                self.uml.inline_member = Some(inline);
                return;
            }
            let Some(member) = Self::find_member_mut(data, &inline.member_id) else {
                self.error = Some("That member no longer exists.".into());
                self.uml.inline_member = Some(inline);
                return;
            };
            member.text = text;
            crate::uml::class::sync_height(e);
            if let Err(error) = next.validate() {
                self.error = Some(format!("Class could not be saved: {error}"));
                self.uml.inline_member = Some(inline);
                return;
            }
            if !self.commit(next) {
                self.uml.inline_member = Some(inline);
                return;
            }
            self.selected = vec![inline.class_id.clone()];
            self.error = None;
        }
        self.edit_id = None;
        self.edit_connector_label = None;
        self.draft_text = None;
        self.edit.focused = false;
        self.modal = Modal::None;
    }
}

/// Whether an element is an editable Mermaid sequence: either a legacy `uml_sequence` element
/// or a Mermaid `diagram` block that parses as `Model::Sequence`.
pub(crate) fn is_editable_sequence(e: &Element) -> bool {
    (e.kind == "uml_sequence" && e.uml_sequence.is_some())
        || (e.kind == "diagram"
            && e.diagram.as_ref().is_some_and(|d| {
                d.lang == crate::scene::DiagramLang::Mermaid
                    && matches!(
                        crate::diagram::parse(d.lang, &d.text),
                        Ok((crate::diagram::Model::Sequence(_), _))
                    )
            }))
}

/// The Mermaid source text of an editable sequence element (`uml_sequence` or Mermaid `diagram`).
pub(crate) fn sequence_source_of(e: &Element) -> Option<&str> {
    if e.kind == "uml_sequence" {
        e.uml_sequence.as_ref().map(|s| s.text.as_str())
    } else if e.kind == "diagram" {
        e.diagram
            .as_ref()
            .filter(|d| d.lang == crate::scene::DiagramLang::Mermaid)
            .map(|d| d.text.as_str())
    } else {
        None
    }
}

/// Builds a temporary `uml_sequence` element carrying the geometry and Mermaid source of either
/// an `uml_sequence` element or a Mermaid sequence `diagram` block, so hit-testing and label
/// placement in `crate::uml::sequence` work identically for both.
pub(crate) fn sequence_proxy(e: &Element) -> Option<Element> {
    if e.kind == "uml_sequence" && e.uml_sequence.is_some() {
        return Some(e.clone());
    }
    if !is_editable_sequence(e) {
        return None;
    }
    let text = sequence_source_of(e)?.to_owned();
    let mut proxy = Element::new("uml_sequence", e.x, e.y);
    proxy.id = e.id.clone();
    proxy.w = e.w;
    proxy.h = e.h;
    proxy.hand = e.hand;
    proxy.uml_sequence = Some(crate::scene::SequenceData { text, reveal: None });
    Some(proxy)
}

/// Applies updated Mermaid sequence source to either an `uml_sequence` element or a Mermaid
/// sequence `diagram` block, refusing removal of a bound mark and resizing to natural size.
fn apply_sequence_text(
    document: &mut crate::scene::Document,
    id: &str,
    text: String,
) -> Result<(), String> {
    let Some(index) = document.elements.iter().position(|e| e.id == id) else {
        return Err("The sequence no longer exists.".to_owned());
    };
    if document.elements[index].kind == "uml_sequence" {
        return crate::uml::sequence::apply_text(document, id, text);
    }
    if !is_editable_sequence(&document.elements[index]) {
        return Err("This element is not an editable Mermaid sequence.".to_owned());
    }
    crate::uml::sequence::parse_text(&text).map_err(|err| err.full())?;
    let Some(kind) = crate::source_element::of(&document.elements[index]) else {
        return Err("The diagram kind is not registered.".to_owned());
    };
    let before_marks = {
        let ctx = crate::source_element::Ctx::new(Some(document), false);
        kind.mark_ids(&document.elements[index], &ctx)
    };
    if let Err(err) = kind.set_source(&mut document.elements[index], text.clone()) {
        return Err(err.full());
    }
    let after_marks = {
        let ctx = crate::source_element::Ctx::new(Some(document), false);
        kind.mark_ids(&document.elements[index], &ctx)
    };
    crate::diagram::check_removed_marks(document, id, &before_marks, &after_marks)?;
    let (hand, direction) = {
        let el = &document.elements[index];
        (
            el.hand.unwrap_or(crate::scene::Hand::Clean),
            el.diagram.as_ref().and_then(|d| d.direction),
        )
    };
    if let Ok((model, _)) = crate::diagram::parse(crate::scene::DiagramLang::Mermaid, &text) {
        let natural = crate::diagram::layout(&model, direction);
        let scale = crate::import::build::scale_of(hand);
        let el = &mut document.elements[index];
        el.w = (natural.size[0] * scale).max(1.0);
        el.h = (natural.size[1] * scale).max(1.0);
    }
    Ok(())
}

/// Reorders the dragged message in an `uml_sequence` or Mermaid sequence `diagram` block towards
/// the row under `point`, returning a new document when the drop position changed order.
pub(crate) fn sequence_reorder_for_point(
    before: &crate::scene::Document,
    id: &str,
    from: usize,
    point: crate::geometry::Point,
) -> Option<crate::scene::Document> {
    let element = before.elements.iter().find(|e| e.id == id)?;
    if element.kind == "uml_sequence" {
        return crate::uml::sequence::reorder_for_point(before, id, from, point);
    }
    let proxy = sequence_proxy(element)?;
    let target = crate::uml::sequence::message_index_at_point(&proxy, point)?;
    if target == from {
        return None;
    }
    let text = sequence_source_of(element)?;
    let next_text = crate::uml::sequence::reorder_text(text, from, target).ok()?;
    if next_text == text {
        return None;
    }
    let mut next = before.clone();
    apply_sequence_text(&mut next, id, next_text).ok()?;
    Some(next)
}

impl AppState {
    /// The single selected UML sequence, if exactly one is selected.
    pub fn selected_uml_sequence(&self) -> Option<&Element> {
        let id = self.selected.first().filter(|_| self.selected.len() == 1)?;
        self.store
            .document
            .elements
            .iter()
            .find(|e| &e.id == id && e.kind == "uml_sequence" && e.uml_sequence.is_some())
    }

    /// The single selected editable Mermaid sequence (`uml_sequence` or Mermaid `diagram` block).
    pub fn selected_editable_sequence(&self) -> Option<&Element> {
        let id = self.selected.first().filter(|_| self.selected.len() == 1)?;
        self.store
            .document
            .elements
            .iter()
            .find(|e| &e.id == id && is_editable_sequence(e))
    }

    fn selected_editable_sequence_id(&self) -> Result<String, String> {
        let e = self
            .selected_editable_sequence()
            .ok_or_else(|| "Select one sequence diagram to edit it.".to_owned())?;
        if e.locked {
            return Err("This sequence is locked; unlock it first.".to_owned());
        }
        Ok(e.id.clone())
    }

    /// Adds a participant declaration to the selected sequence as one undo step.
    pub fn uml_sequence_add_participant(&mut self) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let id = match self.selected_editable_sequence_id() {
            Ok(id) => id,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        let Some(e) = self.store.document.elements.iter().find(|e| e.id == id) else {
            return;
        };
        let Some(text) = sequence_source_of(e).map(str::to_owned) else {
            return;
        };
        let next_id = crate::uml::sequence::next_participant_id(&text);
        let number = next_id.trim_start_matches('P');
        let label = format!("Participant {number}");
        let next_text = crate::uml::sequence::append_participant(&text, &next_id, &label);
        let mut next = self.store.document.clone();
        if let Err(error) = apply_sequence_text(&mut next, &id, next_text) {
            self.error = Some(format!("Sequence could not be saved: {error}"));
            return;
        }
        if self.commit(next) {
            self.error = None;
            self.selected = vec![id];
            self.tool = super::Tool::Select;
            self.status = format!("Added participant {next_id}");
        }
    }

    /// Starts (or toggles off) the bar's + Message lifeline picker.
    pub fn uml_sequence_begin_message(&mut self) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let id = match self.selected_editable_sequence_id() {
            Ok(id) => id,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        if self
            .uml
            .sequence_add
            .as_ref()
            .is_some_and(|pending| pending.sequence_id == id)
        {
            self.uml.sequence_add = None;
            self.status = "Message cancelled".into();
            return;
        }
        self.uml.sequence_add = Some(PendingSequenceMessage {
            sequence_id: id.clone(),
            from: None,
        });
        self.selected = vec![id];
        self.tool = super::Tool::Select;
        self.error = None;
        self.status = "Click a lifeline to choose the message sender".into();
    }

    /// The hint shown on the sequence bar while the + Message picker is active.
    pub fn sequence_add_hint(&self) -> Option<&'static str> {
        let pending = self.uml.sequence_add.as_ref()?;
        Some(if pending.from.is_none() {
            "Click the sender's lifeline"
        } else {
            "Click the recipient's lifeline"
        })
    }

    /// Handles a lifeline click while the + Message picker is active. The second pick opens the
    /// inline label editor; saving it appends the message line in one undo step.
    pub fn uml_sequence_pick_participant(&mut self, participant: String, at: [f32; 2]) {
        let Some(pending) = self.uml.sequence_add.as_mut() else {
            return;
        };
        let sequence_id = pending.sequence_id.clone();
        let Some(e) = self
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == sequence_id && is_editable_sequence(e))
        else {
            self.uml.sequence_add = None;
            return;
        };
        if e.locked {
            self.error = Some("This sequence is locked; unlock it first.".into());
            self.uml.sequence_add = None;
            return;
        }
        if pending.from.is_none() {
            pending.from = Some(participant);
            self.error = None;
            self.status = "Click a lifeline to choose the message recipient".into();
            return;
        }
        let from = pending.from.take().unwrap_or_default();
        let to = participant;
        self.edit_id = None;
        self.edit_connector_label = None;
        self.draft_text = None;
        self.error = None;
        let mut text = TextEdit::new("");
        text.focused = true;
        self.uml.inline_message = Some(InlineSequenceLabel {
            sequence_id,
            target: SequenceLabelTarget::NewMessage { from, to },
            text,
            at,
        });
        self.modal = Modal::Text;
    }

    /// Toggles `autonumber` in the selected sequence's source as one undo step.
    pub fn uml_sequence_toggle_autonumber(&mut self) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let id = match self.selected_editable_sequence_id() {
            Ok(id) => id,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        let Some(e) = self.store.document.elements.iter().find(|e| e.id == id) else {
            return;
        };
        let Some(text) = sequence_source_of(e).map(str::to_owned) else {
            return;
        };
        let was_on = crate::uml::sequence::autonumber_enabled(&text);
        let next_text = crate::uml::sequence::toggle_autonumber(&text);
        if next_text == text {
            return;
        }
        let mut next = self.store.document.clone();
        if let Err(error) = apply_sequence_text(&mut next, &id, next_text) {
            self.error = Some(format!("Sequence could not be saved: {error}"));
            return;
        }
        if self.commit(next) {
            self.error = None;
            self.selected = vec![id];
            self.status = if was_on {
                "Autonumber off".into()
            } else {
                "Autonumber on".into()
            };
        }
    }

    /// Opens an inline editor on one message's label; saving rewrites only that line's label.
    pub fn begin_uml_message_edit(&mut self, id: &str, index: usize) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let Some(e) = self
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == id && is_editable_sequence(e))
        else {
            return;
        };
        if e.locked || e.hidden {
            return;
        }
        let Some(text) = sequence_source_of(e) else {
            return;
        };
        let Ok((_, warnings)) = crate::uml::sequence::parse_text(text) else {
            return;
        };
        let _ = warnings;
        let Some(label) = crate::uml::sequence::message_source_label(text, index) else {
            return;
        };
        let at = sequence_proxy(e)
            .and_then(|proxy| crate::uml::sequence::message_label_rect(&proxy, index))
            .map(|rect| [rect[0], rect[1]])
            .unwrap_or([e.x + 12.0, e.y + 12.0]);
        self.selected = vec![id.to_owned()];
        self.context_menu = None;
        self.popover = None;
        self.error = None;
        self.edit_id = None;
        self.edit_connector_label = None;
        self.draft_text = None;
        let mut edit = TextEdit::new(label);
        edit.focused = true;
        self.uml.inline_message = Some(InlineSequenceLabel {
            sequence_id: id.to_owned(),
            target: SequenceLabelTarget::Existing(index),
            text: edit,
            at,
        });
        self.modal = Modal::Text;
    }

    /// Saves or cancels the open sequence message label edit, one undo step on save.
    pub(crate) fn finish_sequence_label(&mut self, cancel: bool) {
        let Some(inline) = self.uml.inline_message.take() else {
            return;
        };
        let was_new = matches!(inline.target, SequenceLabelTarget::NewMessage { .. });
        if !cancel {
            let mut next = self.store.document.clone();
            let Some(e) = next
                .elements
                .iter()
                .find(|e| e.id == inline.sequence_id && is_editable_sequence(e))
            else {
                self.error = Some("The sequence no longer exists.".into());
                self.uml.inline_message = Some(inline);
                return;
            };
            let Some(text) = sequence_source_of(e).map(str::to_owned) else {
                self.error = Some("The sequence has no editable Mermaid source.".into());
                self.uml.inline_message = Some(inline);
                return;
            };
            let label = inline.text.text.replace(['\r', '\n'], " ");
            let edited = match &inline.target {
                SequenceLabelTarget::Existing(index) => {
                    crate::uml::sequence::set_message_label(&text, *index, &label)
                }
                SequenceLabelTarget::NewMessage { from, to } => Ok(
                    crate::uml::sequence::append_message(&text, from, to, &label),
                ),
            };
            let edited = match edited {
                Ok(edited) => edited,
                Err(error) => {
                    self.error = Some(error.full());
                    self.uml.inline_message = Some(inline);
                    return;
                }
            };
            if let Err(error) = apply_sequence_text(&mut next, &inline.sequence_id, edited) {
                self.error = Some(error);
                self.uml.inline_message = Some(inline);
                return;
            }
            if !self.commit(next) {
                self.uml.inline_message = Some(inline);
                return;
            }
            self.selected = vec![inline.sequence_id.clone()];
            self.error = None;
            self.status = if was_new {
                "Message added".into()
            } else {
                "Message updated".into()
            };
        }
        if was_new {
            self.uml.sequence_add = None;
        }
        self.uml.inline_message = None;
        self.edit_id = None;
        self.edit_connector_label = None;
        self.draft_text = None;
        self.edit.focused = false;
        self.modal = Modal::None;
        self.uml_sequence_source_closed();
    }

    /// Whether the sequence bar's + Message picker is waiting for a lifeline.
    pub fn sequence_add_active(&self) -> bool {
        self.uml.sequence_add.is_some()
    }

    /// Cancels the + Message picker without changing the drawing.
    pub fn cancel_sequence_add(&mut self) -> bool {
        let active = self.uml.sequence_add.take().is_some();
        if active {
            self.status.clear();
        }
        active
    }

    /// Called when the source editor's text changes: schedules a debounced preview.
    pub fn uml_sequence_source_edited(&mut self) {
        if self.modal != Modal::Text {
            return;
        }
        let Some(id) = self.edit_id.as_deref() else {
            return;
        };
        if !self
            .store
            .document
            .elements
            .iter()
            .any(|e| e.id == id && e.kind == "uml_sequence")
        {
            return;
        }
        self.uml.sequence_preview_due = Some(Instant::now() + SEQUENCE_PREVIEW_DEBOUNCE);
        crate::ai::wake(&self.waker);
    }

    /// Builds the provisional document for edited sequence source, with a fresh render id so
    /// cached tiles and bindings follow it.
    fn sequence_preview_document(
        &self,
        id: &str,
        text: String,
    ) -> Result<crate::scene::Document, String> {
        let mut doc = self.store.document.clone();
        let index = doc
            .elements
            .iter()
            .position(|e| e.id == id && e.kind == "uml_sequence")
            .ok_or_else(|| "The sequence no longer exists.".to_owned())?;
        crate::uml::sequence::parse_text(&text).map_err(|err| err.full())?;
        let mut preview_id = format!("{id}__preview");
        let mut n = 2;
        while doc.elements.iter().any(|e| e.id == preview_id) {
            preview_id = format!("{id}__preview{n}");
            n += 1;
        }
        {
            let el = &mut doc.elements[index];
            if let Some(data) = el.uml_sequence.as_mut() {
                data.text = text;
            }
            crate::uml::sequence::sync_size(el);
            el.id = preview_id.clone();
        }
        for e in &mut doc.elements {
            if e.id == preview_id {
                continue;
            }
            if let Some(bindings) = e.bindings.as_mut() {
                if bindings.start_id.as_deref() == Some(id) {
                    bindings.start_id = Some(preview_id.clone());
                }
                if bindings.end_id.as_deref() == Some(id) {
                    bindings.end_id = Some(preview_id.clone());
                }
            }
            if e.parent.as_deref() == Some(id) {
                e.parent = Some(preview_id.clone());
            }
        }
        Ok(doc)
    }

    /// Runs the debounced sequence source preview when its delay has elapsed.
    pub fn tick_uml_preview(&mut self, now: Instant, tx: &mut rune::Tx) -> bool {
        let Some(due) = self.uml.sequence_preview_due else {
            return false;
        };
        if self.modal != Modal::Text {
            self.uml.sequence_preview_due = None;
            return false;
        }
        let Some(id) = self.edit_id.clone() else {
            self.uml.sequence_preview_due = None;
            return false;
        };
        if now < due {
            tx.wake_after(due - now);
            return false;
        }
        self.uml.sequence_preview_due = None;
        let text = self.edit.text.clone();
        if self.uml.sequence_preview_rendered.as_deref() == Some(text.as_str()) {
            return false;
        }
        if !self
            .store
            .document
            .elements
            .iter()
            .any(|e| e.id == id && e.kind == "uml_sequence")
        {
            return false;
        }
        self.uml.sequence_preview_rendered = Some(text.clone());
        match self.sequence_preview_document(&id, text) {
            Ok(doc) => {
                self.uml.sequence_preview_error = None;
                self.error = None;
                self.preview = Some(doc);
                self.uml.sequence_preview_active = true;
                true
            }
            Err(err) => {
                // Keep the last good drawing while the modal shows why it does not parse.
                self.uml.sequence_preview_error = Some(err);
                true
            }
        }
    }

    /// Clears the sequence source-preview state when the text modal closes.
    pub fn uml_sequence_source_closed(&mut self) {
        if self.uml.sequence_preview_active {
            self.preview = None;
        }
        self.uml.sequence_preview_active = false;
        self.uml.sequence_preview_due = None;
        self.uml.sequence_preview_rendered = None;
        self.uml.sequence_preview_error = None;
        self.uml.inline_message = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{rt_for, state};
    use crate::scene::{Document, Member, UmlClassData};
    use rune::{Key, KeyEvent, Mods, TextEdit};

    fn class_state() -> (AppState, String) {
        let mut s = state();
        let mut e = Element::new("uml_class", 400.0, 300.0);
        e.id = "c1".into();
        e.w = 260.0;
        e.uml_class = Some(UmlClassData {
            name: "Order".into(),
            kind: ClassKind::Class,
            stereotypes: vec!["entity".into()],
            attributes: vec![Member {
                id: "m_11111111".into(),
                text: "- id: OrderId".into(),
                is_static: false,
                is_abstract: false,
            }],
            operations: vec![Member {
                id: "m_22222222".into(),
                text: "+ place(): void".into(),
                is_static: false,
                is_abstract: false,
            }],
            literals: Vec::new(),
            hide_empty: true,
        });
        let member = "m_11111111".to_owned();
        s.store.document.elements.push(e);
        s.selected = vec!["c1".into()];
        (s, member)
    }

    #[test]
    fn slash_y_c_inserts_a_uml_class_from_the_insert_submenu() {
        let mut rt = rt_for(state());
        rt.pointer_move(500.0, 350.0);
        rt.frame(0.0);
        rt.key(KeyEvent {
            key: Key::Text("/".into()),
            mods: Mods::default(),
        });
        rt.frame(0.02);
        assert_eq!(rt.state.popover, Some(crate::app::Popover::DiagramMenu));
        rt.key(KeyEvent {
            key: Key::Text("y".into()),
            mods: Mods::default(),
        });
        rt.frame(0.02);
        assert!(rt.state.uml.submenu_open);
        assert_eq!(rt.state.popover, Some(crate::app::Popover::DiagramMenu));
        rt.key(KeyEvent {
            key: Key::Text("c".into()),
            mods: Mods::default(),
        });
        rt.frame(0.03);
        assert_eq!(rt.state.popover, None);
        assert!(!rt.state.uml.submenu_open);
        let e = rt
            .state
            .store
            .document
            .elements
            .iter()
            .find(|e| e.kind == "uml_class")
            .expect("a class was inserted");
        assert!(e.uml_class.is_some());
        assert_eq!(rt.state.selected, vec![e.id.clone()]);
    }

    #[test]
    fn full_source_editor_preserves_member_ids_and_adds_members_in_one_undo() {
        let (mut s, member) = class_state();
        assert!(s.can_edit_source());
        assert!(s.edit_selected_source());
        assert_eq!(s.modal, Modal::Text);
        let source = s.edit.text.clone();
        assert!(source.contains("«entity» Order"), "{source}");
        assert!(source.contains("#1 - id: OrderId"), "{source}");
        let edited = format!("{source}\n+ total(): Money");
        s.edit = TextEdit::new(edited);
        s.finish_text(false);
        assert_eq!(s.modal, Modal::None);
        let e = &s.store.document.elements[0];
        let data = e.uml_class.as_ref().unwrap();
        assert_eq!(data.attributes[0].id, member, "the marker keeps the id");
        assert_eq!(data.operations.len(), 2);
        assert!(data.operations[1].text.contains("total"));
        assert!(data.operations[1].id.starts_with("m_"));
        s.undo(false);
        let restored = s.store.document.elements[0].uml_class.as_ref().unwrap();
        assert_eq!(restored.operations.len(), 1);
        assert_eq!(restored.operations[0].id, "m_22222222");
    }

    #[test]
    fn source_editor_refuses_removing_a_bound_member_and_keeps_the_editor_open() {
        let (mut s, _) = class_state();
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "arrow-1".into();
        arrow.bindings = Some(crate::scene::Bindings {
            start_id: Some("c1".into()),
            start_anchor: Some(crate::scene::Anchor::Mark("m_11111111".into())),
            end_id: Some("c1".into()),
            end_anchor: None,
            ..Default::default()
        });
        // A second class so the document validates with both ends.
        let mut other = Element::new("uml_class", 800.0, 300.0);
        other.id = "c2".into();
        other.uml_class = Some(UmlClassData {
            name: "Other".into(),
            ..Default::default()
        });
        crate::uml::class::sync_height(&mut other);
        arrow.bindings.as_mut().unwrap().end_id = Some("c2".into());
        s.store.document.elements.push(other);
        s.store.document.elements.push(arrow);
        let before = s.store.document.clone();
        assert!(s.edit_selected_source());
        let without = s
            .edit
            .text
            .lines()
            .filter(|l| !l.starts_with("#1"))
            .collect::<Vec<_>>()
            .join("\n");
        s.edit = TextEdit::new(without);
        s.finish_text(false);
        assert_eq!(
            s.modal,
            Modal::Text,
            "the editor stays open with the reason"
        );
        assert!(
            s.error.as_deref().is_some_and(|e| e.contains("arrow-1")),
            "{:?}",
            s.error
        );
        assert_eq!(s.store.document, before);
        s.finish_text(true);
        assert_eq!(s.modal, Modal::None);
        assert_eq!(s.store.document, before);
    }

    #[test]
    fn inline_member_edit_saves_one_member_and_cancels_cleanly() {
        let (mut s, member) = class_state();
        let before = s.store.document.clone();
        s.begin_uml_member_edit("c1", &member);
        assert_eq!(s.modal, Modal::Text);
        assert!(s.uml.inline_member.is_some());
        s.uml.inline_member.as_mut().unwrap().text = TextEdit::new("+ renamed: Value");
        s.finish_text(false);
        assert_eq!(s.modal, Modal::None);
        assert!(s.uml.inline_member.is_none());
        let e = &s.store.document.elements[0];
        assert_eq!(
            e.uml_class.as_ref().unwrap().attributes[0].text,
            "+ renamed: Value"
        );
        assert_eq!(e.uml_class.as_ref().unwrap().attributes[0].id, member);
        s.undo(false);
        assert_eq!(s.store.document, before);

        s.begin_uml_member_edit("c1", &member);
        s.uml.inline_member.as_mut().unwrap().text = TextEdit::new("- never saved");
        s.finish_text(true);
        assert_eq!(s.store.document, before);
        assert_eq!(s.modal, Modal::None);
    }

    #[test]
    fn add_member_and_kind_are_single_undo_steps() {
        let (mut s, _) = class_state();
        s.uml_add_member(false);
        assert_eq!(
            s.store.document.elements[0]
                .uml_class
                .as_ref()
                .unwrap()
                .attributes
                .len(),
            2
        );
        s.uml_add_member(true);
        assert_eq!(
            s.store.document.elements[0]
                .uml_class
                .as_ref()
                .unwrap()
                .operations
                .len(),
            2
        );
        let before_h = s.store.document.elements[0].h;
        s.uml_set_kind(ClassKind::Enum);
        let data = s.store.document.elements[0].uml_class.as_ref().unwrap();
        assert_eq!(data.kind, ClassKind::Enum);
        assert!(s.store.document.elements[0].h >= before_h);
        s.undo(false);
        assert_eq!(
            s.store.document.elements[0]
                .uml_class
                .as_ref()
                .unwrap()
                .kind,
            ClassKind::Class
        );
    }

    #[test]
    fn a_blank_editor_round_trip_still_loads_as_a_document() {
        let (mut s, _) = class_state();
        let doc: &Document = &s.store.document;
        assert!(doc.validate().is_ok());
        assert!(s.edit_selected_source());
        s.finish_text(true);
        assert_eq!(s.modal, Modal::None);
    }
    fn sequence_state(text: Option<&str>) -> (AppState, String) {
        let mut s = state();
        let mut e = Element::new("uml_sequence", 400.0, 300.0);
        e.id = "q1".into();
        e.uml_sequence = Some(crate::scene::SequenceData {
            text: text.unwrap_or(crate::uml::sequence::EXAMPLE).into(),
            reveal: None,
        });
        crate::uml::sequence::sync_size(&mut e);
        e.x = 360.0;
        e.y = 120.0;
        s.store.document.elements.push(e);
        s.selected = vec!["q1".into()];
        (s, "q1".into())
    }

    fn sequence_text(s: &AppState) -> String {
        s.store.document.elements[0]
            .uml_sequence
            .as_ref()
            .unwrap()
            .text
            .clone()
    }

    #[test]
    fn slash_y_s_inserts_a_uml_sequence_from_the_insert_submenu() {
        let mut rt = rt_for(state());
        rt.pointer_move(500.0, 350.0);
        rt.frame(0.0);
        rt.key(KeyEvent {
            key: Key::Text("/".into()),
            mods: Mods::default(),
        });
        rt.frame(0.02);
        assert_eq!(rt.state.popover, Some(crate::app::Popover::DiagramMenu));
        rt.key(KeyEvent {
            key: Key::Text("y".into()),
            mods: Mods::default(),
        });
        rt.frame(0.02);
        assert!(rt.state.uml.submenu_open);
        rt.key(KeyEvent {
            key: Key::Text("s".into()),
            mods: Mods::default(),
        });
        rt.frame(0.03);
        assert_eq!(rt.state.popover, None);
        assert!(!rt.state.uml.submenu_open);
        let e = rt
            .state
            .store
            .document
            .elements
            .iter()
            .find(|e| e.kind == "diagram")
            .expect("a sequence diagram block was inserted");
        assert!(
            e.diagram
                .as_ref()
                .is_some_and(|d| d.text.trim_start().starts_with("sequenceDiagram"))
        );
        assert_eq!(rt.state.selected, vec![e.id.clone()]);
    }

    #[test]
    fn sequence_bar_adds_a_participant_toggles_autonumber_and_appends_messages() {
        let (mut s, _) = sequence_state(None);
        let (sequence, _) = crate::uml::sequence::parse_text(&sequence_text(&s)).unwrap();
        let people_before = sequence.people.len();
        s.uml_sequence_add_participant();
        let (sequence, _) = crate::uml::sequence::parse_text(&sequence_text(&s)).unwrap();
        assert_eq!(sequence.people.len(), people_before + 1);
        assert!(sequence_text(&s).contains("participant P1 as Participant 1"));
        s.undo(false);
        assert_eq!(sequence_text(&s), crate::uml::sequence::EXAMPLE);
        s.selected = vec!["q1".into()];

        assert!(!crate::uml::sequence::autonumber_enabled(&sequence_text(
            &s
        )));
        s.uml_sequence_toggle_autonumber();
        assert!(crate::uml::sequence::autonumber_enabled(&sequence_text(&s)));
        s.undo(false);
        assert_eq!(sequence_text(&s), crate::uml::sequence::EXAMPLE);
        s.selected = vec!["q1".into()];

        let before = s.store.document.clone();
        s.uml_sequence_begin_message();
        assert!(s.sequence_add_active());
        s.uml_sequence_pick_participant("A".into(), [10.0, 10.0]);
        assert_eq!(
            s.modal,
            Modal::None,
            "the first pick waits for the recipient"
        );
        s.uml_sequence_pick_participant("B".into(), [20.0, 20.0]);
        assert_eq!(s.modal, Modal::Text);
        assert!(matches!(
            s.uml.inline_message.as_ref().map(|inline| &inline.target),
            Some(SequenceLabelTarget::NewMessage { from, to }) if from == "A" && to == "B"
        ));
        s.uml.inline_message.as_mut().unwrap().text = TextEdit::new("Ping");
        s.finish_text(false);
        assert_eq!(s.modal, Modal::None);
        assert!(s.sequence_add_hint().is_none());
        assert!(sequence_text(&s).contains("A->>B: Ping"));
        let (sequence, _) = crate::uml::sequence::parse_text(&sequence_text(&s)).unwrap();
        assert_eq!(
            sequence
                .events
                .iter()
                .filter(|event| matches!(
                    event,
                    crate::import::mermaid::sequence::Event::Message(_)
                ))
                .count(),
            3
        );
        s.undo(false);
        assert_eq!(s.store.document, before);
        s.selected = vec!["q1".into()];

        s.uml_sequence_begin_message();
        s.uml_sequence_pick_participant("A".into(), [10.0, 10.0]);
        s.uml_sequence_pick_participant("B".into(), [20.0, 20.0]);
        s.uml.inline_message.as_mut().unwrap().text = TextEdit::new("Never");
        s.finish_text(true);
        assert_eq!(s.modal, Modal::None);
        assert_eq!(s.store.document, before);
        assert!(!s.sequence_add_active());
    }

    #[test]
    fn source_editor_live_preview_saves_keeps_bad_text_open_and_refuses_bound_marks() {
        let text = "sequenceDiagram\nparticipant A as Alice\nparticipant B as Bob\nA->>B: one\nB-->>A: two\n";
        let (mut s, _) = sequence_state(Some(text));
        assert!(s.can_edit_source());
        assert!(s.edit_selected_source());
        assert_eq!(s.modal, Modal::Text);
        assert_eq!(s.edit.text, text);
        let edited = "sequenceDiagram\nparticipant A as Alice\nparticipant B as Bob\nA->>B: one\nB-->>A: two\nA->>B: three\n";
        s.edit = TextEdit::new(edited);
        s.uml_sequence_source_edited();
        assert!(s.preview.is_none(), "preview waits for the debounce");
        let mut tx = rune::Tx::default();
        s.tick_uml_preview(
            std::time::Instant::now() + SEQUENCE_PREVIEW_DEBOUNCE + Duration::from_millis(10),
            &mut tx,
        );
        let preview = s.preview.as_ref().expect("preview after the delay");
        let block = preview
            .elements
            .iter()
            .find(|e| e.kind == "uml_sequence")
            .expect("preview sequence");
        assert_ne!(
            block.id, "q1",
            "the preview sequence uses a fresh render id"
        );
        assert!(block.uml_sequence.as_ref().unwrap().text.contains("three"));

        s.edit = TextEdit::new("not a sequence");
        s.uml_sequence_source_edited();
        s.tick_uml_preview(
            std::time::Instant::now() + SEQUENCE_PREVIEW_DEBOUNCE + Duration::from_millis(10),
            &mut tx,
        );
        assert!(s.uml.sequence_preview_error.is_some());
        assert!(
            s.preview
                .as_ref()
                .unwrap()
                .elements
                .iter()
                .any(|e| e.kind == "uml_sequence"
                    && e.uml_sequence.as_ref().unwrap().text.contains("three")),
            "the last good preview is kept"
        );
        s.edit = TextEdit::new(edited);
        s.finish_text(false);
        assert_eq!(s.modal, Modal::None);
        assert!(s.preview.is_none());
        assert!(sequence_text(&s).contains("three"));
        assert!(s.store.document.elements[0].h > 40.0);

        // Removing a participant an arrow binds to is refused and keeps the editor open.
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "arrow-1".into();
        arrow.bindings = Some(crate::scene::Bindings {
            start_id: Some("q1".into()),
            start_anchor: Some(crate::scene::Anchor::Mark("p:A".into())),
            end_id: None,
            end_anchor: None,
            ..Default::default()
        });
        let q = s.store.document.elements.pop().unwrap();
        s.store.document.elements.push(arrow);
        s.store.document.elements.push(q);
        s.selected = vec!["q1".into()];
        let before = s.store.document.clone();
        assert!(s.edit_selected_source());
        let without = "sequenceDiagram\nparticipant B as Bob\nB->>B: self\n";
        s.edit = TextEdit::new(without);
        s.finish_text(false);
        assert_eq!(
            s.modal,
            Modal::Text,
            "the editor stays open with the reason"
        );
        assert!(
            s.error.as_deref().is_some_and(|e| e.contains("arrow-1")),
            "{:?}",
            s.error
        );
        assert_eq!(s.store.document, before);
        s.finish_text(true);
        assert_eq!(s.modal, Modal::None);
        assert_eq!(s.store.document, before);
    }

    #[test]
    fn double_click_message_label_edits_only_that_line_and_cancels_cleanly() {
        let text = "sequenceDiagram\nparticipant A as Alice\nparticipant B as Bob\nA->>B: one\nalt ok\nB-->>A: two\nend\n";
        let (mut s, _) = sequence_state(Some(text));
        assert!(s.edit_selected_source());
        s.finish_text(true);
        let before = s.store.document.clone();
        s.begin_uml_message_edit("q1", 2);
        assert_eq!(s.modal, Modal::Text);
        assert!(matches!(
            s.uml.inline_message.as_ref().map(|inline| &inline.target),
            Some(SequenceLabelTarget::Existing(2))
        ));
        assert_eq!(s.uml.inline_message.as_ref().unwrap().text.text, "two");
        s.uml.inline_message.as_mut().unwrap().text = TextEdit::new("renamed");
        s.finish_text(false);
        assert_eq!(s.modal, Modal::None);
        let after = sequence_text(&s);
        assert!(after.contains("B-->>A: renamed\n"), "{after}");
        assert!(after.contains("A->>B: one\n"));
        assert!(after.contains("alt ok\n") && after.contains("end\n"));
        s.undo(false);
        assert_eq!(s.store.document, before);

        s.begin_uml_message_edit("q1", 1);
        s.uml.inline_message.as_mut().unwrap().text = TextEdit::new("never saved");
        s.finish_text(true);
        assert_eq!(s.modal, Modal::None);
        assert_eq!(s.store.document, before);
    }

    #[test]
    fn runtime_double_click_on_message_label_edits_it_and_drag_reorders_the_line() {
        let text = "sequenceDiagram\nparticipant A as Alice\nparticipant B as Bob\nA->>B: one\nalt ok\nB-->>A: two\nelse bad\nA->>B: three\nend\n";
        let (s, _) = sequence_state(Some(text));
        let mut rt = rt_for(s);
        rt.frame(0.02);
        let label_rect = {
            let e = &rt.state.store.document.elements[0];
            crate::uml::sequence::message_label_rect(e, 2).expect("message 2 label")
        };
        let [lx, ly] = rt.state.world_to_screen(
            label_rect[0] + label_rect[2] / 2.0,
            label_rect[1] + label_rect[3] / 2.0,
        );
        rt.pointer_down(lx, ly);
        rt.pointer_up(lx, ly);
        rt.frame(0.02);
        rt.pointer_down(lx, ly);
        rt.pointer_up(lx, ly);
        rt.frame(0.05);
        assert_eq!(rt.state.modal, Modal::Text);
        assert!(rt.state.uml.inline_message.is_some());
        rt.state.finish_text(true);
        rt.frame(0.02);
        assert_eq!(rt.state.modal, Modal::None);

        // A fresh runtime keeps Rune's consecutive-click count clear for the drag.
        let mut rt = rt_for(sequence_state(Some(text)).0);
        rt.frame(0.02);

        // Drag message 1 down onto message 3.
        let (arrow1, arrow3) = {
            let e = &rt.state.store.document.elements[0];
            let ctx = crate::source_element::Ctx::new(Some(&rt.state.store.document), false);
            let children = crate::source_element::of(e)
                .unwrap()
                .expand(e, &ctx, None)
                .unwrap();
            let find = |id: &str| {
                let child = children.iter().find(|c| c.id == id).unwrap();
                [child.x + child.w / 2.0, child.y + child.h / 2.0]
            };
            (find("q1/m/1"), find("q1/m/3"))
        };
        let [x1, y1] = rt.state.world_to_screen(arrow1[0], arrow1[1]);
        let [_, y3] = rt.state.world_to_screen(arrow3[0], arrow3[1]);
        rt.pointer_down(x1, y1);
        rt.pointer_move(x1, (y1 + y3) / 2.0);
        rt.pointer_move(x1, y3);
        rt.pointer_up(x1, y3);
        rt.frame(0.03);
        let (sequence, _) = crate::uml::sequence::parse_text(&sequence_text(&rt.state)).unwrap();
        let order: Vec<String> = sequence
            .events
            .iter()
            .filter_map(|event| match event {
                crate::import::mermaid::sequence::Event::Message(m) => Some(m.text.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(order, ["two", "three", "one"]);
        assert!(sequence_text(&rt.state).contains("alt ok"));
        assert!(sequence_text(&rt.state).contains("else bad"));
        rt.state.undo(false);
        assert_eq!(sequence_text(&rt.state), text);
    }

    #[test]
    fn message_picker_consumes_lifeline_clicks_until_both_ends_are_picked() {
        let text = "sequenceDiagram\nparticipant A as Alice\nparticipant B as Bob\nA->>B: one\n";
        let (s, _) = sequence_state(Some(text));
        let mut rt = rt_for(s);
        rt.frame(0.02);
        rt.state.uml_sequence_begin_message();
        let (a, b) = {
            let e = &rt.state.store.document.elements[0];
            let rect = crate::uml::sequence::message_label_rect(e, 1).unwrap();
            let _ = rect;
            let ctx = crate::source_element::Ctx::new(Some(&rt.state.store.document), false);
            let children = crate::source_element::of(e)
                .unwrap()
                .expand(e, &ctx, None)
                .unwrap();
            let centre = |id: &str| {
                let child = children.iter().find(|c| c.id == id).unwrap();
                [child.x + child.w / 2.0, child.y + child.h / 2.0]
            };
            (centre("q1/life/A"), centre("q1/life/B"))
        };
        let [ax, ay] = rt.state.world_to_screen(a[0], a[1]);
        let [bx, by] = rt.state.world_to_screen(b[0], b[1]);
        rt.pointer_down(ax, ay);
        rt.pointer_up(ax, ay);
        rt.frame(0.02);
        assert_eq!(rt.state.modal, Modal::None);
        assert!(rt.state.sequence_add_hint().is_some());
        rt.pointer_down(bx, by);
        rt.pointer_up(bx, by);
        rt.frame(0.02);
        assert_eq!(rt.state.modal, Modal::Text);
        assert!(rt.state.uml.inline_message.is_some());
        rt.state.uml.inline_message.as_mut().unwrap().text = TextEdit::new("Hi there");
        rt.state.finish_text(false);
        rt.frame(0.02);
        assert!(sequence_text(&rt.state).contains("A->>B: Hi there"));
        rt.state.undo(false);
        assert_eq!(sequence_text(&rt.state), text);
    }
}
