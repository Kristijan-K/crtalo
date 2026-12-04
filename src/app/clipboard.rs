//! Copy, cut, paste, duplicate and the clipboard's own JSON format.
use super::command::Tool;
use super::{AppState, Modal};
use crate::scene::{Author, Element, Style};
use rune::{ClipboardContent, Tx};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use uuid::Uuid;

const MAX_CLIPBOARD_ELEMENTS: usize = 2_000;
const MAX_CLIPBOARD_BYTES: usize = 8 * 1024 * 1024;
const MAX_PASTED_TEXT: usize = 20_000;
const MAGIC: &str = "opendraw-clipboard";

/// Which of Ctrl+V, Ctrl+Shift+V or Ctrl+Alt+V requested the clipboard read in flight, since
/// the OS answers them all through the same hook.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PasteIntent {
    #[default]
    Normal,
    InPlace,
    Style,
}

#[derive(Serialize, Deserialize)]
struct Payload {
    magic: String,
    version: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    elements: Vec<Element>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    style: Option<Style>,
}

impl AppState {
    fn selected_elements_owned(&self) -> Vec<Element> {
        self.store
            .document
            .elements
            .iter()
            .filter(|e| self.selected.contains(&e.id))
            .cloned()
            .collect()
    }

    fn write_payload(&mut self, payload: &Payload, tx: &mut Tx) -> bool {
        let Ok(text) = serde_json::to_string(payload) else {
            return false;
        };
        if text.len() > MAX_CLIPBOARD_BYTES {
            self.error = Some("Too much is selected to copy".into());
            return false;
        }
        tx.copy_rich(ClipboardContent::new(text));
        true
    }

    pub fn copy(&mut self, tx: &mut Tx) {
        let elements = self.selected_elements_owned();
        if elements.is_empty() || elements.len() > MAX_CLIPBOARD_ELEMENTS {
            return;
        }
        self.copied = elements.clone();
        self.write_payload(
            &Payload {
                magic: MAGIC.into(),
                version: 1,
                elements,
                style: None,
            },
            tx,
        );
    }

    pub fn cut(&mut self, tx: &mut Tx) {
        self.copy(tx);
        self.delete_selected();
    }

    pub fn copy_style(&mut self, tx: &mut Tx) {
        let Some(style) = self
            .store
            .document
            .elements
            .iter()
            .find(|e| self.selected.contains(&e.id))
            .map(|e| e.style.clone())
        else {
            return;
        };
        self.write_payload(
            &Payload {
                magic: MAGIC.into(),
                version: 1,
                elements: Vec::new(),
                style: Some(style),
            },
            tx,
        );
    }

    fn apply_style_to_selection(&mut self, style: Option<Style>) {
        let Some(style) = style else { return };
        let mut next = self.store.document.clone();
        for e in next
            .elements
            .iter_mut()
            .filter(|e| self.selected.contains(&e.id) && !e.locked)
        {
            e.style = style.clone();
        }
        self.commit(next);
    }

    pub fn duplicate_selected(&mut self) {
        let elements = self.selected_elements_owned();
        if elements.is_empty() {
            return;
        }
        let offset = 20.0 / self.store.document.viewport.zoom.max(0.0001);
        let ids = self.insert_elements(elements, [offset, offset]);
        if !ids.is_empty() {
            self.selected = ids;
        }
    }

    pub(super) fn request_paste(&mut self, tx: &mut Tx, in_place: bool) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        self.paste_intent = if in_place {
            PasteIntent::InPlace
        } else {
            PasteIntent::Normal
        };
        tx.request_paste();
    }

    /// Ctrl+Alt+V: paste the last copied style onto the current selection.
    pub(super) fn request_paste_style(&mut self, tx: &mut Tx) {
        if self.gesture.is_some() || self.modal != Modal::None || self.selected.is_empty() {
            return;
        }
        self.paste_intent = PasteIntent::Style;
        tx.request_paste();
    }

    /// Fresh ids, groups, parents and connectors, shifted by shift; drops any reference to
    /// something outside what is being inserted. Pure: the caller decides whether and when to
    /// commit, so an Alt-drag duplicate can insert at the press and only commit at the release.
    pub(super) fn remap_elements(elements: &[Element], shift: [f32; 2]) -> Vec<Element> {
        if elements.is_empty() || elements.len() > MAX_CLIPBOARD_ELEMENTS {
            return Vec::new();
        }
        let mut elements = elements.to_vec();
        let mut ids = HashMap::new();
        for e in &mut elements {
            let fresh = format!("el_{}", Uuid::new_v4().simple());
            let old = std::mem::replace(&mut e.id, fresh.clone());
            ids.insert(old, fresh);
        }
        let mut groups: HashMap<String, String> = HashMap::new();
        for e in &mut elements {
            e.x += shift[0];
            e.y += shift[1];
            e.group = e.group.take().map(|g| {
                groups
                    .entry(g)
                    .or_insert_with(|| format!("grp_{}", Uuid::new_v4().simple()))
                    .clone()
            });
            e.parent = e.parent.take().and_then(|p| ids.get(&p).cloned());
            if let Some(bindings) = &mut e.bindings {
                bindings.start_id = bindings
                    .start_id
                    .take()
                    .and_then(|id| ids.get(&id).cloned());
                bindings.end_id = bindings.end_id.take().and_then(|id| ids.get(&id).cloned());
            }
            e.author = Some(Author::User);
        }
        elements
    }

    /// Remaps and inserts in one commit, for paste and the duplicate command.
    pub(super) fn insert_elements(&mut self, elements: Vec<Element>, shift: [f32; 2]) -> Vec<String> {
        let elements = Self::remap_elements(&elements, shift);
        if elements.is_empty() {
            return Vec::new();
        }
        let new_ids: Vec<String> = elements.iter().map(|e| e.id.clone()).collect();
        let mut next = self.store.document.clone();
        next.elements.extend(elements);
        if next.validate().is_err() {
            return Vec::new();
        }
        self.commit(next);
        new_ids
    }

    fn centroid_shift(elements: &[Element], at: [f32; 2]) -> [f32; 2] {
        let (mut left, mut top, mut right, mut bottom) = (
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        );
        for e in elements {
            left = left.min(e.x);
            top = top.min(e.y);
            right = right.max(e.x + e.w);
            bottom = bottom.max(e.y + e.h);
        }
        if !left.is_finite() {
            return [0.0, 0.0];
        }
        [at[0] - (left + right) / 2.0, at[1] - (top + bottom) / 2.0]
    }

    /// The root paste hook: every form, so our own JSON, a screenshot or plain text can each be
    /// recognised. \`Tx::request_paste\` for Ctrl+Shift+V and Ctrl+Alt+V set \`paste_intent\` first;
    /// a plain Ctrl+V reaches here directly from Rune without going through \`on_key\` at all.
    pub fn handle_paste_content(&mut self, content: &ClipboardContent, _tx: &mut Tx) {
        let intent = std::mem::replace(&mut self.paste_intent, PasteIntent::Normal);
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        if let Ok(payload) = serde_json::from_str::<Payload>(content.text())
            && payload.magic == MAGIC
        {
            match intent {
                PasteIntent::Style => {
                    self.apply_style_to_selection(
                        payload
                            .style
                            .or_else(|| payload.elements.first().map(|e| e.style.clone())),
                    );
                }
                PasteIntent::Normal if !payload.elements.is_empty() => {
                    self.paste_elements(payload.elements, self.cursor_world());
                }
                PasteIntent::InPlace if !payload.elements.is_empty() => {
                    let ids = self.insert_elements(payload.elements, [0.0, 0.0]);
                    if !ids.is_empty() {
                        self.selected = ids;
                        self.tool = Tool::Select;
                    }
                }
                _ => {}
            }
            return;
        }
        if intent == PasteIntent::Style {
            return;
        }
        // Nothing readable on the system clipboard: fall back to what this window last copied.
        if content.text().trim().is_empty() && !self.copied.is_empty() {
            let copied = self.copied.clone();
            self.paste_elements(copied, self.cursor_world());
            return;
        }
        self.paste_foreign(content, self.cursor_world());
    }

    /// Insert copied elements centred on `at`, select them and switch to the select tool.
    pub(super) fn paste_elements(&mut self, elements: Vec<Element>, at: [f32; 2]) {
        let shift = Self::centroid_shift(&elements, at);
        let ids = self.insert_elements(elements, shift);
        if !ids.is_empty() {
            self.selected = ids;
            self.tool = Tool::Select;
        }
    }

    /// What pasting anything that is not our own clipboard format does for now: plain text
    /// becomes a text element. Recognising code, tables, Mermaid, images and the rest is
    /// \`src/import\`'s job.
    pub fn paste_foreign(&mut self, content: &ClipboardContent, at: [f32; 2]) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let text = content.text().trim();
        if text.is_empty() {
            return;
        }
        let text: String = text.chars().take(MAX_PASTED_TEXT).collect();
        let mut e = Element::new("text", at[0], at[1]);
        e.label = Some(text);
        e.author = Some(Author::Import);
        let id = e.id.clone();
        let mut next = self.store.document.clone();
        next.elements.push(e);
        self.commit(next);
        self.selected = vec![id];
        self.tool = Tool::Select;
    }
}
