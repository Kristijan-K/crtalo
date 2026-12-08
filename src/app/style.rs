//! Editing the selection's style, or the active tool's Defaults when nothing is selected.
//! One commit per change; a slider's drag coalesces into a single commit on release.
use super::AppState;
use super::command::{Defaults, Tool};
use crate::scene::{Align, Arrowhead, Author, Brush, Dash, FillStyle, Font, Hand, Route, Style};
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

    /// A style field across the selection, or `default` (read from the active tool's Defaults
    /// by the caller) when nothing is selected.
    pub fn style_value<T: PartialEq>(&self, get: impl Fn(&Style) -> T, default: T) -> Mixed<T> {
        if self.selected.is_empty() {
            return Mixed::Value(default);
        }
        mixed(self.selected_styles().map(&get), default)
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
            return Mixed::Value(self.defaults.hand_for(self.tool));
        }
        mixed(
            self.store
                .document
                .elements
                .iter()
                .filter(|e| self.selected.contains(&e.id))
                .map(|e| e.hand.unwrap_or_default()),
            self.defaults.hand_for(self.tool),
        )
    }

    /// Whether the active tool draws new elements, so a change to the selection is also what the
    /// next element gets. Select and Hand only move things.
    fn tool_draws(&self) -> bool {
        !matches!(self.tool, Tool::Select | Tool::Hand)
    }

    /// Applies a change to every selected element's style, or to the defaults when nothing is
    /// selected (so the next element drawn picks it up). With a creation tool active, the change
    /// to the selection also goes into the defaults, so the next element matches it.
    fn apply(&mut self, on_style: impl Fn(&mut Style), on_defaults: impl FnOnce(&mut Defaults)) {
        if self.selected.is_empty() {
            on_defaults(&mut self.defaults);
            return;
        }
        let mut next = self.store.document.clone();
        for e in &mut next.elements {
            if self.selected.contains(&e.id) {
                on_style(&mut e.style);
                // A style the person set is theirs, so it is kept as they left it on reload.
                e.author.get_or_insert(Author::User);
            }
        }
        self.commit(next);
        if self.tool_draws() {
            on_defaults(&mut self.defaults);
        }
    }

    pub fn set_stroke(&mut self, color: &str) {
        let (c1, c2) = (color.to_owned(), color.to_owned());
        let tool = self.tool;
        self.apply(
            move |s| s.stroke = c1.clone(),
            move |d| d.set_stroke_for(tool, &c2),
        );
        self.sync_hex();
        self.push_recent_color(color);
    }

    pub fn set_fill(&mut self, color: &str) {
        let (c1, c2) = (color.to_owned(), color.to_owned());
        // Shapes now start unfilled, so picking a fill colour turns the fill on. Hatch and
        // marker are kept as chosen.
        let visible = color != "transparent";
        self.apply(
            move |s| {
                s.fill = c1.clone();
                if visible && s.fill_style == crate::scene::FillStyle::None {
                    s.fill_style = crate::scene::FillStyle::Solid;
                }
            },
            move |d| {
                d.fill = c2;
                if visible && d.fill_style == crate::scene::FillStyle::None {
                    d.fill_style = crate::scene::FillStyle::Solid;
                }
            },
        );
        self.sync_hex();
        self.push_recent_color(color);
    }

    pub fn apply_stroke_hex(&mut self) {
        let text = self.stroke_hex.borrow().text.trim().to_lowercase();
        if let Some(value) = hex_value(&text) {
            self.set_stroke(&value);
        }
    }

    pub fn apply_fill_hex(&mut self) {
        let text = self.fill_hex.borrow().text.trim().to_lowercase();
        if let Some(value) = hex_value(&text) {
            self.set_fill(&value);
        }
    }

    /// Keeps the hex fields showing the current stroke/fill, unless the user is mid-edit.
    pub fn sync_hex(&self) {
        let stroke = match self.style_value(
            |s| s.stroke.clone(),
            self.defaults.stroke_for(self.tool).to_owned(),
        ) {
            Mixed::Value(c) => c,
            Mixed::Mixed => String::new(),
        };
        // With no fill there is no colour to show, so the field says so.
        let fill_style = self.style_value(|s| s.fill_style, self.defaults.fill_style);
        let fill = match fill_style {
            Mixed::Value(FillStyle::None) => "none".to_owned(),
            _ => match self.style_value(|s| s.fill.clone(), self.defaults.fill.clone()) {
                Mixed::Value(c) => c,
                Mixed::Mixed => String::new(),
            },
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

    /// Steps the active stroke width up or down within `[0.5, 40.0]`, matching the Width slider.
    pub fn step_width(&mut self, delta: f32) {
        let tool = self.tool;
        let current = match self.style_value(
            |st| st.stroke_width.to_bits(),
            self.defaults.width_for(tool).to_bits(),
        ) {
            Mixed::Value(bits) => f32::from_bits(bits),
            Mixed::Mixed => self.defaults.width_for(tool),
        };
        let next_width = (current + delta).clamp(0.5, 40.0);
        self.apply(
            move |st| st.stroke_width = next_width,
            move |d| d.set_width_for(tool, next_width),
        );
    }

    pub fn set_hand(&mut self, hand: Hand) {
        let tool = self.tool;
        if self.selected.is_empty() {
            self.defaults.set_hand_for(tool, hand);
            return;
        }
        let mut next = self.store.document.clone();
        for e in &mut next.elements {
            if self.selected.contains(&e.id) {
                e.hand = Some(hand);
            }
        }
        self.commit(next);
        if self.tool_draws() {
            self.defaults.set_hand_for(tool, hand);
        }
    }

    pub fn set_fill_style(&mut self, style: crate::scene::FillStyle) {
        self.apply(move |s| s.fill_style = style, move |d| d.fill_style = style);
    }

    pub fn set_dash(&mut self, dash: Dash) {
        self.apply(move |s| s.dash = dash, move |d| d.dash = dash);
    }

    pub fn set_route(&mut self, route: Route) {
        self.apply(move |s| s.route = route, move |d| d.route = route);
    }

    pub fn set_arrow_start(&mut self, head: Option<Arrowhead>) {
        self.apply(move |s| s.arrow_start = head, move |d| d.arrow_start = head);
    }

    pub fn set_arrow_end(&mut self, head: Option<Arrowhead>) {
        self.apply(move |s| s.arrow_end = head, move |d| d.arrow_end = head);
    }

    pub fn set_font(&mut self, font: Font) {
        self.apply(move |s| s.font = Some(font), move |d| d.font = font);
    }

    pub fn set_align(&mut self, align: Align) {
        self.apply(move |s| s.align = Some(align), move |d| d.align = align);
    }

    pub fn set_text_color(&mut self, color: &str) {
        let owned = color.to_owned();
        self.apply(move |s| s.text_color = Some(owned.clone()), |_| {});
        self.push_recent_color(color);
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
    pub fn style_slider(
        &mut self,
        phase: Phase,
        mut on_style: impl FnMut(&mut Style),
        on_defaults: impl FnOnce(&mut Defaults),
    ) {
        if self.selected.is_empty() {
            on_defaults(&mut self.defaults);
            return;
        }
        if phase == Phase::Down && self.style_drag.is_none() {
            self.style_drag = Some(self.store.document.clone());
        }
        for e in &mut self.store.document.elements {
            if self.selected.contains(&e.id) {
                on_style(&mut e.style);
            }
        }
        if phase == Phase::Up {
            if let Some(before) = self.style_drag.take() {
                let after = std::mem::replace(&mut self.store.document, before);
                self.commit(after);
            }
            if self.tool_draws() {
                on_defaults(&mut self.defaults);
            }
        }
    }
}

/// What a hex field holds as a colour: `#rrggbb` from bare hex digits, or one of the words the
/// document accepts (`auto`, `transparent`), so showing the current colour never reads as an error.
pub(crate) fn hex_value(text: &str) -> Option<String> {
    let text = text.trim().to_lowercase();
    if text.is_empty() {
        return None;
    }
    let value = if text == "auto" || text == "transparent" || text.starts_with('#') {
        text
    } else {
        format!("#{text}")
    };
    crate::scene::valid_color(&value).then_some(value)
}

#[cfg(test)]
mod hex_tests {
    use super::hex_value;
    #[test]
    fn words_and_hex_digits_are_colours() {
        assert_eq!(hex_value("auto").as_deref(), Some("auto"));
        assert_eq!(hex_value("Transparent").as_deref(), Some("transparent"));
        assert_eq!(hex_value("d6336c").as_deref(), Some("#d6336c"));
        assert_eq!(hex_value("#D6336C").as_deref(), Some("#d6336c"));
        assert_eq!(hex_value("zz"), None);
        assert_eq!(hex_value(""), None);
    }
}

#[cfg(test)]
mod fill_tests {
    use crate::app::tests::state;
    use crate::scene::FillStyle;

    #[test]
    fn a_fill_colour_makes_an_unfilled_default_visible() {
        let mut s = state();
        assert_eq!(s.defaults.fill_style, FillStyle::None);
        s.set_fill("#e03131");
        assert_eq!(s.defaults.fill, "#e03131");
        assert_eq!(s.defaults.fill_style, FillStyle::Solid);
    }

    #[test]
    fn a_fill_colour_makes_a_selected_unfilled_shape_visible() {
        let mut s = state();
        s.insert("rect");
        let id = s
            .store
            .document
            .elements
            .last()
            .expect("inserted")
            .id
            .clone();
        assert_eq!(
            s.store.document.elements[0].style.fill_style,
            FillStyle::None
        );
        s.selected = vec![id.clone()];
        s.set_fill("#e03131");
        let e = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == id)
            .expect("still there");
        assert_eq!(e.style.fill, "#e03131");
        assert_eq!(e.style.fill_style, FillStyle::Solid);
    }

    #[test]
    fn a_fill_colour_does_not_overwrite_hatch_or_marker() {
        for style in [FillStyle::Hatch, FillStyle::Marker] {
            let mut s = state();
            s.defaults.fill_style = style;
            s.set_fill("#e03131");
            assert_eq!(s.defaults.fill_style, style);
        }
    }
}
