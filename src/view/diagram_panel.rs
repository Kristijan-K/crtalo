//! The diagram block's bar over a selected block, its warnings list, and the dashed highlight
//! around a node selected inside the block. Controls call the editor methods in app/diagram.rs.
use super::{Palette, button, panel, small};
use crate::app::{AppState, Modal};
use crate::import::graph::Direction;
use rune::{El, LineCap, Shape, canvas, col, row, text};

/// Room the bar takes above the block's top-left corner, in screen points.
const CLEARANCE: f32 = 88.0;
/// The top of the window the title bar and tools take up; the bar stays clear of it.
const ABOVE_CHROME: f32 = 120.0;
const BAR_WIDTH: f32 = 660.0;

fn direction_label(direction: Direction) -> &'static str {
    match direction {
        Direction::Down => "\u{2193}",
        Direction::Up => "\u{2191}",
        Direction::Right => "\u{2192}",
        Direction::Left => "\u{2190}",
    }
}

const DIRECTIONS: [Direction; 4] = [
    Direction::Down,
    Direction::Right,
    Direction::Up,
    Direction::Left,
];

/// The bar shown above one selected diagram block: language, direction, layout actions and
/// warnings.
pub(super) fn bar(s: &AppState, w: f32, p: &Palette) -> Option<El> {
    if s.versions.preview.is_some() {
        return None;
    }
    let e = s.selected_diagram()?;
    if e.locked {
        return None;
    }
    let data = e.diagram.as_ref()?;
    let lang_name = AppState::diagram_language_name(data.lang);
    let is_sequence = s.diagram_is_sequence(e);
    let current = s.diagram_effective_direction(e);
    let warnings = s.diagram_warnings(e);
    let error = s.diagram_error(e);
    let anchor = s.world_to_screen(e.x, e.y);
    let bar_w = BAR_WIDTH.min((w - 16.0).max(280.0));
    let x = anchor[0].min(w - bar_w - 8.0).max(8.0);
    let bottom = s.world_to_screen(e.x, e.y + e.h)[1];
    let y = if anchor[1] - CLEARANCE >= ABOVE_CHROME {
        anchor[1] - CLEARANCE
    } else {
        bottom + 10.0
    };

    let mut actions = row().key("diagram-actions").gap(4.0).items_center().child(
        button(p, lang_name, false)
            .key("diagram-lang")
            .help(format!("Diagram block · {lang_name} source")),
    );
    if is_sequence {
        if data.lang == crate::scene::DiagramLang::Mermaid {
            let add_active = s.sequence_add_active();
            let numbered = crate::uml::sequence::autonumber_enabled(&data.text);
            actions = actions
                .child(
                    button(p, "+ Participant", false)
                        .key("uml-add-participant")
                        .help("Append a participant declaration to the sequence")
                        .on_press(|s: &mut AppState| s.uml_sequence_add_participant()),
                )
                .child(
                    button(p, "+ Message", add_active)
                        .key("uml-add-message")
                        .help("Click the sender's lifeline, then the recipient's, and type the label")
                        .on_press(|s: &mut AppState| s.uml_sequence_begin_message()),
                )
                .child(
                    button(p, "Autonumber", numbered)
                        .key("uml-autonumber")
                        .help("Add or remove the autonumber line in the sequence source")
                        .on_press(|s: &mut AppState| s.uml_sequence_toggle_autonumber()),
                );
            if let Some(hint) = s.sequence_add_hint() {
                actions = actions.child(
                    small(p, hint)
                        .key("uml-sequence-hint")
                        .help("Cancel with Escape or by pressing + Message again"),
                );
            }
        }
    } else {
        let mut directions = row()
            .key("diagram-directions")
            .gap(2.0)
            .items_center()
            .child(small(p, "Direction"));
        for direction in DIRECTIONS {
            directions = directions.child(
                button(p, direction_label(direction), current == Some(direction))
                    .key(format!("diagram-direction-{}", direction.name()))
                    .help(format!("Direction: {}", direction.name()))
                    .on_press(move |s: &mut AppState| s.diagram_set_direction(direction)),
            );
        }
        actions = actions.child(directions).child(
            button(p, "Re-layout", false)
                .key("diagram-relayout")
                .help("Clear dragged node positions and lay out from the source")
                .on_press(|s: &mut AppState| s.diagram_relayout()),
        );
    }
    actions = actions
        .child(
            button(p, "Fit box", false)
                .key("diagram-fit-box")
                .help("Resize the box to the diagram's natural size")
                .on_press(|s: &mut AppState| s.diagram_fit_box()),
        )
        .child(
            button(
                p,
                match data.lang {
                    crate::scene::DiagramLang::Mermaid => "Convert to D2",
                    crate::scene::DiagramLang::D2 => "Convert to Mermaid",
                },
                false,
            )
            .key("diagram-convert-lang")
            .help("Rewrite the block's source in the other diagram language")
            .on_press(|s: &mut AppState| {
                s.diagram_convert_language();
            }),
        );
    let mut more = row()
        .key("diagram-more")
        .gap(4.0)
        .items_center()
        .child(
            button(p, "Convert to shapes", false)
                .key("diagram-to-shapes")
                .help("Replace this block with loose shapes and arrows")
                .on_press(|s: &mut AppState| {
                    s.diagram_convert_to_shapes();
                }),
        )
        .child(
            button(p, "Copy source", false)
                .key("diagram-copy-source")
                .help("Copy the block's source text")
                .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.diagram_copy_source(tx)),
        );
    let count = warnings.len();
    if count > 0 {
        more = more.child(
            button(
                p,
                format!("{count} warning{}", if count == 1 { "" } else { "s" }),
                s.diagram.warnings_open,
            )
            .key("diagram-warnings")
            .help("Show or hide parse warnings")
            .on_press(|s: &mut AppState| s.diagram_toggle_warnings()),
        );
    }
    let mut body = col()
        .key("diagram-bar-list")
        .padding(6.0)
        .gap(4.0)
        .child(actions)
        .child(more);
    if let Some(error) = error {
        body = body.child(
            text(format!("Diagram error: {error}"))
                .key("diagram-error")
                .font(p.font_label())
                .color(p.danger)
                .w_full()
                .wrap(),
        );
    }
    if s.diagram.warnings_open && count > 0 {
        let mut list = col().key("diagram-warnings-list").gap(2.0).w_full();
        for (index, warning) in warnings.into_iter().enumerate() {
            list = list.child(
                text(warning)
                    .key(format!("diagram-warning-{index}"))
                    .font(p.font_label())
                    .color(p.muted)
                    .w_full()
                    .wrap(),
            );
        }
        body = body.child(list);
    }
    Some(
        panel(p)
            .key("diagram-bar")
            .absolute(x, y)
            .w(bar_w)
            .child(body),
    )
}

fn dash_edge(mut shape: Shape, a: [f32; 2], b: [f32; 2], colour: rune::Color) -> Shape {
    let length = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
    let (ux, uy) = (
        (b[0] - a[0]) / length.max(1.0),
        (b[1] - a[1]) / length.max(1.0),
    );
    let mut at = 0.0;
    while at < length {
        let end = (at + 7.0).min(length);
        shape = shape.line(
            [a[0] + ux * at, a[1] + uy * at],
            [a[0] + ux * end, a[1] + uy * end],
            1.8,
            LineCap::Butt,
            colour,
        );
        at += 12.0;
    }
    shape
}

/// The dashed child highlight around a node selected inside the block.
pub(super) fn inner_overlay(root: El, s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    if s.modal != Modal::None
        || s.canvas_only
        || s.preview.is_some()
        || s.versions.preview.is_some()
        || s.presenting()
    {
        return root;
    }
    let Some(rect) = s.diagram_inner_rect() else {
        return root;
    };
    let [x0, y0] = s.world_to_screen(rect[0], rect[1]);
    let [x1, y1] = s.world_to_screen(rect[0] + rect[2], rect[1] + rect[3]);
    let (left, right) = (x0.min(x1), x0.max(x1));
    let (top, bottom) = (y0.min(y1), y0.max(y1));
    if right < -20.0 || bottom < -20.0 || left > w + 20.0 || top > h + 20.0 {
        return root;
    }
    let mut shape = Shape::new().fill(
        vec![[left, top], [right, top], [right, bottom], [left, bottom]],
        p.accent.alpha(0.08),
    );
    shape = dash_edge(shape, [left, top], [right, top], p.accent);
    shape = dash_edge(shape, [right, top], [right, bottom], p.accent);
    shape = dash_edge(shape, [right, bottom], [left, bottom], p.accent);
    shape = dash_edge(shape, [left, bottom], [left, top], p.accent);
    root.child(
        canvas(shape)
            .key("diagram-inner-highlight")
            .absolute(0.0, 0.0)
            .size(w, h),
    )
}
