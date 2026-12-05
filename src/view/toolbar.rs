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

/// A stroke outline with a width that varies along it: `half(t)` is the half width at
/// `t` in 0..=1 along `points`, which must hold at least two points.
fn ribbon(points: &[[f32; 2]], half: impl Fn(f32) -> f32) -> Vec<[f32; 2]> {
    let n = points.len();
    let mut left = Vec::with_capacity(n);
    let mut right = Vec::with_capacity(n);
    for (i, p) in points.iter().enumerate() {
        let a = points[i.saturating_sub(1)];
        let b = points[(i + 1).min(n - 1)];
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len = (dx * dx + dy * dy).sqrt().max(1e-3);
        let (nx, ny) = (-dy / len, dx / len);
        let h = half(i as f32 / (n - 1) as f32);
        left.push([p[0] + nx * h, p[1] + ny * h]);
        right.push([p[0] - nx * h, p[1] - ny * h]);
    }
    right.reverse();
    left.extend(right);
    left
}

/// Points along a wave across the icon, with a fixed hand-made wobble so every sample reads as
/// drawn by hand.
const WOBBLE: [f32; 17] = [
    0.0, 0.5, -0.4, 0.6, -0.2, 0.4, -0.6, 0.2, 0.5, -0.4, 0.3, -0.5, 0.4, -0.2, 0.6, -0.3, 0.0,
];

fn wave(amp: f32, cycles: f32, phase: f32, wobble: f32) -> Vec<[f32; 2]> {
    (0..17)
        .map(|i| {
            let t = i as f32 / 16.0;
            let x = 2.5 + 19.0 * t;
            let y = 12.0 + amp * (std::f32::consts::TAU * cycles * t + phase).sin();
            [x, y + WOBBLE[i] * wobble]
        })
        .collect()
}

/// The yellow of the highlighter band, whatever the icon colour.
fn highlight_yellow() -> Color {
    rune::color::hex("#f2c94c").unwrap_or(Color::BLACK)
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
        // Brushes: each one draws its own stroke, so the four read apart at a glance.
        "brush-pencil" => shape()
            .stroke(vec![[4.5, 18.5], [19.5, 5.5]], 1.0, color)
            .fill(circle_points(7.5, 15.5, 0.7), color)
            .fill(circle_points(11.0, 12.0, 0.7), color)
            .fill(circle_points(14.5, 9.0, 0.7), color)
            .fill(circle_points(17.0, 7.0, 0.7), color),
        "brush-ink" => shape().fill(
            ribbon(
                &(0..=12)
                    .map(|i| {
                        let t = i as f32 / 12.0;
                        [
                            4.0 + 16.0 * t,
                            17.0 - 10.0 * t - 2.0 * (t * std::f32::consts::PI).sin(),
                        ]
                    })
                    .collect::<Vec<_>>(),
                |t| 0.25 + 1.4 * (t * std::f32::consts::PI).sin(),
            ),
            color,
        ),
        "brush-brush" => shape().fill(
            ribbon(
                &(0..=12)
                    .map(|i| {
                        let t = i as f32 / 12.0;
                        [
                            4.0 + 16.0 * t,
                            14.0 - 5.0 * t + 2.0 * (t * std::f32::consts::TAU).sin(),
                        ]
                    })
                    .collect::<Vec<_>>(),
                |t| 0.4 + 2.4 * (1.0 - t).powf(1.5),
            ),
            color,
        ),
        "brush-marker" => shape().stroke_with(
            vec![[4.5, 15.5], [19.5, 8.5]],
            false,
            6.0,
            LineCap::Butt,
            color.alpha(0.35),
        ),
        "brush-highlighter" => shape().stroke_with(
            vec![[4.5, 15.5], [19.5, 8.5]],
            false,
            6.0,
            LineCap::Butt,
            highlight_yellow().alpha(0.75),
        ),
        // Hand samples: the same wave drawn four ways, and a tapered one for the person's own hand.
        "hand-clean" => {
            shape().stroke_with(wave(3.0, 1.0, 0.0, 0.0), false, 1.6, LineCap::Round, color)
        }
        "hand-careful" => {
            shape().stroke_with(wave(3.0, 1.5, 0.0, 0.0), false, 1.2, LineCap::Round, color)
        }
        "hand-sketch" => shape()
            .stroke_with(wave(3.0, 1.0, 0.0, 0.9), false, 1.0, LineCap::Round, color)
            .stroke_with(
                wave(2.6, 1.0, 0.25, -0.7),
                false,
                1.0,
                LineCap::Round,
                color,
            ),
        "hand-loose" => {
            shape().stroke_with(wave(4.0, 0.8, 0.3, 1.6), false, 1.9, LineCap::Round, color)
        }
        "hand-mine" => shape().fill(
            ribbon(&wave(3.4, 1.2, 0.1, 0.5), |t| {
                0.3 + 1.0 * (t * std::f32::consts::PI).sin()
            }),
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
        "callout" => shape()
            .stroke_with(
                vec![[10.0, 4.5], [20.0, 4.5], [20.0, 12.0], [10.0, 12.0]],
                true,
                STROKE,
                LineCap::Round,
                color,
            )
            .stroke(vec![[4.5, 19.5], [9.5, 13.0]], STROKE, color),
        "pin" => shape()
            .stroke_path(&circle(12.0, 9.0, 5.4), STROKE, LineCap::Round, color)
            .stroke(vec![[12.0, 14.4], [12.0, 20.5]], STROKE, color),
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
        // A rubber stamp: a knob on a neck, a block with a flared base, and the surface it marks.
        "stamps" => shape()
            .stroke_path(&circle(12.0, 6.6, 2.6), STROKE, LineCap::Round, color)
            .stroke(vec![[12.0, 9.2], [12.0, 12.4]], STROKE, color)
            .stroke_with(
                vec![[7.0, 12.4], [17.0, 12.4], [18.5, 16.0], [5.5, 16.0]],
                true,
                STROKE,
                LineCap::Round,
                color,
            )
            .stroke(vec![[4.0, 19.5], [20.0, 19.5]], STROKE, color),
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
        // A dashed box with a numbered corner: a scene for the replay camera.
        "scene" => shape()
            .stroke(
                vec![
                    [4.0, 6.0],
                    [20.0, 6.0],
                    [20.0, 18.0],
                    [4.0, 18.0],
                    [4.0, 6.0],
                ],
                STROKE,
                color,
            )
            .fill(circle_points(7.0, 6.0, 2.6), color),
        // A dashed marquee with a corner handle: mark part of the canvas.
        "region" => shape()
            .stroke(vec![[5.0, 8.0], [5.0, 5.0], [8.0, 5.0]], STROKE, color)
            .stroke(vec![[11.0, 5.0], [13.0, 5.0]], STROKE, color)
            .stroke(vec![[16.0, 5.0], [19.0, 5.0], [19.0, 8.0]], STROKE, color)
            .stroke(vec![[19.0, 11.0], [19.0, 13.0]], STROKE, color)
            .stroke(vec![[5.0, 11.0], [5.0, 13.0]], STROKE, color)
            .stroke(vec![[5.0, 16.0], [5.0, 19.0], [8.0, 19.0]], STROKE, color)
            .stroke(vec![[11.0, 19.0], [13.0, 19.0]], STROKE, color)
            .fill(
                vec![[14.0, 14.0], [20.0, 16.5], [17.0, 17.3], [16.3, 20.2]],
                color,
            ),
        "laser" => shape()
            .stroke(vec![[6.0, 18.0], [15.0, 9.0]], 2.1, color)
            .fill(circle_points(17.0, 7.0, 1.6), color)
            .stroke(vec![[20.0, 4.0], [21.4, 2.6]], 1.4, color)
            .stroke(vec![[21.5, 7.0], [23.2, 7.0]], 1.4, color)
            .stroke(vec![[17.0, 3.0], [17.0, 1.3]], 1.4, color),
        "more" => shape()
            .fill(circle_points(6.0, 12.0, 1.7), color)
            .fill(circle_points(12.0, 12.0, 1.7), color)
            .fill(circle_points(18.0, 12.0, 1.7), color),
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
            .stroke(
                vec![
                    [5.5, 15.5],
                    [8.5, 9.5],
                    [11.5, 15.5],
                    [14.5, 9.5],
                    [17.5, 15.5],
                    [19.0, 11.0],
                ],
                1.3,
                color,
            ),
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
        "eye-off" => shape()
            .stroke_path(&circle(12.0, 12.0, 2.6), STROKE, LineCap::Round, color)
            .stroke_with(
                vec![[3.0, 12.0], [12.0, 6.0], [21.0, 12.0], [12.0, 18.0]],
                true,
                STROKE,
                LineCap::Round,
                color,
            )
            .stroke(vec![[4.0, 4.0], [20.0, 20.0]], STROKE, color),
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

/// An icon button: no text glyph, a tooltip with its name and a keycap for its shortcut, and the
/// active wash when `on`.
fn tool(p: &Palette, key: &str, name: &str, tip: &str, shortcut: &str, on: bool) -> El {
    col()
        .key(key)
        .center()
        .w(34.0)
        .h(34.0)
        .radius(7.0)
        .fill(if on { p.wash } else { Color::TRANSPARENT })
        .role("button")
        .label(tip)
        .focusable(true)
        .help(tip)
        .help_keys([shortcut])
        .child(icon(name, if on { p.accent } else { p.ink }))
}

fn divider(p: &Palette) -> El {
    el().w(1.0).h(22.0).fill(p.border)
}

/// The toolbar's width in points, from its fixed buttons: `collapsed` drops the five rarely
/// used tools into the More flyout and adds its button.
fn width_of(collapsed: bool, gap: f32) -> f32 {
    let (tools, dividers, children) = if collapsed {
        (526.0, 3.0, 21.0)
    } else {
        // The wide toolbar shows every More tool as a button, the Scene tool among them.
        (696.0, 4.0, 27.0)
    };
    tools + dividers + (children - 1.0) * gap + 12.0
}

/// Where the toolbar goes: centred in the room between the title box and the AI box, so it
/// never overlaps either. Returns `(x, width, collapsed)`.
pub(super) fn placement(w: f32) -> (f32, f32, bool) {
    let gap = gap_for(w);
    let room = (w - 290.0).max(0.0);
    let collapsed = width_of(false, gap) > room;
    let width = width_of(collapsed, gap);
    let centre = (180.0 + (w - 110.0).max(180.0)) / 2.0;
    let x = (centre - width / 2.0).max(180.0);
    (x, width, collapsed)
}

fn gap_for(w: f32) -> f32 {
    if w < 1100.0 { 2.0 } else { 4.0 }
}

/// The icon toolbar under the title: tools grouped as in the design, a brush flyout on Pen,
/// and the rarely used tools behind a More flyout when the window is narrow.
pub(super) fn toolbar(s: &AppState, w: f32, p: &Palette) -> El {
    let (_, _, collapsed) = placement(w);
    let pen_group = row()
        .key("tool-pen-group")
        .gap(0.0)
        .items_center()
        .child(
            tool(p, "tool-pen", "pen", "Pen", "P", s.tool == Tool::Pen)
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
    let mut row = row()
        .key("toolbar-row")
        .gap(gap_for(w))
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
            )
            .on_press_tx(|s: &mut AppState, tx| s.run(Command::SelectTool(Tool::Select), tx)),
        )
        .child(
            tool(p, "tool-hand", "hand", "Hand", "H", s.tool == Tool::Hand)
                .on_press_tx(|s: &mut AppState, tx| s.run(Command::SelectTool(Tool::Hand), tx)),
        )
        .child(pen_group)
        .child(
            tool(
                p,
                "tool-highlighter",
                "highlighter",
                "Highlighter",
                "M",
                s.tool == Tool::Highlighter,
            )
            .on_press_tx(|s: &mut AppState, tx| s.run(Command::SelectTool(Tool::Highlighter), tx)),
        )
        .child(
            tool(
                p,
                "tool-eraser",
                "eraser",
                "Eraser",
                "E",
                s.tool == Tool::Eraser,
            )
            .on_press_tx(|s: &mut AppState, tx| s.run(Command::SelectTool(Tool::Eraser), tx)),
        )
        .child(divider(p))
        .child(
            tool(p, "tool-rect", "rect", "Rectangle", "R", false)
                .on_press(|s: &mut AppState| s.insert("rect")),
        )
        .child(
            tool(p, "tool-ellipse", "ellipse", "Ellipse", "O", false)
                .on_press(|s: &mut AppState| s.insert("ellipse")),
        )
        .child(
            tool(p, "tool-diamond", "diamond", "Diamond", "G", false)
                .on_press(|s: &mut AppState| s.insert("diamond")),
        )
        .child(
            tool(p, "tool-line", "line", "Line", "L", false)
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
            )
            .on_press_tx(|s: &mut AppState, tx| s.run(Command::SelectTool(Tool::Arrow), tx)),
        )
        .child(divider(p))
        .child(
            tool(p, "tool-text", "text", "Text", "T", false)
                .on_press_tx(|s: &mut AppState, tx| s.run(Command::OpenText, tx)),
        )
        .child(
            tool(p, "tool-sticky", "sticky", "Sticky note", "S", false)
                .on_press(|s: &mut AppState| s.insert("sticky")),
        )
        .child(
            tool(p, "tool-frame", "frame", "Frame", "F", false)
                .on_press(|s: &mut AppState| s.insert("frame")),
        )
        .child(
            tool(
                p,
                "tool-pin",
                "pin",
                "Pin (numbered marker)",
                "N",
                s.tool == Tool::Pin,
            )
            .on_press_tx(|s: &mut AppState, tx| s.run(Command::SelectTool(Tool::Pin), tx)),
        )
        .child(
            tool(
                p,
                "tool-callout",
                "callout",
                "Callout (arrow to a note)",
                "K",
                s.tool == Tool::Callout,
            )
            .on_press_tx(|s: &mut AppState, tx| s.run(Command::SelectTool(Tool::Callout), tx)),
        )
        .child(divider(p));
    if collapsed {
        row = row.child(
            tool(
                p,
                "tool-more",
                "more",
                "More tools",
                "",
                s.popover == Some(Popover::MoreTools),
            )
            .label("More tools")
            .help("More tools — image, code card, UI primitive, laser, eyedropper, region")
            .on_press(|s: &mut AppState| {
                s.popover = if s.popover == Some(Popover::MoreTools) {
                    None
                } else {
                    Some(Popover::MoreTools)
                };
            }),
        );
    } else {
        for item in MORE_TOOLS {
            row = row.child(more_tool_button(p, s, item));
        }
    }
    row
}

/// The tools the narrow toolbar keeps in its More flyout: key, glyph, name, shortcut, and what
/// pressing does.
#[derive(Clone, Copy)]
enum MoreAction {
    Tool(Tool),
    Image,
    Stamps,
    Code,
    Ui,
}

const MORE_TOOLS: &[(&str, &str, &str, &str, MoreAction)] = &[
    ("tool-image", "image", "Image", "I", MoreAction::Image),
    ("tool-code", "code", "Code card", "`", MoreAction::Code),
    ("tool-stamps", "stamps", "Stamps", "", MoreAction::Stamps),
    ("tool-ui", "ui", "UI primitive", "U", MoreAction::Ui),
    (
        "tool-laser",
        "laser",
        "Laser pointer",
        "Q",
        MoreAction::Tool(Tool::Laser),
    ),
    (
        "tool-eyedropper",
        "eyedropper",
        "Eyedropper",
        "Y",
        MoreAction::Tool(Tool::Eyedropper),
    ),
    (
        "tool-region",
        "region",
        "Region",
        "Z",
        MoreAction::Tool(Tool::Region),
    ),
    (
        "tool-scene",
        "scene",
        "Scene",
        "",
        MoreAction::Tool(Tool::Scene),
    ),
];

/// The Scene tool's help text, as the toolbar and the More flyout show it.
const SCENE_HELP: &str = "Scene: mark an area for the replay camera";

fn run_more(s: &mut AppState, action: MoreAction, tx: &mut rune::Tx) {
    s.popover = None;
    match action {
        MoreAction::Image => s.run(Command::ImportImage, tx),
        MoreAction::Stamps => s.open_stamps(),
        MoreAction::Tool(tool) => s.run(Command::SelectTool(tool), tx),
        MoreAction::Code => s.insert("code"),
        MoreAction::Ui => {
            if s.modal == Modal::None {
                s.modal = Modal::Picker
            }
        }
    }
}

/// One of the rarely used tools, as a toolbar button (wide toolbar) or a flyout row (narrow).
fn more_tool_button(p: &Palette, s: &AppState, item: &(&str, &str, &str, &str, MoreAction)) -> El {
    let (key, glyph, name, shortcut, action) = *item;
    let on = match action {
        MoreAction::Tool(tool) => s.tool == tool,
        MoreAction::Ui => s.modal == Modal::Picker,
        MoreAction::Image | MoreAction::Code | MoreAction::Stamps => false,
    };
    let button = tool(p, key, glyph, name, shortcut, on);
    let button = match action {
        MoreAction::Tool(Tool::Scene) => button.label(SCENE_HELP).help(SCENE_HELP),
        _ => button,
    };
    button.on_press_tx(move |s: &mut AppState, tx| run_more(s, action, tx))
}

/// The More flyout under the toolbar, for the narrow layout.
pub(super) fn more_flyout(s: &AppState, p: &Palette, x: f32) -> El {
    let mut body = col().key("more-tools-list").padding(6.0).gap(2.0);
    for item in MORE_TOOLS {
        let (key, glyph, name, shortcut, action) = *item;
        let on = match action {
            MoreAction::Tool(tool) => s.tool == tool,
            MoreAction::Ui => s.modal == Modal::Picker,
            MoreAction::Image | MoreAction::Code | MoreAction::Stamps => false,
        };
        body = body.child(
            row()
                .key(format!("more-{key}"))
                .gap(8.0)
                .items_center()
                .px(8.0)
                .py(6.0)
                .radius(6.0)
                .fill(if on { p.wash } else { Color::TRANSPARENT })
                .role("menuitem")
                .label(name)
                .focusable(true)
                .child(icon(glyph, if on { p.accent } else { p.ink }))
                .child(small(p, name))
                .child(el().grow(1.0))
                .child(small(p, shortcut))
                .on_press_tx(move |s: &mut AppState, tx| run_more(s, action, tx)),
        );
    }
    panel(p)
        .key("more-tools")
        .child(body)
        .absolute(x, 62.0)
        .w(190.0)
}

const BRUSHES: &[(crate::scene::Brush, &str, &str)] = &[
    (crate::scene::Brush::Pencil, "brush-pencil", "Pencil"),
    (crate::scene::Brush::Ink, "brush-ink", "Ink"),
    (crate::scene::Brush::Brush, "brush-brush", "Brush"),
    (crate::scene::Brush::Marker, "brush-marker", "Marker"),
    (
        crate::scene::Brush::Highlighter,
        "brush-highlighter",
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

/// The Insert menu under the document title.
pub(super) fn diagram_menu(p: &Palette) -> El {
    let item = |key: &'static str, label: &'static str| {
        row()
            .key(key)
            .px(10.0)
            .py(8.0)
            .radius(6.0)
            .role("menuitem")
            .label(label)
            .focusable(true)
            .child(text(label).font(type_::BODY).color(p.ink))
    };
    let body = col()
        .key("diagram-menu-list")
        .padding(6.0)
        .gap(1.0)
        .child(
            item("insert-horizontal-lanes", "Swimlanes · left to right").on_press(
                |s: &mut AppState| {
                    s.popover = None;
                    s.insert_lanes(crate::scene::LaneOrientation::Horizontal);
                },
            ),
        )
        .child(
            item("insert-vertical-lanes", "Swimlanes · top to bottom").on_press(
                |s: &mut AppState| {
                    s.popover = None;
                    s.insert_lanes(crate::scene::LaneOrientation::Vertical);
                },
            ),
        )
        .child(
            item("insert-database", "Database cylinder").on_press(|s: &mut AppState| {
                s.popover = None;
                s.insert("database");
            }),
        )
        .child(
            item("insert-erd", "ERD table").on_press(|s: &mut AppState| {
                s.popover = None;
                s.insert_erd();
            }),
        )
        .child(
            item("insert-timeline", "Timeline").on_press(|s: &mut AppState| {
                s.popover = None;
                s.insert_timeline();
            }),
        )
        .child(
            item("insert-markdown", "Markdown note").on_press(|s: &mut AppState| {
                s.popover = None;
                s.insert_markdown();
            }),
        );
    panel(p)
        .key("diagram-menu")
        .child(body)
        .absolute(20.0, 110.0)
        .w(230.0)
}

/// The compact file menu under the title: New, Open, Save, Save as, the image setting, and Export.
/// `embed` is whether the drawing keeps its images in its file, shown as a check.
pub(super) fn file_menu(p: &Palette, embed: bool, scenes: bool) -> El {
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
        .child(
            item("menu-save-as-single", "Save as single file…").on_press_tx(
                |s: &mut AppState, tx| {
                    s.popover = None;
                    s.save_as_single(tx);
                },
            ),
        )
        .child(
            item(
                "menu-embed-images",
                if embed {
                    "✓ Embed images in file"
                } else {
                    "Embed images in file"
                },
            )
            .on_press(|s: &mut AppState| {
                s.popover = None;
                s.toggle_embed_images();
            }),
        )
        .child(
            item(
                "menu-show-scenes",
                if scenes {
                    "✓ Show scenes"
                } else {
                    "Show scenes"
                },
            )
            .on_press(|s: &mut AppState| {
                s.popover = None;
                s.toggle_scenes_layer();
            }),
        )
        .child(el().h(1.0).fill(p.border))
        .child(
            item("menu-replay", "Replay drawing").on_press(|s: &mut AppState| {
                s.popover = None;
                s.open_replay();
            }),
        )
        .child(
            item("menu-history", "History…").on_press(|s: &mut AppState| {
                s.popover = None;
                s.open_history();
            }),
        )
        .child(
            item("menu-present", "Present").on_press(|s: &mut AppState| {
                s.popover = None;
                s.start_presenting();
            }),
        )
        .child(el().h(1.0).fill(p.border))
        .child(item("menu-export", "Export…").on_press(|s: &mut AppState| {
            s.popover = None;
            s.open_export(ExportFormat::Png);
        }));
    panel(p)
        .key("file-menu")
        .child(body)
        .absolute(20.0, 76.0)
        .w(190.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shortcut(name: &str) -> &'static str {
        MORE_TOOLS
            .iter()
            .find(|item| item.2 == name)
            .unwrap_or_else(|| panic!("{name} is in the toolbar"))
            .3
    }

    #[test]
    fn the_toolbar_keycaps_match_the_keys_that_select_laser_and_eyedropper() {
        assert_eq!(shortcut("Laser pointer"), "Q");
        assert_eq!(shortcut("Eyedropper"), "Y");
        assert_eq!(shortcut("Image"), "I");
    }

    #[test]
    fn stamps_and_image_have_different_icons() {
        let glyph = |name: &str| {
            MORE_TOOLS
                .iter()
                .find(|item| item.2 == name)
                .unwrap_or_else(|| panic!("{name} is in the toolbar"))
                .1
        };
        assert_ne!(glyph("Stamps"), glyph("Image"));
        assert_eq!(glyph("Stamps"), "stamps");
    }
}
