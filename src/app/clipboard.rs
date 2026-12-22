//! Copy, cut, paste, duplicate and the clipboard's own JSON format.
use super::command::Tool;
use super::paste_route::PasteAsTarget;
use super::{AppState, Modal, Popover};
use crate::scene::{Element, Style};
use rune::{ClipboardContent, Tx};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const MAX_CLIPBOARD_ELEMENTS: usize = 2_000;
const MAX_CLIPBOARD_BYTES: usize = 8 * 1024 * 1024;
const MAGIC: &str = "crtalo-clipboard";

/// Which of Ctrl+V, Ctrl+Shift+V or Ctrl+Alt+V requested the clipboard read in flight, since
/// the OS answers them all through the same hook.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PasteIntent {
    #[default]
    Normal,
    InPlace,
    Style,
    /// Edit → Paste as…: read the clipboard as this target, or report that it has no such form.
    As(PasteAsTarget),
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
        let with_kids =
            super::selection::with_descendants(&self.store.document, &self.selected);
        self.store
            .document
            .elements
            .iter()
            .filter(|e| with_kids.contains(&e.id))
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
        let elements = match self.detach_copies(self.selected_elements_owned()) {
            Ok(elements) => elements,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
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
        let elements = match self.detach_copies(self.selected_elements_owned()) {
            Ok(elements) => elements,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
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

    /// Edit → Paste as…: the clipboard read as `target`. The clipboard is read through the same
    /// hook as every paste.
    pub(crate) fn request_paste_as(&mut self, tx: &mut Tx, target: PasteAsTarget) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        self.paste_intent = PasteIntent::As(target);
        tx.request_paste();
    }

    /// Open Edit → Paste as…: read the clipboard once and list the readings it really offers.
    /// Only the forms present are enabled; choosing a row calls `request_paste_as`. The menu
    /// keeps the small enabled/reason rows, never the clipboard bytes themselves.
    pub(crate) fn request_paste_as_menu(&mut self, tx: &mut Tx) {
        if self.gesture.is_some() || self.modal != Modal::None || self.presenting() {
            return;
        }
        self.context_menu = None;
        self.popover = Some(Popover::PasteAs);
        self.paste_as_menu = None;
        tx.read_clipboard(|s: &mut AppState, content, _tx| {
            if s.popover == Some(Popover::PasteAs) && s.modal == Modal::None && s.gesture.is_none()
            {
                s.paste_as_menu = Some(super::paste_route::paste_as_options(content));
            }
        });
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
        let mut out = crate::objects::remap(
            elements,
            shift,
            |_| format!("el_{}", Uuid::new_v4().simple()),
            |_| format!("grp_{}", Uuid::new_v4().simple()),
            Some(crate::scene::Author::User),
        );
        Self::relink_copied_charts(elements, &mut out);
        out
    }

    /// A chart copied with its table keeps the link, to the table's copy. `remap` keeps the order of the
    /// elements, so `copies[i]` is the copy of `originals[i]`.
    fn relink_copied_charts(originals: &[Element], copies: &mut [Element]) {
        let fresh: std::collections::HashMap<String, String> = originals
            .iter()
            .zip(copies.iter())
            .map(|(old, new)| (old.id.clone(), new.id.clone()))
            .collect();
        for copy in copies.iter_mut() {
            let Some(table) = crate::chart_source::linked_table(copy) else {
                continue;
            };
            if let (Some(new_id), Some(data)) = (fresh.get(&table), copy.chart.as_mut()) {
                data.text = crate::chart_source::relink(&data.text, new_id);
            }
        }
    }

    /// Remaps and inserts in one commit, for paste and the duplicate command.
    pub(super) fn insert_elements(
        &mut self,
        elements: Vec<Element>,
        shift: [f32; 2],
    ) -> Vec<String> {
        let elements = Self::remap_elements(&elements, shift);
        if elements.is_empty() {
            return Vec::new();
        }
        let new_ids: Vec<String> = elements.iter().map(|e| e.id.clone()).collect();
        let mut next = self.store.document.clone();
        next.elements.extend(elements);
        super::annotate::continue_pins(&mut next, &new_ids);
        if next.validate().is_err() {
            return Vec::new();
        }
        self.commit(next);
        new_ids
    }

    pub(super) fn centroid_shift(elements: &[Element], at: [f32; 2]) -> [f32; 2] {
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
    pub fn handle_paste_content(&mut self, content: &ClipboardContent, tx: &mut Tx) {
        self.paste_seq = self.paste_seq.wrapping_add(1);
        let intent = std::mem::replace(&mut self.paste_intent, PasteIntent::Normal);
        if self.gesture.is_some() {
            return;
        }
        if self.modal == Modal::Files
            && let Some(dialog) = &mut self.files
            && dialog.view == super::files::FilesView::External
        {
            let text = content.text().trim();
            if !text.is_empty() {
                dialog.external_link = rune::TextEdit::new(text);
                dialog.error = None;
            }
            return;
        }
        if self.modal != Modal::None {
            return;
        }
        if let Ok(payload) = serde_json::from_str::<Payload>(content.text())
            && payload.magic == MAGIC
        {
            match intent {
                PasteIntent::As(_) => {}
                PasteIntent::Style => {
                    self.apply_style_to_selection(
                        payload
                            .style
                            .or_else(|| payload.elements.first().map(|e| e.style.clone())),
                    );
                    return;
                }
                PasteIntent::Normal if !payload.elements.is_empty() => {
                    self.paste_elements(payload.elements, self.cursor_world());
                    return;
                }
                PasteIntent::InPlace if !payload.elements.is_empty() => {
                    let ids = self.insert_elements(payload.elements, [0.0, 0.0]);
                    if !ids.is_empty() {
                        self.selected = ids;
                        self.tool = Tool::Select;
                    }
                    return;
                }
                _ => return,
            }
        }
        // A document file opens the Import window when a backend is installed. This runs after the
        // native payload and style checks above, so our own clipboard stays native and a style-only
        // paste never imports, and before the foreign classifier can reach a stale window copy.
        if matches!(intent, PasteIntent::Normal | PasteIntent::InPlace)
            && self.route_pasted_document(content.files())
        {
            return;
        }
        // The foreign routes classify every form first; the window's own copy is one of them and
        // only applies to a genuinely empty clipboard (see `paste_route::classify`).
        match intent {
            PasteIntent::Style => {}
            PasteIntent::As(target) => self.paste_as(content, target, self.cursor_world(), tx),
            PasteIntent::Normal | PasteIntent::InPlace => {
                self.paste_foreign(content, self.cursor_world(), tx);
            }
        }
    }

    /// Insert copied elements centred on `at`, select them and switch to the select tool.
    pub(crate) fn paste_elements(&mut self, elements: Vec<Element>, at: [f32; 2]) {
        let shift = Self::centroid_shift(&elements, at);
        let ids = self.insert_elements(elements, shift);
        if !ids.is_empty() {
            self.selected = ids;
            self.tool = Tool::Select;
        }
    }
}
