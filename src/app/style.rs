//! Editing the selection's style, or the active tool's defaults when nothing is selected.
//! One commit per change; a slider's drag coalesces into a single commit on release.
use super::AppState;
use crate::scene::{Align, Arrowhead, Brush, Dash, Font, Hand, Route, Style};
use rune::{Phase, TextEdit};

/// A value read across the selection: the same on every element, or mixed (shown as "mixed",
/// and left untouched until the user picks one explicitly).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mixed<T> {
    Value(T),
    Mixed,
}

/// `fallback` when `values` turns out empty (a stale selection), else "all equal" or mixed.
fn mixed<T: PartialEq>(mut values: impl Iterator<Item = T>, fallback: T) -> Mixed<T> {
    let Some(first) = values.next() else {
        return Mixed::Value(fallback);
    };
    if values.all(|v| v == first) {
        Mixed::Value(first)
    } else {
        Mixed::Mixed
    }
}

impl AppState {
    fn selected_styles(&self) -> impl Iterator<Item = &Style> {
        self.store
            .document
            .elements
            .iter()
            .filter(|e| self.selected.contains(&e.id))
            .map(|e| &e.style)
    }

    /// A style field across the selection, or the active tool's default when nothing is
    /// selected.
    pub fn style_value<T: PartialEq>(&self, get: impl Fn(&Style) -> T) -> Mixed<T> {
        let fallback = get(&self.defaults.style);
        if self.selected.is_empty() {
            return Mixed::Value(fallback);
        }
        mixed(self.selected_styles().map(&get), fallback)
    }

    pub fn brush_value(&self) -> Mixed<Brush> {
        if self.selected.is_empty() {
            return Mixed::Value(self.defaults.brush);
        }
        mixed(
            self.store
                .document
                .elements
                .iter()
                .filter(|e| self.selected.contains(&e.id))
                .map(|e| e.brush.unwrap_or_default()),
            self.defaults.brush,
        )
    }

    pub fn hand_value(&self) -> Mixed<Hand> {
        if self.selected.is_empty() {
            return Mixed::Value(self.defaults.hand);
        }
        mixed(
            self.store
                .document
                .elements
                .iter()
                .filter(|e| self.selected.contains(&e.id))
                .map(|e| e.hand.unwrap_or_default()),
            self.defaults.hand,
        )
    }

    fn apply_style(&mut self, apply: impl Fn(&mut Style)) {
        if self.selected.is_empty() {
            apply(&mut self.defaults.style);
            return;
        }
        let mut next = self.store.document.clone();
        for e in &mut next.elements {
            if self.selected.contains(&e.id) {
                apply(&mut e.style);
            }
        }
        self.commit(next);
    }

    pub fn set_stroke(&mut self, color: &str) {
        let color = color.to_owned();
        self.apply_style(|s| s.stroke = color.clone());
        self.sync_hex();
        self.push_recent_color(&color);
    }

    pub fn set_fill(&mut self, color: &str) {
        let color = color.to_owned();
        self.apply_style(|s| s.fill = color.clone());
        self.sync_hex();
        self.push_recent_color(&color);
    }

    pub fn apply_stroke_hex(&mut self) {
        let text = self.stroke_hex.borrow().text.trim().to_lowercase();
        let value = format!("#{text}");
        if crate::scene::valid_color(&value) {
            self.set_stroke(&value);
        }
    }

    pub fn apply_fill_hex(&mut self) {
        let text = self.fill_hex.borrow().text.trim().to_lowercase();
        let value = format!("#{text}");
        if crate::scene::valid_color(&value) {
            self.set_fill(&value);
        }
    }

    /// Keeps the hex fields showing the current stroke/fill, unless the user is mid-edit.
    pub(super) fn sync_hex(&mut self) {
        let stroke = match self.style_value(|s| s.stroke.clone()) {
            Mixed::Value(c) => c,
            Mixed::Mixed => String::new(),
        };
        let fill = match self.style_value(|s| s.fill.clone()) {
            Mixed::Value(c) => c,
            Mixed::Mixed => String::new(),
        };
        if !self.stroke_hex.borrow().focused {
            *self.stroke_hex.borrow_mut() = TextEdit::new(stroke.trim_start_matches('#'));
        }
        if !self.fill_hex.borrow().focused {
            *self.fill_hex.borrow_mut() = TextEdit::new(fill.trim_start_matches('#'));
        }
    }

    pub fn set_brush(&mut self, brush: Brush) {
        if self.selected.is_empty() {
            self.defaults.brush = brush;
            return;
        }
        let mut next = self.store.document.clone();
        for e in &mut next.elements {
            if self.selected.contains(&e.id) {
                e.brush = Some(brush);
            }
        }
        self.commit(next);
    }

    pub fn set_hand(&mut self, hand: Hand) {
        if self.selected.is_empty() {
            self.defaults.hand = hand;
            return;
        }
        let mut next = self.store.document.clone();
        for e in &mut next.elements {
            if self.selected.contains(&e.id) {
                e.hand = Some(hand);
            }
        }
        self.commit(next);
    }

    pub fn set_fill_style(&mut self, style: crate::scene::FillStyle) {
        self.apply_style(|s| s.fill_style = style);
    }

    pub fn set_dash(&mut self, dash: Dash) {
        self.apply_style(|s| s.dash = dash);
    }

    pub fn set_route(&mut self, route: Route) {
        self.apply_style(|s| s.route = route);
    }

    pub fn set_arrow_start(&mut self, head: Option<Arrowhead>) {
        self.apply_style(|s| s.arrow_start = head);
    }

    pub fn set_arrow_end(&mut self, head: Option<Arrowhead>) {
        self.apply_style(|s| s.arrow_end = head);
    }

    pub fn set_font(&mut self, font: Font) {
        self.apply_style(|s| s.font = Some(font));
    }

    pub fn set_align(&mut self, align: Align) {
        self.apply_style(|s| s.align = Some(align));
    }

    pub fn set_text_color(&mut self, color: &str) {
        let color = color.to_owned();
        self.apply_style(|s| s.text_color = Some(color.clone()));
        self.push_recent_color(&color);
    }

    pub fn set_paper(&mut self, color: Option<&str>) {
        let mut next = self.store.document.clone();
        next.meta.paper = color.map(str::to_owned);
        self.commit(next);
        if let Some(color) = color {
            self.push_recent_color(color);
        }
    }

    /// A style slider's drag: `Phase::Down`/`Move` preview live, in the document when there is
    /// a selection (so it draws immediately) or straight into the defaults; `Phase::Up` commits
    /// once, as a resize or move gesture does.
    pub fn style_slider(&mut self, phase: Phase, mut set: impl FnMut(&mut Style)) {
        if self.selected.is_empty() {
            set(&mut self.defaults.style);
            return;
        }
        if phase == Phase::Down && self.style_drag.is_none() {
            self.style_drag = Some(self.store.document.clone());
        }
        for e in &mut self.store.document.elements {
            if self.selected.contains(&e.id) {
                set(&mut e.style);
            }
        }
        if phase == Phase::Up
            && let Some(before) = self.style_drag.take()
        {
            let after = std::mem::replace(&mut self.store.document, before);
            self.commit(after);
        }
    }
}
