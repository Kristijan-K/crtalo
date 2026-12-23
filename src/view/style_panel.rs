//! The style panel (left): edits the selection, or the active tool's Defaults when nothing is
//! selected. One commit per change; width/opacity/corner-radius/angle sliders coalesce their
//! drag into a single commit.
use super::toolbar::icon;
use super::{Palette, button, panel, small};
use crate::app::style::Mixed;
use crate::app::{AppState, Popover, Tool};
use crate::scene::{
    Align, Arrowhead, Brush, Dash, ELBOW_CORNER_PRESETS, Effect, EffectKind, EffectTrigger,
    FillStyle, Flow, FlowDirection, FlowLook, Font, Hand, LineJump, Relation, Route,
};
use crate::shortcut_text::shortcut_label;
use rune::{Color, Cursor, El, LineCap, Phase, Shape, canvas, col, el, row, text, text_input};

const PANEL_W: f32 = 200.0;
/// Slider ranges for the connector smart-grid and elbow controls.
const GRID_STEP_MAX: f32 = 64.0;
const LINE_SPACING_MIN: f32 = 4.0;
const LINE_SPACING_MAX: f32 = 64.0;
const CLEARANCE_MAX: f32 = 96.0;
const ELBOW_RADIUS_MAX: f32 = 48.0;

pub(super) fn panel_width(scale: f32) -> f32 {
    (PANEL_W * scale).round().max(176.0)
}

pub(super) fn is_shown(s: &AppState) -> bool {
    let kinds = selected_kinds(s);
    wanted(s, &kinds).is_some()
}

fn track_width(p: &Palette) -> f32 {
    let panel_w = panel_width(p.scale);
    let pad = p.sp(12.0).max(8.0);
    (panel_w - pad * 2.0 - 4.0).max(120.0)
}

const AREA_KINDS: &[&str] = &[
    "rect",
    "ellipse",
    "diamond",
    "triangle",
    "sticky",
    "frame",
    "lane",
    "database",
    "table",
    "code",
    "markdown",
    "shape",
    "uml_class",
    "ui_button",
    "ui_input",
    "ui_card",
    "ui_modal",
    "ui_navbar",
];
const RADIUS_KINDS: &[&str] = &[
    "rect",
    "sticky",
    "frame",
    "image",
    "table",
    "code",
    "markdown",
    "uml_class",
    "ui_button",
    "ui_input",
    "ui_card",
    "ui_modal",
    "ui_navbar",
];
const LINE_KINDS: &[&str] = &["line", "arrow"];
const TEXT_KINDS: &[&str] = &["text"];

fn selected_kinds(s: &AppState) -> Vec<String> {
    s.store
        .document
        .elements
        .iter()
        .filter(|e| s.selected.contains(&e.id))
        .map(|e| e.kind.clone())
        .collect()
}

/// Whether a control group tied to `kinds` applies: nothing selected (editing Defaults, which
/// every tool shares) or at least one selected element is one of `kinds`.
fn applies(kinds: &[String], of: &[&str]) -> bool {
    kinds.is_empty() || kinds.iter().any(|k| of.contains(&k.as_str()))
}

fn section(p: &Palette, label: &str, body: El) -> El {
    col()
        .key(format!("style-section-{label}"))
        .gap(4.0)
        .w_full()
        .child(small(p, label))
        .child(body)
}

fn swatch(key: String, color: Color, active: bool, p: &Palette) -> El {
    el().key(key)
        .w(20.0)
        .h(20.0)
        .radius(6.0)
        .fill(color)
        .border(
            if active { 2.0 } else { 1.0 },
            if active { p.accent } else { p.border },
        )
        .focusable(true)
        .role("button")
}

fn auto_swatch(key: &str, active: bool, p: &Palette) -> El {
    let shape = rune::Shape::new()
        .view_box(20.0, 20.0)
        .fill(vec![[0.0, 0.0], [20.0, 0.0], [0.0, 20.0]], Color::BLACK)
        .fill(vec![[20.0, 0.0], [20.0, 20.0], [0.0, 20.0]], Color::WHITE);
    el().key(key.to_owned())
        .w(20.0)
        .h(20.0)
        .radius(6.0)
        .clip_rounded(6.0)
        .border(
            if active { 2.0 } else { 1.0 },
            if active { p.accent } else { p.border },
        )
        .focusable(true)
        .role("button")
        .label("Auto")
        .help("Auto — follows the theme")
        .child(canvas(shape).size(20.0, 20.0))
}

/// A square with a diagonal cross: the "No fill" swatch, for a shape with no fill at all.
fn none_swatch(key: String, active: bool, p: &Palette) -> El {
    let danger = p.danger;
    let shape = rune::Shape::new()
        .view_box(20.0, 20.0)
        .fill(
            vec![[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]],
            Color::WHITE,
        )
        .fill(
            vec![[2.3, 16.3], [3.7, 17.7], [17.7, 3.7], [16.3, 2.3]],
            danger,
        );
    el().key(key)
        .w(20.0)
        .h(20.0)
        .radius(6.0)
        .clip_rounded(6.0)
        .border(
            if active { 2.0 } else { 1.0 },
            if active { p.accent } else { p.border },
        )
        .focusable(true)
        .role("button")
        .label("No fill")
        .help(
            "No fill: the shape is see-through inside, and its colour is kept for when fill is on",
        )
        // Drawn inside the border, so the ring around an active swatch stays visible.
        .child(canvas(shape).size(16.0, 16.0))
}

/// The "No fill" swatch of a row: whether it is ringed, and what pressing it does.
type NoneSwatch = (bool, fn(&mut AppState));

/// A row of colour swatches, led by Auto and, when `none` is given, a "No fill" swatch that is
/// ringed when `active` and presses to `press`.
fn swatch_row(
    key: &'static str,
    colors: &[&str],
    current: Mixed<String>,
    p: &Palette,
    on: impl Fn(&mut AppState, &str) + Clone + 'static,
    none: Option<NoneSwatch>,
) -> El {
    let mut r = row().key(key).gap(4.0).flex_wrap();
    if let Some((active, press)) = none {
        r = r.child(none_swatch(format!("{key}-none"), active, p).on_press(press));
    }
    let on_auto = on.clone();
    r = r.child(
        auto_swatch("", current == Mixed::Value("auto".into()), p)
            .key(format!("{key}-auto"))
            .on_press(move |s: &mut AppState| on_auto(s, "auto")),
    );
    for color in colors {
        let active = current == Mixed::Value((*color).into());
        let on = on.clone();
        let c = (*color).to_owned();
        r = r.child(
            swatch(format!("{key}-{color}"), p_color(color), active, p)
                .label(color.to_string())
                .on_press(move |s: &mut AppState| on(s, &c)),
        );
    }
    r
}

fn p_color(hex: &str) -> Color {
    rune::color::hex(hex).unwrap_or(Color::BLACK)
}

/// A row of small text buttons for a document enum (`Brush::ALL`, `Hand::ALL`, ...).
fn choice_row<T: Copy + PartialEq + 'static>(
    key: &'static str,
    options: &'static [T],
    label: impl Fn(T) -> &'static str,
    current: Mixed<T>,
    p: &Palette,
    on: impl Fn(&mut AppState, T) + Clone + 'static,
) -> El {
    let mut r = row().key(key).gap(3.0).flex_wrap();
    for &opt in options {
        let active = current == Mixed::Value(opt);
        let on = on.clone();
        let text_label = label(opt);
        r = r.child(
            row()
                .key(format!("{key}-{text_label}"))
                .px(p.sp(8.0).max(5.0))
                .py(p.sp(5.0).max(3.0))
                .radius(p.sp(6.0).max(4.0))
                .fill(if active { p.wash } else { Color::TRANSPARENT })
                .role("button")
                .label(text_label)
                .focusable(true)
                .child(text(text_label).font(p.font_label()).color(if active {
                    p.accent
                } else {
                    p.ink
                }))
                .on_press(move |s: &mut AppState| on(s, opt)),
        );
    }
    r
}

/// The fonts side by side, each named in its own lettering so the button shows what it does. All
/// four fit one row, as the other choices do.
fn font_row(current: Mixed<Font>, p: &Palette) -> El {
    const GAP: f32 = 3.0;
    let width = ((track_width(p) - GAP * 3.0) / 4.0).floor();
    let mut r = row().key("font-choice").gap(GAP);
    for &font in Font::ALL {
        let active = current == Mixed::Value(font);
        let color = if active { p.accent } else { p.ink };
        let name = font.name();
        let sample = match font {
            Font::Hand => crate::render::text::lines(
                &[name.to_owned()],
                crate::render::text::Type {
                    font,
                    size: (15.0 * p.scale).max(12.0),
                    weight: 450.0,
                    italic: false,
                },
                color,
                Align::Center,
                width - 4.0,
                1.0,
            ),
            _ => text(name)
                .font(
                    rune::tok::TextStyle::new((13.0 * p.scale).max(10.5), 500.0)
                        .family(crate::app::text::font_family(font)),
                )
                .color(color),
        };
        r = r.child(
            row()
                .key(format!("font-choice-{name}"))
                .w(width)
                .h(p.sp(30.0).max(24.0))
                .center()
                .radius(6.0)
                .fill(if active { p.wash } else { Color::TRANSPARENT })
                .role("button")
                .label(name)
                .focusable(true)
                .help(font_tip(font))
                .child(sample)
                .on_press(move |s: &mut AppState| s.set_font(font)),
        );
    }
    r
}

/// What a font looks like, shown when the pointer rests on its button.
fn font_tip(font: Font) -> &'static str {
    match font {
        Font::Sans => "Sans: clean and easy to read",
        Font::Hand => "Hand: written with the pen, like a sketch",
        Font::Mono => "Mono: every letter the same width, for code",
        Font::Serif => "Serif: classic book type",
    }
}

/// What a brush is for, shown when the pointer rests on its button.
fn brush_tip(brush: Brush) -> Option<&'static str> {
    match brush {
        Brush::Pencil => Some("Light, grainy line; what is under it shows through"),
        Brush::Ink => Some("Solid line that tapers; drawn on top"),
        Brush::Marker => Some("Solid, even felt-tip line; drawn on top"),
        _ => None,
    }
}

/// A row of icon buttons (brush, hand, fill style). `tip` gives a longer explanation for an
/// option; without one the button's own name is the tooltip.
fn icon_choice_row<T: Copy + PartialEq + 'static>(
    key: &'static str,
    options: &'static [(T, &'static str, &'static str)],
    current: Mixed<T>,
    p: &Palette,
    tip: impl Fn(T) -> Option<&'static str>,
    on: impl Fn(&mut AppState, T) + Clone + 'static,
) -> El {
    let mut r = row().key(key).gap(p.sp(4.0).max(2.0));
    let btn_w = p.sp(32.0).max(26.0);
    let btn_h = p.sp(30.0).max(24.0);
    for (opt, glyph, name) in options {
        let active = current == Mixed::Value(*opt);
        let on = on.clone();
        let opt = *opt;
        let help = tip(opt).unwrap_or(*name);
        r = r.child(
            col()
                .key(format!("{key}-{name}"))
                .center()
                .w(btn_w)
                .h(btn_h)
                .radius(p.sp(6.0).max(4.0))
                .fill(if active { p.wash } else { Color::TRANSPARENT })
                .role("button")
                .label(*name)
                .focusable(true)
                .help(help)
                .child(icon(glyph, if active { p.accent } else { p.ink }))
                .on_press(move |s: &mut AppState| on(s, opt)),
        );
    }
    r
}

/// A track the user can click or drag anywhere along; `Phase::Up` is where the caller commits.
fn slider(
    key: impl Into<String>,
    frac: f32,
    p: &Palette,
    on: impl Fn(&mut AppState, Phase, f32) + 'static,
) -> El {
    let key: String = key.into();
    let frac = frac.clamp(0.0, 1.0);
    let track_w = track_width(p);
    let thumb_x = frac * (track_w - 14.0);
    el().key(key.clone())
        .w(track_w)
        .h(18.0)
        .focusable(true)
        .role("slider")
        .child(
            el().key(format!("{key}-rail"))
                .absolute(0.0, 7.0)
                .w(track_w)
                .h(4.0)
                .radius(2.0)
                .fill(p.border),
        )
        .child(
            el().key(format!("{key}-fill"))
                .absolute(0.0, 7.0)
                .w(thumb_x + 7.0)
                .h(4.0)
                .radius(2.0)
                .fill(p.accent),
        )
        .child(
            el().key(format!("{key}-thumb"))
                .absolute(thumb_x, 2.0)
                .w(14.0)
                .h(14.0)
                .radius(7.0)
                .fill(p.panel)
                .border(2.0, p.accent),
        )
        .on_drag(move |s: &mut AppState, d: &mut rune::Drag, _tx| {
            let frac = (d.x / d.w.max(1.0)).clamp(0.0, 1.0);
            on(s, d.phase, frac);
        })
}

/// Formats a world-unit setting for the panel, dropping a trailing `.0` on whole values.
fn px_text(value: f32) -> String {
    if (value - value.round()).abs() < 0.05 {
        format!("{:.0} px", value.round())
    } else {
        format!("{value:.1} px")
    }
}

/// A pill switch whose knob sits on the right when on.
fn switch(
    key: &'static str,
    label: &'static str,
    on: bool,
    p: &Palette,
    on_press: impl Fn(&mut AppState) + 'static,
) -> El {
    el().key(key)
        .w(34.0)
        .h(18.0)
        .radius(9.0)
        .fill(if on { p.accent } else { p.border })
        .cursor(Cursor::Pointer)
        .role("switch")
        .label(label)
        .help(format!("{label}: {}", if on { "on" } else { "off" }))
        .focusable(true)
        .child(
            el().key(format!("{key}-knob"))
                .absolute(if on { 18.0 } else { 2.0 }, 2.0)
                .w(14.0)
                .h(14.0)
                .radius(7.0)
                .fill(p.panel),
        )
        .on_press(move |s: &mut AppState| on_press(s))
}

/// A labelled switch row, the label on the left and the switch on the right.
fn toggle_row(
    key: &'static str,
    label: &'static str,
    on: bool,
    p: &Palette,
    on_press: impl Fn(&mut AppState) + 'static,
) -> El {
    row()
        .key(format!("{key}-row"))
        .gap(6.0)
        .items_center()
        .w_full()
        .child(small(p, label))
        .child(el().grow(1.0))
        .child(switch(key, label, on, p, on_press))
}

/// A labelled value line over a draggable slider, with the live value at the right.
fn slider_row(
    key: &'static str,
    label: &'static str,
    value: String,
    frac: f32,
    p: &Palette,
    on: impl Fn(&mut AppState, Phase, f32) + 'static,
) -> El {
    col()
        .key(format!("{key}-row"))
        .gap(2.0)
        .w_full()
        .child(
            row()
                .w_full()
                .gap(4.0)
                .items_center()
                .child(small(p, label))
                .child(el().grow(1.0))
                .child(small(p, value).key(format!("{key}-value"))),
        )
        .child(slider(format!("{key}-slider"), frac, p, on))
}

/// A tiny icon for one relation: its dash and the heads its preset puts at the start and end.
fn relation_icon(relation: Option<Relation>, color: Color) -> El {
    let (dash, tail, head) = match relation {
        Some(relation) => {
            let (dash, tail, head, _) = crate::uml::relation::preset(relation);
            (dash, tail, head)
        }
        None => (Dash::Solid, None, None),
    };
    let mut shape = Shape::new();
    let shaft = if dash == Dash::Solid {
        vec![vec![[3.0, 10.0], [18.0, 10.0]]]
    } else if dash == Dash::Dashed {
        vec![
            vec![[3.0, 10.0], [7.0, 10.0]],
            vec![[10.0, 10.0], [14.0, 10.0]],
            vec![[17.0, 10.0], [20.0, 10.0]],
        ]
    } else {
        vec![
            vec![[3.0, 10.0], [4.5, 10.0]],
            vec![[7.0, 10.0], [8.5, 10.0]],
            vec![[11.0, 10.0], [12.5, 10.0]],
            vec![[15.0, 10.0], [16.5, 10.0]],
            vec![[19.0, 10.0], [20.5, 10.0]],
        ]
    };
    for line in shaft {
        shape = shape.stroke(line, 1.5, color);
    }
    let diamond = |shape: Shape, cx: f32, filled: bool| {
        let pts = vec![[cx - 4.0, 10.0], [cx, 7.0], [cx + 4.0, 10.0], [cx, 13.0]];
        if filled {
            shape.fill(pts, color)
        } else {
            shape.stroke_with(pts, true, 1.4, LineCap::Round, color)
        }
    };
    if let Some(tail) = tail {
        shape = match tail {
            Arrowhead::DiamondOpen => diamond(shape, 6.5, false),
            Arrowhead::Diamond => diamond(shape, 6.5, true),
            _ => shape,
        };
    }
    if let Some(head) = head {
        shape = match head {
            Arrowhead::Arrow => shape
                .stroke(vec![[21.0, 10.0], [16.0, 7.5]], 1.4, color)
                .stroke(vec![[21.0, 10.0], [16.0, 12.5]], 1.4, color),
            Arrowhead::TriangleOpen => shape.stroke_with(
                vec![[21.0, 10.0], [14.5, 6.8], [14.5, 13.2]],
                true,
                1.4,
                LineCap::Round,
                color,
            ),
            _ => shape,
        };
    }
    canvas(shape).size(24.0, 20.0)
}

/// Whether every selected connector links two UML use-case shapes (include/extend come first
/// for those relationships, per `docs/next/uml.md` §5).
fn between_use_cases(s: &AppState) -> bool {
    let doc = &s.store.document;
    let is_use_case = |id: &str| {
        doc.elements
            .iter()
            .find(|e| e.id == id)
            .and_then(|e| e.stencil.as_ref())
            .is_some_and(|stencil| stencil.pack == "uml" && stencil.id == "use-case")
    };
    let mut any = false;
    for id in &s.selected {
        let Some(e) = doc.elements.iter().find(|e| &e.id == id) else {
            continue;
        };
        if !crate::geometry::is_connector(e) {
            continue;
        }
        any = true;
        let Some(bindings) = e.bindings.as_ref() else {
            return false;
        };
        let (Some(start), Some(end)) = (bindings.start_id.as_deref(), bindings.end_id.as_deref())
        else {
            return false;
        };
        if !is_use_case(start) || !is_use_case(end) {
            return false;
        }
    }
    any
}

/// The relation picker's button order.
fn relation_order(s: &AppState) -> Vec<Relation> {
    if between_use_cases(s) {
        let mut order = vec![Relation::Include, Relation::Extend];
        order.extend(
            Relation::ALL
                .iter()
                .copied()
                .filter(|r| !matches!(r, Relation::Include | Relation::Extend)),
        );
        order
    } else {
        Relation::ALL.to_vec()
    }
}

/// The compact picker of the ten UML relationships plus None, as icon buttons.
fn relation_choice(s: &AppState, current: Mixed<Option<Relation>>, p: &Palette) -> El {
    let mut r = row().key("relation-choice").gap(2.0).flex_wrap();
    let none_active = current == Mixed::Value(None);
    r = r.child(
        row()
            .key("relation-choice-none")
            .center()
            .w(p.sp(26.0).max(22.0))
            .h(p.sp(22.0).max(18.0))
            .radius(p.sp(5.0).max(4.0))
            .fill(if none_active {
                p.wash
            } else {
                Color::TRANSPARENT
            })
            .role("button")
            .label("No relationship")
            .focusable(true)
            .help("No relationship — keep the style without a meaning")
            .child(relation_icon(
                None,
                if none_active { p.accent } else { p.ink },
            ))
            .on_press(|s: &mut AppState| s.set_relation(None)),
    );
    for relation in relation_order(s) {
        let active = current == Mixed::Value(Some(relation));
        let color = if active { p.accent } else { p.ink };
        let title = crate::uml::relation::title(relation);
        r = r.child(
            row()
                .key(format!("relation-choice-{}", relation.name()))
                .center()
                .w(p.sp(26.0).max(22.0))
                .h(p.sp(22.0).max(18.0))
                .radius(p.sp(5.0).max(4.0))
                .fill(if active { p.wash } else { Color::TRANSPARENT })
                .role("button")
                .label(title)
                .focusable(true)
                .help(crate::uml::relation::hint(relation))
                .child(relation_icon(Some(relation), color))
                .on_press(move |s: &mut AppState| s.set_relation(Some(relation))),
        );
    }
    r
}

/// A connector Start text or End text field in the style panel.
fn connector_label_field(
    key: &'static str,
    title: &'static str,
    edit: &rune::TextEdit,
    p: &Palette,
    start: bool,
) -> El {
    row()
        .key(format!("{key}-row"))
        .gap(6.0)
        .items_center()
        .w_full()
        .child(small(p, title))
        .child(el().grow(1.0))
        .child(
            text_input(edit, p.font_label())
                .key(key)
                .label(title)
                .single_line()
                .placeholder("—", p.muted)
                .color(p.ink)
                .caret(p.accent, p.wash)
                .w(p.sp(84.0).max(64.0))
                .h(p.sp(24.0).max(20.0))
                .padding(p.sp(5.0).max(3.0))
                .radius(p.sp(6.0).max(4.0))
                .fill(p.wash)
                .border(1.0, p.border)
                .on_submit(move |s: &mut AppState, _| s.apply_connector_label(start))
                .on_edit(move |s: &mut AppState| {
                    if start {
                        s.connector_label_edits.start.get_mut()
                    } else {
                        s.connector_label_edits.end.get_mut()
                    }
                }),
        )
}

/// The UML relationship picker and the two end-text fields for connectors.
fn relationship_section(s: &AppState, p: &Palette) -> El {
    let relation = s.relation_value();
    let start = s.connector_label_edits.start.borrow();
    let end = s.connector_label_edits.end.borrow();
    let body = col()
        .gap(5.0)
        .w_full()
        .child(relation_choice(s, relation, p))
        .child(connector_label_field(
            "style-end-start",
            "Start text",
            &start,
            p,
            true,
        ))
        .child(connector_label_field(
            "style-end-end",
            "End text",
            &end,
            p,
            false,
        ));
    section(p, "RELATIONSHIP", body)
}

/// The smart-grid routing controls for connectors: the switch, grid step, line spacing, clearance,
/// crossing avoidance and how a crossing is drawn. They edit the selection, or the connector
/// defaults when nothing is selected, exactly as the other style rows do.
fn smart_grid_section(s: &AppState, p: &Palette) -> El {
    let d = &s.defaults;
    let smart_grid = s.connector_style_value(|st| st.smart_grid, d.smart_grid);
    let avoid = s.connector_style_value(|st| st.avoid_crossings, d.avoid_crossings);
    let jump = s.connector_style_value(|st| st.line_jump, d.line_jump);
    let step = match s.connector_style_value(|st| st.grid_step.to_bits(), d.grid_step.to_bits()) {
        Mixed::Value(bits) => f32::from_bits(bits),
        Mixed::Mixed => d.grid_step,
    };
    let spacing =
        match s.connector_style_value(|st| st.line_spacing.to_bits(), d.line_spacing.to_bits()) {
            Mixed::Value(bits) => f32::from_bits(bits),
            Mixed::Mixed => d.line_spacing,
        };
    let clearance =
        match s.connector_style_value(|st| st.clearance.to_bits(), d.clearance.to_bits()) {
            Mixed::Value(bits) => f32::from_bits(bits),
            Mixed::Mixed => d.clearance,
        };
    let step_text = px_text(if step > 0.0 {
        step
    } else {
        s.store.document.meta.grid_size
    });
    let body = col()
        .key("smart-grid-controls")
        .gap(7.0)
        .w_full()
        .child(toggle_row(
            "smart-grid-toggle",
            "Smart grid",
            smart_grid == Mixed::Value(true),
            p,
            |s: &mut AppState| {
                let on = s.connector_style_value(|st| st.smart_grid, s.defaults.smart_grid)
                    == Mixed::Value(true);
                s.set_smart_grid(!on);
            },
        ))
        .child(slider_row(
            "grid-step",
            "Grid step",
            step_text,
            step / GRID_STEP_MAX,
            p,
            |s, phase, frac| {
                let step = (frac * GRID_STEP_MAX).round();
                s.connector_style_slider(
                    phase,
                    move |st| st.grid_step = step,
                    move |d| d.grid_step = step,
                );
            },
        ))
        .child(slider_row(
            "line-spacing",
            "Line spacing",
            px_text(spacing),
            (spacing - LINE_SPACING_MIN) / (LINE_SPACING_MAX - LINE_SPACING_MIN),
            p,
            |s, phase, frac| {
                let spacing =
                    (LINE_SPACING_MIN + frac * (LINE_SPACING_MAX - LINE_SPACING_MIN)).round();
                s.connector_style_slider(
                    phase,
                    move |st| st.line_spacing = spacing,
                    move |d| d.line_spacing = spacing,
                );
            },
        ))
        .child(slider_row(
            "clearance",
            "Clearance",
            px_text(clearance),
            clearance / CLEARANCE_MAX,
            p,
            |s, phase, frac| {
                let clearance = (frac * CLEARANCE_MAX).round();
                s.connector_style_slider(
                    phase,
                    move |st| st.clearance = clearance,
                    move |d| d.clearance = clearance,
                );
            },
        ))
        .child(toggle_row(
            "avoid-crossings-toggle",
            "Avoid crossings",
            avoid == Mixed::Value(true),
            p,
            |s: &mut AppState| {
                let on = s
                    .connector_style_value(|st| st.avoid_crossings, s.defaults.avoid_crossings)
                    == Mixed::Value(true);
                s.set_avoid_crossings(!on);
            },
        ))
        .child(
            col()
                .key("line-jump-row")
                .gap(3.0)
                .w_full()
                .child(small(p, "If lines cross"))
                .child(line_jump_choice(jump, p)),
        );
    section(p, "SMART GRID", body)
}

/// The "If lines cross" choices: None, Bridge and Gap. Keys stay the enum names (lowercase),
/// while the buttons read as words.
fn line_jump_choice(current: Mixed<LineJump>, p: &Palette) -> El {
    let mut r = row().key("line-jump-choice").gap(3.0).flex_wrap();
    for &jump in LineJump::ALL {
        let active = current == Mixed::Value(jump);
        let slug = jump.name();
        let shown = match jump {
            LineJump::None => "None",
            LineJump::Bridge => "Bridge",
            LineJump::Gap => "Gap",
        };
        r = r.child(
            row()
                .key(format!("line-jump-choice-{slug}"))
                .px(p.sp(8.0).max(5.0))
                .py(p.sp(5.0).max(3.0))
                .radius(p.sp(6.0).max(4.0))
                .fill(if active { p.wash } else { Color::TRANSPARENT })
                .role("button")
                .label(shown)
                .focusable(true)
                .child(text(shown).font(p.font_label()).color(if active {
                    p.accent
                } else {
                    p.ink
                }))
                .on_press(move |s: &mut AppState| s.set_line_jump(jump)),
        );
    }
    r
}

/// A tiny visual for one flow look, drawn in the style panel.
fn flow_look_icon(look: Option<FlowLook>, color: Color) -> El {
    let mut shape = Shape::new();
    let dot = |shape: Shape, x: f32, y: f32, r: f32| {
        shape.fill(crate::geometry::ellipse([x, y], [r, r], 0.08), color)
    };
    match look {
        None => {
            shape = shape.line([4.0, 16.0], [16.0, 4.0], 1.6, LineCap::Round, color);
            shape = shape.line(
                [4.5, 10.0],
                [15.5, 10.0],
                1.2,
                LineCap::Round,
                color.alpha(0.45),
            );
        }
        Some(FlowLook::Dots) => {
            shape = dot(shape, 5.0, 10.0, 1.7);
            shape = dot(shape, 10.0, 10.0, 1.7);
            shape = dot(shape, 15.0, 10.0, 1.7);
        }
        Some(FlowLook::Dashes) => {
            shape = shape.line([3.5, 10.0], [7.5, 10.0], 2.0, LineCap::Round, color);
            shape = shape.line([9.5, 10.0], [13.5, 10.0], 2.0, LineCap::Round, color);
            shape = shape.line([15.5, 10.0], [18.5, 10.0], 2.0, LineCap::Round, color);
        }
        Some(FlowLook::Comet) => {
            shape = dot(shape, 6.0, 10.0, 1.0);
            shape = dot(shape, 10.0, 10.0, 1.5);
            shape = dot(shape, 13.5, 10.0, 2.0);
            shape = dot(shape, 16.5, 10.0, 2.6);
        }
        Some(FlowLook::Pulse) => {
            shape = shape.stroke_with(
                crate::geometry::ellipse([10.0, 10.0], [5.5, 5.5], 0.1),
                true,
                1.6,
                LineCap::Round,
                color,
            );
            shape = dot(shape, 10.0, 10.0, 1.8);
        }
        Some(FlowLook::Surge) => {
            shape = shape.stroke_with(
                vec![
                    [3.0, 10.0],
                    [6.5, 6.5],
                    [10.0, 10.0],
                    [13.5, 13.5],
                    [17.0, 10.0],
                ],
                false,
                2.0,
                LineCap::Round,
                color,
            );
        }
        Some(FlowLook::Beam) => {
            shape = shape.fill(
                vec![[3.0, 10.0], [16.5, 6.5], [17.5, 10.0], [16.5, 13.5]],
                color,
            );
        }
        Some(FlowLook::Chevrons) => {
            shape = shape.stroke_with(
                vec![[4.0, 6.0], [8.5, 10.0], [4.0, 14.0]],
                false,
                1.8,
                LineCap::Round,
                color,
            );
            shape = shape.stroke_with(
                vec![[11.0, 6.0], [15.5, 10.0], [11.0, 14.0]],
                false,
                1.8,
                LineCap::Round,
                color,
            );
        }
        Some(FlowLook::Tracer) => {
            shape = shape.line(
                [3.0, 10.0],
                [17.0, 10.0],
                1.1,
                LineCap::Round,
                color.alpha(0.35),
            );
            shape = shape.line([6.5, 10.0], [14.5, 10.0], 2.6, LineCap::Round, color);
        }
        Some(FlowLook::Glow) => {
            shape = shape.fill(
                crate::geometry::ellipse([10.0, 10.0], [6.5, 6.5], 0.08),
                color.alpha(0.22),
            );
            shape = shape.fill(
                crate::geometry::ellipse([10.0, 10.0], [4.2, 4.2], 0.08),
                color.alpha(0.45),
            );
            shape = dot(shape, 10.0, 10.0, 2.2);
        }
    }
    canvas(shape).size(20.0, 20.0)
}

/// The 2x5 grid of flow choices:
/// Row 1: Off, Dots, Dashes, Comet, Pulse
/// Row 2: Surge, Beam, Chevrons, Tracer, Glow
fn flow_look_row(current: Mixed<Option<FlowLook>>, p: &Palette) -> El {
    const ROWS: [[Option<FlowLook>; 5]; 2] = [
        [
            None,
            Some(FlowLook::Dots),
            Some(FlowLook::Dashes),
            Some(FlowLook::Comet),
            Some(FlowLook::Pulse),
        ],
        [
            Some(FlowLook::Surge),
            Some(FlowLook::Beam),
            Some(FlowLook::Chevrons),
            Some(FlowLook::Tracer),
            Some(FlowLook::Glow),
        ],
    ];
    let mut grid = col().key("style-flow-choice").gap(3.0);
    for choices in ROWS {
        let mut buttons = row().gap(3.0);
        for choice in choices {
            let active = current == Mixed::Value(choice);
            let slug = choice.map(FlowLook::name).unwrap_or("off");
            let label = match choice {
                None => "Off",
                Some(FlowLook::Dots) => "Dots",
                Some(FlowLook::Dashes) => "Dashes",
                Some(FlowLook::Comet) => "Comet",
                Some(FlowLook::Pulse) => "Pulse",
                Some(FlowLook::Surge) => "Surge",
                Some(FlowLook::Beam) => "Beam",
                Some(FlowLook::Chevrons) => "Chevrons",
                Some(FlowLook::Tracer) => "Tracer",
                Some(FlowLook::Glow) => "Glow",
            };
            let help = match choice {
                None => "No flow on this connector",
                Some(FlowLook::Dots) => "Dots travel along the connector",
                Some(FlowLook::Dashes) => "Short dashes travel along the connector",
                Some(FlowLook::Comet) => "A comet head with a trailing tail",
                Some(FlowLook::Pulse) => "One pulse traverses the connector and pauses",
                Some(FlowLook::Surge) => "Variable-width traveling ribbon",
                Some(FlowLook::Beam) => "Curve-following tapered beam",
                Some(FlowLook::Chevrons) => "Directional chevrons aligned to the path",
                Some(FlowLook::Tracer) => "Draw-and-erase lit segment",
                Some(FlowLook::Glow) => "Multi-layer translucent halo pulse",
            };
            buttons = buttons.child(
                col()
                    .key(format!("style-flow-{slug}"))
                    .center()
                    .w(p.sp(28.0).max(24.0))
                    .h(p.sp(28.0).max(24.0))
                    .radius(p.sp(6.0).max(4.0))
                    .fill(if active { p.wash } else { Color::TRANSPARENT })
                    .role("button")
                    .label(label)
                    .help(help)
                    .focusable(true)
                    .child(flow_look_icon(
                        choice,
                        if active { p.accent } else { p.ink },
                    ))
                    .on_press(move |s: &mut AppState| s.set_flow_look(choice)),
            );
        }
        grid = grid.child(buttons);
    }
    grid
}

/// Direction chips: forward, reverse or both ways.
fn flow_direction_row(current: Mixed<FlowDirection>, p: &Palette) -> El {
    let choices = [
        (FlowDirection::Forward, "→", "Forward"),
        (FlowDirection::Reverse, "←", "Reverse"),
        (FlowDirection::Both, "↔", "Both"),
    ];
    let mut buttons = row().key("style-flow-dir").gap(3.0);
    for (direction, glyph, label) in choices {
        let active = current == Mixed::Value(direction);
        let slug = direction.name();
        buttons = buttons.child(
            row()
                .key(format!("style-flow-dir-{slug}"))
                .center()
                .w(p.sp(30.0).max(26.0))
                .h(p.sp(24.0).max(20.0))
                .radius(p.sp(6.0).max(4.0))
                .fill(if active { p.wash } else { Color::TRANSPARENT })
                .role("button")
                .label(label)
                .help(format!("{label} flow"))
                .focusable(true)
                .child(text(glyph).font(p.font_label()).color(if active {
                    p.accent
                } else {
                    p.ink
                }))
                .on_press(move |s: &mut AppState| s.set_flow_direction(direction)),
        );
    }
    buttons
}

/// Speed preset chips and the custom speed slider.
fn flow_speed_row(speed: f32, p: &Palette) -> El {
    let presets = [
        ("slow", 40.0, "Slow", "40"),
        ("normal", 90.0, "Normal", "90"),
        ("fast", 200.0, "Fast", "200"),
    ];
    let mut buttons = row().key("style-flow-speed").gap(3.0);
    for (slug, value, name, number) in presets {
        let active = (speed - value).abs() < 0.5;
        let label = format!("{name} {number}");
        let color = if active { p.accent } else { p.ink };
        buttons = buttons.child(
            col()
                .key(format!("style-flow-speed-{slug}"))
                .center()
                .gap(0.0)
                .px(p.sp(7.0).max(4.0))
                .py(p.sp(3.0).max(2.0))
                .radius(p.sp(6.0).max(4.0))
                .fill(if active { p.wash } else { Color::TRANSPARENT })
                .role("button")
                .label(label.clone())
                .help(format!("{label} world units per second"))
                .focusable(true)
                .child(small(p, name).color(color))
                .child(text(number).font(rune::tok::type_::LABEL).color(color))
                .on_press(move |s: &mut AppState| s.set_flow_speed(value)),
        );
    }
    buttons
}

/// The flow controls for selected connectors (or new connectors when nothing is selected).
fn flow_section(s: &AppState, p: &Palette, palette_colors: &[&str]) -> El {
    let look = s.connector_style_value(
        |st| st.flow.as_ref().map(|flow| flow.look),
        s.defaults.flow.as_ref().map(|flow| flow.look),
    );
    let mut body = col().gap(6.0).w_full().child(flow_look_row(look, p));
    let on = !matches!(look, Mixed::Value(None));
    if on {
        let direction = s.connector_style_value(
            |st| {
                st.flow
                    .as_ref()
                    .map(|flow| flow.direction)
                    .unwrap_or_default()
            },
            s.defaults
                .flow
                .as_ref()
                .map(|flow| flow.direction)
                .unwrap_or_default(),
        );
        let speed = match s.connector_style_value(
            |st| {
                st.flow
                    .as_ref()
                    .map(|flow| flow.speed.to_bits())
                    .unwrap_or_else(|| Flow::default().speed.to_bits())
            },
            s.defaults
                .flow
                .as_ref()
                .map(|flow| flow.speed.to_bits())
                .unwrap_or_else(|| Flow::default().speed.to_bits()),
        ) {
            Mixed::Value(bits) => f32::from_bits(bits),
            Mixed::Mixed => Flow::default().speed,
        };
        let colour = s.connector_style_value(
            |st| {
                st.flow
                    .as_ref()
                    .and_then(|flow| flow.color.clone())
                    .unwrap_or_else(|| "auto".into())
            },
            s.defaults
                .flow
                .as_ref()
                .and_then(|flow| flow.color.clone())
                .unwrap_or_else(|| "auto".into()),
        );
        let size = match s.connector_style_value(
            |st| {
                st.flow
                    .as_ref()
                    .map(|flow| flow.size.to_bits())
                    .unwrap_or_else(|| Flow::default().size.to_bits())
            },
            s.defaults
                .flow
                .as_ref()
                .map(|flow| flow.size.to_bits())
                .unwrap_or_else(|| Flow::default().size.to_bits()),
        ) {
            Mixed::Value(bits) => f32::from_bits(bits),
            Mixed::Mixed => Flow::default().size,
        };
        let width_pulse = match s.connector_style_value(
            |st| {
                st.flow
                    .as_ref()
                    .map(|flow| flow.width_pulse.to_bits())
                    .unwrap_or_else(|| Flow::default().width_pulse.to_bits())
            },
            s.defaults
                .flow
                .as_ref()
                .map(|flow| flow.width_pulse.to_bits())
                .unwrap_or_else(|| Flow::default().width_pulse.to_bits()),
        ) {
            Mixed::Value(bits) => f32::from_bits(bits),
            Mixed::Mixed => Flow::default().width_pulse,
        };
        let end_colour = s.connector_style_value(
            |st| {
                st.flow
                    .as_ref()
                    .and_then(|flow| flow.end_color.clone())
                    .unwrap_or_else(|| "auto".into())
            },
            s.defaults
                .flow
                .as_ref()
                .and_then(|flow| flow.end_color.clone())
                .unwrap_or_else(|| "auto".into()),
        );
        let flow_invalid = hex_invalid(&s.flow_hex.borrow());
        body = body
            .child(flow_direction_row(direction, p))
            .child(flow_speed_row(speed, p))
            .child(slider_row(
                "flow-speed",
                "Speed",
                format!("{speed:.0}"),
                ((speed - 5.0) / 995.0).clamp(0.0, 1.0),
                p,
                |s, phase, frac| {
                    let speed = 5.0 + frac * 995.0;
                    s.connector_style_slider(
                        phase,
                        move |st| {
                            if let Some(flow) = &mut st.flow {
                                flow.speed = speed;
                            }
                        },
                        move |defaults| {
                            if let Some(flow) = &mut defaults.flow {
                                flow.speed = speed;
                            }
                        },
                    );
                },
            ))
            .child(slider_row(
                "flow-size",
                "Size",
                format!("{size:.1}×"),
                ((size - 1.0) / 5.0).clamp(0.0, 1.0),
                p,
                |s, phase, frac| {
                    let size = (1.0 + frac * 5.0).clamp(1.0, 6.0);
                    s.connector_style_slider(
                        phase,
                        move |st| {
                            if let Some(flow) = &mut st.flow {
                                flow.size = size;
                            }
                        },
                        move |defaults| {
                            if let Some(flow) = &mut defaults.flow {
                                flow.size = size;
                            }
                        },
                    );
                },
            ))
            .child(slider_row(
                "style-flow-width-pulse",
                "Width pulse",
                format!("{:.0}%", width_pulse.clamp(0.0, 1.0) * 100.0),
                width_pulse.clamp(0.0, 1.0),
                p,
                |s, phase, frac| {
                    let pulse = frac.clamp(0.0, 1.0);
                    s.connector_style_slider(
                        phase,
                        move |st| {
                            if let Some(flow) = &mut st.flow {
                                flow.width_pulse = pulse;
                            }
                        },
                        move |defaults| {
                            if let Some(flow) = &mut defaults.flow {
                                flow.width_pulse = pulse;
                            }
                        },
                    );
                },
            ))
            .child(
                col()
                    .key("flow-colour")
                    .gap(3.0)
                    .w_full()
                    .child(small(p, "Colour"))
                    .child(swatch_row(
                        "flow-colour-swatches",
                        palette_colors,
                        colour,
                        p,
                        |s, colour| s.set_flow_color(colour),
                        None,
                    ))
                    .child(
                        row().key("flow-hex-row").gap(6.0).items_center().child(
                            hex_field("flow-hex", &s.flow_hex.borrow(), p, flow_invalid)
                                .on_submit(|s: &mut AppState, _| s.apply_flow_hex())
                                .on_edit(|s: &mut AppState| s.flow_hex.get_mut()),
                        ),
                    ),
            )
            .child(
                col()
                    .key("style-flow-end-color")
                    .gap(3.0)
                    .w_full()
                    .child(small(p, "End colour"))
                    .child(swatch_row(
                        "flow-end-colour-swatches",
                        palette_colors,
                        end_colour,
                        p,
                        |s, colour| {
                            let val = if colour == "auto" {
                                None
                            } else {
                                Some(colour.to_owned())
                            };
                            s.set_flow_end_color(val);
                        },
                        None,
                    )),
            );
    }
    section(p, "FLOW", body)
}

/// A tiny visual for one element effect kind, drawn in the style panel.
fn effect_icon(kind: Option<EffectKind>, color: Color) -> El {
    let mut shape = Shape::new();
    let dot = |shape: Shape, x: f32, y: f32, r: f32| {
        shape.fill(crate::geometry::ellipse([x, y], [r, r], 0.08), color)
    };
    match kind {
        None => {
            shape = shape.line([4.0, 16.0], [16.0, 4.0], 1.6, LineCap::Round, color);
            shape = shape.stroke_with(
                crate::geometry::ellipse([10.0, 10.0], [5.5, 5.5], 0.1),
                true,
                1.2,
                LineCap::Round,
                color.alpha(0.4),
            );
        }
        Some(EffectKind::Glow) => {
            shape = shape.fill(
                crate::geometry::ellipse([10.0, 10.0], [6.8, 6.8], 0.08),
                color.alpha(0.22),
            );
            shape = shape.fill(
                crate::geometry::ellipse([10.0, 10.0], [4.3, 4.3], 0.08),
                color.alpha(0.48),
            );
            shape = dot(shape, 10.0, 10.0, 2.2);
        }
        Some(EffectKind::Orbit) => {
            shape = shape.stroke_with(
                crate::geometry::ellipse([10.0, 10.0], [6.0, 4.5], 0.1),
                true,
                1.3,
                LineCap::Round,
                color.alpha(0.45),
            );
            shape = dot(shape, 15.2, 8.0, 2.2);
        }
        Some(EffectKind::Ripple) => {
            shape = shape.stroke_with(
                crate::geometry::ellipse([10.0, 10.0], [6.8, 6.8], 0.1),
                true,
                1.1,
                LineCap::Round,
                color.alpha(0.45),
            );
            shape = shape.stroke_with(
                crate::geometry::ellipse([10.0, 10.0], [4.0, 4.0], 0.1),
                true,
                1.4,
                LineCap::Round,
                color,
            );
            shape = dot(shape, 10.0, 10.0, 1.4);
        }
        Some(EffectKind::Sheen) => {
            shape = shape.stroke_with(
                vec![[4.0, 5.0], [16.0, 5.0], [16.0, 15.0], [4.0, 15.0]],
                true,
                1.2,
                LineCap::Round,
                color.alpha(0.45),
            );
            shape = shape.fill(
                vec![[8.0, 5.0], [12.0, 5.0], [9.5, 15.0], [5.5, 15.0]],
                color.alpha(0.7),
            );
        }
        Some(EffectKind::Highlight) => {
            shape = shape.fill(
                vec![[3.5, 7.5], [16.5, 7.5], [16.5, 13.0], [3.5, 13.0]],
                color.alpha(0.4),
            );
            shape = shape.line([5.0, 10.2], [15.0, 10.2], 1.6, LineCap::Round, color);
        }
        Some(EffectKind::Trace) => {
            shape = shape.stroke_with(
                vec![
                    [4.0, 14.0],
                    [7.5, 6.5],
                    [11.5, 13.0],
                    [14.5, 7.5],
                ],
                false,
                1.7,
                LineCap::Round,
                color,
            );
            shape = dot(shape, 14.5, 7.5, 2.0);
        }
        Some(EffectKind::Vortex) => {
            shape = shape.stroke_with(
                crate::geometry::ellipse([10.0, 10.0], [5.8, 5.8], 0.12),
                true,
                1.5,
                LineCap::Round,
                color.alpha(0.35),
            );
            shape = shape.stroke_with(
                vec![[10.0, 4.2], [14.5, 6.5], [15.5, 11.0]],
                false,
                2.2,
                LineCap::Round,
                color,
            );
        }
        Some(EffectKind::Boil) => {
            shape = shape.stroke_with(
                vec![
                    [4.0, 10.0],
                    [6.5, 7.0],
                    [9.5, 12.5],
                    [12.5, 7.5],
                    [16.0, 10.5],
                ],
                false,
                1.7,
                LineCap::Round,
                color,
            );
        }
        Some(EffectKind::Breathe) => {
            shape = shape.fill(
                crate::geometry::ellipse([10.0, 10.0], [5.8, 5.8], 0.08),
                color.alpha(0.3),
            );
            shape = shape.stroke_with(
                crate::geometry::ellipse([10.0, 10.0], [3.5, 3.5], 0.1),
                true,
                1.6,
                LineCap::Round,
                color,
            );
        }
        Some(EffectKind::Float) => {
            shape = shape.fill(
                crate::geometry::ellipse([10.0, 8.0], [4.2, 3.2], 0.08),
                color,
            );
            shape = shape.line(
                [6.5, 14.5],
                [13.5, 14.5],
                1.6,
                LineCap::Round,
                color.alpha(0.45),
            );
        }
    }
    canvas(shape).size(20.0, 20.0)
}

fn effect_kind_label(kind: Option<EffectKind>) -> (&'static str, &'static str) {
    match kind {
        None => ("Off", "No effect on this element"),
        Some(EffectKind::Glow) => ("Glow", "Breathing multi-layer halo"),
        Some(EffectKind::Orbit) => ("Orbit", "Comet orbiting the outline"),
        Some(EffectKind::Ripple) => ("Ripple", "Expanding concentric rings"),
        Some(EffectKind::Sheen) => ("Sheen", "Diagonal specular sweep"),
        Some(EffectKind::Highlight) => ("Highlight", "Marker wipe across bounds"),
        Some(EffectKind::Trace) => ("Trace", "Continuous self-drawing loop"),
        Some(EffectKind::Vortex) => ("Vortex", "Chasing lit window along paths"),
        Some(EffectKind::Boil) => ("Boil", "Hand-drawn living-ink wiggle"),
        Some(EffectKind::Breathe) => ("Breathe", "Subtle scale pulse"),
        Some(EffectKind::Float) => ("Float", "Gentle vertical hover"),
    }
}

/// 2-row icon choice grid for element effects:
/// Row 1: Off, Glow, Orbit, Ripple, Sheen, Highlight
/// Row 2: Trace, Vortex, Boil, Breathe, Float
fn effect_kind_grid(current: Mixed<Option<EffectKind>>, p: &Palette) -> El {
    const ROW1: [Option<EffectKind>; 6] = [
        None,
        Some(EffectKind::Glow),
        Some(EffectKind::Orbit),
        Some(EffectKind::Ripple),
        Some(EffectKind::Sheen),
        Some(EffectKind::Highlight),
    ];
    const ROW2: [Option<EffectKind>; 5] = [
        Some(EffectKind::Trace),
        Some(EffectKind::Vortex),
        Some(EffectKind::Boil),
        Some(EffectKind::Breathe),
        Some(EffectKind::Float),
    ];
    let make_row = |choices: &[Option<EffectKind>]| {
        let mut buttons = row().gap(3.0);
        for &choice in choices {
            let active = current == Mixed::Value(choice);
            let slug = choice.map(EffectKind::name).unwrap_or("off");
            let (label, help) = effect_kind_label(choice);
            buttons = buttons.child(
                col()
                    .key(format!("style-effect-{slug}"))
                    .center()
                    .w(p.sp(24.0).max(22.0))
                    .h(p.sp(26.0).max(22.0))
                    .radius(p.sp(6.0).max(4.0))
                    .fill(if active { p.wash } else { Color::TRANSPARENT })
                    .role("button")
                    .label(label)
                    .help(help)
                    .focusable(true)
                    .child(effect_icon(choice, if active { p.accent } else { p.ink }))
                    .on_press(move |s: &mut AppState| s.set_effect_kind(choice)),
            );
        }
        buttons
    };
    col()
        .key("style-effect-choice")
        .gap(3.0)
        .child(make_row(&ROW1))
        .child(make_row(&ROW2))
}

fn effect_trigger_row(current: Mixed<EffectTrigger>, p: &Palette) -> El {
    let choices = [
        (EffectTrigger::Always, "Always"),
        (EffectTrigger::Enter, "On scene"),
        (EffectTrigger::Arrival, "On arrival"),
        (EffectTrigger::Click, "On click"),
    ];
    let mut buttons = row().key("style-effect-triggers").gap(3.0).flex_wrap();
    for (trigger, label) in choices {
        let active = current == Mixed::Value(trigger);
        let slug = trigger.name();
        buttons = buttons.child(
            row()
                .key(format!("style-effect-trigger-{slug}"))
                .center()
                .px(p.sp(6.0).max(4.0))
                .py(p.sp(3.0).max(2.0))
                .radius(p.sp(6.0).max(4.0))
                .fill(if active { p.wash } else { Color::TRANSPARENT })
                .role("button")
                .label(label)
                .focusable(true)
                .child(small(p, label).color(if active { p.accent } else { p.ink }))
                .on_press(move |s: &mut AppState| s.set_effect_trigger(trigger)),
        );
    }
    buttons
}

fn effect_speed_row(speed: f32, p: &Palette) -> El {
    let presets = [
        ("slow", 0.5_f32, "Slow 0.5×"),
        ("normal", 1.0_f32, "Normal 1×"),
        ("fast", 2.0_f32, "Fast 2×"),
    ];
    let mut buttons = row().key("style-effect-speed-presets").gap(3.0).flex_wrap();
    for (slug, value, label) in presets {
        let active = (speed - value).abs() < 0.05;
        let color = if active { p.accent } else { p.ink };
        buttons = buttons.child(
            row()
                .key(format!("style-effect-speed-{slug}"))
                .center()
                .px(p.sp(5.0).max(3.0))
                .py(p.sp(3.0).max(2.0))
                .radius(p.sp(6.0).max(4.0))
                .fill(if active { p.wash } else { Color::TRANSPARENT })
                .role("button")
                .label(label)
                .focusable(true)
                .child(small(p, label).color(color))
                .on_press(move |s: &mut AppState| s.set_effect_speed(value)),
        );
    }
    buttons
}

/// The element EFFECT controls shown under More for any non-scene selection.
fn effect_section(s: &AppState, p: &Palette, palette_colors: &[&str]) -> El {
    let kind = s.effect_style_value(
        |st| st.effect.as_ref().map(|fx| fx.kind),
        s.defaults.effect.as_ref().map(|fx| fx.kind),
    );
    let mut body = col().gap(6.0).w_full().child(effect_kind_grid(kind, p));
    let on = !matches!(kind, Mixed::Value(None));
    if on {
        let trigger = s.effect_style_value(
            |st| {
                st.effect
                    .as_ref()
                    .map(|fx| fx.trigger)
                    .unwrap_or_default()
            },
            s.defaults
                .effect
                .as_ref()
                .map(|fx| fx.trigger)
                .unwrap_or_default(),
        );
        let speed = match s.effect_style_value(
            |st| {
                st.effect
                    .as_ref()
                    .map(|fx| fx.speed.to_bits())
                    .unwrap_or_else(|| Effect::default().speed.to_bits())
            },
            s.defaults
                .effect
                .as_ref()
                .map(|fx| fx.speed.to_bits())
                .unwrap_or_else(|| Effect::default().speed.to_bits()),
        ) {
            Mixed::Value(bits) => f32::from_bits(bits),
            Mixed::Mixed => Effect::default().speed,
        };
        let intensity = match s.effect_style_value(
            |st| {
                st.effect
                    .as_ref()
                    .map(|fx| fx.intensity.to_bits())
                    .unwrap_or_else(|| Effect::default().intensity.to_bits())
            },
            s.defaults
                .effect
                .as_ref()
                .map(|fx| fx.intensity.to_bits())
                .unwrap_or_else(|| Effect::default().intensity.to_bits()),
        ) {
            Mixed::Value(bits) => f32::from_bits(bits),
            Mixed::Mixed => Effect::default().intensity,
        };
        let colour = s.effect_style_value(
            |st| {
                st.effect
                    .as_ref()
                    .and_then(|fx| fx.color.clone())
                    .unwrap_or_else(|| "auto".into())
            },
            s.defaults
                .effect
                .as_ref()
                .and_then(|fx| fx.color.clone())
                .unwrap_or_else(|| "auto".into()),
        );
        let supports_end_color = matches!(
            kind,
            Mixed::Value(Some(
                EffectKind::Orbit | EffectKind::Vortex | EffectKind::Glow
            )) | Mixed::Mixed
        );
        body = body
            .child(effect_trigger_row(trigger, p))
            .child(effect_speed_row(speed, p))
            .child(slider_row(
                "style-effect-speed",
                "Speed",
                format!("{speed:.1}×"),
                ((speed - 0.1) / 4.9).clamp(0.0, 1.0),
                p,
                |s, phase, frac| {
                    let speed = (0.1 + frac * 4.9).clamp(0.1, 5.0);
                    s.effect_style_slider(
                        phase,
                        move |st| {
                            if let Some(fx) = &mut st.effect {
                                fx.speed = speed;
                            }
                        },
                        move |d| {
                            if let Some(fx) = &mut d.effect {
                                fx.speed = speed;
                            }
                        },
                    );
                },
            ))
            .child(slider_row(
                "style-effect-intensity",
                "Intensity",
                format!("{intensity:.1}×"),
                ((intensity - 0.1) / 1.9).clamp(0.0, 1.0),
                p,
                |s, phase, frac| {
                    let intensity = (0.1 + frac * 1.9).clamp(0.1, 2.0);
                    s.effect_style_slider(
                        phase,
                        move |st| {
                            if let Some(fx) = &mut st.effect {
                                fx.intensity = intensity;
                            }
                        },
                        move |d| {
                            if let Some(fx) = &mut d.effect {
                                fx.intensity = intensity;
                            }
                        },
                    );
                },
            ))
            .child(
                col()
                    .key("style-effect-colour")
                    .gap(3.0)
                    .w_full()
                    .child(small(p, "Colour"))
                    .child(swatch_row(
                        "effect-colour-swatches",
                        palette_colors,
                        colour,
                        p,
                        |s, colour| {
                            let val = if colour == "auto" {
                                None
                            } else {
                                Some(colour.to_owned())
                            };
                            s.set_effect_color(val);
                        },
                        None,
                    )),
            );
        if supports_end_color {
            let end_colour = s.effect_style_value(
                |st| {
                    st.effect
                        .as_ref()
                        .and_then(|fx| fx.end_color.clone())
                        .unwrap_or_else(|| "auto".into())
                },
                s.defaults
                    .effect
                    .as_ref()
                    .and_then(|fx| fx.end_color.clone())
                    .unwrap_or_else(|| "auto".into()),
            );
            body = body.child(
                col()
                    .key("style-effect-end-color")
                    .gap(3.0)
                    .w_full()
                    .child(small(p, "End colour"))
                    .child(swatch_row(
                        "effect-end-colour-swatches",
                        palette_colors,
                        end_colour,
                        p,
                        |s, colour| {
                            let val = if colour == "auto" {
                                None
                            } else {
                                Some(colour.to_owned())
                            };
                            s.set_effect_end_color(val);
                        },
                        None,
                    )),
            );
        }
    }
    section(p, "EFFECT", body)
}

/// The elbow corner controls for connectors: the Sharp, Soft and Round presets and the radius
/// slider. The radius is the connector style's `corner_radius`, which elbow routing uses.
fn corners_section(s: &AppState, p: &Palette) -> El {
    let radius = match s.connector_style_value(
        |st| st.corner_radius.to_bits(),
        s.defaults.corner_radius.to_bits(),
    ) {
        Mixed::Value(bits) => f32::from_bits(bits),
        Mixed::Mixed => s.defaults.corner_radius,
    };
    let mut presets = row().key("corner-preset-choice").gap(3.0).flex_wrap();
    for (name, value) in ELBOW_CORNER_PRESETS {
        let value = *value;
        let active = (radius - value).abs() < 0.5;
        presets = presets.child(
            row()
                .key(format!("corner-preset-{}", name.to_lowercase()))
                .px(p.sp(8.0).max(5.0))
                .py(p.sp(5.0).max(3.0))
                .radius(p.sp(6.0).max(4.0))
                .fill(if active { p.wash } else { Color::TRANSPARENT })
                .role("button")
                .label(*name)
                .help(format!("{name} elbow corners ({})", px_text(value)))
                .focusable(true)
                .child(text(*name).font(p.font_label()).color(if active {
                    p.accent
                } else {
                    p.ink
                }))
                .on_press(move |s: &mut AppState| s.set_corner_radius(value)),
        );
    }
    let body = col()
        .key("elbow-corners")
        .gap(6.0)
        .w_full()
        .child(presets)
        .child(slider_row(
            "radius",
            "Radius",
            px_text(radius),
            radius / ELBOW_RADIUS_MAX,
            p,
            |s, phase, frac| {
                let radius = (frac * ELBOW_RADIUS_MAX).round();
                s.connector_style_slider(
                    phase,
                    move |st| st.corner_radius = radius,
                    move |d| d.corner_radius = radius,
                );
            },
        ));
    section(p, "CORNERS", body)
}

/// Red only while the person has typed something that is not a colour; an empty field (mixed
/// values, or just cleared) shows the placeholder instead.
fn hex_invalid(edit: &rune::TextEdit) -> bool {
    let text = edit.text.trim();
    // "none" is what the fill field shows when there is no fill, not an error.
    !text.is_empty() && text != "none" && crate::app::style::hex_value(text).is_none()
}

/// A labelled hex field for one colour section.
fn hex_field(key: &'static str, edit: &rune::TextEdit, p: &Palette, invalid: bool) -> El {
    row()
        .key(key)
        .gap(p.sp(6.0).max(4.0))
        .items_center()
        .child(small(p, "Hex"))
        .child(
            text_input(edit, p.font_label())
                .key(format!("{key}-input"))
                .label(match key {
                    "stroke-hex" => "Stroke hex colour",
                    "svg-hex" => "Picture colour hex",
                    "flow-hex" => "Flow hex colour",
                    _ => "Fill hex colour",
                })
                .single_line()
                .placeholder("#rrggbb", p.muted)
                .color(if invalid { p.danger } else { p.ink })
                .caret(p.accent, p.wash)
                .w(p.sp(100.0).max(76.0))
                .h(p.sp(26.0).max(22.0))
                .padding(p.sp(6.0).max(4.0))
                .radius(p.sp(6.0).max(4.0))
                .fill(p.wash)
                .border(1.0, if invalid { p.danger } else { p.border }),
        )
}

/// What the panel shows: the groups that apply to the selection, or, with nothing selected, the
/// groups the active tool draws with. `None` when the tool has no style (Select, Hand, ...).
#[derive(Default)]
struct Wanted {
    fill: bool,
    brush: bool,
    smooth: bool,
    hand: bool,
    fill_style: bool,
    text: bool,
    label: bool,
    dash: bool,
    arrows: bool,
    /// A line or arrow selection, or the Line/Arrow tool: shows the connector routing settings.
    connector: bool,
    radius: bool,
    paper: bool,
    /// The stroke is the text colour: text kinds only, or the Text tool.
    text_only: bool,
}

fn wanted(s: &AppState, kinds: &[String]) -> Option<Wanted> {
    if !kinds.is_empty() {
        let freehand = kinds.iter().any(|k| k == "freehand");
        let closed_freehand = s
            .store
            .document
            .elements
            .iter()
            .any(|e| s.selected.contains(&e.id) && e.kind == "freehand" && e.closed);
        let hand_area = kinds.iter().any(|k| AREA_KINDS.contains(&k.as_str()) && k != "lane");
        let textured_area = kinds
            .iter()
            .any(|k| AREA_KINDS.contains(&k.as_str()) && k != "lane");
        let connector = applies(kinds, LINE_KINDS);
        let area = applies(kinds, AREA_KINDS) || closed_freehand;
        return Some(Wanted {
            fill: area,
            brush: freehand,
            smooth: freehand,
            hand: freehand || hand_area,
            fill_style: textured_area || closed_freehand,
            text: applies(kinds, TEXT_KINDS),
            label: area,
            dash: textured_area || connector || closed_freehand,
            arrows: connector,
            connector,
            radius: applies(kinds, RADIUS_KINDS),
            paper: false,
            text_only: kinds.iter().all(|k| TEXT_KINDS.contains(&k.as_str())),
        });
    }
    let shape = || Wanted {
        fill: true,
        fill_style: true,
        hand: true,
        dash: true,
        radius: true,
        paper: true,
        ..Default::default()
    };
    match s.tool {
        // The highlighter is always a highlighter, so it has no brush to choose.
        Tool::Pen => Some(Wanted {
            brush: true,
            smooth: true,
            paper: true,
            ..Default::default()
        }),
        Tool::Highlighter => Some(Wanted {
            paper: true,
            ..Default::default()
        }),
        Tool::Rect
        | Tool::Ellipse
        | Tool::Diamond
        | Tool::Triangle
        | Tool::Sticky
        | Tool::Frame
        | Tool::Code
        | Tool::Ui => Some(shape()),
        Tool::Line | Tool::Arrow => Some(Wanted {
            dash: true,
            arrows: true,
            connector: true,
            paper: true,
            ..Default::default()
        }),
        Tool::Text => Some(Wanted {
            text: true,
            text_only: true,
            paper: true,
            ..Default::default()
        }),
        _ => None,
    }
}

/// A colour for a swatch: a hex colour, or the clear colour for `transparent`.
fn swatch_colour(hex: &str) -> Color {
    if hex == "transparent" {
        Color::TRANSPARENT
    } else {
        p_color(hex)
    }
}

/// The width of one named swatch's cell in the Colours and Stamp colours sections, in panel points.
/// The name under the swatch is cut to this width, so names never run into the next swatch.
const NAMED_CELL_W: f32 = 64.0;

/// A swatch with its palette name under it, in a fixed-width cell. A long name is truncated with an
/// ellipsis; the full name is the cell's tooltip and accessible label. `key` is the cell's key.
fn named_swatch(key: String, cell: El, name: &str, p: &Palette) -> El {
    let width = p.sp(NAMED_CELL_W);
    col()
        .key(key)
        .w(width)
        .gap(2.0)
        .label(name.to_owned())
        .help(name.to_owned())
        .child(cell)
        .child(small(p, name.to_owned()).w(width).truncate())
}

/// The Colours of a selected SVG picture. One swatch per colour in its file, showing what it is
/// drawn in. The chosen one takes the palette and the hex field, as fill and stroke do. Below, the
/// picture converts to shapes, and its colours reset when any are changed. `None` for any other
/// selection.
fn svg_colours(s: &AppState, p: &Palette) -> Option<El> {
    let picture = s.selected_picture()?;
    let data = picture.image.as_ref()?;
    if !data.asset.ends_with(".svg") {
        return None;
    }
    let source = s.svg_source_colours();
    let mut body = col().key("svg-colours").gap(6.0).w_full();
    if source.is_empty() {
        body = body.child(small(p, "No colours to change in this picture"));
    } else {
        let mut swatches = row().key("svg-colour-swatches").gap(4.0).flex_wrap();
        for from in &source {
            let swap = data
                .colors
                .iter()
                .find(|c| c.from.eq_ignore_ascii_case(from));
            let to = swap.map_or(from.as_str(), |c| c.to.as_str());
            let name = swap.and_then(|c| c.name.clone());
            let active = s.svg_colour.as_deref() == Some(from.as_str());
            let press = from.clone();
            let cell = swatch(
                format!("svg-colour-{}", from.trim_start_matches('#')),
                swatch_colour(to),
                active,
                p,
            )
            .label(match &name {
                Some(name) => format!("{name}: {from}, drawn as {to}"),
                None => format!("{from}, drawn as {to}"),
            })
            .on_press(move |s: &mut AppState| s.select_svg_colour(&press));
            // A colour a stamp palette names shows the entry's name under its swatch.
            swatches = swatches.child(match name {
                Some(name) => named_swatch(
                    format!("svg-colour-name-{}", from.trim_start_matches('#')),
                    cell,
                    &name,
                    p,
                ),
                None => col().gap(2.0).child(cell),
            });
        }
        body = body.child(swatches);
    }
    // The chosen colour takes the palette and the hex field, as a fill or stroke does.
    if let Some(active) = s
        .svg_colour
        .clone()
        .filter(|c| source.iter().any(|f| f == c))
    {
        let mut palette = row().key("svg-colour-palette").gap(4.0).flex_wrap();
        for &color in s.active_palette() {
            let from = active.clone();
            palette = palette.child(
                swatch(
                    format!("svg-colour-to-{}", color.trim_start_matches('#')),
                    p_color(color),
                    data.colors
                        .iter()
                        .any(|c| c.from.eq_ignore_ascii_case(&active) && c.to == color),
                    p,
                )
                .label(color.to_string())
                .on_press(move |s: &mut AppState| s.set_svg_colour(&from, color)),
            );
        }
        body = body.child(palette);
        let invalid = hex_invalid(&s.svg_hex.borrow());
        body = body.child(
            row().key("svg-hex-row").gap(6.0).items_center().child(
                hex_field("svg-hex", &s.svg_hex.borrow(), p, invalid)
                    .on_submit(|s: &mut AppState, _| s.apply_svg_hex())
                    .on_edit(|s: &mut AppState| s.svg_hex.get_mut()),
            ),
        );
    }
    let mut actions = row().key("svg-actions").gap(4.0).flex_wrap();
    actions = actions.child(
        button(p, "Convert to shapes", false)
            .key("svg-convert-shapes")
            .help("Replace this picture with its shapes, in the same box, grouped")
            .on_press(|s: &mut AppState| {
                s.convert_selected_svg();
            }),
    );
    if !data.colors.is_empty() {
        actions = actions.child(
            button(p, "Reset colours", false)
                .key("svg-colours-reset")
                .on_press(|s: &mut AppState| s.reset_svg_colours()),
        );
    }
    body = body.child(actions);
    if let Some(reset) = stamp_reset(s, p) {
        body = body.child(reset);
    }
    Some(body)
}

/// The Stamp colours of the selection: one swatch and name per palette entry the selected elements
/// came from, showing its current colour. Editing recolours that entry in the selection only, and
/// the reset action restores the stamp's defaults. A single SVG picture has no section of its own:
/// its entry names are on its Colours swatches. `None` when nothing selected came from a stamp.
fn stamp_colours(s: &AppState, p: &Palette) -> Option<El> {
    let entries = s.selected_stamp_colours();
    if entries.is_empty() {
        return None;
    }
    if s.selected_picture()
        .and_then(|e| e.image.as_ref())
        .is_some_and(|d| d.asset.ends_with(".svg"))
    {
        return None;
    }
    // Fixed-width cells wrap onto further lines at the panel's width, two or more to a line.
    let mut swatches = row().key("stamp-colour-swatches").gap(8.0).flex_wrap();
    for (name, colour) in &entries {
        let active = s.stamp_colour.as_deref() == Some(name.as_str());
        let press = name.clone();
        let cell = swatch(
            format!("stamp-colour-{}", crate::stamps::slug_of(name)),
            swatch_colour(colour),
            active,
            p,
        )
        .label(format!("{name}: {colour}"))
        .on_press(move |s: &mut AppState| s.select_stamp_colour(&press));
        swatches = swatches.child(named_swatch(
            format!("stamp-colour-name-{}", crate::stamps::slug_of(name)),
            cell,
            name,
            p,
        ));
    }
    let mut body = col().key("stamp-colours").gap(6.0).w_full().child(swatches);
    // The chosen entry takes the palette and the hex field, as the picture's colours do.
    if let Some(active) = s
        .stamp_colour
        .clone()
        .filter(|c| entries.iter().any(|(name, _)| name == c))
    {
        let current = entries
            .iter()
            .find(|(name, _)| *name == active)
            .map(|(_, colour)| colour.clone())
            .unwrap_or_default();
        let mut palette = row().key("stamp-colour-palette").gap(4.0).flex_wrap();
        for &color in s.active_palette() {
            let name = active.clone();
            palette = palette.child(
                swatch(
                    format!("stamp-colour-to-{}", color.trim_start_matches('#')),
                    p_color(color),
                    color.eq_ignore_ascii_case(&current),
                    p,
                )
                .label(color.to_string())
                .on_press(move |s: &mut AppState| s.set_stamp_colour(&name, color)),
            );
        }
        body = body.child(palette);
        let invalid = hex_invalid(&s.stamp_hex.borrow());
        body = body.child(
            row().key("stamp-hex-row").gap(6.0).items_center().child(
                hex_field("stamp-hex", &s.stamp_hex.borrow(), p, invalid)
                    .on_submit(|s: &mut AppState, _| s.apply_stamp_hex())
                    .on_edit(|s: &mut AppState| s.stamp_hex.get_mut()),
            ),
        );
    }
    if let Some(reset) = stamp_reset(s, p) {
        body = body.child(reset);
    }
    Some(body)
}

/// The action that restores the selection's palette colours to its stamp's defaults. When the
/// stamp is gone, a short note says so instead, and nothing is offered. `None` without a stamp.
fn stamp_reset(s: &AppState, p: &Palette) -> Option<El> {
    let name = s.selected_stamp_name()?;
    if s.stamp_exists(&name) {
        return Some(
            button(p, "Reset to stamp defaults", false)
                .key("stamp-colours-reset")
                .on_press(|s: &mut AppState| s.reset_stamp_colours()),
        );
    }
    Some(
        small(
            p,
            format!("The stamp “{name}” is no longer in the library, so there are no defaults to reset to."),
        )
        .w_full()
        .wrap()
        .key("stamp-colours-gone"),
    )
}

/// The visible way into the source editor for a timeline, ERD table or Markdown card: the
/// same editor a double-click opens.
fn edit_source_button(p: &Palette) -> El {
    row()
        .key("style-edit-source")
        .gap(8.0)
        .items_center()
        .px(8.0)
        .py(6.0)
        .radius(6.0)
        .fill(p.wash)
        .border(1.0, p.border)
        .role("button")
        .label("Edit text")
        .help(shortcut_label(
            "Edit the selected timeline, ERD table or Markdown source (Ctrl+E)",
        ))
        .focusable(true)
        .child(icon("text", p.ink))
        .child(text("Edit text").font(p.font_label()).color(p.ink))
        .on_press(|s: &mut AppState| {
            s.edit_selected_source();
        })
}

/// The disclosure row that shows or hides the less common groups.
fn more_toggle(p: &Palette, open: bool) -> El {
    row()
        .key("style-more")
        .gap(4.0)
        .items_center()
        .px(6.0)
        .py(4.0)
        .radius(6.0)
        .role("button")
        .label(if open {
            "Show fewer options"
        } else {
            "More options"
        })
        .focusable(true)
        .child(
            text(if open { "Less ▴" } else { "More ▾" })
                .font(p.font_label())
                .color(p.muted),
        )
        .on_press(|s: &mut AppState| s.style_more = !s.style_more)
}

/// What the FILL row shows: whether "No fill" rings, and the colour that rings. With no fill no
/// colour rings, because none is shown; the colour itself is kept for when fill is turned on.
fn fill_row_state(s: &AppState) -> (bool, Mixed<String>) {
    let no_fill =
        s.style_value(|st| st.fill_style, s.defaults.fill_style) == Mixed::Value(FillStyle::None);
    let colour = if no_fill {
        Mixed::Value("none".to_owned())
    } else {
        s.style_value(|st| st.fill.clone(), s.defaults.fill.clone())
    };
    (no_fill, colour)
}

// In a narrow window the drawer temporarily takes the style panel's slot.
pub(super) fn fits(s: &AppState, w: f32, p: &Palette) -> bool {
    !s.images_open
        || super::images::inset(s, w, p) + panel_width(p.scale)
            <= super::region_bar::right_edge(s, w, p)
}

/// The style panel. Returns the panel element (its own `.absolute`); the caller also mounts any
/// open popover (palette-set menu) via `popover`.
pub(super) fn panel_view(root: El, s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    if !fits(s, w, p) {
        return root;
    }
    let kinds = selected_kinds(s);
    let Some(want) = wanted(s, &kinds) else {
        return root;
    };
    // The hex fields show the current colours unless the person is typing in one.
    s.sync_hex();
    if want.connector {
        s.sync_connector_labels();
    }
    let palette_colors = s.active_palette();
    let stroke_invalid = hex_invalid(&s.stroke_hex.borrow());
    let fill_invalid = hex_invalid(&s.fill_hex.borrow());

    let mut body = col().key("style-body").gap(p.sp(10.0).max(6.0)).w_full();

    // Connector routing belongs at the top of the panel, right under its title area.
    if want.connector {
        body = body.child(section(
            p,
            "ROUTE",
            choice_row(
                "route-choice",
                Route::ALL,
                Route::name,
                s.connector_style_value(|st| st.route, s.defaults.route),
                p,
                |s, r| s.set_route(r),
            ),
        ));
        body = body.child(smart_grid_section(s, p));
        body = body.child(corners_section(s, p));
    }

    if s.can_edit_source() {
        body = body.child(section(p, "SOURCE", edit_source_button(p)));
    }

    if let Some(colours) = svg_colours(s, p) {
        body = body.child(section(p, "COLOURS", colours));
    }

    if let Some(colours) = stamp_colours(s, p) {
        body = body.child(section(p, "STAMP COLOURS", colours));
    }

    let stroke_label = if want.text_only {
        "TEXT COLOUR"
    } else {
        "STROKE"
    };
    let add_to_palette = row()
        .key("add-palette")
        .w(p.sp(24.0).max(20.0))
        .h(p.sp(24.0).max(20.0))
        .center()
        .radius(6.0)
        .border(1.0, p.border)
        .role("button")
        .label("Add to document palette")
        .focusable(true)
        .help("Add stroke colour to the document palette")
        .child(text("+").font(p.font_label()).color(p.ink))
        .on_press(|s: &mut AppState| {
            if let Mixed::Value(c) = s.style_value(
                |st| st.stroke.clone(),
                s.defaults.stroke_for(s.tool).to_owned(),
            ) {
                s.add_document_color(&c);
            }
        });
    body = body.child(section(
        p,
        stroke_label,
        col()
            .gap(6.0)
            .w_full()
            .child(swatch_row(
                "stroke-swatches",
                palette_colors,
                s.style_value(
                    |st| st.stroke.clone(),
                    s.defaults.stroke_for(s.tool).to_owned(),
                ),
                p,
                |s: &mut AppState, c: &str| s.set_stroke(c),
                None,
            ))
            .child(
                row()
                    .key("stroke-hex-row")
                    .gap(6.0)
                    .items_center()
                    .child(
                        hex_field("stroke-hex", &s.stroke_hex.borrow(), p, stroke_invalid)
                            .on_submit(|s: &mut AppState, _| s.apply_stroke_hex())
                            .on_edit(|s: &mut AppState| s.stroke_hex.get_mut()),
                    )
                    .child(add_to_palette),
            ),
    ));

    if want.fill {
        let (no_fill, fill_current) = fill_row_state(s);
        let press_no_fill: fn(&mut AppState) = |s| s.set_fill_style(FillStyle::None);
        body = body.child(section(
            p,
            "FILL",
            col()
                .gap(6.0)
                .w_full()
                .child(swatch_row(
                    "fill-swatches",
                    palette_colors,
                    fill_current,
                    p,
                    |s: &mut AppState, c: &str| s.set_fill(c),
                    Some((no_fill, press_no_fill)),
                ))
                .child(
                    row().key("fill-hex-row").gap(6.0).items_center().child(
                        hex_field("fill-hex", &s.fill_hex.borrow(), p, fill_invalid)
                            .on_submit(|s: &mut AppState, _| s.apply_fill_hex())
                            .on_edit(|s: &mut AppState| s.fill_hex.get_mut()),
                    ),
                ),
        ));
    }

    if !s.recent_colors.is_empty() {
        let mut recent = row().key("recent-colors").gap(4.0).flex_wrap();
        for color in &s.recent_colors {
            let c = color.clone();
            recent = recent.child(
                swatch(format!("recent-{color}"), p_color(color), false, p)
                    .label(color.clone())
                    .on_press(move |s: &mut AppState| s.set_stroke(&c)),
            );
        }
        body = body.child(section(p, "RECENT", recent));
    }

    body = body.child(
        row()
            .key("palette-set-trigger")
            .px(6.0)
            .py(4.0)
            .radius(6.0)
            .fill(if s.popover == Some(Popover::PaletteSets) {
                p.wash
            } else {
                Color::TRANSPARENT
            })
            .role("button")
            .label("Palette")
            .focusable(true)
            .child(small(
                p,
                format!("Palette: {}", crate::app::palette::SETS[s.palette_set].name),
            ))
            .on_press(|s: &mut AppState| {
                s.popover = if s.popover == Some(Popover::PaletteSets) {
                    None
                } else {
                    Some(Popover::PaletteSets)
                };
            }),
    );

    if want.brush {
        body = body.child(section(
            p,
            "BRUSH",
            icon_choice_row(
                "brush-choice",
                &[
                    (Brush::Pencil, "brush-pencil", "Pencil"),
                    (Brush::Ink, "brush-ink", "Ink"),
                    (Brush::Marker, "brush-marker", "Marker"),
                ],
                match s.brush_value() {
                    Mixed::Value(b) => Mixed::Value(b.as_offered()),
                    Mixed::Mixed => Mixed::Mixed,
                },
                p,
                brush_tip,
                |s: &mut AppState, b: Brush| s.set_brush(b),
            ),
        ));
    }

    if want.smooth {
        body = body.child(section(
            p,
            "SMOOTHING",
            choice_row(
                "smooth-choice",
                &[false, true],
                |on| if on { "On" } else { "Off" },
                s.smooth_value(),
                p,
                |s: &mut AppState, on: bool| s.set_smooth(on),
            ),
        ));
    }

    if want.hand {
        body = body.child(section(
            p,
            "HAND",
            icon_choice_row(
                "hand-choice",
                &[
                    (Hand::Clean, "hand-clean", "Clean"),
                    (Hand::Careful, "hand-careful", "Careful"),
                    (Hand::Sketch, "hand-sketch", "Sketch"),
                    (Hand::Loose, "hand-loose", "Loose"),
                    (Hand::Mine, "hand-mine", "Mine"),
                ],
                s.hand_value(),
                p,
                |_: Hand| None,
                |s: &mut AppState, h: Hand| s.set_hand(h),
            ),
        ));
    }

    if want.fill_style {
        let fill_style = s.style_value(|st| st.fill_style, s.defaults.fill_style);
        let mut block = col().gap(8.0).w_full().child(icon_choice_row(
            "fill-style-choice",
            &[
                (FillStyle::None, "fill-none", "None"),
                (FillStyle::Solid, "fill-solid", "Solid"),
                (FillStyle::Hatch, "fill-hatch", "Hatch"),
                (FillStyle::Marker, "fill-marker", "Marker"),
            ],
            fill_style,
            p,
            |_: FillStyle| None,
            |s: &mut AppState, f: FillStyle| s.set_fill_style(f),
        ));
        if matches!(
            fill_style,
            Mixed::Value(FillStyle::Hatch | FillStyle::Marker)
        ) {
            let angle = match s.style_value(|st| st.fill_angle.map(|a| a.to_bits()), None) {
                Mixed::Value(Some(bits)) => f32::from_bits(bits),
                _ => 0.0,
            };
            block = block.child(slider(
                "fill-angle-slider",
                angle / 180.0,
                p,
                |s, phase, frac| {
                    let degrees = frac * 180.0;
                    s.style_slider(phase, move |st| st.fill_angle = Some(degrees), |_| {});
                },
            ));
        }
        body = body.child(section(p, "FILL STYLE", block));
    }

    if want.text {
        body = body.child(section(
            p,
            "FONT",
            font_row(
                s.style_value(|st| st.font.unwrap_or_default(), s.defaults.font),
                p,
            ),
        ));
        let size = match s.style_value(
            |st| st.font_size.map(|v| v.to_bits()),
            Some(s.defaults.font_size.to_bits()),
        ) {
            Mixed::Value(Some(bits)) => f32::from_bits(bits),
            _ => 20.0,
        };
        body = body.child(section(
            p,
            "SIZE",
            slider(
                "font-size-slider",
                (size - 8.0) / 112.0,
                p,
                |s, phase, frac| {
                    let size = 8.0 + frac * 112.0;
                    s.style_slider(
                        phase,
                        move |st| st.font_size = Some(size),
                        move |d| d.font_size = size,
                    );
                },
            ),
        ));
        body = body.child(section(
            p,
            "ALIGN",
            choice_row(
                "align-choice",
                Align::ALL,
                Align::name,
                s.style_value(|st| st.align.unwrap_or_default(), s.defaults.align),
                p,
                |s, a| s.set_align(a),
            ),
        ));
    }

    if want.label {
        body = body.child(section(
            p,
            "LABEL COLOUR",
            swatch_row(
                "label-color-swatches",
                palette_colors,
                s.style_value(
                    |st| st.text_color.clone().unwrap_or_default(),
                    String::new(),
                ),
                p,
                |s: &mut AppState, c: &str| s.set_text_color(c),
                None,
            ),
        ));
    }

    // The width shown and edited is the active tool's own: the pen's, the highlighter's, a box's
    // or a connector's.
    let tool = s.tool;
    let width = match s.style_value(
        |st| st.stroke_width.to_bits(),
        s.defaults.width_for(tool).to_bits(),
    ) {
        Mixed::Value(bits) => f32::from_bits(bits),
        Mixed::Mixed => 2.0,
    };
    body = body.child(section(
        p,
        "WIDTH",
        slider("width-slider", width / 40.0, p, move |s, phase, frac| {
            let width = (frac * 40.0).max(0.5);
            s.style_slider(
                phase,
                move |st| st.stroke_width = width,
                move |d| d.set_width_for(tool, width),
            );
        }),
    ));
    let opacity = match s.style_value(|st| st.opacity.to_bits(), s.defaults.opacity.to_bits()) {
        Mixed::Value(bits) => f32::from_bits(bits),
        Mixed::Mixed => 1.0,
    };
    body = body.child(section(
        p,
        "OPACITY",
        slider("opacity-slider", opacity, p, |s, phase, frac| {
            s.style_slider(
                phase,
                move |st| st.opacity = frac,
                move |d| d.opacity = frac,
            );
        }),
    ));

    // The less common groups start collapsed under "More".
    let mut more: Vec<El> = Vec::new();
    if want.connector {
        more.push(flow_section(s, p, palette_colors));
        more.push(relationship_section(s, p));
    }
    let has_non_scene_selection = s.selected.is_empty()
        || s.store
            .document
            .elements
            .iter()
            .any(|e| s.selected.contains(&e.id) && e.kind != "scene");
    if has_non_scene_selection {
        more.push(effect_section(s, p, palette_colors));
    }
    if want.dash {
        more.push(section(
            p,
            "DASH",
            choice_row(
                "dash-choice",
                Dash::ALL,
                Dash::name,
                s.style_value(|st| st.dash, s.defaults.dash),
                p,
                |s, d| s.set_dash(d),
            ),
        ));
    }
    if want.arrows {
        let heads: &'static [Option<Arrowhead>] = &[
            Some(Arrowhead::None),
            Some(Arrowhead::Arrow),
            Some(Arrowhead::Triangle),
            Some(Arrowhead::TriangleOpen),
            Some(Arrowhead::Dot),
            Some(Arrowhead::Bar),
            Some(Arrowhead::Diamond),
            Some(Arrowhead::DiamondOpen),
            Some(Arrowhead::One),
            Some(Arrowhead::Many),
        ];
        let cardinalities: &'static [Option<Arrowhead>] = &[
            Some(Arrowhead::ZeroOrOne),
            Some(Arrowhead::ExactlyOne),
            Some(Arrowhead::ZeroOrMany),
            Some(Arrowhead::OneOrMany),
        ];
        let head_name = |h: Option<Arrowhead>| match h {
            None | Some(Arrowhead::None) => "None",
            Some(h) => h.name(),
        };
        let start = s.style_value(
            |st| Some(st.arrow_start.unwrap_or(Arrowhead::None)),
            Some(s.defaults.arrow_start.unwrap_or(Arrowhead::None)),
        );
        let default_end = if (kinds.is_empty() && s.tool == Tool::Line)
            || (!kinds.is_empty() && kinds.iter().all(|k| k == "line"))
        {
            Arrowhead::None
        } else {
            Arrowhead::Arrow
        };
        let end = s.style_value(
            |st| Some(st.arrow_end.unwrap_or(default_end)),
            Some(s.defaults.arrow_end.unwrap_or(default_end)),
        );
        more.push(section(
            p,
            "ARROW START",
            col()
                .gap(2.0)
                .child(choice_row(
                    "arrow-start-choice",
                    heads,
                    head_name,
                    start,
                    p,
                    |s, h| s.set_arrow_start(h),
                ))
                .child(choice_row(
                    "arrow-start-cardinality",
                    cardinalities,
                    head_name,
                    start,
                    p,
                    |s, h| s.set_arrow_start(h),
                )),
        ));
        more.push(section(
            p,
            "ARROW END",
            col()
                .gap(2.0)
                .child(choice_row(
                    "arrow-end-choice",
                    heads,
                    head_name,
                    end,
                    p,
                    |s, h| s.set_arrow_end(h),
                ))
                .child(choice_row(
                    "arrow-end-cardinality",
                    cardinalities,
                    head_name,
                    end,
                    p,
                    |s, h| s.set_arrow_end(h),
                )),
        ));
    }
    if want.radius {
        let radius = match s.style_value(|st| st.corner_radius.to_bits(), 12.0_f32.to_bits()) {
            Mixed::Value(bits) => f32::from_bits(bits),
            Mixed::Mixed => 0.0,
        };
        more.push(section(
            p,
            "CORNER RADIUS",
            slider("shape-radius-slider", radius / 48.0, p, |s, phase, frac| {
                let radius = frac * 48.0;
                s.style_slider(phase, move |st| st.corner_radius = radius, |_| {});
            }),
        ));
    }
    if want.paper {
        let paper = s.store.document.meta.paper.clone();
        more.push(section(
            p,
            "PAPER",
            swatch_row(
                "paper-swatches",
                palette_colors,
                Mixed::Value(paper.unwrap_or_else(|| "auto".into())),
                p,
                |s: &mut AppState, c: &str| s.set_paper(Some(c)),
                None,
            ),
        ));
    }
    if !more.is_empty() {
        body = body.child(more_toggle(p, s.style_more));
        if s.style_more {
            for group in more {
                body = body.child(group);
            }
        }
    }

    let panel_w = panel_width(p.scale);
    let pad = p.sp(12.0).max(8.0);
    let max_h = (h - 130.0 - 76.0).max(120.0);
    root.child(
        panel(p)
            .key("style-panel")
            .absolute(super::images::inset(s, w, p).max(20.), 130.0)
            .w(panel_w)
            .max_h(max_h)
            .padding(pad)
            .child(
                col()
                    .key("style-scroll")
                    .w_full()
                    .shrink()
                    .min_h(0.0)
                    .scroll(rune::ScrollSpec {
                        stick_bottom: false,
                    })
                    .child(body),
            ),
    )
}

/// The palette-set picker popover.
pub(super) fn palette_set_popover(s: &AppState, w: f32, p: &Palette) -> El {
    let mut body = col().key("palette-set-list").padding(6.0).gap(1.0);
    for (i, set) in crate::app::palette::SETS.iter().enumerate() {
        body = body.child(
            row()
                .key(format!("palette-set-{i}"))
                .px(p.sp(10.0).max(7.0))
                .py(p.sp(7.0).max(4.0))
                .radius(p.sp(6.0).max(4.0))
                .role("menuitemradio")
                .label(set.name)
                .focusable(true)
                .child(text(set.name).font(p.font_body()).color(p.ink))
                .on_press(move |s: &mut AppState| {
                    s.set_palette_set(i);
                    s.popover = None;
                }),
        );
    }
    panel(p)
        .key("palette-set-popover")
        .child(body)
        .absolute(super::images::inset(s, w, p).max(20.), 400.0)
        .w(180.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wanted_for_shape_enables_fill_fill_style_and_label() {
        let s = AppState::new();
        let w = wanted(&s, &["shape".to_owned()]).expect("shape shows style panel");
        assert!(w.fill, "shape shows fill controls");
        assert!(w.fill_style, "shape shows fill style controls");
        assert!(w.label, "shape shows label colour controls");
        assert!(w.hand, "shape shows hand controls");
        assert!(w.dash, "shape shows dash controls");
        assert!(!w.radius, "shape has no corner radius");
    }

    #[test]
    fn the_pen_has_a_brush_and_smoothing_row_and_the_highlighter_does_not() {
        let mut s = AppState::new();
        s.tool = Tool::Pen;
        assert!(
            wanted(&s, &[]).is_some_and(|w| w.brush && w.smooth),
            "the pen shows its brush and smoothing toggle"
        );
        s.tool = Tool::Highlighter;
        assert!(
            wanted(&s, &[]).is_some_and(|w| !w.brush && !w.smooth),
            "the highlighter has no brush or smoothing to choose"
        );
    }

    #[test]
    fn the_hand_row_shows_the_hand_of_the_active_tool() {
        use crate::scene::Hand;
        let mut s = AppState::new();
        s.defaults.hand = Hand::Sketch;
        s.tool = Tool::Rect;
        assert_eq!(
            s.hand_value(),
            Mixed::Value(Hand::Clean),
            "the rectangle tool starts clean, not in the pen's hand"
        );
        s.set_hand(Hand::Loose);
        assert_eq!(s.hand_value(), Mixed::Value(Hand::Loose));
        assert_eq!(s.defaults.hand, Hand::Sketch, "the pen keeps its hand");
    }

    #[test]
    fn the_brush_tips_say_what_each_brush_does_on_the_page() {
        assert_eq!(
            brush_tip(Brush::Marker),
            Some("Solid, even felt-tip line; drawn on top")
        );
        assert_eq!(
            brush_tip(Brush::Ink),
            Some("Solid line that tapers; drawn on top")
        );
        assert_eq!(
            brush_tip(Brush::Pencil),
            Some("Light, grainy line; what is under it shows through")
        );
        assert_eq!(brush_tip(Brush::Highlighter), None);
    }

    fn tall_rt(s: AppState) -> rune::Runtime<AppState> {
        let mut rt = rune::Runtime::new(
            s,
            crate::view::view,
            (1200.0, 1400.0),
            rune::Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.on_key = Some(crate::app::on_key);
        rt.frame(0.0);
        rt
    }

    fn has_key(rt: &rune::Runtime<AppState>, key: &str) -> bool {
        rt.elements().iter().any(|e| e.key.as_deref() == Some(key))
    }

    fn rect_of(rt: &rune::Runtime<AppState>, key: &str) -> [f32; 4] {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} is not on screen"))
            .rect
    }

    fn tap(rt: &mut rune::Runtime<AppState>, key: &str) {
        let [x, y, w, h] = rect_of(rt, key);
        rt.pointer_down(x + w / 2.0, y + h / 2.0);
        rt.pointer_up(x + w / 2.0, y + h / 2.0);
        rt.frame(0.02);
    }

    #[test]
    fn connector_tools_and_selections_show_smart_grid_and_corner_controls() {
        for tool in [Tool::Line, Tool::Arrow] {
            let mut s = crate::app::tests::state();
            s.tool = tool;
            let rt = tall_rt(s);
            assert!(has_key(&rt, "style-section-ROUTE"), "{tool:?}");
            assert!(has_key(&rt, "style-section-SMART GRID"), "{tool:?}");
            assert!(has_key(&rt, "style-section-CORNERS"), "{tool:?}");
            for key in [
                "smart-grid-toggle",
                "grid-step-slider",
                "grid-step-value",
                "line-spacing-slider",
                "line-spacing-value",
                "clearance-slider",
                "clearance-value",
                "avoid-crossings-toggle",
                "line-jump-choice",
                "corner-preset-sharp",
                "corner-preset-soft",
                "corner-preset-round",
                "radius-slider",
                "radius-value",
            ] {
                assert!(has_key(&rt, key), "{tool:?} is missing {key}");
            }
            assert_eq!(rt.state.defaults.corner_radius, 16.0);
        }

        let mut s = crate::app::tests::state();
        s.tool = Tool::Rect;
        let rt = tall_rt(s);
        assert!(!has_key(&rt, "style-section-SMART GRID"));
        assert!(!has_key(&rt, "style-section-CORNERS"));
        assert!(!has_key(&rt, "smart-grid-toggle"));
        assert!(!has_key(&rt, "style-section-ROUTE"));
    }

    #[test]
    fn smart_grid_switches_and_choices_edit_defaults_with_no_selection() {
        let mut s = crate::app::tests::state();
        s.tool = Tool::Arrow;
        let mut rt = tall_rt(s);
        tap(&mut rt, "smart-grid-toggle");
        assert!(rt.state.defaults.smart_grid);
        assert_eq!(rt.state.defaults.route, Route::Elbow);
        tap(&mut rt, "smart-grid-toggle");
        assert!(!rt.state.defaults.smart_grid);
        tap(&mut rt, "smart-grid-toggle");
        assert!(rt.state.defaults.smart_grid);
        assert_eq!(rt.state.defaults.route, Route::Elbow);

        tap(&mut rt, "route-choice-curved");
        assert_eq!(rt.state.defaults.route, Route::Curved);
        assert!(!rt.state.defaults.smart_grid);
        tap(&mut rt, "smart-grid-toggle");
        assert_eq!(rt.state.defaults.route, Route::Elbow);
        assert!(rt.state.defaults.smart_grid);
        tap(&mut rt, "route-choice-straight");
        assert_eq!(rt.state.defaults.route, Route::Straight);
        assert!(!rt.state.defaults.smart_grid);
        tap(&mut rt, "route-choice-elbow");
        tap(&mut rt, "smart-grid-toggle");
        assert!(rt.state.defaults.smart_grid);
        assert_eq!(rt.state.defaults.route, Route::Elbow);

        tap(&mut rt, "avoid-crossings-toggle");
        assert!(!rt.state.defaults.avoid_crossings);
        tap(&mut rt, "avoid-crossings-toggle");
        assert!(rt.state.defaults.avoid_crossings);

        tap(&mut rt, "line-jump-choice-bridge");
        assert_eq!(rt.state.defaults.line_jump, LineJump::Bridge);
        tap(&mut rt, "line-jump-choice-gap");
        assert_eq!(rt.state.defaults.line_jump, LineJump::Gap);
        tap(&mut rt, "line-jump-choice-none");
        assert_eq!(rt.state.defaults.line_jump, LineJump::None);

        tap(&mut rt, "corner-preset-soft");
        assert_eq!(rt.state.defaults.corner_radius, 8.0);
        tap(&mut rt, "corner-preset-round");
        assert_eq!(rt.state.defaults.corner_radius, 16.0);
        tap(&mut rt, "corner-preset-sharp");
        assert_eq!(rt.state.defaults.corner_radius, 0.0);
    }

    #[test]
    fn smart_grid_controls_edit_a_selected_connector_without_touching_defaults() {
        let mut s = crate::app::tests::state();
        let mut arrow = crate::scene::Element::new("arrow", 320.0, 320.0);
        arrow.id = "conn".into();
        arrow.style.line_jump = LineJump::None;
        s.store.document.elements.push(arrow);
        s.selected = vec!["conn".into()];
        s.tool = Tool::Select;
        let mut rt = tall_rt(s);
        assert!(has_key(&rt, "style-section-SMART GRID"));
        tap(&mut rt, "smart-grid-toggle");
        tap(&mut rt, "avoid-crossings-toggle");
        tap(&mut rt, "line-jump-choice-bridge");
        tap(&mut rt, "corner-preset-soft");
        let style = &rt
            .state
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "conn")
            .unwrap()
            .style;
        assert!(style.smart_grid);
        assert_eq!(style.route, Route::Elbow);
        assert!(!style.avoid_crossings);
        assert_eq!(style.line_jump, LineJump::Bridge);
        assert_eq!(style.corner_radius, 8.0);
        assert!(
            rt.state.defaults.smart_grid,
            "editing a selected connector remembers the last arrow type in defaults"
        );
        assert_eq!(rt.state.defaults.route, Route::Elbow);
        assert_eq!(rt.state.defaults.line_jump, LineJump::Bridge);
    }

    #[test]
    fn connector_routing_controls_sit_at_the_top_and_route_choices_clear_smart_state() {
        // With the Arrow tool active, the routing controls are at the top of the panel at the
        // normal window size and change the defaults with their route invariant.
        let mut s = crate::app::tests::state();
        s.tool = Tool::Arrow;
        let mut rt = crate::app::tests::rt_for(s);
        assert!(rect_of(&rt, "smart-grid-toggle")[1] < rect_of(&rt, "style-section-STROKE")[1]);
        assert!(rect_of(&rt, "corner-preset-round")[1] < rect_of(&rt, "style-section-STROKE")[1]);
        tap(&mut rt, "smart-grid-toggle");
        assert!(rt.state.defaults.smart_grid);
        assert_eq!(rt.state.defaults.route, Route::Elbow);
        tap(&mut rt, "route-choice-straight");
        assert_eq!(rt.state.defaults.route, Route::Straight);
        assert!(!rt.state.defaults.smart_grid);
        tap(&mut rt, "smart-grid-toggle");
        assert_eq!(rt.state.defaults.route, Route::Elbow);
        tap(&mut rt, "route-choice-curved");
        assert_eq!(rt.state.defaults.route, Route::Curved);
        assert!(!rt.state.defaults.smart_grid);

        // A selected smart elbow whose stored route points came from routing/pinning returns to
        // a clean two-end connector when Curved or Straight is chosen from the panel.
        let mut s = crate::app::tests::state();
        let mut arrow = crate::scene::Element::new("arrow", 120.0, 140.0);
        arrow.id = "conn".into();
        arrow.x = 120.0;
        arrow.y = 140.0;
        arrow.w = 260.0;
        arrow.h = 160.0;
        arrow.points = vec![[0.0, 0.0], [80.0, 0.0], [80.0, 160.0], [260.0, 160.0]];
        arrow.style.route = Route::Elbow;
        arrow.style.smart_grid = true;
        arrow.style.pinned_segment = Some([[200.0, 300.0], [340.0, 300.0]]);
        s.store.document.elements.push(arrow);
        s.selected = vec!["conn".into()];
        let mut rt = crate::app::tests::rt_for(s);
        assert!(rect_of(&rt, "smart-grid-toggle")[1] < rect_of(&rt, "style-section-STROKE")[1]);

        tap(&mut rt, "route-choice-curved");
        let e = &rt.state.store.document.elements[0];
        assert_eq!(e.style.route, Route::Curved);
        assert!(!e.style.smart_grid);
        assert_eq!(e.style.pinned_segment, None);
        assert_eq!(e.points, vec![[0.0, 0.0], [260.0, 160.0]]);
        let path = crate::geometry::arrow_points(&rt.state.store.document, e);
        assert_eq!(path.first().copied(), Some([120.0, 140.0]));
        assert_eq!(path.last().copied(), Some([380.0, 300.0]));

        tap(&mut rt, "route-choice-straight");
        let e = &rt.state.store.document.elements[0];
        assert_eq!(e.style.route, Route::Straight);
        assert!(!e.style.smart_grid);
        assert_eq!(e.points.len(), 2);
        assert_eq!(
            crate::geometry::connector_vertices(&rt.state.store.document, e),
            vec![[120.0, 140.0], [380.0, 300.0]]
        );
        assert!(
            !rt.state.defaults.smart_grid && rt.state.defaults.route == Route::Straight,
            "a Select-tool edit leaves the defaults alone"
        );
    }

    #[test]
    fn smart_grid_toggle_on_a_mixed_selection_reads_and_edits_only_the_connector() {
        let mut s = crate::app::tests::state();
        let mut arrow = crate::scene::Element::new("arrow", 120.0, 140.0);
        arrow.id = "conn".into();
        arrow.x = 120.0;
        arrow.y = 140.0;
        arrow.w = 260.0;
        arrow.h = 160.0;
        arrow.points = vec![[0.0, 0.0], [80.0, 0.0], [80.0, 160.0], [260.0, 160.0]];
        arrow.style.route = Route::Elbow;
        arrow.style.smart_grid = true;
        let mut rect = crate::scene::Element::new("rect", 500.0, 300.0);
        rect.id = "box".into();
        rect.style.route = Route::Curved;
        rect.style.corner_radius = 7.0;
        s.store.document.elements.push(arrow);
        s.store.document.elements.push(rect);
        s.selected = vec!["conn".into(), "box".into()];
        let mut rt = tall_rt(s);
        assert!(has_key(&rt, "smart-grid-toggle"));
        tap(&mut rt, "smart-grid-toggle");
        let arrow = rt
            .state
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "conn")
            .unwrap();
        let rect = rt
            .state
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "box")
            .unwrap();
        assert!(!arrow.style.smart_grid, "the smart connector turns off");
        assert_eq!(arrow.points.len(), 2);
        assert_eq!(rect.style.route, Route::Curved);
        assert_eq!(rect.style.corner_radius, 7.0);
        assert_eq!(rect.author, None);
    }

    #[test]
    fn connector_relationship_presets_and_end_text_fields_edit_the_selection() {
        let mut s = crate::app::tests::state();
        let mut arrow = crate::scene::Element::new("arrow", 320.0, 320.0);
        arrow.id = "rel".into();
        arrow.points = vec![[0.0, 0.0], [200.0, 0.0]];
        s.store.document.elements.push(arrow);
        s.selected = vec!["rel".into()];
        s.style_more = true;
        let mut rt = tall_rt(s);
        for key in [
            "style-section-RELATIONSHIP",
            "relation-choice",
            "relation-choice-none",
            "relation-choice-generalization",
            "relation-choice-realization",
            "relation-choice-aggregation",
            "style-end-start",
            "style-end-start-row",
            "style-end-end",
            "style-end-end-row",
            "arrow-end-choice-triangle_open",
            "arrow-end-choice-diamond_open",
        ] {
            assert!(has_key(&rt, key), "missing {key}");
        }
        tap(&mut rt, "relation-choice-generalization");
        let e = &rt.state.store.document.elements[0];
        assert_eq!(
            e.style.arrow_end,
            Some(crate::scene::Arrowhead::TriangleOpen)
        );
        assert_eq!(
            e.connector.as_ref().and_then(|c| c.relation),
            Some(crate::scene::Relation::Generalization)
        );
        tap(&mut rt, "relation-choice-realization");
        let e = &rt.state.store.document.elements[0];
        assert_eq!(e.style.dash, crate::scene::Dash::Dashed);
        rt.state.set_start_label("1");
        rt.state.set_end_label("0..*");
        let e = &rt.state.store.document.elements[0];
        assert_eq!(
            e.connector.as_ref().and_then(|c| c.start_label.as_deref()),
            Some("1")
        );
        assert_eq!(
            e.connector.as_ref().and_then(|c| c.end_label.as_deref()),
            Some("0..*")
        );
        tap(&mut rt, "relation-choice-none");
        let e = &rt.state.store.document.elements[0];
        assert!(
            e.connector.is_some(),
            "end labels keep the extras after the relation clears"
        );
        assert_eq!(e.connector.as_ref().and_then(|c| c.relation), None);
        rt.state.set_start_label("");
        rt.state.set_end_label("");
        assert!(rt.state.store.document.elements[0].connector.is_none());
    }
}

#[cfg(test)]
mod fill_row_tests {
    use super::*;
    use crate::app::tests::{rect_at, state};

    #[test]
    fn a_default_shape_rings_no_fill_and_its_hex_says_none() {
        let mut s = state();
        s.tool = Tool::Rect;
        let (no_fill, colour) = fill_row_state(&s);
        assert!(no_fill);
        assert_eq!(colour, Mixed::Value("none".into()));
        s.sync_hex();
        assert_eq!(s.fill_hex.borrow().text, "none");
    }

    #[test]
    fn a_colour_turns_the_fill_on_and_the_none_swatch_gives_it_back_keeping_the_colour() {
        let mut s = state();
        s.tool = Tool::Rect;
        s.set_fill("#e03131");
        let (no_fill, colour) = fill_row_state(&s);
        assert!(!no_fill);
        assert_eq!(colour, Mixed::Value("#e03131".into()));

        // The None swatch presses to this.
        s.set_fill_style(FillStyle::None);
        let (no_fill, _) = fill_row_state(&s);
        assert!(no_fill);
        assert_eq!(s.defaults.fill, "#e03131", "the colour is kept in memory");
        s.sync_hex();
        assert_eq!(s.fill_hex.borrow().text, "none");
    }

    #[test]
    fn a_selected_unfilled_shape_rings_no_fill() {
        let mut s = state();
        let mut shape = rect_at("a", 300.0, 300.0);
        shape.style.fill_style = FillStyle::None;
        s.store.document.elements.push(shape);
        s.selected = vec!["a".into()];
        assert!(fill_row_state(&s).0);
        s.set_fill("#e03131");
        assert!(!fill_row_state(&s).0);
    }

    #[test]
    fn none_in_the_fill_field_is_not_an_error() {
        let mut edit = rune::TextEdit::new("none");
        assert!(!hex_invalid(&edit));
        edit = rune::TextEdit::new("nope");
        assert!(hex_invalid(&edit));
    }
}

#[cfg(test)]
mod flow_panel_tests {
    use super::*;
    use crate::app::tests::state;
    use crate::scene::Element;
    use rune::{Env, Runtime};

    fn rt_for(s: AppState) -> Runtime<AppState> {
        let mut rt = Runtime::new(
            s,
            crate::view::view,
            (1200.0, 1400.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.on_key = Some(crate::app::on_key);
        rt.frame(0.0);
        rt
    }

    fn has(rt: &Runtime<AppState>, key: &str) -> bool {
        rt.elements().iter().any(|e| e.key.as_deref() == Some(key))
    }

    fn press(rt: &mut Runtime<AppState>, key: &str) {
        let [x, y, w, h] = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} is not on screen"))
            .rect;
        rt.pointer_down(x + w / 2.0, y + h / 2.0);
        rt.pointer_up(x + w / 2.0, y + h / 2.0);
        rt.frame(0.02);
    }

    #[test]
    fn flow_controls_edit_connector_defaults_through_the_panel() {
        let mut s = state();
        s.tool = Tool::Arrow;
        let mut rt = rt_for(s);
        press(&mut rt, "style-more");
        for key in [
            "style-section-FLOW",
            "style-flow-off",
            "style-flow-dots",
            "style-flow-dashes",
            "style-flow-comet",
            "style-flow-pulse",
        ] {
            assert!(has(&rt, key), "{key} is missing from the FLOW group");
        }
        assert!(rt.state.defaults.flow.is_none());
        assert!(!has(&rt, "style-flow-dir-reverse"));

        press(&mut rt, "style-flow-comet");
        assert_eq!(
            rt.state.defaults.flow.as_ref().map(|f| f.look),
            Some(FlowLook::Comet)
        );
        for key in [
            "style-flow-dir-forward",
            "style-flow-dir-reverse",
            "style-flow-dir-both",
            "style-flow-speed-slow",
            "style-flow-speed-normal",
            "style-flow-speed-fast",
            "flow-speed-slider",
            "flow-size-slider",
            "flow-colour-swatches-auto",
            "flow-hex-input",
        ] {
            assert!(has(&rt, key), "{key} is missing while flow is on");
        }
        press(&mut rt, "style-flow-dir-reverse");
        assert_eq!(
            rt.state.defaults.flow.as_ref().map(|f| f.direction),
            Some(FlowDirection::Reverse)
        );
        press(&mut rt, "style-flow-speed-fast");
        assert_eq!(
            rt.state.defaults.flow.as_ref().map(|f| f.speed),
            Some(200.0)
        );
        press(&mut rt, "style-flow-speed-slow");
        assert_eq!(rt.state.defaults.flow.as_ref().map(|f| f.speed), Some(40.0));
        rt.state.set_flow_size(4.5);
        assert_eq!(rt.state.defaults.flow.as_ref().map(|f| f.size), Some(4.5));
        let colour = rt.state.active_palette()[0].to_owned();
        press(&mut rt, &format!("flow-colour-swatches-{colour}"));
        assert_eq!(
            rt.state
                .defaults
                .flow
                .as_ref()
                .and_then(|f| f.color.clone()),
            Some(colour.clone())
        );
        assert_eq!(
            rt.state.flow_hex.borrow().text,
            colour.trim_start_matches('#')
        );
        *rt.state.flow_hex.borrow_mut() = rune::TextEdit::new("ff00aa");
        rt.state.apply_flow_hex();
        assert_eq!(
            rt.state
                .defaults
                .flow
                .as_ref()
                .and_then(|f| f.color.clone()),
            Some("#ff00aa".into())
        );
        press(&mut rt, "flow-colour-swatches-auto");
        assert_eq!(
            rt.state
                .defaults
                .flow
                .as_ref()
                .and_then(|f| f.color.clone()),
            None,
            "auto means the connector's stroke colour"
        );
        assert_eq!(rt.state.flow_hex.borrow().text, "auto");
        let arrow = rt.state.defaults.element("arrow", 0.0, 0.0);
        assert_eq!(
            arrow.style.flow.as_ref().map(|f| (f.look, f.speed, f.size)),
            Some((FlowLook::Comet, 40.0, 4.5)),
            "new connectors take the chosen flow"
        );
        press(&mut rt, "style-flow-off");
        assert!(rt.state.defaults.flow.is_none());
        assert!(!has(&rt, "style-flow-dir-reverse"));
        assert!(
            rt.state
                .defaults
                .element("arrow", 0.0, 0.0)
                .style
                .flow
                .is_none(),
            "turning flow off gives later connectors none"
        );
    }

    #[test]
    fn a_selected_flowing_connector_shows_and_edits_its_own_flow() {
        let mut s = state();
        let mut arrow = Element::new("arrow", 100.0, 100.0);
        arrow.id = "rel".into();
        (arrow.w, arrow.h) = (200.0, 0.0);
        arrow.points = vec![[0.0, 0.0], [200.0, 0.0]];
        arrow.style.flow = Some(Flow {
            look: FlowLook::Pulse,
            speed: 200.0,
            ..Default::default()
        });
        s.store.document.elements.push(arrow);
        s.selected = vec!["rel".into()];
        let mut rt = rt_for(s);
        press(&mut rt, "style-more");
        assert!(has(&rt, "style-section-FLOW"));
        assert!(has(&rt, "style-flow-speed-fast"));
        assert!(has(&rt, "style-flow-dir-forward"));
    }
    #[test]
    fn as_uml_use_case_connector_offers_include_and_extend_first() {
        use crate::app::tests::state;
        use crate::scene::{Bindings, Element, Relation, StencilRef};
        let shape = |id: &str, x: f32| {
            let mut e = Element::new("shape", x, 100.0);
            e.id = id.into();
            e.x = x;
            e.y = 100.0;
            e.w = 140.0;
            e.h = 70.0;
            e.stencil = Some(StencilRef {
                pack: "uml".into(),
                id: "use-case".into(),
                version: "1.0.0".into(),
            });
            e
        };
        let mut s = state();
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "rel".into();
        arrow.bindings = Some(Bindings {
            start_id: Some("a".into()),
            end_id: Some("b".into()),
            ..Default::default()
        });
        s.store.document.elements = vec![shape("a", 50.0), shape("b", 320.0), arrow];
        s.selected = vec!["rel".into()];
        s.style_more = true;
        let order = relation_order(&s);
        assert_eq!(&order[..2], &[Relation::Include, Relation::Extend]);
        let rt = rt_for(s);
        let keys: Vec<String> = rt
            .elements()
            .iter()
            .filter_map(|e| e.key.clone())
            .filter(|k| {
                k.starts_with("relation-choice-")
                    && k != "relation-choice"
                    && k != "relation-choice-none"
            })
            .collect();
        assert_eq!(
            keys.first().map(String::as_str),
            Some("relation-choice-include")
        );
        assert_eq!(
            keys.get(1).map(String::as_str),
            Some("relation-choice-extend")
        );
    }
}
