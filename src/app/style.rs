//! Editing the selection's style, or the active tool's Defaults when nothing is selected.
//! One commit per change; a slider's drag coalesces into a single commit on release.
use super::AppState;
use super::command::{Defaults, Tool};
use crate::scene::{
    Align, Arrowhead, Author, Brush, ConnectorExtras, Dash, Effect, EffectKind, EffectTrigger,
    Element, FillStyle, Flow, FlowDirection, FlowLook, Font, Hand, LineJump, Relation, Route,
    Style,
};
use rune::{Phase, TextEdit};

/// Whether `e` is a line or arrow, the only kinds smart-grid routing applies to.
fn is_connector(e: &Element) -> bool {
    matches!(e.kind.as_str(), "line" | "arrow")
}

/// Drop empty connector extras once their last setting is cleared.
fn tidy_connector_extras(e: &mut Element) {
    if e.connector.as_ref().is_some_and(ConnectorExtras::is_empty) {
        e.connector = None;
    }
}

/// Trim a connector end label; empty clears it and overlong text keeps its first 200 characters.
fn clean_connector_label(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(trimmed.chars().take(200).collect())
}

/// Drops stored interior route vertices left behind by smart-grid routing or a pinned drag,
/// keeping only a connector's two ends. Only call this for a connector that was smart-routed:
/// hand-placed via points on an ordinary route are the person's and must be kept.
fn keep_connector_endpoints(e: &mut Element) {
    if !is_connector(e) || e.points.len() <= 2 {
        return;
    }
    let first = e.points[0];
    let last = *e.points.last().expect("at least two points");
    e.points.clear();
    e.points.push(first);
    e.points.push(last);
}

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

    /// A connector-only style field across the selected lines and arrows, or `default` when
    /// nothing is selected. Shapes in a mixed selection keep their own style out of routing
    /// controls, so opening the connector panel does not read them as "mixed".
    pub fn connector_style_value<T: PartialEq>(
        &self,
        get: impl Fn(&Style) -> T,
        default: T,
    ) -> Mixed<T> {
        if self.selected.is_empty() {
            return Mixed::Value(default);
        }
        mixed(
            self.store
                .document
                .elements
                .iter()
                .filter(|e| self.selected.contains(&e.id) && is_connector(e))
                .map(|e| get(&e.style)),
            default,
        )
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

    /// Whether recorded freehand strokes are path-smoothed across the selection (or the
    /// persisted default when nothing is selected).
    pub fn smooth_value(&self) -> Mixed<bool> {
        if self.selected.is_empty() {
            return Mixed::Value(self.stroke_smoothing());
        }
        mixed(
            self.store
                .document
                .elements
                .iter()
                .filter(|e| self.selected.contains(&e.id) && e.kind == "freehand")
                .map(|e| e.smooth.unwrap_or(true)),
            self.stroke_smoothing(),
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
        self.apply_element(|e| on_style(&mut e.style), on_defaults);
    }

    fn apply_element(
        &mut self,
        on_element: impl Fn(&mut Element),
        on_defaults: impl FnOnce(&mut Defaults),
    ) {
        if self.selected.is_empty() {
            on_defaults(&mut self.defaults);
            return;
        }
        let mut next = self.store.document.clone();
        for e in &mut next.elements {
            if self.selected.contains(&e.id) {
                on_element(e);
                // A style the person set is theirs, so it is kept as they left it on reload.
                e.author.get_or_insert(Author::User);
            }
        }
        self.commit(next);
        if self.tool_draws() {
            on_defaults(&mut self.defaults);
        }
    }

    /// Persists the current connector/arrow defaults to `settings.json` in interactive mode.
    pub(super) fn persist_arrow_defaults(&mut self) {
        let saved = self.defaults.to_saved();
        if self.settings.arrow_defaults == saved {
            return;
        }
        self.settings.arrow_defaults = saved.clone();
        if !self.snapshot_only && !self.canvas_only && !cfg!(test) {
            let _ = crate::ai::Settings::update(|s| s.arrow_defaults = saved.clone());
        }
    }

    /// Like [`Self::apply_element`], but only edits selected lines and arrows. Connector routing
    /// controls use this so mixed selections do not write connector style fields onto shapes.
    fn apply_connectors(
        &mut self,
        on_element: impl Fn(&mut Element),
        on_defaults: impl FnOnce(&mut Defaults),
    ) {
        if self.selected.is_empty() {
            on_defaults(&mut self.defaults);
            self.persist_arrow_defaults();
            return;
        }
        let mut next = self.store.document.clone();
        let mut any = false;
        for e in &mut next.elements {
            if self.selected.contains(&e.id) && is_connector(e) {
                on_element(e);
                e.author.get_or_insert(Author::User);
                any = true;
            }
        }
        if any {
            self.commit(next);
            // Always remember explicit connector edits (even when Tool::Select is active)
            // so the next arrow drawn uses the last arrow type the user chose.
            on_defaults(&mut self.defaults);
            self.persist_arrow_defaults();
        } else if self.tool_draws() {
            on_defaults(&mut self.defaults);
            self.persist_arrow_defaults();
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

    pub fn apply_flow_hex(&mut self) {
        let text = self.flow_hex.borrow().text.trim().to_lowercase();
        if text.is_empty() || text == "auto" {
            self.set_flow_color("auto");
        } else if let Some(value) = hex_value(&text) {
            self.set_flow_color(&value);
        }
    }

    /// Keeps the hex fields showing the current stroke/fill/flow colour, unless the user is mid-edit.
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
        let flow = match self.connector_style_value(
            |st| {
                st.flow
                    .as_ref()
                    .and_then(|flow| flow.color.clone())
                    .unwrap_or_else(|| "auto".into())
            },
            self.defaults
                .flow
                .as_ref()
                .and_then(|flow| flow.color.clone())
                .unwrap_or_else(|| "auto".into()),
        ) {
            Mixed::Value(c) => c,
            Mixed::Mixed => String::new(),
        };
        if !self.stroke_hex.borrow().focused {
            *self.stroke_hex.borrow_mut() = TextEdit::new(stroke.trim_start_matches('#'));
        }
        if !self.fill_hex.borrow().focused {
            *self.fill_hex.borrow_mut() = TextEdit::new(fill.trim_start_matches('#'));
        }
        if !self.flow_hex.borrow().focused {
            *self.flow_hex.borrow_mut() = TextEdit::new(flow.trim_start_matches('#'));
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

    /// Sets path smoothing on selected freehand strokes, or updates the persisted default
    /// when nothing is selected (and when a drawing tool is active).
    pub fn set_smooth(&mut self, smooth: bool) {
        if self.selected.is_empty() {
            self.set_stroke_smoothing(smooth);
            return;
        }
        let mut next = self.store.document.clone();
        for e in &mut next.elements {
            if self.selected.contains(&e.id) && e.kind == "freehand" {
                e.smooth = Some(smooth);
                e.author.get_or_insert(Author::User);
            }
        }
        self.commit(next);
        if self.tool_draws() {
            self.set_stroke_smoothing(smooth);
        }
    }

    pub fn set_fill_style(&mut self, style: crate::scene::FillStyle) {
        self.apply(move |s| s.fill_style = style, move |d| d.fill_style = style);
    }

    pub fn set_dash(&mut self, dash: Dash) {
        let any_connector = self
            .store
            .document
            .elements
            .iter()
            .any(|e| self.selected.contains(&e.id) && is_connector(e));
        self.apply(move |s| s.dash = dash, move |d| d.dash = dash);
        if any_connector {
            self.defaults.dash = dash;
            self.persist_arrow_defaults();
        }
    }

    /// Turns connector flow off (`None`) or picks its look, on selected connectors and on the
    /// defaults for new ones.
    pub fn set_flow_look(&mut self, look: Option<FlowLook>) {
        self.apply_connectors(
            move |e| match look {
                Some(look) => {
                    let flow = e.style.flow.get_or_insert_with(Flow::default);
                    flow.look = look;
                }
                None => e.style.flow = None,
            },
            move |d| match look {
                Some(look) => {
                    let flow = d.flow.get_or_insert_with(Flow::default);
                    flow.look = look;
                }
                None => d.flow = None,
            },
        );
    }

    /// Sets the direction of an existing flow on selected connectors and on the defaults.
    pub fn set_flow_direction(&mut self, direction: FlowDirection) {
        self.apply_connectors(
            move |e| {
                if let Some(flow) = &mut e.style.flow {
                    flow.direction = direction;
                }
            },
            move |d| {
                if let Some(flow) = &mut d.flow {
                    flow.direction = direction;
                }
            },
        );
    }

    /// Sets the speed of an existing flow in world units per second (5..=1000).
    pub fn set_flow_speed(&mut self, speed: f32) {
        if !speed.is_finite() {
            return;
        }
        let speed = speed.clamp(5.0, 1000.0);
        self.apply_connectors(
            move |e| {
                if let Some(flow) = &mut e.style.flow {
                    flow.speed = speed;
                }
            },
            move |d| {
                if let Some(flow) = &mut d.flow {
                    flow.speed = speed;
                }
            },
        );
    }

    /// Sets the particle size of an existing flow as a multiple of stroke width (1.0..=6.0).
    pub fn set_flow_size(&mut self, size: f32) {
        if !size.is_finite() {
            return;
        }
        let size = size.clamp(1.0, 6.0);
        self.apply_connectors(
            move |e| {
                if let Some(flow) = &mut e.style.flow {
                    flow.size = size;
                }
            },
            move |d| {
                if let Some(flow) = &mut d.flow {
                    flow.size = size;
                }
            },
        );
    }

    /// Sets the particle colour of an existing flow. `"auto"` clears the override so particles use
    /// the connector's own stroke colour.
    pub fn set_flow_color(&mut self, color: &str) {
        let color = if color == "auto" {
            None
        } else {
            Some(color.to_owned())
        };
        self.apply_connectors(
            {
                let color = color.clone();
                move |e| {
                    if let Some(flow) = &mut e.style.flow {
                        flow.color = color.clone();
                    }
                }
            },
            move |d| {
                if let Some(flow) = &mut d.flow {
                    flow.color = color;
                }
            },
        );
        self.sync_hex();
    }

    /// Sets the optional end colour of an existing flow for a start-to-end gradient.
    /// `None` (or `"auto"` / `"same"`) clears the override.
    pub fn set_flow_end_color(&mut self, color: Option<String>) {
        let color = color.filter(|c| !matches!(c.as_str(), "" | "auto" | "same"));
        self.apply_connectors(
            {
                let color = color.clone();
                move |e| {
                    if let Some(flow) = &mut e.style.flow {
                        flow.end_color = color.clone();
                    }
                }
            },
            move |d| {
                if let Some(flow) = &mut d.flow {
                    flow.end_color = color;
                }
            },
        );
    }

    /// Sets the width-pulse amplitude (0.0..=1.0) of an existing flow.
    pub fn set_flow_width_pulse(&mut self, value: f32) {
        if !value.is_finite() {
            return;
        }
        let value = value.clamp(0.0, 1.0);
        self.apply_connectors(
            move |e| {
                if let Some(flow) = &mut e.style.flow {
                    flow.width_pulse = value;
                }
            },
            move |d| {
                if let Some(flow) = &mut d.flow {
                    flow.width_pulse = value;
                }
            },
        );
    }

    /// Gives each selected connector that has no flow the default flow, as one undo step.
    pub fn add_flow_to_selected_connectors(&mut self) {
        if self.selected.is_empty() {
            return;
        }
        let mut next = self.store.document.clone();
        let mut any = false;
        for e in &mut next.elements {
            if self.selected.contains(&e.id) && is_connector(e) && e.style.flow.is_none() {
                e.style.flow = Some(Flow::default());
                e.author.get_or_insert(Author::User);
                any = true;
            }
        }
        if any {
            self.commit(next);
        }
    }

    /// Applies a change to `style.effect` on every selected non-scene element, or to `defaults`.
    fn apply_effect(
        &mut self,
        change: impl Fn(&mut Element),
        default: impl FnOnce(&mut Defaults),
    ) {
        if self.selected.is_empty() {
            default(&mut self.defaults);
            return;
        }
        let mut next = self.store.document.clone();
        let mut any = false;
        for e in &mut next.elements {
            if self.selected.contains(&e.id) && e.kind != "scene" && !e.locked {
                change(e);
                e.author.get_or_insert(Author::User);
                any = true;
            }
        }
        if any {
            self.commit(next);
        }
    }

    /// A style.effect value across selected non-scene elements, or `default` when nothing is selected.
    pub fn effect_style_value<T: PartialEq>(
        &self,
        get: impl Fn(&Style) -> T,
        default: T,
    ) -> Mixed<T> {
        if self.selected.is_empty() {
            return Mixed::Value(default);
        }
        mixed(
            self.store
                .document
                .elements
                .iter()
                .filter(|e| self.selected.contains(&e.id) && e.kind != "scene")
                .map(|e| get(&e.style)),
            default,
        )
    }

    /// Updates an effect slider across selected non-scene elements, coalescing a drag into one undo step.
    pub fn effect_style_slider(
        &mut self,
        phase: Phase,
        change: impl Fn(&mut Style),
        default: impl FnOnce(&mut Defaults),
    ) {
        if self.selected.is_empty() {
            default(&mut self.defaults);
            return;
        }
        match phase {
            Phase::Down => {
                if self.style_drag.is_none() {
                    self.style_drag = Some(self.store.document.clone());
                }
                for e in &mut self.store.document.elements {
                    if self.selected.contains(&e.id) && e.kind != "scene" && !e.locked {
                        change(&mut e.style);
                    }
                }
            }
            Phase::Move => {
                for e in &mut self.store.document.elements {
                    if self.selected.contains(&e.id) && e.kind != "scene" && !e.locked {
                        change(&mut e.style);
                    }
                }
            }
            Phase::Up => {
                for e in &mut self.store.document.elements {
                    if self.selected.contains(&e.id) && e.kind != "scene" && !e.locked {
                        change(&mut e.style);
                        e.author.get_or_insert(Author::User);
                    }
                }
                if let Some(before) = self.style_drag.take() {
                    let after = self.store.document.clone();
                    self.store.document = before;
                    if after != self.store.document {
                        self.commit(after);
                    }
                }
            }
        }
    }

    /// Sets the effect kind on selected non-scene elements (or defaults). `None` clears the effect.
    pub fn set_effect_kind(&mut self, kind: Option<EffectKind>) {
        self.apply_effect(
            move |e| match kind {
                Some(kind) => {
                    let effect = e.style.effect.get_or_insert_with(Effect::default);
                    effect.kind = kind;
                }
                None => e.style.effect = None,
            },
            move |d| match kind {
                Some(kind) => {
                    let effect = d.effect.get_or_insert_with(Effect::default);
                    effect.kind = kind;
                }
                None => d.effect = None,
            },
        );
    }

    /// Sets the trigger of an existing effect on selected non-scene elements (or defaults).
    pub fn set_effect_trigger(&mut self, trigger: EffectTrigger) {
        self.apply_effect(
            move |e| {
                if let Some(effect) = &mut e.style.effect {
                    effect.trigger = trigger;
                }
            },
            move |d| {
                if let Some(effect) = &mut d.effect {
                    effect.trigger = trigger;
                }
            },
        );
    }

    /// Sets the speed multiplier (0.1..=5.0) of an existing effect.
    pub fn set_effect_speed(&mut self, speed: f32) {
        if !speed.is_finite() {
            return;
        }
        let speed = speed.clamp(0.1, 5.0);
        self.apply_effect(
            move |e| {
                if let Some(effect) = &mut e.style.effect {
                    effect.speed = speed;
                }
            },
            move |d| {
                if let Some(effect) = &mut d.effect {
                    effect.speed = speed;
                }
            },
        );
    }

    /// Sets the visual intensity (0.1..=2.0) of an existing effect.
    pub fn set_effect_intensity(&mut self, intensity: f32) {
        if !intensity.is_finite() {
            return;
        }
        let intensity = intensity.clamp(0.1, 2.0);
        self.apply_effect(
            move |e| {
                if let Some(effect) = &mut e.style.effect {
                    effect.intensity = intensity;
                }
            },
            move |d| {
                if let Some(effect) = &mut d.effect {
                    effect.intensity = intensity;
                }
            },
        );
    }

    /// Sets the colour of an existing effect. `None` (or `"auto"`) clears the override.
    pub fn set_effect_color(&mut self, color: Option<String>) {
        let color = color.filter(|c| !matches!(c.as_str(), "" | "auto"));
        self.apply_effect(
            {
                let color = color.clone();
                move |e| {
                    if let Some(effect) = &mut e.style.effect {
                        effect.color = color.clone();
                    }
                }
            },
            move |d| {
                if let Some(effect) = &mut d.effect {
                    effect.color = color;
                }
            },
        );
    }

    /// Sets the optional end colour of an existing effect (for Orbit/Vortex/Glow gradients).
    pub fn set_effect_end_color(&mut self, color: Option<String>) {
        let color = color.filter(|c| !matches!(c.as_str(), "" | "auto" | "same"));
        self.apply_effect(
            {
                let color = color.clone();
                move |e| {
                    if let Some(effect) = &mut e.style.effect {
                        effect.end_color = color.clone();
                    }
                }
            },
            move |d| {
                if let Some(effect) = &mut d.effect {
                    effect.end_color = color;
                }
            },
        );
    }

    /// Clears `style.effect` from all selected non-scene elements.
    pub fn clear_effect(&mut self) {
        self.set_effect_kind(None);
    }

    /// Attaches an effect of `kind` to every selected non-scene element as one undo step.
    pub fn add_effect_to_selected(&mut self, kind: EffectKind) {
        if self.selected.is_empty() {
            return;
        }
        let mut next = self.store.document.clone();
        let mut any = false;
        for e in &mut next.elements {
            if self.selected.contains(&e.id) && e.kind != "scene" && !e.locked {
                let effect = e.style.effect.get_or_insert_with(Effect::default);
                effect.kind = kind;
                e.author.get_or_insert(Author::User);
                any = true;
            }
        }
        if any {
            self.commit(next);
        }
    }

    pub fn set_route(&mut self, route: Route) {
        let clear_smart = matches!(route, Route::Straight | Route::Curved);
        self.apply_connectors(
            move |e| {
                let was_smart = e.style.smart_grid;
                e.style.route = route;
                if clear_smart {
                    e.style.smart_grid = false;
                    e.style.pinned_segment = None;
                    // Only smart-routed vertices are ours to drop; a manual via route keeps
                    // its waypoints when the person switches between Straight and Curved.
                    if was_smart {
                        keep_connector_endpoints(e);
                    }
                }
            },
            move |d| {
                d.route = route;
                if clear_smart {
                    d.smart_grid = false;
                }
            },
        );
    }

    /// Sets the corner radius on selected shapes/connectors, or on the defaults when nothing
    /// is selected. The radius is kept finite and non-negative.
    pub fn set_corner_radius(&mut self, radius: f32) {
        if !radius.is_finite() {
            return;
        }
        let radius = radius.clamp(0.0, 1_000_000.0);
        let any_connector = self
            .store
            .document
            .elements
            .iter()
            .any(|e| self.selected.contains(&e.id) && is_connector(e));
        self.apply_element(
            move |e| e.style.corner_radius = radius,
            move |d| d.corner_radius = radius,
        );
        if any_connector {
            self.defaults.corner_radius = radius;
            self.persist_arrow_defaults();
        }
    }

    /// Turns smart-grid routing on or off for the selected connectors, or for new connectors
    /// when nothing is selected. With a drawing tool active the change also goes into the
    /// defaults. Turning it on implies the elbow route; turning it off drops the smart router's
    /// stored vertices and pin so the connector starts cleanly from its two ends without losing
    /// manual waypoints on connectors that were never smart-routed.
    pub fn set_smart_grid(&mut self, on: bool) {
        self.apply_connectors(
            move |e| {
                let was_smart = e.style.smart_grid;
                e.style.smart_grid = on;
                if on {
                    e.style.route = Route::Elbow;
                } else {
                    if was_smart {
                        keep_connector_endpoints(e);
                    }
                    e.style.pinned_segment = None;
                }
            },
            move |d| {
                d.smart_grid = on;
                if on {
                    d.route = Route::Elbow;
                }
            },
        );
    }

    /// Sets the smart-grid step in world units (zero follows the document grid).
    #[cfg(test)]
    pub fn set_grid_step(&mut self, step: f32) {
        if !step.is_finite() {
            return;
        }
        let step = step.clamp(0.0, 1_000_000.0);
        self.apply_connectors(
            move |e| e.style.grid_step = step,
            move |d| d.grid_step = step,
        );
    }

    /// Sets the spacing between parallel smart-grid routes in world units.
    #[cfg(test)]
    pub fn set_line_spacing(&mut self, spacing: f32) {
        if !spacing.is_finite() {
            return;
        }
        let spacing = spacing.clamp(1.0, 1_000_000.0);
        self.apply_connectors(
            move |e| e.style.line_spacing = spacing,
            move |d| d.line_spacing = spacing,
        );
    }

    /// Sets the clearance smart-grid routes keep from shapes and other routes, in world units.
    #[cfg(test)]
    pub fn set_clearance(&mut self, clearance: f32) {
        if !clearance.is_finite() {
            return;
        }
        let clearance = clearance.clamp(0.0, 1_000_000.0);
        self.apply_connectors(
            move |e| e.style.clearance = clearance,
            move |d| d.clearance = clearance,
        );
    }

    /// Turns crossing avoidance on or off for smart-grid routing.
    pub fn set_avoid_crossings(&mut self, on: bool) {
        self.apply_connectors(
            move |e| e.style.avoid_crossings = on,
            move |d| d.avoid_crossings = on,
        );
    }

    /// Sets how crossings are drawn where two routed connectors meet.
    pub fn set_line_jump(&mut self, jump: LineJump) {
        self.apply_connectors(
            move |e| e.style.line_jump = jump,
            move |d| d.line_jump = jump,
        );
    }

    /// Pins a segment of the selected connector in world coordinates, or clears the pin with
    /// `None` so the router chooses again. Pins belong to one connector, not to the defaults.
    #[cfg(test)]
    pub fn set_pinned_segment(&mut self, segment: Option<[[f32; 2]; 2]>) {
        let segment = segment.filter(|points| {
            points
                .iter()
                .flatten()
                .all(|n| n.is_finite() && n.abs() <= 1_000_000.0)
        });
        self.apply_connectors(move |e| e.style.pinned_segment = segment, |_| {});
    }

    pub fn set_arrow_start(&mut self, head: Option<Arrowhead>) {
        let editing_line_only = !self.selected.is_empty()
            && self
                .store
                .document
                .elements
                .iter()
                .filter(|e| self.selected.contains(&e.id) && is_connector(e))
                .all(|e| e.kind == "line");
        let is_line_tool = self.tool == Tool::Line && self.selected.is_empty();
        self.apply_connectors(
            move |e| e.style.arrow_start = head,
            move |d| {
                if editing_line_only || is_line_tool {
                    d.line_arrow_start = head;
                } else {
                    d.arrow_start = head;
                }
            },
        );
    }

    pub fn set_arrow_end(&mut self, head: Option<Arrowhead>) {
        let editing_line_only = !self.selected.is_empty()
            && self
                .store
                .document
                .elements
                .iter()
                .filter(|e| self.selected.contains(&e.id) && is_connector(e))
                .all(|e| e.kind == "line");
        let is_line_tool = self.tool == Tool::Line && self.selected.is_empty();
        self.apply_connectors(
            move |e| e.style.arrow_end = head,
            move |d| {
                if editing_line_only || is_line_tool {
                    d.line_arrow_end = head;
                } else {
                    d.arrow_end = head;
                }
            },
        );
    }

    /// The UML relationship across the selected connectors, or the defaults.
    pub fn relation_value(&self) -> Mixed<Option<Relation>> {
        if self.selected.is_empty() {
            return Mixed::Value(self.defaults.relation);
        }
        mixed(
            self.store
                .document
                .elements
                .iter()
                .filter(|e| self.selected.contains(&e.id) && is_connector(e))
                .map(|e| e.connector.as_ref().and_then(|extras| extras.relation)),
            None,
        )
    }

    /// The start or end text across the selected connectors.
    pub fn connector_label_value(&self, start: bool) -> Mixed<String> {
        if self.selected.is_empty() {
            return Mixed::Value(String::new());
        }
        mixed(
            self.store
                .document
                .elements
                .iter()
                .filter(|e| self.selected.contains(&e.id) && is_connector(e))
                .map(|e| {
                    let text = if start {
                        e.connector.as_ref().and_then(|x| x.start_label.as_deref())
                    } else {
                        e.connector.as_ref().and_then(|x| x.end_label.as_deref())
                    };
                    text.unwrap_or("").to_owned()
                }),
            String::new(),
        )
    }

    /// Chooses a UML relationship, writing its preset dash and heads and keeping the relation
    /// meaning. Picking None clears the meaning but leaves the style alone.
    pub fn set_relation(&mut self, relation: Option<Relation>) {
        self.apply_connectors(
            move |e| match relation {
                Some(r) => {
                    let (dash, tail, head, label) = crate::uml::relation::preset(r);
                    e.style.dash = dash;
                    e.style.arrow_start = Some(tail.unwrap_or(Arrowhead::None));
                    e.style.arrow_end = Some(head.unwrap_or(Arrowhead::None));
                    e.connector
                        .get_or_insert_with(ConnectorExtras::default)
                        .relation = Some(r);
                    if let Some(label) = label {
                        let replace = e.label.as_deref().is_none_or(|text| {
                            text.is_empty()
                                || Relation::ALL.iter().any(|other| {
                                    crate::uml::relation::preset_label(*other) == Some(text)
                                })
                        });
                        if replace {
                            e.label = Some(label.to_owned());
                        }
                    }
                }
                None => {
                    if let Some(extras) = e.connector.as_mut() {
                        extras.relation = None;
                    }
                    tidy_connector_extras(e);
                }
            },
            move |d| {
                d.relation = relation;
                if let Some(r) = relation {
                    let (dash, tail, head, _) = crate::uml::relation::preset(r);
                    d.dash = dash;
                    d.arrow_start = Some(tail.unwrap_or(Arrowhead::None));
                    d.arrow_end = Some(head.unwrap_or(Arrowhead::None));
                }
            },
        );
    }

    /// Sets the start text of the selected connectors, or of new connectors when nothing is
    /// selected. Empty text removes it; long text is kept to 200 characters.
    pub fn set_start_label(&mut self, text: &str) {
        let label = clean_connector_label(text);
        let for_element = label.clone();
        self.apply_connectors(
            move |e| {
                if for_element.is_none() && e.connector.is_none() {
                    return;
                }
                e.connector
                    .get_or_insert_with(ConnectorExtras::default)
                    .start_label = for_element.clone();
                tidy_connector_extras(e);
            },
            |_| {},
        );
    }

    /// Sets the end text of the selected connectors, or of new connectors when nothing is selected.
    pub fn set_end_label(&mut self, text: &str) {
        let label = clean_connector_label(text);
        let for_element = label.clone();
        self.apply_connectors(
            move |e| {
                if for_element.is_none() && e.connector.is_none() {
                    return;
                }
                e.connector
                    .get_or_insert_with(ConnectorExtras::default)
                    .end_label = for_element.clone();
                tidy_connector_extras(e);
            },
            |_| {},
        );
    }

    /// Keeps the style-panel start and end text fields in sync with the selection, unless the
    /// person is typing in them.
    pub fn sync_connector_labels(&self) {
        let start = match self.connector_label_value(true) {
            Mixed::Value(value) => value,
            Mixed::Mixed => String::new(),
        };
        let end = match self.connector_label_value(false) {
            Mixed::Value(value) => value,
            Mixed::Mixed => String::new(),
        };
        if !self.connector_label_edits.start.borrow().focused {
            *self.connector_label_edits.start.borrow_mut() = TextEdit::new(start);
        }
        if !self.connector_label_edits.end.borrow().focused {
            *self.connector_label_edits.end.borrow_mut() = TextEdit::new(end);
        }
    }

    /// Applies the start or end text field when its text is submitted.
    pub fn apply_connector_label(&mut self, start: bool) {
        let text = if start {
            self.connector_label_edits.start.borrow().text.clone()
        } else {
            self.connector_label_edits.end.borrow().text.clone()
        };
        if start {
            self.set_start_label(&text);
        } else {
            self.set_end_label(&text);
        }
    }

    pub fn set_font(&mut self, font: Font) {
        self.apply_element(
            move |e| {
                e.style.font = Some(font);
                if e.kind == "text" {
                    crate::render::text::fit_text_box(e);
                }
            },
            move |d| d.font = font,
        );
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
        let before = self.style_drag.as_ref();
        for (index, e) in self.store.document.elements.iter_mut().enumerate() {
            if self.selected.contains(&e.id) {
                let prev_font_size = e.style.font_size;
                on_style(&mut e.style);
                if e.kind == "text" && e.style.font_size != prev_font_size {
                    if let Some(orig) = before
                        .and_then(|doc| doc.elements.get(index))
                        .filter(|orig| orig.id == e.id)
                    {
                        e.x = orig.x;
                        e.y = orig.y;
                        e.w = orig.w;
                        e.h = orig.h;
                    }
                    crate::render::text::fit_text_box(e);
                }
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

    /// Like [`Self::style_slider`], but only previews and commits on selected connectors. Used
    /// by the smart-grid and elbow controls so a shape in a mixed selection is left alone.
    pub fn connector_style_slider(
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
        let mut any = false;
        for e in &mut self.store.document.elements {
            if self.selected.contains(&e.id) && is_connector(e) {
                on_style(&mut e.style);
                any = true;
            }
        }
        if phase == Phase::Up {
            if let Some(before) = self.style_drag.take() {
                if any {
                    let after = std::mem::replace(&mut self.store.document, before);
                    self.commit(after);
                } else {
                    self.store.document = before;
                }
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

#[cfg(test)]
mod text_size_tests {
    use crate::app::tests::state;
    use crate::render::text::place;
    use crate::scene::Font;
    use rune::Phase;

    #[test]
    fn font_size_slider_expands_text_box_so_it_never_vanishes_and_restores_when_dragged_back() {
        let mut s = state();
        let mut e = s.defaults.element("text", 200.0, 200.0);
        e.label = Some("asdas".into());
        let id = e.id.clone();
        let (x0, y0, w0, h0) = (e.x, e.y, e.w, e.h);
        s.store.document.elements.push(e);
        s.selected = vec![id];

        s.style_slider(Phase::Down, |st| st.font_size = Some(40.0), |_| {});
        assert!(place(&s.store.document.elements[0]).is_some());
        s.style_slider(Phase::Move, |st| st.font_size = Some(90.0), |_| {});
        let large = &s.store.document.elements[0];
        assert!(large.h > h0);
        assert_eq!(
            place(large).expect("large text stays visible").lines,
            ["asdas"]
        );

        // Dragging back to 14pt in the same gesture restores the starting box.
        s.style_slider(Phase::Move, |st| st.font_size = Some(14.0), |_| {});
        let back = &s.store.document.elements[0];
        assert_eq!((back.x, back.y, back.w, back.h), (x0, y0, w0, h0));

        // Releasing at 80pt commits one step with the fitted box.
        s.style_slider(Phase::Up, |st| st.font_size = Some(80.0), |_| {});
        assert!(place(&s.store.document.elements[0]).is_some());

        s.set_font(Font::Hand);
        assert_eq!(
            place(&s.store.document.elements[0])
                .expect("hand text stays visible")
                .look
                .font,
            Font::Hand
        );
    }
}

#[cfg(test)]
mod smart_grid_style_tests {
    use crate::app::Tool;
    use crate::app::tests::state;
    use crate::scene::{Author, Element, LineJump, Route};
    use rune::Phase;

    #[test]
    fn smart_grid_defaults_follow_the_panel_and_reach_new_connectors() {
        let mut s = state();
        s.tool = Tool::Arrow;
        s.set_smart_grid(true);
        s.set_grid_step(8.0);
        s.set_line_spacing(12.0);
        s.set_clearance(32.0);
        s.set_avoid_crossings(false);
        s.set_line_jump(LineJump::Bridge);
        s.set_corner_radius(8.0);

        assert!(s.defaults.smart_grid);
        assert_eq!(s.defaults.route, Route::Elbow);
        assert_eq!(s.defaults.grid_step, 8.0);
        assert_eq!(s.defaults.line_spacing, 12.0);
        assert_eq!(s.defaults.clearance, 32.0);
        assert!(!s.defaults.avoid_crossings);
        assert_eq!(s.defaults.line_jump, LineJump::Bridge);
        assert_eq!(s.defaults.corner_radius, 8.0);

        let arrow = s.defaults.element("arrow", 200.0, 200.0);
        assert!(arrow.style.smart_grid);
        assert_eq!(arrow.style.route, Route::Elbow);
        assert_eq!(arrow.style.grid_step, 8.0);
        assert_eq!(arrow.style.line_spacing, 12.0);
        assert_eq!(arrow.style.clearance, 32.0);
        assert!(!arrow.style.avoid_crossings);
        assert_eq!(arrow.style.line_jump, LineJump::Bridge);
        assert_eq!(arrow.style.corner_radius, 8.0);
        assert_eq!(arrow.style.pinned_segment, None);

        let line = s.defaults.element("line", 200.0, 200.0);
        assert!(line.style.smart_grid);
        assert_eq!(line.style.route, Route::Elbow);
        assert_eq!(line.style.grid_step, 8.0);

        // Other kinds keep their own geometry defaults.
        let rect = s.defaults.element("rect", 200.0, 200.0);
        assert!(!rect.style.smart_grid);
        assert_eq!(rect.style.corner_radius, 12.0);
    }

    #[test]
    fn smart_grid_settings_edit_the_selection_as_one_undo_step() {
        let mut s = state();
        let mut arrow = Element::new("arrow", 100.0, 100.0);
        arrow.id = "a".into();
        s.store.document.elements.push(arrow);
        let mut other = Element::new("rect", 300.0, 100.0);
        other.id = "r".into();
        s.store.document.elements.push(other);
        s.selected = vec!["a".into()];
        s.tool = Tool::Select;

        s.set_smart_grid(true);
        let e = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "a")
            .unwrap();
        assert!(e.style.smart_grid);
        assert_eq!(e.style.route, Route::Elbow);
        assert_eq!(e.author, Some(Author::User));
        assert!(
            s.defaults.smart_grid,
            "explicit connector edits update the next-element arrow defaults"
        );
        assert!(
            !s.store
                .document
                .elements
                .iter()
                .find(|e| e.id == "r")
                .unwrap()
                .style
                .smart_grid,
            "unselected elements are untouched"
        );
        assert!(s.store.undo());
        let undone = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "a")
            .unwrap();
        assert!(!undone.style.smart_grid);
        assert_eq!(undone.style.route, Route::Straight);
        assert!(s.store.redo());

        s.set_grid_step(24.0);
        s.set_line_spacing(20.0);
        s.set_clearance(40.0);
        s.set_avoid_crossings(false);
        s.set_line_jump(LineJump::Gap);
        s.set_corner_radius(16.0);
        s.set_pinned_segment(Some([[10.0, 20.0], [110.0, 20.0]]));
        let e = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "a")
            .unwrap();
        assert_eq!(e.style.grid_step, 24.0);
        assert_eq!(e.style.line_spacing, 20.0);
        assert_eq!(e.style.clearance, 40.0);
        assert!(!e.style.avoid_crossings);
        assert_eq!(e.style.line_jump, LineJump::Gap);
        assert_eq!(e.style.corner_radius, 16.0);
        assert_eq!(e.style.pinned_segment, Some([[10.0, 20.0], [110.0, 20.0]]));

        s.set_pinned_segment(None);
        assert_eq!(
            s.store
                .document
                .elements
                .iter()
                .find(|e| e.id == "a")
                .unwrap()
                .style
                .pinned_segment,
            None
        );
    }

    #[test]
    fn editing_a_selection_with_a_connector_tool_also_updates_defaults() {
        let mut s = state();
        let mut arrow = Element::new("arrow", 100.0, 100.0);
        arrow.id = "a".into();
        s.store.document.elements.push(arrow);
        s.selected = vec!["a".into()];
        s.tool = Tool::Arrow;

        s.set_smart_grid(true);
        s.set_grid_step(12.0);
        s.set_line_spacing(20.0);
        s.set_clearance(28.0);
        s.set_avoid_crossings(false);
        s.set_line_jump(LineJump::Bridge);
        s.set_corner_radius(8.0);
        assert!(s.defaults.smart_grid);
        assert_eq!(s.defaults.route, Route::Elbow);
        assert_eq!(s.defaults.grid_step, 12.0);
        assert_eq!(s.defaults.line_spacing, 20.0);
        assert_eq!(s.defaults.clearance, 28.0);
        assert!(!s.defaults.avoid_crossings);
        assert_eq!(s.defaults.line_jump, LineJump::Bridge);
        assert_eq!(s.defaults.corner_radius, 8.0);
        assert_eq!(
            s.store.document.elements[0].style.route,
            Route::Elbow,
            "the selected connector also follows smart grid to elbow"
        );

        // A pin is specific to the connector and never becomes a default.
        s.set_pinned_segment(Some([[0.0, 0.0], [50.0, 0.0]]));
        let e = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "a")
            .unwrap();
        assert_eq!(e.style.pinned_segment, Some([[0.0, 0.0], [50.0, 0.0]]));
        let next = s.defaults.element("arrow", 300.0, 300.0);
        assert_eq!(next.style.pinned_segment, None);
    }

    #[test]
    fn smart_grid_values_are_mixed_across_a_mixed_selection_and_sliders_coalesce() {
        let mut s = state();
        let mut a = Element::new("arrow", 100.0, 100.0);
        a.id = "a".into();
        a.style.smart_grid = true;
        let mut b = Element::new("arrow", 200.0, 200.0);
        b.id = "b".into();
        s.store.document.elements.push(a);
        s.store.document.elements.push(b);
        s.selected = vec!["a".into(), "b".into()];
        assert!(matches!(
            s.style_value(|st| st.smart_grid, s.defaults.smart_grid),
            super::Mixed::Mixed
        ));

        // A slider drag previews and commits once when released.
        s.style_slider(Phase::Down, |st| st.grid_step = 8.0, |d| d.grid_step = 8.0);
        s.style_slider(
            Phase::Move,
            |st| st.grid_step = 16.0,
            |d| d.grid_step = 16.0,
        );
        s.style_slider(Phase::Up, |st| st.grid_step = 24.0, |d| d.grid_step = 24.0);
        assert!(
            s.store
                .document
                .elements
                .iter()
                .all(|e| e.style.grid_step == 24.0)
        );
        assert!(s.store.undo());
        assert!(
            s.store
                .document
                .elements
                .iter()
                .all(|e| e.style.grid_step == 0.0)
        );
    }

    #[test]
    fn invalid_values_are_clamped_or_ignored_before_they_reach_the_document() {
        let mut s = state();
        let mut arrow = Element::new("arrow", 100.0, 100.0);
        arrow.id = "a".into();
        s.store.document.elements.push(arrow);
        s.selected = vec!["a".into()];
        s.set_grid_step(-5.0);
        assert_eq!(s.store.document.elements[0].style.grid_step, 0.0);
        s.set_line_spacing(0.0);
        assert_eq!(s.store.document.elements[0].style.line_spacing, 1.0);
        s.set_clearance(-3.0);
        assert_eq!(s.store.document.elements[0].style.clearance, 0.0);
        s.set_corner_radius(f32::NAN);
        assert_eq!(s.store.document.elements[0].style.corner_radius, 12.0);
        s.set_grid_step(f32::INFINITY);
        assert_eq!(s.store.document.elements[0].style.grid_step, 0.0);
        s.set_pinned_segment(Some([[f32::NAN, 0.0], [1.0, 1.0]]));
        assert_eq!(s.store.document.elements[0].style.pinned_segment, None);
        assert!(s.store.document.validate().is_ok());
    }

    #[test]
    fn smart_grid_on_implies_elbow_and_off_collapses_stored_route_vertices() {
        let mut s = state();
        let mut arrow = Element::new("arrow", 100.0, 100.0);
        arrow.id = "a".into();
        arrow.x = 100.0;
        arrow.y = 100.0;
        arrow.w = 100.0;
        arrow.h = 50.0;
        arrow.points = vec![[0.0, 0.0], [50.0, 0.0], [100.0, 50.0]];
        s.store.document.elements.push(arrow);
        s.selected = vec!["a".into()];
        s.tool = Tool::Select;

        s.set_smart_grid(true);
        let e = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "a")
            .unwrap();
        assert!(e.style.smart_grid);
        assert_eq!(e.style.route, Route::Elbow, "smart grid implies elbow");

        // The router stores the resolved route as points. Turning smart grid off drops those
        // waypoints so the connector is a clean two-end geometry again.
        s.set_smart_grid(false);
        let e = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "a")
            .unwrap();
        assert!(!e.style.smart_grid);
        assert_eq!(e.style.route, Route::Elbow);
        assert_eq!(e.points.len(), 2);
    }

    #[test]
    fn set_route_straight_or_curved_clears_smart_grid_and_waypoints_on_selection() {
        let mut s = state();
        let mut arrow = Element::new("arrow", 100.0, 100.0);
        arrow.id = "a".into();
        arrow.x = 100.0;
        arrow.y = 100.0;
        arrow.w = 200.0;
        arrow.h = 100.0;
        arrow.points = vec![[0.0, 0.0], [80.0, 0.0], [80.0, 100.0], [200.0, 100.0]];
        arrow.style.route = Route::Elbow;
        arrow.style.smart_grid = true;
        arrow.style.pinned_segment = Some([[180.0, 200.0], [280.0, 200.0]]);
        s.store.document.elements.push(arrow);
        s.selected = vec!["a".into()];
        s.tool = Tool::Select;

        s.set_route(Route::Curved);
        let e = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "a")
            .unwrap();
        assert_eq!(e.style.route, Route::Curved);
        assert!(!e.style.smart_grid);
        assert_eq!(e.style.pinned_segment, None);
        assert_eq!(e.points, vec![[0.0, 0.0], [200.0, 100.0]]);
        let path = crate::geometry::arrow_points(&s.store.document, e);
        assert_eq!(path.first().copied(), Some([100.0, 100.0]));
        assert_eq!(path.last().copied(), Some([300.0, 200.0]));
        assert!(
            !s.defaults.smart_grid && s.defaults.route == Route::Straight,
            "the Select tool leaves the defaults alone"
        );

        // Switching back to straight starts from the two ends, not the old elbow vertices.
        s.set_route(Route::Straight);
        let e = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "a")
            .unwrap();
        assert_eq!(e.style.route, Route::Straight);
        assert!(!e.style.smart_grid);
        assert_eq!(e.points.len(), 2);
        assert_eq!(
            crate::geometry::connector_vertices(&s.store.document, e),
            vec![[100.0, 100.0], [300.0, 200.0]]
        );
    }

    #[test]
    fn route_and_smart_grid_changes_on_defaults_keep_the_invariant() {
        let mut s = state();
        s.tool = Tool::Arrow;
        s.set_smart_grid(true);
        assert!(s.defaults.smart_grid);
        assert_eq!(s.defaults.route, Route::Elbow);
        s.set_route(Route::Straight);
        assert!(!s.defaults.smart_grid);
        assert_eq!(s.defaults.route, Route::Straight);
        s.set_smart_grid(true);
        s.set_route(Route::Curved);
        assert!(!s.defaults.smart_grid);
        assert_eq!(s.defaults.route, Route::Curved);
        let line = s.defaults.element("line", 0.0, 0.0);
        assert!(!line.style.smart_grid);
        assert_eq!(line.style.route, Route::Curved);

        // Smart-grid defaults always create elbow connectors, even if the route field is stale.
        s.defaults.smart_grid = true;
        s.defaults.route = Route::Curved;
        let arrow = s.defaults.element("arrow", 0.0, 0.0);
        assert!(arrow.style.smart_grid);
        assert_eq!(arrow.style.route, Route::Elbow);
    }

    #[test]
    fn set_route_on_a_selection_with_a_connector_tool_also_clears_defaults_smart_grid() {
        let mut s = state();
        let mut arrow = Element::new("arrow", 100.0, 100.0);
        arrow.id = "a".into();
        s.store.document.elements.push(arrow);
        s.selected = vec!["a".into()];
        s.tool = Tool::Arrow;
        s.set_smart_grid(true);
        assert!(s.defaults.smart_grid);
        assert_eq!(s.defaults.route, Route::Elbow);

        s.set_route(Route::Curved);
        let e = &s.store.document.elements[0];
        assert_eq!(e.style.route, Route::Curved);
        assert!(!e.style.smart_grid);
        assert!(!s.defaults.smart_grid);
        assert_eq!(s.defaults.route, Route::Curved);
    }

    #[test]
    fn route_changes_preserve_manual_waypoints_on_a_mixed_selection() {
        let mut s = state();
        let mut smart = Element::new("arrow", 100.0, 100.0);
        smart.id = "smart".into();
        smart.x = 100.0;
        smart.y = 100.0;
        smart.w = 300.0;
        smart.h = 180.0;
        smart.points = vec![[0.0, 0.0], [60.0, 0.0], [60.0, 180.0], [300.0, 180.0]];
        smart.style.route = Route::Elbow;
        smart.style.smart_grid = true;
        smart.style.pinned_segment = Some([[160.0, 280.0], [260.0, 280.0]]);
        let manual_points = vec![[0.0, 0.0], [80.0, 20.0], [160.0, 40.0], [300.0, 180.0]];
        let mut manual = Element::new("arrow", 100.0, 100.0);
        manual.id = "manual".into();
        manual.x = 100.0;
        manual.y = 100.0;
        manual.w = 300.0;
        manual.h = 180.0;
        manual.points = manual_points.clone();
        manual.style.route = Route::Elbow;
        s.store.document.elements.push(smart);
        s.store.document.elements.push(manual);
        s.selected = vec!["smart".into(), "manual".into()];
        s.tool = Tool::Select;

        s.set_route(Route::Curved);
        let smart = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "smart")
            .unwrap();
        let manual = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "manual")
            .unwrap();
        assert_eq!(smart.style.route, Route::Curved);
        assert!(!smart.style.smart_grid);
        assert_eq!(smart.style.pinned_segment, None);
        assert_eq!(smart.points, vec![[0.0, 0.0], [300.0, 180.0]]);
        assert_eq!(manual.style.route, Route::Curved);
        assert!(!manual.style.smart_grid);
        assert_eq!(
            manual.points, manual_points,
            "manual via points survive a route change in a mixed selection"
        );

        s.set_route(Route::Straight);
        let manual = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "manual")
            .unwrap();
        assert_eq!(manual.style.route, Route::Straight);
        assert_eq!(manual.points, manual_points);
    }

    #[test]
    fn connector_controls_in_a_mixed_selection_leave_shapes_untouched() {
        let mut s = state();
        let mut arrow = Element::new("arrow", 100.0, 100.0);
        arrow.id = "a".into();
        arrow.x = 100.0;
        arrow.y = 100.0;
        arrow.w = 200.0;
        arrow.h = 100.0;
        arrow.points = vec![[0.0, 0.0], [80.0, 0.0], [80.0, 100.0], [200.0, 100.0]];
        arrow.style.route = Route::Elbow;
        arrow.style.smart_grid = true;
        arrow.style.pinned_segment = Some([[180.0, 200.0], [280.0, 200.0]]);
        let mut rect = Element::new("rect", 300.0, 100.0);
        rect.id = "r".into();
        rect.style.route = Route::Curved;
        rect.style.corner_radius = 7.0;
        rect.style.grid_step = 3.0;
        s.store.document.elements.push(arrow);
        s.store.document.elements.push(rect);
        s.selected = vec!["a".into(), "r".into()];
        s.tool = Tool::Select;

        assert!(matches!(
            s.style_value(|st| st.smart_grid, s.defaults.smart_grid),
            super::Mixed::Mixed
        ));
        assert_eq!(
            s.connector_style_value(|st| st.smart_grid, s.defaults.smart_grid),
            super::Mixed::Value(true),
            "connector controls read only the selected connectors"
        );

        s.set_smart_grid(false);
        s.connector_style_slider(Phase::Down, |st| st.grid_step = 8.0, |_| {});
        s.connector_style_slider(Phase::Up, |st| st.grid_step = 8.0, |_| {});
        let arrow = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "a")
            .unwrap();
        let rect = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "r")
            .unwrap();
        assert!(!arrow.style.smart_grid);
        assert_eq!(arrow.style.pinned_segment, None);
        assert_eq!(arrow.points, vec![[0.0, 0.0], [200.0, 100.0]]);
        assert_eq!(arrow.style.grid_step, 8.0);
        assert_eq!(rect.style.route, Route::Curved);
        assert_eq!(rect.style.corner_radius, 7.0);
        assert_eq!(rect.style.grid_step, 3.0);
        assert_eq!(rect.style.pinned_segment, None);
        assert_eq!(
            rect.author, None,
            "a shape in a mixed selection is not marked edited by connector controls"
        );
    }

    #[test]
    fn smart_grid_off_keeps_manual_waypoints_of_a_non_smart_connector() {
        let mut s = state();
        let manual_points = vec![[0.0, 0.0], [50.0, 0.0], [100.0, 50.0]];
        let mut arrow = Element::new("arrow", 100.0, 100.0);
        arrow.id = "a".into();
        arrow.x = 100.0;
        arrow.y = 100.0;
        arrow.w = 100.0;
        arrow.h = 50.0;
        arrow.points = manual_points.clone();
        arrow.style.route = Route::Straight;
        s.store.document.elements.push(arrow);
        s.selected = vec!["a".into()];

        s.set_smart_grid(false);
        let e = &s.store.document.elements[0];
        assert!(!e.style.smart_grid);
        assert_eq!(e.points, manual_points);
    }
}
