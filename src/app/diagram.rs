//! In-app diagram block editing: its bar actions, inner-node selection and drag, live source
//! preview while the text modal is open, and converting a block to loose shapes.
use super::{AppState, Modal};
use crate::geometry::Point;
use crate::import::graph::Direction;
use crate::import::{self, Format};
use crate::scene::{DiagramLang, Document, Element, Hand};
use crate::source_element::Ctx;
use rune::{ClipboardContent, Tx};
use std::time::{Duration, Instant};

/// How long after the last keystroke the source modal previews the edited diagram.
pub const PREVIEW_DEBOUNCE: Duration = Duration::from_millis(250);

/// Window state for diagram block editing. Never saved or undone.
#[derive(Default)]
pub struct DiagramUi {
    /// The node inside the selected block chosen for dragging or nudging, by block and node id.
    pub inner: Option<(String, String)>,
    /// Whether the bar's warnings list is expanded.
    pub warnings_open: bool,
    /// Pending debounced source preview while the text modal edits a block.
    pub preview_due: Option<Instant>,
    /// The source text last tried for preview.
    pub preview_rendered: Option<String>,
    /// Parse error from the last preview attempt, shown in the modal.
    pub preview_error: Option<String>,
    /// Whether the current provisional preview document is ours to clear.
    pub preview_active: bool,
}

impl AppState {
    /// The single selected diagram block, if exactly one diagram is selected.
    pub fn selected_diagram(&self) -> Option<&Element> {
        let id = self.selected.first().filter(|_| self.selected.len() == 1)?;
        self.store
            .document
            .elements
            .iter()
            .find(|e| &e.id == id && e.kind == "diagram")
    }

    fn selected_diagram_source(
        &self,
    ) -> Result<(String, DiagramLang, String, Option<Hand>), String> {
        let e = self
            .selected_diagram()
            .ok_or_else(|| "Select one diagram block to edit it.".to_owned())?;
        if e.locked {
            return Err("This diagram block is locked; unlock it first.".to_owned());
        }
        let data = e
            .diagram
            .as_ref()
            .ok_or_else(|| "This element has no diagram source.".to_owned())?;
        Ok((e.id.clone(), data.lang, data.text.clone(), e.hand))
    }

    /// The language name shown on the diagram bar.
    pub fn diagram_language_name(lang: DiagramLang) -> &'static str {
        match lang {
            DiagramLang::Mermaid => "Mermaid",
            DiagramLang::D2 => "D2",
        }
    }

    /// Parse warnings of a diagram block, or empty when it does not parse.
    pub fn diagram_warnings(&self, e: &Element) -> Vec<String> {
        let Some(data) = e.diagram.as_ref() else {
            return Vec::new();
        };
        match crate::diagram::parse(data.lang, &data.text) {
            Ok((_, warnings)) => warnings,
            Err(_) => Vec::new(),
        }
    }

    /// The parse error of a diagram block, when it does not parse.
    pub fn diagram_error(&self, e: &Element) -> Option<String> {
        let data = e.diagram.as_ref()?;
        crate::diagram::parse(data.lang, &data.text)
            .err()
            .map(|err| err.full())
    }

    /// Whether the diagram block currently parses as a sequence diagram.
    pub fn diagram_is_sequence(&self, e: &Element) -> bool {
        let Some(data) = e.diagram.as_ref() else {
            return false;
        };
        matches!(
            crate::diagram::parse(data.lang, &data.text),
            Ok((crate::diagram::Model::Sequence(_), _))
        )
    }

    /// The layout direction in force: the block override, else the source's own for graphs.
    pub fn diagram_effective_direction(&self, e: &Element) -> Option<Direction> {
        let data = e.diagram.as_ref()?;
        if let Some(direction) = data.direction {
            return Some(direction);
        }
        match crate::diagram::parse(data.lang, &data.text) {
            Ok((crate::diagram::Model::Graph(graph), _)) => Some(graph.direction),
            _ => None,
        }
    }

    /// Sets the block's layout direction as one undo step.
    pub fn diagram_set_direction(&mut self, direction: Direction) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let Ok((id, ..)) = self.selected_diagram_source() else {
            return;
        };
        let mut next = self.store.document.clone();
        let changed = next
            .elements
            .iter_mut()
            .find(|e| e.id == id)
            .and_then(|e| e.diagram.as_mut())
            .map(|data| {
                let changed = data.direction != Some(direction);
                data.direction = Some(direction);
                changed
            })
            .unwrap_or(false);
        if changed {
            self.commit(next);
        }
    }

    /// Clears every dragged node position so the block lays out from its source again.
    pub fn diagram_relayout(&mut self) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let Ok((id, ..)) = self.selected_diagram_source() else {
            return;
        };
        let mut next = self.store.document.clone();
        let changed = next
            .elements
            .iter_mut()
            .find(|e| e.id == id)
            .and_then(|e| e.diagram.as_mut())
            .is_some_and(|data| {
                let had = !data.placed.is_empty();
                data.placed.clear();
                had
            });
        if changed && self.commit(next) {
            self.status = "Re-laid out diagram".into();
        }
    }

    /// Resizes the block to its diagram's natural size at the current hand so it draws at scale 1.
    pub fn diagram_fit_box(&mut self) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let Ok((id, lang, text, hand)) = self.selected_diagram_source() else {
            return;
        };
        let Ok((model, _)) = crate::diagram::parse(lang, &text) else {
            return;
        };
        let direction = self
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == id)
            .and_then(|e| e.diagram.as_ref())
            .and_then(|d| d.direction);
        let natural = crate::diagram::layout(&model, direction);
        let scale = crate::import::build::scale_of(hand.unwrap_or(Hand::Clean));
        let w = (natural.size[0] * scale).max(1.0);
        let h = (natural.size[1] * scale).max(1.0);
        let mut next = self.store.document.clone();
        let Some(e) = next.elements.iter_mut().find(|e| e.id == id) else {
            return;
        };
        if (e.w - w).abs() < 0.001 && (e.h - h).abs() < 0.001 {
            return;
        }
        e.w = w;
        e.h = h;
        if self.commit(next) {
            self.status = "Fitted box to diagram".into();
        }
    }

    /// Replaces the selected block with the loose shapes a paste of the same source would make,
    /// as one undo step and in the block's place in the z-order.
    pub fn diagram_convert_to_shapes(&mut self) -> bool {
        if self.gesture.is_some() || self.modal != Modal::None {
            return false;
        }
        let Ok((id, lang, text, hand)) = self.selected_diagram_source() else {
            return false;
        };
        let Some(block) = self
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == id)
            .cloned()
        else {
            return false;
        };
        let at = [block.x + block.w / 2.0, block.y + block.h / 2.0];
        let mut options = self.import_options(at);
        options.hand = hand.unwrap_or(Hand::Clean);
        let format = match lang {
            DiagramLang::Mermaid => Format::Mermaid,
            DiagramLang::D2 => Format::DiagramShapes(DiagramLang::D2),
        };
        let imported = match import::import(format, &text, &options) {
            Ok(imported) => imported,
            Err(error) => {
                self.error = Some(error);
                return false;
            }
        };
        let ids: Vec<String> = imported.elements.iter().map(|e| e.id.clone()).collect();
        let mut next = self.store.document.clone();
        let Some(index) = next.elements.iter().position(|e| e.id == id) else {
            return false;
        };
        next.elements.splice(index..=index, imported.elements);
        if let Err(error) = next.validate() {
            self.error = Some(format!("Converted diagram is invalid: {error}"));
            return false;
        }
        if !self.commit(next) {
            return false;
        }
        self.selected = ids;
        self.diagram.inner = None;
        if imported.warnings.is_empty() {
            self.status = "Converted diagram to shapes".into();
        } else {
            self.status = imported.warnings.join(" ");
        }
        true
    }

    /// Rewrites the selected block's source in the other diagram language with the DS5
    /// printers, keeping node ids and dragged positions. One undo step; a chart that cannot be
    /// written in the target language, a parse error or a locked block is refused unchanged.
    pub fn diagram_convert_language(&mut self) -> bool {
        if self.gesture.is_some() || self.modal != Modal::None {
            return false;
        }
        let (id, lang, text, _hand) = match self.selected_diagram_source() {
            Ok(found) => found,
            Err(error) => {
                self.error = Some(error);
                return false;
            }
        };
        let target = match lang {
            DiagramLang::Mermaid => DiagramLang::D2,
            DiagramLang::D2 => DiagramLang::Mermaid,
        };
        let (model, _) = match crate::diagram::parse(lang, &text) {
            Ok(found) => found,
            Err(err) => {
                self.error = Some(err.full());
                return false;
            }
        };
        let fragment_warning = lang == DiagramLang::Mermaid
            && target == DiagramLang::D2
            && matches!(
                &model,
                crate::diagram::Model::Sequence(seq)
                    if seq.events.iter().any(|event| {
                        matches!(
                            event,
                            crate::import::mermaid::sequence::Event::Open { kind, .. }
                                if matches!(
                                    kind.to_ascii_lowercase().as_str(),
                                    "alt" | "opt" | "loop" | "par" | "critical" | "break"
                                )
                        )
                    })
            );
        let printed = match crate::diagram::print::print(&model, target) {
            Ok(printed) => printed,
            Err(error) => {
                self.error = Some(error);
                return false;
            }
        };
        let mut next = self.store.document.clone();
        let Some(index) = next
            .elements
            .iter()
            .position(|e| e.id == id && e.kind == "diagram")
        else {
            self.error = Some("The diagram block no longer exists.".into());
            return false;
        };
        let Some(kind) = crate::source_element::of(&next.elements[index]) else {
            return false;
        };
        let before_marks = {
            let ctx = Ctx::new(Some(&next), false);
            kind.mark_ids(&next.elements[index], &ctx)
        };
        let Some(data) = next.elements[index].diagram.as_mut() else {
            return false;
        };
        data.lang = target;
        if let Err(err) = kind.set_source(&mut next.elements[index], printed) {
            self.error = Some(err.full());
            return false;
        }
        let after_marks = {
            let ctx = Ctx::new(Some(&next), false);
            kind.mark_ids(&next.elements[index], &ctx)
        };
        if let Err(error) =
            crate::diagram::check_removed_marks(&next, &id, &before_marks, &after_marks)
        {
            self.error = Some(error);
            return false;
        }
        if let Err(error) = next.validate() {
            self.error = Some(format!("Converted diagram is invalid: {error}"));
            return false;
        }
        if !self.commit(next) {
            return false;
        }
        self.error = None;
        self.status = if fragment_warning {
            "Converted diagram to D2 (fragment frames like alt/opt/loop/par/critical/break are not preserved in D2)".into()
        } else {
            format!(
                "Converted diagram to {}",
                Self::diagram_language_name(target)
            )
        };
        true
    }

    /// Copies the selected diagram block's source text to the system clipboard.
    pub fn diagram_copy_source(&mut self, tx: &mut Tx) {
        let Ok((_, _, text, _)) = self.selected_diagram_source() else {
            return;
        };
        tx.copy_rich(ClipboardContent::new(text));
        self.status = "Copied diagram source".into();
    }

    /// Expands or collapses the bar's warnings list.
    pub fn diagram_toggle_warnings(&mut self) {
        self.diagram.warnings_open = !self.diagram.warnings_open;
    }

    /// The visible inner node selection: (block id, node id), only while its block is selected
    /// and the node still exists in the source.
    pub fn diagram_inner_node(&self) -> Option<(String, String)> {
        let (block, node) = self.diagram.inner.as_ref()?;
        if self.selected.len() != 1 || &self.selected[0] != block {
            return None;
        }
        let e = self
            .store
            .document
            .elements
            .iter()
            .find(|e| &e.id == block && e.kind == "diagram")?;
        let ctx = Ctx::new(Some(&self.store.document), false);
        let kind = crate::source_element::of(e)?;
        kind.mark_ids(e, &ctx)
            .iter()
            .any(|id| id == node)
            .then(|| (block.clone(), node.clone()))
    }

    /// The world box of the selected inner node, when there is one.
    pub fn diagram_inner_rect(&self) -> Option<[f32; 4]> {
        let (block, node) = self.diagram_inner_node()?;
        let e = self
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == block)?;
        let children = diagram_children(&self.store.document, e)?;
        let target = format!("{block}/n/{node}");
        children
            .iter()
            .find(|c| c.id == target)
            .map(|c| [c.x, c.y, c.w, c.h])
    }

    /// Clears the inner node selection, returning to the block. Returns whether one was shown.
    pub fn clear_diagram_inner(&mut self) -> bool {
        let shown = self.diagram_inner_node().is_some();
        self.diagram.inner = None;
        shown
    }

    /// Nudges the selected inner node by a world delta as one undo step.
    pub fn nudge_diagram_node(&mut self, dx: f32, dy: f32) -> bool {
        let Some((block, node)) = self.diagram_inner_node() else {
            return false;
        };
        let Some(e) = self.store.document.elements.iter().find(|e| e.id == block) else {
            return false;
        };
        if e.locked {
            return false;
        }
        let ctx = Ctx::new(Some(&self.store.document), false);
        let Some(centre) = crate::source_element::of(e).and_then(|k| k.mark_point(e, &ctx, &node))
        else {
            return false;
        };
        let mut next = self.store.document.clone();
        if !set_node_center(&mut next, &block, &node, [centre[0] + dx, centre[1] + dy]) {
            return false;
        }
        self.commit(next);
        true
    }

    /// Called when the source editor's text changes: schedules a debounced preview.
    pub fn diagram_source_edited(&mut self) {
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
            .any(|e| e.id == id && e.kind == "diagram")
        {
            return;
        }
        self.diagram.preview_due = Some(Instant::now() + PREVIEW_DEBOUNCE);
        crate::ai::wake(&self.waker);
    }

    /// The provisional document for an edited diagram source. The block gets a fresh preview id
    /// (and every binding or parent naming it is remapped), so switching from the live tiled
    /// canvas to the full preview renderer never reuses the old element's cached drawing.
    fn preview_document(&self, id: &str, text: String) -> Result<Document, String> {
        let mut doc = self.store.document.clone();
        let index = doc
            .elements
            .iter()
            .position(|e| e.id == id && e.kind == "diagram")
            .ok_or_else(|| "The diagram block no longer exists.".to_owned())?;
        let mut preview_id = format!("{id}__preview");
        let mut n = 2;
        while doc.elements.iter().any(|e| e.id == preview_id) {
            preview_id = format!("{id}__preview{n}");
            n += 1;
        }
        {
            let el = &mut doc.elements[index];
            let kind = crate::source_element::of(el)
                .ok_or_else(|| "The diagram kind is not registered.".to_owned())?;
            kind.set_source(el, text).map_err(|err| err.full())?;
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

    /// Runs the debounced source preview when its delay has elapsed. Returns whether the drawn
    /// document or its error changed.
    pub fn tick_diagram_preview(&mut self, now: Instant, tx: &mut Tx) -> bool {
        let Some(due) = self.diagram.preview_due else {
            return false;
        };
        if self.modal != Modal::Text {
            self.diagram.preview_due = None;
            return false;
        }
        let Some(id) = self.edit_id.clone() else {
            self.diagram.preview_due = None;
            return false;
        };
        if now < due {
            tx.wake_after(due - now);
            return false;
        }
        self.diagram.preview_due = None;
        let text = self.edit.text.clone();
        if self.diagram.preview_rendered.as_deref() == Some(text.as_str()) {
            return false;
        }
        let Some(lang) = self
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == id && e.kind == "diagram")
            .and_then(|e| e.diagram.as_ref())
            .map(|d| d.lang)
        else {
            return false;
        };
        self.diagram.preview_rendered = Some(text.clone());
        match crate::diagram::parse(lang, &text) {
            Ok(_) => {
                match self.preview_document(&id, text) {
                    Ok(doc) => {
                        self.diagram.preview_error = None;
                        self.error = None;
                        self.preview = Some(doc);
                        self.diagram.preview_active = true;
                    }
                    Err(err) => self.diagram.preview_error = Some(err),
                }
                true
            }
            Err(err) => {
                // Keep the last good drawing while the modal shows the error line.
                self.diagram.preview_error = Some(err.full());
                true
            }
        }
    }

    /// Clears the ever-present source-preview state when the text modal closes.
    pub fn diagram_source_closed(&mut self) {
        if self.diagram.preview_active {
            self.preview = None;
        }
        self.diagram.preview_active = false;
        self.diagram.preview_due = None;
        self.diagram.preview_rendered = None;
        self.diagram.preview_error = None;
    }
}

/// The expanded children of a diagram block, if it parses.
pub(crate) fn diagram_children(document: &Document, block: &Element) -> Option<Vec<Element>> {
    let kind = crate::source_element::of(block)?;
    let ctx = Ctx::new(Some(document), false);
    kind.expand(block, &ctx, None).ok()
}

/// The node inside a diagram block under a world point, if any.
pub(crate) fn node_at(document: &Document, block_id: &str, point: Point) -> Option<String> {
    let block = document
        .elements
        .iter()
        .find(|e| e.id == block_id && e.kind == "diagram")?;
    let kind = crate::source_element::of(block)?;
    let ctx = Ctx::new(Some(document), false);
    let node_ids = kind.mark_ids(block, &ctx);
    if node_ids.is_empty() {
        return None;
    }
    let children = diagram_children(document, block)?;
    let mut best: Option<(String, f32)> = None;
    for node in node_ids {
        let child_id = format!("{block_id}/n/{node}");
        let Some(child) = children.iter().find(|c| c.id == child_id) else {
            continue;
        };
        let (left, top) = (
            child.x.min(child.x + child.w),
            child.y.min(child.y + child.h),
        );
        let (right, bottom) = (
            child.x.max(child.x + child.w),
            child.y.max(child.y + child.h),
        );
        if point[0] < left || point[0] > right || point[1] < top || point[1] > bottom {
            continue;
        }
        let area = (right - left).max(0.001) * (bottom - top).max(0.001);
        if best.as_ref().is_none_or(|(_, a)| area < *a) {
            best = Some((node, area));
        }
    }
    best.map(|(node, _)| node)
}

/// The world centre of a node mark inside a diagram block.
pub(crate) fn node_center(document: &Document, block_id: &str, node_id: &str) -> Option<Point> {
    let block = document
        .elements
        .iter()
        .find(|e| e.id == block_id && e.kind == "diagram")?;
    let kind = crate::source_element::of(block)?;
    let ctx = Ctx::new(Some(document), false);
    kind.mark_point(block, &ctx, node_id)
}

/// Writes a dragged node's centre as a fraction of its block's box.
pub(crate) fn set_node_center(
    document: &mut Document,
    block_id: &str,
    node_id: &str,
    centre: Point,
) -> bool {
    let Some(index) = document
        .elements
        .iter()
        .position(|e| e.id == block_id && e.kind == "diagram")
    else {
        return false;
    };
    let e = &document.elements[index];
    let w = e.w.max(0.001);
    let h = e.h.max(0.001);
    let fraction = [
        ((centre[0] - e.x) / w).clamp(-1.0, 2.0),
        ((centre[1] - e.y) / h).clamp(-1.0, 2.0),
    ];
    let Some(data) = document.elements[index].diagram.as_mut() else {
        return false;
    };
    data.placed.insert(node_id.to_owned(), fraction);
    true
}

/// The layer list name of an unlabelled diagram block, such as "Diagram · Mermaid flowchart".
pub fn layer_name(e: &Element) -> String {
    let Some(data) = e.diagram.as_ref() else {
        return "Diagram".into();
    };
    match data.lang {
        DiagramLang::Mermaid => {
            let kind = crate::import::mermaid::looks_like(&data.text)
                .map(|kind| kind.name())
                .unwrap_or("diagram");
            format!("Diagram · Mermaid {kind}")
        }
        DiagramLang::D2 => {
            let sequence = matches!(
                crate::diagram::parse(DiagramLang::D2, &data.text),
                Ok((crate::diagram::Model::Sequence(_), _))
            );
            if sequence {
                "Diagram · D2 sequence diagram".into()
            } else {
                "Diagram · D2 diagram".into()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{rt_for, state};
    use crate::import::graph::Direction as GraphDirection;
    use crate::scene::{Anchor, Bindings, ChartData, Element, Hand};
    use rune::{Key, KeyEvent, Mods, Runtime, Tx};
    use std::collections::HashMap;

    fn block(id: &str, lang: DiagramLang, text: &str) -> Element {
        let mut e = Element::new("diagram", 0.0, 0.0);
        e.id = id.into();
        e.x = 300.0;
        e.y = 150.0;
        let data = e.diagram.as_mut().unwrap();
        data.lang = lang;
        data.text = text.into();
        e
    }

    fn selected_block(text: &str) -> AppState {
        let mut s = state();
        let e = block("d1", DiagramLang::Mermaid, text);
        s.store.document.elements.push(e);
        s.selected = vec!["d1".into()];
        s
    }

    fn normalized(elements: &[Element]) -> Vec<String> {
        let ids: HashMap<&str, String> = elements
            .iter()
            .enumerate()
            .map(|(i, e)| (e.id.as_str(), format!("#{i}")))
            .collect();
        let remap = |id: &str| ids.get(id).cloned().unwrap_or_else(|| format!("?{id}"));
        elements
            .iter()
            .map(|e| {
                let mut e = e.clone();
                e.id = remap(&e.id);
                e.group = None;
                e.parent = e.parent.as_deref().map(remap);
                if let Some(b) = e.bindings.as_mut() {
                    b.start_id = b.start_id.as_deref().map(remap);
                    b.end_id = b.end_id.as_deref().map(remap);
                }
                serde_json::to_string(&e).unwrap()
            })
            .collect()
    }

    #[test]
    fn pasting_mermaid_and_d2_defaults_to_edited_source_blocks() {
        let mut rt = rt_for(state());
        rt.pointer_move(720.0, 440.0);
        rt.frame(0.0);
        rt.paste("flowchart LR\n  A[Start] --> B[End]");
        rt.frame(0.02);
        assert_eq!(rt.state.store.document.elements.len(), 1);
        assert_eq!(rt.state.store.document.elements[0].kind, "diagram");
        let choice = rt.state.live_paste_choice().expect("chooser opens");
        assert_eq!(choice.chosen, Format::DiagramBlock(DiagramLang::Mermaid));
        assert_eq!(
            choice
                .alternatives()
                .into_iter()
                .map(|(label, _)| label)
                .collect::<Vec<_>>(),
            ["Diagram block", "Shapes", "Code", "Text"]
        );

        let s = state();
        let mut rt = rt_for(s);
        rt.pointer_move(720.0, 440.0);
        rt.frame(0.0);
        let d2 = "direction: right\ncloud: Cloud {\n  api: {\n    label: API\n    style.fill: \"#ffcc00\"\n  }\n  users: Users {\n    shape: sql_table\n    id: int {constraint: primary_key}\n    name: text {constraint: unique}\n  }\n  api -> users: reads\n}\n";
        rt.paste(d2);
        rt.frame(0.02);
        assert_eq!(rt.state.store.document.elements.len(), 1);
        let e = &rt.state.store.document.elements[0];
        assert_eq!(e.kind, "diagram");
        let data = e.diagram.as_ref().unwrap();
        assert_eq!(data.lang, DiagramLang::D2);
        let ctx = Ctx::new(Some(&rt.state.store.document), false);
        let children = crate::source_element::of(e)
            .unwrap()
            .expand(e, &ctx, None)
            .unwrap();
        assert!(
            children
                .iter()
                .any(|c| c.id.contains("/c/") || c.label.as_deref() == Some("Cloud")),
            "the container draws: {:?}",
            children
                .iter()
                .map(|c| (&c.kind, &c.label, &c.id))
                .collect::<Vec<_>>()
        );
        assert!(
            children.iter().any(|c| {
                c.label
                    .as_deref()
                    .is_some_and(|l| l.contains("Users") || l.contains("id") || l.contains("int"))
                    || c.table.is_some()
            }),
            "the sql_table container and fields draw: {:?}",
            children
                .iter()
                .map(|c| (&c.kind, &c.label))
                .collect::<Vec<_>>()
        );
        let choice = rt.state.live_paste_choice().expect("chooser opens");
        assert_eq!(choice.chosen, Format::DiagramBlock(DiagramLang::D2));
        assert_eq!(
            choice
                .alternatives()
                .into_iter()
                .map(|(label, _)| label)
                .collect::<Vec<_>>(),
            ["Diagram block", "Shapes", "Code", "Text"]
        );
        rt.state
            .choose_paste(Format::DiagramShapes(DiagramLang::D2));
        rt.frame(0.04);
        assert!(
            rt.state
                .store
                .document
                .elements
                .iter()
                .all(|e| e.kind != "diagram")
        );
        assert!(!rt.state.store.document.elements.is_empty());
    }

    #[test]
    fn editing_the_source_adds_a_node_and_keeps_dragged_positions_with_one_undo() {
        let mut s = selected_block("flowchart LR\n  A[One] --> B[Two]\n");
        s.store
            .document
            .elements
            .iter_mut()
            .find(|e| e.id == "d1")
            .unwrap()
            .diagram
            .as_mut()
            .unwrap()
            .placed
            .insert("A".into(), [0.2, 0.7]);
        let old_h = s.store.document.elements[0].h;
        assert!(s.edit_selected_source());
        assert_eq!(s.modal, Modal::Text);
        s.edit = rune::TextEdit::new(
            "flowchart TD\n  A[One] --> B[Two]\n  B --> C[Three]\n  C --> D[Four]\n",
        );
        s.finish_text(false);
        assert_eq!(s.modal, Modal::None);
        assert_eq!(s.store.document.elements.len(), 1);
        let e = &s.store.document.elements[0];
        let data = e.diagram.as_ref().unwrap();
        assert!(data.text.contains("D[Four]"));
        assert_eq!(data.placed.get("A"), Some(&[0.2, 0.7]));
        assert!(
            (e.h - old_h).abs() > 0.1,
            "the box takes the new natural aspect"
        );
        s.undo(false);
        assert!(
            !s.store.document.elements[0]
                .diagram
                .as_ref()
                .unwrap()
                .text
                .contains("Four")
        );
    }

    #[test]
    fn double_click_on_a_diagram_block_opens_the_source_editor() {
        let text = "flowchart LR\n  A[One] --> B[Two]\n";
        let s = selected_block(text);
        let corner = [
            s.store.document.elements[0].x + 240.0,
            s.store.document.elements[0].y + 22.0,
        ];
        let mut rt = rt_for(s);
        rt.frame(0.0);
        rt.pointer_down(corner[0], corner[1]);
        rt.pointer_up(corner[0], corner[1]);
        rt.frame(0.02);
        rt.pointer_down(corner[0], corner[1]);
        rt.pointer_up(corner[0], corner[1]);
        rt.frame(0.05);
        assert_eq!(rt.state.modal, Modal::Text);
        assert_eq!(rt.state.edit_id.as_deref(), Some("d1"));
        assert_eq!(rt.state.edit.text, text);
    }

    #[test]
    fn preview_uses_a_fresh_id_remaps_bindings_and_keeps_nodes_apart() {
        let original = "flowchart LR\n  Auth[Sign in] --> API[API]\n  API --> DB[(Database)]\n  API --> Queue[Jobs]\n  Queue --> Worker[Worker]\n";
        let text = "flowchart LR\n  Auth[Sign in] --> API[API]\n  API --> DB[(Database)]\n  API --> Queue[Jobs]\n  Queue --> Worker[Worker]\n  API --> Cache[(Cache)]\n";
        let mut s = selected_block(original);
        {
            let e = &mut s.store.document.elements[0];
            e.x = 340.0;
            e.y = 90.0;
            e.w = 640.0;
            e.h = 480.0;
        }
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "ext".into();
        arrow.bindings = Some(Bindings {
            start_id: Some("d1".into()),
            start_anchor: Some(Anchor::Mark("API".into())),
            ..Bindings::default()
        });
        s.store.document.elements.push(arrow);
        assert!(s.edit_selected_source());
        s.edit = rune::TextEdit::new(text);
        s.diagram_source_edited();
        s.tick_diagram_preview(
            Instant::now() + PREVIEW_DEBOUNCE + Duration::from_millis(10),
            &mut Tx::default(),
        );
        let doc = s.preview.clone().expect("preview");
        let e = doc
            .elements
            .iter()
            .find(|e| e.kind == "diagram")
            .expect("preview block");
        assert_ne!(e.id, "d1", "the preview block uses a fresh render id");
        let preview_id = e.id.clone();
        let arrow = doc.elements.iter().find(|e| e.id == "ext").unwrap();
        assert_eq!(
            arrow.bindings.as_ref().unwrap().start_id.as_deref(),
            Some(preview_id.as_str()),
            "bindings follow the preview block id"
        );
        assert!(
            crate::geometry::anchor_point(e, Some(Anchor::Mark("API".into())), None).is_some(),
            "the remapped arrow still resolves its node mark"
        );
        let kind = crate::source_element::of(e).unwrap();
        let ctx = Ctx::new(Some(&doc), false);
        let children = kind.expand(e, &ctx, None).unwrap();
        let prefix = format!("{preview_id}/n/");
        let nodes: Vec<[f32; 4]> = children
            .iter()
            .filter(|c| {
                c.id.starts_with(&prefix) && !c.id[prefix.len()..].contains('/') && c.kind != "text"
            })
            .map(|c| [c.x, c.y, c.w, c.h])
            .collect();
        assert_eq!(nodes.len(), 6, "every node expands in the preview");
        for i in 0..nodes.len() {
            for j in i + 1..nodes.len() {
                let (a, b) = (nodes[i], nodes[j]);
                let overlap = a[0] < b[0] + b[2]
                    && b[0] < a[0] + a[2]
                    && a[1] < b[1] + b[3]
                    && b[1] < a[1] + a[3];
                assert!(!overlap, "{a:?} overlaps {b:?}");
            }
        }
        s.finish_text(true);
        assert_eq!(s.store.document.elements[0].id, "d1");
        assert_eq!(
            s.store
                .document
                .elements
                .iter()
                .find(|e| e.id == "ext")
                .and_then(|e| e.bindings.as_ref())
                .and_then(|b| b.start_id.as_deref()),
            Some("d1")
        );
        assert!(s.preview.is_none());
    }

    #[test]
    fn live_source_preview_is_debounced_keeps_the_last_good_and_cancel_clears() {
        let mut s = selected_block("flowchart LR\n  A[One] --> B[Two]\n");
        assert!(s.edit_selected_source());
        let good = "flowchart LR\n  A[One] --> B[Two]\n  B --> C[Three]\n";
        s.edit = rune::TextEdit::new(good);
        s.diagram_source_edited();
        assert!(s.preview.is_none(), "preview waits for the debounce");
        let mut tx = Tx::default();
        s.tick_diagram_preview(
            Instant::now() + PREVIEW_DEBOUNCE + Duration::from_millis(10),
            &mut tx,
        );
        let preview = s.preview.as_ref().expect("preview after the delay");
        assert!(
            preview.elements[0]
                .diagram
                .as_ref()
                .unwrap()
                .text
                .contains("C[Three]")
        );
        assert!(s.diagram.preview_error.is_none());

        s.edit = rune::TextEdit::new("gantt\n  title A");
        s.diagram_source_edited();
        s.tick_diagram_preview(
            Instant::now() + PREVIEW_DEBOUNCE + Duration::from_millis(10),
            &mut tx,
        );
        let kept = s.preview.as_ref().expect("last good preview is kept");
        assert!(
            kept.elements[0]
                .diagram
                .as_ref()
                .unwrap()
                .text
                .contains("B[Two]")
        );
        assert!(
            s.diagram
                .preview_error
                .as_deref()
                .is_some_and(|e| e.contains("line")),
            "{:?}",
            s.diagram.preview_error
        );

        s.finish_text(true);
        assert_eq!(s.modal, Modal::None);
        assert!(s.preview.is_none(), "cancel clears the provisional preview");
        assert!(s.diagram.preview_error.is_none());
    }

    #[test]
    fn convert_to_shapes_matches_the_loose_import_and_is_one_undo() {
        let text = "flowchart LR\n  A[Start] --> B[End]\n  B --> C[Done]\n";
        let mut s = selected_block(text);
        let e = s.store.document.elements[0].clone();
        let at = [e.x + e.w / 2.0, e.y + e.h / 2.0];
        let mut options = s.import_options(at);
        options.hand = e.hand.unwrap_or(Hand::Clean);
        let expected = import::import(Format::Mermaid, text, &options).unwrap();
        assert!(s.diagram_convert_to_shapes());
        assert_eq!(
            normalized(&s.store.document.elements),
            normalized(&expected.elements)
        );
        assert_eq!(
            s.selected,
            s.store
                .document
                .elements
                .iter()
                .map(|e| e.id.clone())
                .collect::<Vec<_>>()
        );
        s.undo(false);
        assert_eq!(s.store.document.elements.len(), 1);
        assert_eq!(s.store.document.elements[0].id, "d1");
        assert_eq!(s.store.document.elements[0].kind, "diagram");
    }

    #[test]
    fn convert_language_round_trips_both_ways_keeps_placed_and_is_one_undo() {
        let original = "flowchart LR\n  Auth[Sign in] --> API[API]\n  API --> DB[(Database)]\n  API --> Queue[Jobs]\n";
        let mut s = selected_block(original);
        s.store.document.elements[0]
            .diagram
            .as_mut()
            .unwrap()
            .placed
            .insert("API".into(), [0.3, 0.6]);
        let before_children = {
            let ctx = Ctx::new(Some(&s.store.document), false);
            crate::source_element::of(&s.store.document.elements[0])
                .unwrap()
                .expand(&s.store.document.elements[0], &ctx, None)
                .unwrap()
        };
        assert!(s.diagram_convert_language());
        let d2 = &s.store.document.elements[0];
        let data = d2.diagram.as_ref().unwrap();
        assert_eq!(data.lang, DiagramLang::D2);
        assert_eq!(data.placed.get("API"), Some(&[0.3, 0.6]));
        assert!(
            data.text.contains("direction:") || data.text.contains("->"),
            "{}",
            data.text
        );
        let d2_children = {
            let ctx = Ctx::new(Some(&s.store.document), false);
            crate::source_element::of(d2)
                .unwrap()
                .expand(d2, &ctx, None)
                .unwrap()
        };
        let ids = |children: &[Element]| -> Vec<String> {
            let mut ids: Vec<String> = children
                .iter()
                .filter(|c| c.id.starts_with("d1/n/") && !c.id["d1/n/".len()..].contains('/'))
                .map(|c| c.id.clone())
                .collect();
            ids.sort();
            ids
        };
        assert_eq!(ids(&d2_children), ids(&before_children));

        assert!(s.diagram_convert_language());
        let mermaid = &s.store.document.elements[0];
        let data = mermaid.diagram.as_ref().unwrap();
        assert_eq!(data.lang, DiagramLang::Mermaid);
        assert_eq!(data.placed.get("API"), Some(&[0.3, 0.6]));
        assert!(data.text.starts_with("flowchart"), "{}", data.text);
        s.undo(false);
        assert_eq!(
            s.store.document.elements[0].diagram.as_ref().unwrap().lang,
            DiagramLang::D2
        );
        s.undo(false);
        assert_eq!(
            s.store.document.elements[0].diagram.as_ref().unwrap().lang,
            DiagramLang::Mermaid
        );
        assert_eq!(
            s.store.document.elements[0].diagram.as_ref().unwrap().text,
            original
        );
        assert_eq!(
            s.store.document.elements[0]
                .diagram
                .as_ref()
                .unwrap()
                .placed
                .get("API"),
            Some(&[0.3, 0.6])
        );
    }

    #[test]
    fn convert_language_refuses_charts_locked_and_bad_source_unchanged() {
        // A Mermaid chart has no D2 source.
        let mut s = selected_block("pie title Pets\n  \"Dogs\" : 386\n  \"Cats\" : 85\n");
        let before = s.store.document.clone();
        let revision = s.store.revision;
        assert!(!s.diagram_convert_language());
        assert!(
            s.error
                .as_deref()
                .is_some_and(|e| e.contains("cannot be written as D2")),
            "{:?}",
            s.error
        );
        assert_eq!(s.store.document, before);
        assert_eq!(s.store.revision, revision);

        // A locked block is refused.
        let mut s = selected_block("flowchart LR\n  A --> B\n");
        s.store.document.elements[0].locked = true;
        let before = s.store.document.clone();
        let revision = s.store.revision;
        assert!(!s.diagram_convert_language());
        assert!(
            s.error.as_deref().is_some_and(|e| e.contains("locked")),
            "{:?}",
            s.error
        );
        assert_eq!(s.store.document, before);
        assert_eq!(s.store.revision, revision);

        // A source that does not parse is refused.
        let mut s = selected_block("gantt\n  title Plan\n");
        let before = s.store.document.clone();
        let revision = s.store.revision;
        assert!(!s.diagram_convert_language());
        assert!(s.error.is_some());
        assert_eq!(s.store.document, before);
        assert_eq!(s.store.revision, revision);
    }

    #[test]
    fn an_external_arrow_bound_to_a_node_follows_its_drag() {
        let mut s = selected_block("flowchart LR\n  A[One] --> B[Two]\n  B --> C[Three]\n");
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "ext".into();
        arrow.bindings = Some(Bindings {
            start_id: Some("d1".into()),
            start_anchor: Some(Anchor::Mark("B".into())),
            ..Bindings::default()
        });
        s.store.document.elements.push(arrow);
        let before = crate::geometry::anchor_point(
            &s.store.document.elements[0],
            Some(Anchor::Mark("B".into())),
            None,
        )
        .unwrap();
        let centre = node_center(&s.store.document, "d1", "B").unwrap();
        assert!(set_node_center(
            &mut s.store.document,
            "d1",
            "B",
            [centre[0] + 80.0, centre[1] + 50.0]
        ));
        let after = crate::geometry::anchor_point(
            &s.store.document.elements[0],
            Some(Anchor::Mark("B".into())),
            None,
        )
        .unwrap();
        assert!(
            (after[0] - before[0]).abs() > 20.0,
            "{before:?} -> {after:?}"
        );
        assert!(
            (after[1] - before[1]).abs() > 10.0,
            "{before:?} -> {after:?}"
        );
    }

    #[test]
    fn inner_node_drag_escape_and_arrow_keys_edit_placed_in_one_step() {
        let text = "flowchart LR\n  A[One] --> B[Two]\n  B --> C[Three]\n";
        let s = selected_block(text);
        let mut rt = rt_for(s);
        rt.frame(0.0);
        let centre = node_center(&rt.state.store.document, "d1", "B").unwrap();
        let [sx, sy] = rt.state.world_to_screen(centre[0], centre[1]);
        rt.pointer_down(sx, sy);
        rt.pointer_up(sx, sy);
        rt.frame(0.02);
        assert_eq!(
            rt.state.diagram_inner_node(),
            Some(("d1".into(), "B".into()))
        );
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("diagram-inner-highlight")),
            "the dashed child highlight draws"
        );
        let target = [sx + 60.0, sy + 40.0];
        rt.pointer_down(sx, sy);
        rt.pointer_move((sx + target[0]) / 2.0, (sy + target[1]) / 2.0);
        rt.pointer_move(target[0], target[1]);
        rt.pointer_up(target[0], target[1]);
        rt.frame(0.04);
        let placed = rt
            .state
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "d1")
            .unwrap()
            .diagram
            .as_ref()
            .unwrap()
            .placed
            .get("B")
            .copied()
            .expect("B has a placed fraction");
        assert!(placed[0] > 0.2 && placed[1] > 0.2, "{placed:?}");
        assert_eq!(
            rt.state.diagram_inner_node(),
            Some(("d1".into(), "B".into()))
        );
        rt.state.undo(false);
        assert!(
            rt.state.store.document.elements[0]
                .diagram
                .as_ref()
                .unwrap()
                .placed
                .is_empty()
        );
        rt.state.selected = vec!["d1".into()];
        rt.state.diagram.inner = Some(("d1".into(), "B".into()));
        rt.key(KeyEvent {
            key: Key::Right,
            mods: Mods::default(),
        });
        rt.frame(0.06);
        let placed = rt.state.store.document.elements[0]
            .diagram
            .as_ref()
            .unwrap()
            .placed
            .get("B")
            .copied()
            .expect("arrow nudge moves the node");
        assert!(placed[0] > 0.0, "{placed:?}");
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        rt.frame(0.08);
        assert!(rt.state.diagram_inner_node().is_none());
        assert_eq!(rt.state.selected, vec!["d1".to_owned()]);
    }

    #[test]
    fn bar_actions_relayout_direction_fit_convert_copy_and_warnings() {
        let d2 = "a: A\nb: B\na -> b: link\na.link: https://example.test/x\n";
        let mut s = state();
        let mut e = block("d1", DiagramLang::D2, d2);
        e.diagram
            .as_mut()
            .unwrap()
            .placed
            .insert("a".into(), [0.3, 0.3]);
        s.store.document.elements.push(e);
        s.selected = vec!["d1".into()];
        let mut rt = rt_for(s);
        rt.frame(0.0);
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("diagram-bar"))
        );
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some("D2")),
            "the language badge shows D2"
        );
        for key in [
            "diagram-direction-down",
            "diagram-direction-right",
            "diagram-relayout",
            "diagram-fit-box",
            "diagram-to-shapes",
            "diagram-copy-source",
            "diagram-warnings",
        ] {
            assert!(
                rt.elements().iter().any(|e| e.key.as_deref() == Some(key)),
                "{key} is on the bar"
            );
        }
        let click = |rt: &mut Runtime<AppState>, key: &str| {
            let rect = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("{key}"))
                .rect;
            rt.pointer_down(rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0);
            rt.pointer_up(rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0);
            rt.frame(0.02);
        };
        click(&mut rt, "diagram-direction-right");
        assert_eq!(
            rt.state.store.document.elements[0]
                .diagram
                .as_ref()
                .unwrap()
                .direction,
            Some(GraphDirection::Right)
        );
        let placed_before = rt.state.store.document.elements[0]
            .diagram
            .as_ref()
            .unwrap()
            .placed
            .clone();
        click(&mut rt, "diagram-relayout");
        assert!(
            rt.state.store.document.elements[0]
                .diagram
                .as_ref()
                .unwrap()
                .placed
                .is_empty()
        );
        assert!(!placed_before.is_empty());

        click(&mut rt, "diagram-warnings");
        assert!(rt.state.diagram.warnings_open);
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("diagram-warnings-list"))
        );
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("diagram-warning-0"))
        );

        let clipboard = rune::clipboard::memory();
        rt.use_clipboard(&clipboard);
        click(&mut rt, "diagram-copy-source");
        let copied = clipboard.text().unwrap_or_default();
        assert!(copied.contains("a -> b: link"), "{copied:?}");

        let (w0, h0) = {
            let e = &rt.state.store.document.elements[0];
            (e.w, e.h)
        };
        click(&mut rt, "diagram-fit-box");
        let e = &rt.state.store.document.elements[0];
        assert!((e.w - w0).abs() > 0.1 || (e.h - h0).abs() > 0.1);
        assert_eq!(rt.state.error, None);
        click(&mut rt, "diagram-to-shapes");
        assert!(
            rt.state
                .store
                .document
                .elements
                .iter()
                .all(|e| e.kind != "diagram")
        );
        assert!(!rt.state.store.document.elements.is_empty());
        rt.state.undo(false);
        assert_eq!(rt.state.store.document.elements.len(), 1);
        assert_eq!(rt.state.store.document.elements[0].kind, "diagram");
    }

    #[test]
    fn bar_convert_language_button_rewrites_the_block_and_flips_its_label() {
        let s = selected_block("flowchart LR\n  A[One] --> B[Two]\n");
        let mut rt = rt_for(s);
        rt.frame(0.0);
        let click = |rt: &mut Runtime<AppState>, key: &str| {
            let rect = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("{key}"))
                .rect;
            rt.pointer_down(rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0);
            rt.pointer_up(rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0);
            rt.frame(0.02);
        };
        let label = |rt: &Runtime<AppState>, key: &str| -> Option<String> {
            rt.elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(key))
                .and_then(|e| e.label.clone())
        };
        assert_eq!(
            label(&rt, "diagram-convert-lang").as_deref(),
            Some("Convert to D2")
        );
        click(&mut rt, "diagram-convert-lang");
        assert_eq!(
            rt.state.store.document.elements[0]
                .diagram
                .as_ref()
                .unwrap()
                .lang,
            DiagramLang::D2
        );
        assert_eq!(
            label(&rt, "diagram-convert-lang").as_deref(),
            Some("Convert to Mermaid")
        );
        rt.state.undo(false);
        assert_eq!(
            rt.state.store.document.elements[0]
                .diagram
                .as_ref()
                .unwrap()
                .lang,
            DiagramLang::Mermaid
        );
    }

    #[test]
    fn slash_menu_g_inserts_a_diagram_block_and_layers_names_it() {
        let mut rt = rt_for(state());
        rt.pointer_move(500.0, 350.0);
        rt.frame(0.0);
        rt.key(KeyEvent {
            key: Key::Text("/".into()),
            mods: Mods::default(),
        });
        rt.frame(0.02);
        assert!(rt.state.popover.is_some());
        let item = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("insert-diagram"))
            .expect("Diagram (Mermaid/D2) is in the Insert menu");
        assert_eq!(item.label.as_deref(), Some("Diagram (Mermaid/D2)"));
        rt.key(KeyEvent {
            key: Key::Text("g".into()),
            mods: Mods::default(),
        });
        rt.frame(0.04);
        assert_eq!(rt.state.store.document.elements.len(), 1);
        let e = &rt.state.store.document.elements[0];
        assert_eq!(e.kind, "diagram");
        assert_eq!(rt.state.selected, vec![e.id.clone()]);
        assert_eq!(layer_name(e), "Diagram · Mermaid flowchart");
        let mut rt = rt_for({
            let mut s = state();
            s.layers_panel = true;
            let e = block("d1", DiagramLang::D2, "a -> b\n");
            s.store.document.elements.push(e);
            s
        });
        rt.frame(0.0);
        assert!(
            rt.elements().iter().any(|e| e
                .text
                .as_deref()
                .is_some_and(|t| t == "Diagram · D2 diagram")),
            "{:?}",
            rt.elements()
                .into_iter()
                .filter_map(|e| e.text)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn typing_in_the_diagram_source_modal_schedules_a_live_preview() {
        let mut s = selected_block("flowchart LR\n  A[One] --> B[Two]\n  B --> C[Three]\n");
        assert!(s.edit_selected_source());
        let mut rt = rt_for(s);
        rt.poll = Some(crate::app::poll);
        rt.frame(0.0);
        rt.key(KeyEvent {
            key: Key::Text("x".into()),
            mods: Mods::default(),
        });
        rt.frame(0.02);
        assert!(
            rt.state.diagram.preview_due.is_some(),
            "the editor callback schedules the debounced preview"
        );
        rt.state.diagram.preview_due = Some(Instant::now());
        rt.state.edit =
            rune::TextEdit::new("flowchart LR\n  A[One] --> B[Two]\n  B --> C[Three]\n");
        rt.frame(0.05);
        assert!(
            rt.state.preview.is_some() || rt.state.diagram.preview_error.is_some(),
            "the poll runs the due preview"
        );
        rt.state.finish_text(true);
        assert!(rt.state.preview.is_none());
    }

    #[test]
    fn chart_and_diagram_errors_show_in_the_inline_source_editor() {
        for (kind, text) in [("diagram", "not a diagram"), ("chart", "chart nope")] {
            let mut e = Element::new(kind, 120.0, 120.0);
            e.id = "s1".into();
            if kind == "diagram" {
                e.diagram.as_mut().unwrap().text = "flowchart LR\n  A --> B\n".into();
            } else {
                e.chart = Some(ChartData {
                    text: crate::chart::EXAMPLE.into(),
                    reveal: None,
                });
            }
            let mut s = state();
            s.store.document.elements.push(e);
            s.selected = vec!["s1".into()];
            s.edit_id = Some("s1".into());
            s.edit = rune::TextEdit::new(text);
            s.edit.focused = true;
            s.modal = Modal::Text;
            let mut rt = rt_for(s);
            rt.frame(0.02);
            rt.key(KeyEvent {
                key: Key::Enter,
                mods: Mods {
                    ctrl: true,
                    ..Mods::default()
                },
            });
            rt.frame(0.04);
            assert_eq!(rt.state.modal, Modal::Text, "{kind} keeps the editor open");
            assert!(
                rt.elements().iter().any(|e| e
                    .text
                    .as_deref()
                    .is_some_and(|t| t.contains("line") || t.contains("not"))),
                "{kind} error text is shown"
            );
        }
    }
    #[test]
    fn mermaid_class_and_sequence_paste_offer_explicit_native_and_loose_readings() {
        let class_text = "classDiagram\n  class Animal {\n    +String name\n  }\n  class Duck\n  Animal <|-- Duck\n";
        let mut rt = rt_for(state());
        rt.pointer_move(720.0, 440.0);
        rt.frame(0.0);
        rt.paste(class_text);
        rt.frame(0.02);
        assert_eq!(rt.state.store.document.elements.len(), 1);
        assert_eq!(rt.state.store.document.elements[0].kind, "diagram");
        let choice = rt.state.live_paste_choice().expect("chooser opens");
        assert_eq!(choice.chosen, Format::DiagramBlock(DiagramLang::Mermaid));
        let rows: Vec<&str> = choice.alternatives().iter().map(|(l, _)| *l).collect();
        assert_eq!(
            rows,
            ["Diagram block", "UML classes", "Shapes", "Code", "Text"]
        );
        rt.state.choose_paste(Format::UmlClasses);
        rt.frame(0.04);
        let elements = &rt.state.store.document.elements;
        assert!(
            elements.iter().any(|e| e.kind == "uml_class"
                && e.uml_class.as_ref().is_some_and(|d| d.name == "Animal")),
            "the explicit native reading makes UML classes"
        );
        assert!(elements.iter().all(|e| e.kind != "diagram"));
        assert!(rt.state.store.undo());
        assert!(rt.state.store.document.elements.is_empty());

        let mut rt = rt_for(state());
        rt.pointer_move(720.0, 440.0);
        rt.frame(0.0);
        rt.paste(class_text);
        rt.frame(0.02);
        rt.state.choose_paste(Format::Mermaid);
        rt.frame(0.04);
        let elements = &rt.state.store.document.elements;
        assert!(
            elements.iter().all(|e| e.kind != "uml_class"),
            "the explicit loose reading keeps plain shapes"
        );
        assert!(elements.iter().any(|e| e.kind == "table"));

        let sequence_text = "sequenceDiagram\n  participant U as User\n  participant A as API\n  U->>A: GET /x\n  A-->>U: 200\n";
        let mut rt = rt_for(state());
        rt.pointer_move(720.0, 440.0);
        rt.frame(0.0);
        rt.paste(sequence_text);
        rt.frame(0.02);
        assert_eq!(rt.state.store.document.elements.len(), 1);
        assert_eq!(rt.state.store.document.elements[0].kind, "diagram");
        let choice = rt.state.live_paste_choice().expect("chooser opens");
        let rows: Vec<&str> = choice.alternatives().iter().map(|(l, _)| *l).collect();
        assert_eq!(rows, ["Diagram block", "Shapes", "Code", "Text"]);
        assert!(rt.state.store.undo());
        assert!(rt.state.store.document.elements.is_empty());

        let mut rt = rt_for(state());
        rt.pointer_move(720.0, 440.0);
        rt.frame(0.0);
        rt.paste(sequence_text);
        rt.frame(0.02);
        rt.state.choose_paste(Format::Mermaid);
        rt.frame(0.04);
        let elements = &rt.state.store.document.elements;
        assert!(elements.iter().all(|e| e.kind != "uml_sequence"));
        assert!(elements.iter().any(|e| e.kind == "arrow"));
    }

    #[test]
    fn sequence_diagram_block_edits_inline_and_warns_when_converting_fragments_to_d2() {
        let mut s = state();
        let mut e = Element::new("diagram", 200.0, 220.0);
        e.id = "seq_block".into();
        e.w = 420.0;
        e.h = 300.0;
        e.diagram = Some(crate::scene::DiagramData {
            lang: DiagramLang::Mermaid,
            text: "sequenceDiagram\nparticipant A as Alice\nparticipant B as Bob\nalt ok\nA->>B: Hello\nend\n".into(),
            direction: None,
            placed: Default::default(),
            reveal: None,
        });
        s.store.document.elements.push(e);
        s.selected = vec!["seq_block".into()];
        assert!(s.diagram_is_sequence(s.selected_diagram().unwrap()));

        let mut rt = rt_for(s);
        rt.frame(0.0);
        let has = |rt: &rune::Runtime<AppState>, key: &str| {
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some(key))
        };
        assert!(has(&rt, "diagram-bar"));
        assert!(has(&rt, "uml-add-participant"));
        assert!(has(&rt, "uml-add-message"));
        assert!(has(&rt, "uml-autonumber"));
        assert!(!has(&rt, "diagram-directions"));
        assert!(!has(&rt, "diagram-relayout"));

        rt.state.uml_sequence_add_participant();
        let text = rt.state.selected_diagram().unwrap().diagram.as_ref().unwrap().text.clone();
        assert!(text.contains("participant P1 as Participant 1"));

        rt.state.uml_sequence_toggle_autonumber();
        let text = rt.state.selected_diagram().unwrap().diagram.as_ref().unwrap().text.clone();
        assert!(crate::uml::sequence::autonumber_enabled(&text));

        assert!(rt.state.diagram_convert_language());
        assert_eq!(
            rt.state.selected_diagram().unwrap().diagram.as_ref().unwrap().lang,
            DiagramLang::D2
        );
        assert!(rt.state.status.contains("fragment"));
    }
}
