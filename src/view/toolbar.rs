//! The icon toolbar, the file menu beneath the title, and the brush flyout.
use super::{Palette, panel, small};
use crate::app::style::Mixed;
use crate::app::{AppState, Command, ExportFormat, Modal, Popover, Tool};
use rune::tok::type_;
use rune::{Color, El, LineCap, Path, Shape, canvas, col, el, row, text};

const ICON: f32 = 24.0;
const STROKE: f32 = 1.7;

fn shape() -> Shape {
    Shape::new().view_box(ICON, ICON)
}

fn circle(cx: f32, cy: f32, r: f32) -> Path {
    let k = r * 0.5523;
    Path::new()
        .move_to([cx + r, cy])
        .cubic_to([cx + r, cy + k], [cx + k, cy + r], [cx, cy + r])
        .cubic_to([cx - k, cy + r], [cx - r, cy + k], [cx - r, cy])
        .cubic_to([cx - r, cy - k], [cx - k, cy - r], [cx, cy - r])
        .cubic_to([cx + k, cy - r], [cx + r, cy - k], [cx + r, cy])
        .close()
}

/// A filled circle as a coarse polygon (good enough at icon size).
fn circle_points(cx: f32, cy: f32, r: f32) -> Vec<[f32; 2]> {
    (0..16)
        .map(|i| {
            let t = i as f32 / 16.0 * std::f32::consts::TAU;
            [cx + t.cos() * r, cy + t.sin() * r]
        })
        .collect()
}

/// Draws `name` on a 24 x 24 grid with Rune shapes (no glyph stand-ins), in `color`.
pub(super) fn icon(name: &str, color: Color) -> El {
    let s = match name {
        "select" => shape().fill(
            vec![
                [5.0, 3.5],
                [5.0, 18.5],
                [9.2, 14.6],
                [11.8, 20.5],
                [14.6, 19.2],
                [12.0, 13.4],
                [18.0, 13.4],
            ],
            color,
        ),
        "hand" => shape()
            .stroke(vec![[8.5, 13.0], [8.5, 5.2]], 1.9, color)
            .stroke(vec![[11.5, 13.0], [11.5, 4.4]], 1.9, color)
            .stroke(vec![[14.5, 13.0], [14.5, 5.0]], 1.9, color)
            .stroke(vec![[17.3, 13.5], [17.3, 7.2]], 1.9, color)
            .stroke_with(
                vec![
                    [7.0, 13.0],
                    [7.0, 20.0],
                    [12.0, 21.5],
                    [17.5, 20.0],
                    [17.5, 11.0],
                ],
                false,
                1.6,
                LineCap::Round,
                color,
            ),
        "pen" => shape()
            .stroke(vec![[6.0, 19.0], [15.5, 9.5]], 2.1, color)
            .fill(
                vec![[14.6, 9.0], [20.2, 3.4], [21.6, 4.8], [16.0, 10.4]],
                color,
            )
            .fill(
                vec![[5.0, 20.4], [6.6, 18.8], [7.6, 19.8], [6.0, 21.4]],
                color,
            ),
        "highlighter" => shape()
            .fill(
                vec![[7.0, 19.0], [12.0, 7.0], [16.0, 8.6], [11.0, 20.6]],
                color,
            )
            .stroke(vec![[12.0, 7.0], [16.4, 3.2]], 2.0, color),
        "eraser" => shape()
            .fill(
                vec![
                    [5.5, 14.0],
                    [13.5, 6.0],
                    [19.5, 12.0],
                    [13.0, 18.5],
                    [8.0, 18.5],
                ],
                color,
            )
            .stroke(vec![[8.0, 18.5], [5.0, 15.5]], 1.6, color),
        "rect" => shape().stroke_with(
            vec![[4.5, 6.0], [19.5, 6.0], [19.5, 18.0], [4.5, 18.0]],
            true,
            STROKE,
            LineCap::Round,
            color,
        ),
        "ellipse" => shape().stroke_path(&circle(12.0, 12.0, 7.6), STROKE, LineCap::Round, color),
        "diamond" => shape().stroke_with(
            vec![[12.0, 4.0], [20.0, 12.0], [12.0, 20.0], [4.0, 12.0]],
            true,
            STROKE,
            LineCap::Round,
            color,
        ),
        "line" => shape().stroke(vec![[5.0, 19.0], [19.0, 5.0]], STROKE, color),
        "arrow" => shape()
            .stroke(vec![[5.0, 19.0], [18.0, 6.0]], STROKE, color)
            .stroke(vec![[18.0, 6.0], [11.5, 6.6]], STROKE, color)
            .stroke(vec![[18.0, 6.0], [17.4, 12.5]], STROKE, color),
        "text" => shape()
            .stroke(vec![[5.5, 5.5], [18.5, 5.5]], STROKE, color)
            .stroke(vec![[12.0, 5.5], [12.0, 19.0]], STROKE, color),
        "sticky" => shape()
            .stroke_with(
                vec![
                    [5.0, 5.0],
                    [19.0, 5.0],
                    [19.0, 14.5],
                    [14.5, 19.0],
                    [5.0, 19.0],
                ],
                true,
                STROKE,
                LineCap::Round,
                color,
            )
            .stroke(
                vec![[14.5, 19.0], [14.5, 14.5], [19.0, 14.5]],
                STROKE,
                color,
            ),
        "frame" => shape()
            .stroke(vec![[5.0, 9.0], [5.0, 5.0], [9.0, 5.0]], STROKE, color)
            .stroke(vec![[15.0, 5.0], [19.0, 5.0], [19.0, 9.0]], STROKE, color)
            .stroke(
                vec![[19.0, 15.0], [19.0, 19.0], [15.0, 19.0]],
                STROKE,
                color,
            )
            .stroke(vec![[9.0, 19.0], [5.0, 19.0], [5.0, 15.0]], STROKE, color),
        "image" => shape()
            .stroke_with(
                vec![[4.5, 5.5], [19.5, 5.5], [19.5, 18.5], [4.5, 18.5]],
                true,
                STROKE,
                LineCap::Round,
                color,
            )
            .fill(circle_points(9.0, 10.0, 1.6), color)
            .stroke(
                vec![
                    [5.5, 17.5],
                    [10.5, 11.5],
                    [14.0, 15.0],
                    [16.5, 12.0],
                    [18.5, 14.5],
                ],
                STROKE,
                color,
            ),
        "code" => shape()
            .stroke(vec![[9.5, 6.0], [4.5, 12.0], [9.5, 18.0]], STROKE, color)
            .stroke(vec![[14.5, 6.0], [19.5, 12.0], [14.5, 18.0]], STROKE, color),
        "ui" => shape()
            .stroke_with(
                vec![[4.5, 5.5], [19.5, 5.5], [19.5, 18.5], [4.5, 18.5]],
                true,
                STROKE,
                LineCap::Round,
                color,
            )
            .fill(
                vec![[4.5, 5.5], [19.5, 5.5], [19.5, 9.0], [4.5, 9.0]],
                color,
            ),
        "eyedropper" => shape()
            .stroke(vec![[6.5, 17.5], [14.5, 9.5]], 2.1, color)
            .fill(circle_points(16.5, 7.5, 3.0), color)
            .fill(
                vec![[5.4, 18.6], [7.0, 17.0], [8.0, 18.0], [6.4, 19.6]],
                color,
            ),
        "laser" => shape()
            .stroke(vec![[6.0, 18.0], [15.0, 9.0]], 2.1, color)
            .fill(circle_points(17.0, 7.0, 1.6), color)
            .stroke(vec![[20.0, 4.0], [21.4, 2.6]], 1.4, color)
            .stroke(vec![[21.5, 7.0], [23.2, 7.0]], 1.4, color)
            .stroke(vec![[17.0, 3.0], [17.0, 1.3]], 1.4, color),
        "chevron-down" => shape().stroke_with(
            vec![[8.0, 10.0], [12.0, 14.0], [16.0, 10.0]],
            false,
            1.6,
            LineCap::Round,
            color,
        ),
        "chevron-up" => shape().stroke_with(
            vec![[8.0, 14.0], [12.0, 10.0], [16.0, 14.0]],
            false,
            1.6,
            LineCap::Round,
            color,
        ),
        "fill-none" => shape().stroke(vec![[5.0, 19.0], [19.0, 5.0]], STROKE, color),
        "fill-solid" => shape().fill(
            vec![[5.0, 5.0], [19.0, 5.0], [19.0, 19.0], [5.0, 19.0]],
            color,
        ),
        "fill-hatch" => shape()
            .stroke_with(
                vec![[4.5, 4.5], [19.5, 4.5], [19.5, 19.5], [4.5, 19.5]],
                true,
                1.4,
                LineCap::Round,
                color,
            )
            .stroke(vec![[5.0, 13.0], [13.0, 5.0]], 1.3, color)
            .stroke(vec![[5.0, 19.0], [19.0, 5.0]], 1.3, color)
            .stroke(vec![[11.0, 19.0], [19.0, 11.0]], 1.3, color),
        "fill-marker" => shape()
            .stroke_with(
                vec![[4.5, 4.5], [19.5, 4.5], [19.5, 19.5], [4.5, 19.5]],
                true,
                1.4,
                LineCap::Round,
                color,
            )
            .stroke(vec![[5.0, 13.0], [13.0, 5.0]], 1.2, color)
            .stroke(vec![[5.0, 19.0], [19.0, 5.0]], 1.2, color)
            .stroke(vec![[11.0, 19.0], [19.0, 11.0]], 1.2, color)
            .stroke(vec![[5.0, 7.0], [7.0, 5.0]], 1.2, color)
            .stroke(vec![[17.0, 19.0], [19.0, 17.0]], 1.2, color),
        "lock" => shape()
            .stroke_with(
                vec![[7.0, 11.0], [17.0, 11.0], [17.0, 19.0], [7.0, 19.0]],
                true,
                STROKE,
                LineCap::Round,
                color,
            )
            .stroke_path(
                &{
                    let r = 4.0;
                    Path::new()
                        .move_to([8.0, 11.0])
                        .line_to([8.0, 8.0])
                        .cubic_to([8.0, 8.0 - r], [16.0, 8.0 - r], [16.0, 8.0])
                        .line_to([16.0, 11.0])
                },
                STROKE,
                LineCap::Round,
                color,
            ),
        "eye" => shape()
            .stroke_path(&circle(12.0, 12.0, 2.6), STROKE, LineCap::Round, color)
            .stroke_with(
                vec![[3.0, 12.0], [12.0, 6.0], [21.0, 12.0], [12.0, 18.0]],
                true,
                STROKE,
                LineCap::Round,
                color,
            ),
        "trash" => shape()
            .stroke_with(
                vec![[6.5, 7.5], [17.5, 7.5], [16.5, 19.5], [7.5, 19.5]],
                true,
                STROKE,
                LineCap::Round,
                color,
            )
            .stroke(vec![[4.5, 7.5], [19.5, 7.5]], STROKE, color)
            .stroke(
                vec![[9.5, 7.5], [10.0, 4.5], [14.0, 4.5], [14.5, 7.5]],
                STROKE,
                color,
            ),
        "grip" => shape()
            .fill(circle_points(9.0, 7.0, 1.3), color)
            .fill(circle_points(15.0, 7.0, 1.3), color)
            .fill(circle_points(9.0, 12.0, 1.3), color)
            .fill(circle_points(15.0, 12.0, 1.3), color)
            .fill(circle_points(9.0, 17.0, 1.3), color)
            .fill(circle_points(15.0, 17.0, 1.3), color),
        _ => shape(),
    };
    canvas(s).size(19.0, 19.0)
}

/// An icon button: no text glyph, a tooltip with its shortcut, and the active wash when `on`.
fn tool(
    p: &Palette,
    key: &str,
    name: &str,
    tip: &str,
    shortcut: &str,
    on: bool,
    enabled: bool,
) -> El {
    let ink = if !enabled {
        p.muted.alpha(0.45)
    } else if on {
        p.accent
    } else {
        p.ink
    };
    col()
        .key(key)
        .center()
        .w(34.0)
        .h(34.0)
        .radius(7.0)
        .fill(if on { p.wash } else { Color::TRANSPARENT })
        .role("button")
        .label(tip)
        .focusable(enabled)
        .help(format!("{tip} — {shortcut}"))
        .child(icon(name, ink))
}

fn divider(p: &Palette) -> El {
    el().w(1.0).h(22.0).fill(p.border)
}

/// The icon toolbar under the title: tools grouped as in the design, a brush flyout on Pen,
/// and the active tool shown with the accent wash. Narrows its gaps down to the 900-wide
/// minimum instead of wrapping.
pub(super) fn toolbar(s: &AppState, w: f32, p: &Palette) -> El {
    let gap = if w < 1100.0 { 2.0 } else { 4.0 };
    let pen_group = row()
        .key("tool-pen-group")
        .gap(0.0)
        .items_center()
        .child(
            tool(p, "tool-pen", "pen", "Pen", "P", s.tool == Tool::Pen, true)
                .on_press_tx(|s: &mut AppState, tx| s.run(Command::SelectTool(Tool::Pen), tx)),
        )
        .child(
            col()
                .key("tool-pen-flyout")
                .center()
                .w(16.0)
                .h(34.0)
                .role("button")
                .label("Brush")
                .focusable(true)
                .help("Choose a brush")
                .child(icon("chevron-down", p.muted))
                .on_press(|s: &mut AppState| {
                    s.popover = if s.popover == Some(Popover::BrushFlyout) {
                        None
                    } else {
                        Some(Popover::BrushFlyout)
                    };
                }),
        );
    row()
        .key("toolbar-row")
        .gap(gap)
        .padding(5.0)
        .items_center()
        .child(
            tool(
                p,
                "tool-select",
                "select",
                "Select",
                "V",
                s.tool == Tool::Select,
                true,
            )
            .on_press_tx(|s: &mut AppState, tx| s.run(Command::SelectTool(Tool::Select), tx)),
        )
        .child(
            tool(p, "tool-hand", "hand", "Hand", "H", false, false)
                .help("Hand — H (pan; coming soon)"),
        )
        .child(pen_group)
        .child(
            tool(
                p,
                "tool-highlighter",
                "highlighter",
                "Highlighter",
                "M",
                false,
                false,
            )
            .help("Highlighter — M (coming soon)"),
        )
        .child(
            tool(p, "tool-eraser", "eraser", "Eraser", "E", false, false)
                .help("Eraser — E (coming soon)"),
        )
        .child(divider(p))
        .child(
            tool(p, "tool-rect", "rect", "Rectangle", "R", false, true)
                .on_press(|s: &mut AppState| s.insert("rect")),
        )
        .child(
            tool(p, "tool-ellipse", "ellipse", "Ellipse", "O", false, true)
                .on_press(|s: &mut AppState| s.insert("ellipse")),
        )
        .child(
            tool(p, "tool-diamond", "diamond", "Diamond", "G", false, true)
                .on_press(|s: &mut AppState| s.insert("diamond")),
        )
        .child(
            tool(p, "tool-line", "line", "Line", "L", false, true)
                .on_press(|s: &mut AppState| s.insert("line")),
        )
        .child(
            tool(
                p,
                "tool-arrow",
                "arrow",
                "Arrow",
                "A",
                s.tool == Tool::Arrow,
                true,
            )
            .on_press_tx(|s: &mut AppState, tx| s.run(Command::SelectTool(Tool::Arrow), tx)),
        )
        .child(divider(p))
        .child(
            tool(p, "tool-text", "text", "Text", "T", false, true)
                .on_press_tx(|s: &mut AppState, tx| s.run(Command::OpenText, tx)),
        )
        .child(
            tool(p, "tool-sticky", "sticky", "Sticky note", "S", false, true)
                .on_press(|s: &mut AppState| s.insert("sticky")),
        )
        .child(
            tool(p, "tool-frame", "frame", "Frame", "F", false, true)
                .on_press(|s: &mut AppState| s.insert("frame")),
        )
        .child(divider(p))
        .child(
            tool(p, "tool-image", "image", "Image", "I", false, false)
                .help("Image — I (paste an image for now)"),
        )
        .child(
            tool(p, "tool-code", "code", "Code card", "`", false, true)
                .on_press(|s: &mut AppState| s.insert("code")),
        )
        .child(
            tool(
                p,
                "tool-ui",
                "ui",
                "UI primitive",
                "U",
                s.modal == Modal::Picker,
                true,
            )
            .on_press(|s: &mut AppState| {
                if s.modal == Modal::None {
                    s.modal = Modal::Picker
                }
            }),
        )
        .child(divider(p))
        .child(
            tool(
                p,
                "tool-eyedropper",
                "eyedropper",
                "Eyedropper",
                "Q",
                false,
                false,
            )
            .help("Eyedropper — Q (coming soon)"),
        )
        .child(
            tool(p, "tool-laser", "laser", "Laser pointer", "Y", false, false)
                .help("Laser pointer — Y (coming soon)"),
        )
}

const BRUSHES: &[(crate::scene::Brush, &str, &str)] = &[
    (crate::scene::Brush::Pencil, "pen", "Pencil"),
    (crate::scene::Brush::Ink, "pen", "Ink"),
    (crate::scene::Brush::Brush, "pen", "Brush"),
    (crate::scene::Brush::Marker, "highlighter", "Marker"),
    (
        crate::scene::Brush::Highlighter,
        "highlighter",
        "Highlighter",
    ),
];

/// The brush flyout under the Pen button.
pub(super) fn brush_flyout(s: &AppState, p: &Palette) -> El {
    let current = match s.brush_value() {
        Mixed::Value(b) => Some(b),
        Mixed::Mixed => None,
    };
    let mut body = col().key("brush-flyout-list").padding(6.0).gap(2.0);
    for (brush, glyph, name) in BRUSHES {
        let active = current == Some(*brush);
        let brush = *brush;
        body = body.child(
            row()
                .key(format!("brush-{name}"))
                .gap(8.0)
                .items_center()
                .px(8.0)
                .py(6.0)
                .radius(6.0)
                .fill(if active { p.wash } else { Color::TRANSPARENT })
                .role("menuitemradio")
                .label(*name)
                .focusable(true)
                .child(icon(glyph, if active { p.accent } else { p.ink }))
                .child(small(p, *name))
                .on_press(move |s: &mut AppState| {
                    s.set_brush(brush);
                    s.popover = None;
                }),
        );
    }
    panel(p)
        .key("brush-flyout")
        .child(body)
        .absolute(90.0, 62.0)
        .w(170.0)
}

/// The compact file menu under the title: New, Open, Save, Save as, and Export.
pub(super) fn file_menu(p: &Palette) -> El {
    let item = |key: &'static str, label: &'static str| {
        row()
            .key(key)
            .px(10.0)
            .py(7.0)
            .radius(6.0)
            .role("menuitem")
            .label(label)
            .focusable(true)
            .child(text(label).font(type_::BODY).color(p.ink))
    };
    let body = col()
        .key("file-menu-list")
        .padding(6.0)
        .gap(1.0)
        .child(item("menu-new", "New").on_press(|s: &mut AppState| {
            s.popover = None;
            s.new_document();
        }))
        .child(
            item("menu-open", "Open…").on_press_tx(|s: &mut AppState, tx| {
                s.popover = None;
                s.open_file(tx);
            }),
        )
        .child(item("menu-save", "Save").on_press(|s: &mut AppState| {
            s.popover = None;
            s.save_drawing();
        }))
        .child(
            item("menu-save-as", "Save as…").on_press_tx(|s: &mut AppState, tx| {
                s.popover = None;
                s.save_as(tx);
            }),
        )
        .child(el().h(1.0).fill(p.border))
        .child(
            item("menu-export-png", "Export PNG…").on_press_tx(|s: &mut AppState, tx| {
                s.popover = None;
                s.export_as(tx, ExportFormat::Png);
            }),
        )
        .child(
            item("menu-export-svg", "Export SVG…").on_press_tx(|s: &mut AppState, tx| {
                s.popover = None;
                s.export_as(tx, ExportFormat::Svg);
            }),
        )
        .child(
            item("menu-export-pdf", "Export PDF…").on_press_tx(|s: &mut AppState, tx| {
                s.popover = None;
                s.export_as(tx, ExportFormat::Pdf);
            }),
        );
    panel(p)
        .key("file-menu")
        .child(body)
        .absolute(20.0, 76.0)
        .w(190.0)
}
