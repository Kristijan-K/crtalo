//! The icon toolbar, the file menu beneath the title, and the brush flyout.
use super::{Palette, panel, small};
use crate::app::files::Preview;
use crate::app::style::Mixed;
use crate::app::{AppState, Command, ExportFormat, Popover, Tool};
use crate::assets::Assets;
use crate::shortcut_text::shortcut_label;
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
        // Brushes: each one draws its own stroke, so the three read apart at a glance.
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
        // A solid felt-tip stroke: the marker is opaque now, like the ink.
        "brush-marker" => shape().stroke_with(
            vec![[4.5, 15.5], [19.5, 8.5]],
            false,
            6.0,
            LineCap::Butt,
            color,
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
        "triangle" => shape().stroke_with(
            vec![[12.0, 4.5], [19.5, 19.0], [4.5, 19.0]],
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
fn tool(p: &Palette, key: &str, name: &str, tip: &str, shortcut: &str, on: bool, size: f32) -> El {
    col()
        .key(key)
        .center()
        .w(size)
        .h(size)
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

/// A responsive toolbar: tools that do not fit remain available in More.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ToolbarMode {
    Wide,
    Normal,
    Compact,
}

#[derive(Clone, Copy)]
pub(super) struct ToolbarLayout {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    mode: ToolbarMode,
}

fn primary_visible(mode: ToolbarMode, key: &str) -> bool {
    match mode {
        ToolbarMode::Wide => true,
        ToolbarMode::Normal => !matches!(key, "tool-pin" | "tool-callout"),
        ToolbarMode::Compact => matches!(
            key,
            "tool-select" | "tool-hand" | "tool-pen" | "tool-rect" | "tool-arrow" | "tool-text"
        ),
    }
}

fn button_size_for(w: f32) -> f32 {
    if (1200.0..1280.0).contains(&w) {
        26.0
    } else if (1280.0..1360.0).contains(&w) {
        28.0
    } else if w < 1460.0 {
        32.0
    } else {
        34.0
    }
}

fn gap_for(w: f32) -> f32 {
    if (1200.0..1320.0).contains(&w) {
        1.0
    } else if w < 1410.0 {
        2.0
    } else {
        4.0
    }
}

fn width_of(mode: ToolbarMode, btn: f32, gap: f32) -> f32 {
    let primary = PRIMARY_TOOLS
        .iter()
        .filter(|item| primary_visible(mode, item.0))
        .count();
    let extra = if mode == ToolbarMode::Wide {
        MORE_TOOLS.len()
    } else {
        1
    };
    // Three groups of primary tools, the More group, and Insert, separated by four rules.
    // Trailing 8 pt matches the view's 4 pt row padding per side, and keeps the
    // Wide bar fitting beside the five-button top-right pill at 1200 pt
    // (see placement's RIGHT_RESERVE).
    let children = primary + extra + 1 + 4;
    primary as f32 * btn
        + 16.0
        + extra as f32 * btn
        + 66.0
        + 4.0
        + (children - 1) as f32 * gap
        + 8.0
}

pub(super) fn placement(w: f32) -> ToolbarLayout {
    // Leave space for the File and open-image strip. Tighten the tool spacing
    // before hiding tools on a standard 1200 pt desktop.
    let left_reserve = if w < 1200. {
        248.
    } else if w < 1320. {
        290.
    } else {
        304.
    };
    // Top-right pill holds AI | Share | Inspect | ? | Settings; the toolbar
    // centres in what is left so the two never overlap at 1200 pt in Wide mode.
    const RIGHT_RESERVE: f32 = 226.0;
    let btn = button_size_for(w);
    let gap = gap_for(w);
    let room = (w - left_reserve - RIGHT_RESERVE).max(0.0);
    let mode = if width_of(ToolbarMode::Wide, btn, gap) <= room {
        ToolbarMode::Wide
    } else if width_of(ToolbarMode::Normal, btn, gap) <= room {
        ToolbarMode::Normal
    } else {
        ToolbarMode::Compact
    };
    let width = width_of(mode, btn, gap);
    // In a small window use a second row, rather than covering the title or top-right pill.
    if width > room {
        ToolbarLayout {
            x: ((w - width) / 2.0).max(8.0),
            y: 86.0,
            width,
            mode,
        }
    } else {
        let centre = (left_reserve + (w - RIGHT_RESERVE).max(left_reserve)) / 2.0;
        ToolbarLayout {
            x: (centre - width / 2.0).max(left_reserve),
            y: 22.0,
            width,
            mode,
        }
    }
}

#[derive(Clone, Copy)]
enum MoreAction {
    Tool(Tool),
    Text,
    Stamps,
}
type ToolSpec = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    MoreAction,
);

const PRIMARY_TOOLS: &[ToolSpec] = &[
    (
        "tool-select",
        "select",
        "Select",
        "V",
        MoreAction::Tool(Tool::Select),
    ),
    (
        "tool-hand",
        "hand",
        "Hand",
        "H",
        MoreAction::Tool(Tool::Hand),
    ),
    ("tool-pen", "pen", "Pen", "P", MoreAction::Tool(Tool::Pen)),
    (
        "tool-highlighter",
        "highlighter",
        "Highlighter",
        "M",
        MoreAction::Tool(Tool::Highlighter),
    ),
    (
        "tool-eraser",
        "eraser",
        "Eraser",
        "E",
        MoreAction::Tool(Tool::Eraser),
    ),
    (
        "tool-rect",
        "rect",
        "Rectangle",
        "R",
        MoreAction::Tool(Tool::Rect),
    ),
    (
        "tool-ellipse",
        "ellipse",
        "Ellipse",
        "O",
        MoreAction::Tool(Tool::Ellipse),
    ),
    (
        "tool-diamond",
        "diamond",
        "Diamond",
        "G",
        MoreAction::Tool(Tool::Diamond),
    ),
    (
        "tool-triangle",
        "triangle",
        "Triangle",
        "U",
        MoreAction::Tool(Tool::Triangle),
    ),
    (
        "tool-line",
        "line",
        "Line",
        "L",
        MoreAction::Tool(Tool::Line),
    ),
    (
        "tool-arrow",
        "arrow",
        "Arrow",
        "A",
        MoreAction::Tool(Tool::Arrow),
    ),
    ("tool-text", "text", "Text", "T", MoreAction::Text),
    (
        "tool-sticky",
        "sticky",
        "Sticky note",
        "S",
        MoreAction::Tool(Tool::Sticky),
    ),
    (
        "tool-frame",
        "frame",
        "Frame",
        "F",
        MoreAction::Tool(Tool::Frame),
    ),
    (
        "tool-pin",
        "pin",
        "Pin (numbered marker)",
        "N",
        MoreAction::Tool(Tool::Pin),
    ),
    (
        "tool-callout",
        "callout",
        "Callout (arrow to a note)",
        "K",
        MoreAction::Tool(Tool::Callout),
    ),
];

/// Tools that do not fit on the bar in every window. Insert actions (Image, Code card, UI
/// components) live in the Insert menu only, so the two menus never offer the same thing twice.
const MORE_TOOLS: &[ToolSpec] = &[
    ("tool-stamps", "stamps", "Stamps", "B", MoreAction::Stamps),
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
        "X",
        MoreAction::Tool(Tool::Scene),
    ),
];

const SCENE_HELP: &str = "Scene (X): mark an area for the replay camera";

fn run_more(s: &mut AppState, action: MoreAction, tx: &mut rune::Tx) {
    s.popover = None;
    match action {
        MoreAction::Tool(tool) => s.run(Command::SelectTool(tool), tx),
        MoreAction::Text => s.run(Command::OpenText, tx),
        MoreAction::Stamps => s.open_stamps(),
    }
}

fn action_active(s: &AppState, action: MoreAction) -> bool {
    match action {
        MoreAction::Tool(tool) => s.tool == tool,
        _ => false,
    }
}

fn more_tool_button(p: &Palette, s: &AppState, item: &ToolSpec, btn: f32) -> El {
    let (key, glyph, name, shortcut, action) = *item;
    let (glyph, name) = if key == "tool-pen" {
        pen_face(s)
    } else {
        (glyph, name.to_owned())
    };
    let button = tool(
        p,
        key,
        glyph,
        &name,
        shortcut,
        action_active(s, action),
        btn,
    );
    let button = if matches!(action, MoreAction::Tool(Tool::Scene)) {
        button.label(SCENE_HELP).help(SCENE_HELP)
    } else {
        button
    };
    button.on_press(move |s: &mut AppState, tx: &mut rune::Tx| run_more(s, action, tx))
}

pub(super) fn toolbar(s: &AppState, w: f32, p: &Palette) -> El {
    let layout = placement(w);
    let btn = button_size_for(w);
    let mut bar = row()
        .key("toolbar-row")
        .gap(gap_for(w))
        .padding(4.0)
        .items_center();
    for (i, item) in PRIMARY_TOOLS.iter().enumerate() {
        if !primary_visible(layout.mode, item.0) {
            continue;
        }
        if i == 5 || i == 11 {
            bar = bar.child(divider(p));
        }
        if item.0 == "tool-pen" {
            bar = bar.child(
                row()
                    .key("tool-pen-group")
                    .gap(0.0)
                    .items_center()
                    .child(more_tool_button(p, s, item, btn))
                    .child(
                        col()
                            .key("tool-pen-flyout")
                            .center()
                            .w(16.0)
                            .h(btn)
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
                    ),
            );
        } else {
            bar = bar.child(more_tool_button(p, s, item, btn));
        }
    }
    bar = bar.child(divider(p));
    if layout.mode == ToolbarMode::Wide {
        for item in MORE_TOOLS {
            bar = bar.child(more_tool_button(p, s, item, btn));
        }
    } else {
        bar = bar.child(
            tool(
                p,
                "tool-more",
                "more",
                "More tools",
                "",
                s.popover == Some(Popover::MoreTools),
                btn,
            )
            .label("More tools")
            .help("More drawing tools")
            .on_press(|s: &mut AppState| {
                s.popover = if s.popover == Some(Popover::MoreTools) {
                    None
                } else {
                    Some(Popover::MoreTools)
                };
            }),
        );
    }
    bar.child(divider(p)).child(
        row()
            .key("diagram-menu-trigger")
            .w(66.0)
            .h(34.0)
            .center()
            .radius(7.0)
            .fill(if s.popover == Some(Popover::DiagramMenu) {
                p.wash
            } else {
                Color::TRANSPARENT
            })
            .role("button")
            .label("Insert")
            .focusable(true)
            .help("Insert elements, diagrams, tables and notes (/)")
            .child(text("Insert ▾").font(type_::LABEL).color(p.ink))
            .on_press(|s: &mut AppState| {
                s.uml.submenu_open = false;
                s.popover = if s.popover == Some(Popover::DiagramMenu) {
                    None
                } else {
                    Some(Popover::DiagramMenu)
                };
            }),
    )
}

/// The overflow is scrollable in short windows and includes every hidden primary tool.
/// Styled like the Insert menu: body text, icon in a fixed box so the glyphs line up,
/// and a keycap badge for the shortcut.
pub(super) fn more_flyout(s: &AppState, p: &Palette, w: f32, h: f32) -> El {
    let layout = placement(w);
    let mut body = col().key("more-tools-list").padding(6.0).gap(1.0);
    for item in PRIMARY_TOOLS
        .iter()
        .filter(|item| !primary_visible(layout.mode, item.0))
        .chain(MORE_TOOLS.iter())
    {
        let (key, glyph, name, shortcut, action) = *item;
        let on = action_active(s, action);
        body = body.child(
            row()
                .key(format!("more-{key}"))
                .gap(p.sp(10.0).max(6.0))
                .items_center()
                .px(p.sp(10.0).max(7.0))
                .py(p.sp(7.0).max(4.0))
                .radius(p.sp(6.0).max(4.0))
                .fill(if on { p.wash } else { Color::TRANSPARENT })
                .role("menuitem")
                .label(name)
                .focusable(true)
                .child(
                    col()
                        .w(20.0)
                        .h(20.0)
                        .center()
                        .child(icon(glyph, if on { p.accent } else { p.ink })),
                )
                .child(text(name).font(p.font_body()).color(p.ink).truncate())
                .child(el().grow(1.0))
                .child(menu_keycap(p, &format!("more-{key}"), shortcut))
                .on_press(move |s: &mut AppState, tx: &mut rune::Tx| run_more(s, action, tx)),
        );
    }
    let y = layout.y + 48.0;
    let menu_w = menu_width(p, MENU_W_MORE, w);
    let x = (layout.x + layout.width - menu_w).clamp(8.0, (w - menu_w - 8.0).max(8.0));
    panel(p)
        .key("more-tools")
        .absolute(x, y)
        .w(menu_w)
        .max_h((h - y - 10.0).max(40.0))
        .child(
            col()
                .key("more-tools-scroll")
                .w_full()
                .shrink()
                .min_h(0.0)
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .child(body),
        )
}

/// The Pen's brushes. The highlighter is not one of them: it has its own button, which draws it
/// behind the ink.
const BRUSHES: &[(crate::scene::Brush, &str, &str, &str)] = &[
    (crate::scene::Brush::Pencil, "brush-pencil", "Pencil", "1"),
    (crate::scene::Brush::Ink, "brush-ink", "Ink", "2"),
    (crate::scene::Brush::Marker, "brush-marker", "Marker", "3"),
];

/// The Pen button's icon and tooltip: the brush the pen draws with, so the toolbar says which one
/// is in use. A mixed selection has no single brush and keeps the generic pen.
fn pen_face(s: &AppState) -> (&'static str, String) {
    match s.brush_value() {
        Mixed::Value(crate::scene::Brush::Pencil) => ("brush-pencil", "Pen · Pencil".into()),
        Mixed::Value(crate::scene::Brush::Marker) => ("brush-marker", "Pen · Marker".into()),
        Mixed::Value(_) => ("brush-ink", "Pen · Ink".into()),
        Mixed::Mixed => ("pen", "Pen".into()),
    }
}

/// The brush flyout under the Pen button.
pub(super) fn brush_flyout(s: &AppState, p: &Palette, w: f32) -> El {
    let current = match s.brush_value() {
        Mixed::Value(b) => Some(b.as_offered()),
        Mixed::Mixed => None,
    };
    let mut body = col().key("brush-flyout-list").padding(6.0).gap(1.0);
    for (brush, glyph, name, key_hint) in BRUSHES {
        let active = current == Some(*brush);
        let brush = *brush;
        body = body.child(
            row()
                .key(format!("brush-{name}"))
                .gap(p.sp(10.0).max(6.0))
                .items_center()
                .px(p.sp(10.0).max(7.0))
                .py(p.sp(7.0).max(4.0))
                .radius(p.sp(6.0).max(4.0))
                .fill(if active { p.wash } else { Color::TRANSPARENT })
                .role("menuitemradio")
                .label(*name)
                .focusable(true)
                .child(
                    col()
                        .w(20.0)
                        .h(20.0)
                        .center()
                        .child(icon(glyph, if active { p.accent } else { p.ink })),
                )
                .child(text(*name).font(p.font_body()).color(p.ink).truncate())
                .child(el().grow(1.0))
                .child(menu_keycap(p, &format!("brush-{name}"), key_hint))
                .on_press(move |s: &mut AppState| {
                    s.set_brush(brush);
                    s.popover = None;
                }),
        );
    }
    let toggle_row = |key: &'static str, label: &'static str, on: bool| {
        row()
            .key(key)
            .gap(p.sp(10.0).max(6.0))
            .items_center()
            .px(p.sp(10.0).max(7.0))
            .py(p.sp(7.0).max(4.0))
            .radius(p.sp(6.0).max(4.0))
            .role("menuitemcheckbox")
            .label(label)
            .checked(on)
            .focusable(true)
            .child(text(label).font(p.font_body()).color(p.ink).truncate())
            .child(el().grow(1.0))
            .child(
                text(if on { "On" } else { "Off" })
                    .font(p.font_label())
                    .color(if on { p.accent } else { p.muted }),
            )
    };
    body = body
        .child(el().w_full().h(1.0).my(4.0).fill(p.border))
        .child(
            toggle_row(
                "brush-flyout-smoothing",
                "Stroke smoothing",
                s.stroke_smoothing(),
            )
            .help("Smooth recorded pen strokes (Off keeps raw points)")
            .on_press(|s: &mut AppState| s.toggle_stroke_smoothing()),
        )
        .child(
            toggle_row(
                "brush-flyout-hold-to-shape",
                "Hold to shape",
                s.settings.hold_to_shape,
            )
            .help("Pause at end of stroke to snap to shape (Alt+Shift+G)")
            .on_press(|s: &mut AppState| s.toggle_hold_to_shape()),
        );
    let menu_w = menu_width(p, 210.0, w);
    panel(p)
        .key("brush-flyout")
        .child(body)
        .absolute(
            (placement(w).x + 72.0).min((w - menu_w - 8.0).max(8.0)),
            placement(w).y + 48.0,
        )
        .w(menu_w)
}

/// The base widths of the popover menus at 100%. A menu grows with the interface size like the
/// text and padding inside it, and never wider than the window allows.
const MENU_W_INSERT: f32 = 326.0;
const MENU_W_MORE: f32 = 300.0;

/// The width of a popover menu at the current interface size, kept inside the window.
fn menu_width(p: &Palette, base: f32, w: f32) -> f32 {
    p.sp(base).min((w - 16.0).max(180.0))
}

/// A right-aligned keycap badge inside menu popovers. `row_key` is the key of the menu row it sits
/// in; the badge is keyed `{row}-keys` so tests can find it.
fn menu_keycap(p: &Palette, row_key: &str, keys: &str) -> El {
    let font = if p.scale >= 0.999 {
        rune::tok::TextStyle::new(11.0, 600.0).mono()
    } else {
        rune::tok::TextStyle::new((11.0 * p.scale).max(9.0), 600.0).mono()
    };
    row()
        .key(format!("{row_key}-keys"))
        .px(p.sp(6.0).max(4.0))
        .py(1.0)
        .radius(p.sp(5.0).max(4.0))
        .fill(p.wash)
        .border(1.0, p.border)
        .shrink_by(0.0)
        .child(
            text(shortcut_label(keys).into_owned())
                .font(font)
                .color(p.ink)
                .max_lines(1),
        )
}

fn menu_item(p: &Palette, key: &'static str, label: &str, shortcut: &'static str) -> El {
    let row = row()
        .key(key)
        .gap(p.sp(8.0).max(5.0))
        .px(p.sp(10.0).max(7.0))
        .py(p.sp(7.0).max(4.0))
        .items_center()
        .radius(p.sp(6.0).max(4.0))
        .role("menuitem")
        .label(label)
        .focusable(true)
        .child(text(label).font(p.font_body()).color(p.ink).truncate());
    if shortcut.is_empty() {
        row
    } else {
        row.child(el().grow(1.0))
            .child(menu_keycap(p, key, shortcut))
    }
}

/// Insert is anchored to the end of the toolbar, independently of the File menu.
pub(super) fn diagram_menu(p: &Palette, w: f32, h: f32, uml_open: bool) -> El {
    use crate::app::InsertKind;
    use crate::scene::LaneOrientation;
    let item = |key: &'static str, label: &'static str, shortcut: &'static str| {
        menu_item(p, key, label, shortcut)
    };
    let section = |label: &'static str| {
        row()
            .px(p.sp(10.0).max(7.0))
            .pt(p.sp(6.0).max(4.0))
            .pb(p.sp(2.0).max(1.0))
            .child(text(label).font(p.font_label()).color(p.muted))
    };
    let body = col()
        .key("diagram-menu-list")
        .padding(6.0)
        .gap(1.0)
        .child(
            item("insert-shapes", "Browse Elements & Shapes…", "Shift+S").on_press(
                |s: &mut AppState| {
                    s.popover = None;
                    s.open_shapes_panel();
                },
            ),
        )
        .child(section("DIAGRAMS FROM CODE"))
        .child(
            item("insert-diagram", "Diagram (Mermaid/D2)", "Shift+G").on_press(|s: &mut AppState| {
                s.popover = None;
                s.insert("diagram");
            }),
        )
        .child(section("STRUCTURED BLOCKS"))
        .child(
            item("insert-uml", "UML \u{25b8}", "Shift+U").on_press(|s: &mut AppState| {
                s.uml.submenu_open = true;
            }),
        )
        .child(
            item("insert-horizontal-lanes", "Horizontal swimlanes", "Alt+H").on_press(
                |s: &mut AppState| {
                    s.configure_insert(InsertKind::Lanes(LaneOrientation::Horizontal))
                },
            ),
        )
        .child(
            item("insert-vertical-lanes", "Vertical swimlanes", "Alt+V").on_press(
                |s: &mut AppState| s.configure_insert(InsertKind::Lanes(LaneOrientation::Vertical)),
            ),
        )
        .child(
            item("insert-database", "Database cylinder", "Shift+D").on_press(|s: &mut AppState| {
                s.popover = None;
                s.insert("database");
            }),
        )
        .child(
            item("insert-erd", "ERD table", "Shift+E")
                .on_press(|s: &mut AppState| s.configure_insert(InsertKind::Erd)),
        )
        .child(
            item("insert-table", "Table", "Shift+T")
                .on_press(|s: &mut AppState| s.configure_insert(InsertKind::Table)),
        )
        .child(
            item("insert-timeline", "Timeline", "Alt+T")
                .on_press(|s: &mut AppState| s.configure_insert(InsertKind::Timeline)),
        )
        .child(
            item("insert-chart", "Chart", "Alt+C").on_press(|s: &mut AppState| {
                s.popover = None;
                s.insert_chart();
            }),
        )
        .child(section("NOTES & MEDIA"))
        .child(
            item("insert-markdown", "Markdown note", "Shift+M").on_press(|s: &mut AppState| {
                s.popover = None;
                s.insert_markdown();
            }),
        )
        .child(
            item("insert-code", "Code card", "Backtick").on_press(|s: &mut AppState| {
                s.popover = None;
                s.insert("code");
            }),
        )
        .child(item("insert-image", "Image", "I").on_press(
            |s: &mut AppState, tx: &mut rune::Tx| {
                s.popover = None;
                s.run(Command::ImportImage, tx);
            },
        ))
        .child(
            item("insert-components", "My components", "Ctrl+Alt+Shift+L").on_press(
                |s: &mut AppState| {
                    s.popover = None;
                    s.open_components_library();
                },
            ),
        );
    let body = if uml_open {
        col()
            .key("diagram-menu-list")
            .padding(6.0)
            .gap(1.0)
            .child(
                item("insert-uml-back", "‹ Insert", "")
                    .on_press(|s: &mut AppState| s.uml.submenu_open = false),
            )
            .child(
                item("insert-uml-class", "Class", "C").on_press(|s: &mut AppState| {
                    s.popover = None;
                    s.uml.submenu_open = false;
                    s.insert("uml_class");
                }),
            )
            .child(
                item("insert-uml-sequence", "Sequence", "S").on_press(|s: &mut AppState| {
                    s.popover = None;
                    s.uml.submenu_open = false;
                    s.insert_sequence_diagram();
                }),
            )
            .child(
                item("insert-uml-all", "All UML shapes…", "A").on_press(|s: &mut AppState| {
                    s.popover = None;
                    s.uml.submenu_open = false;
                    s.open_shapes_panel_pack("uml");
                }),
            )
    } else {
        body
    };
    let layout = placement(w);
    let y = layout.y + 48.0;
    let menu_w = menu_width(p, MENU_W_INSERT, w);
    let x = (layout.x + layout.width - menu_w).clamp(8.0, (w - menu_w - 8.0).max(8.0));
    panel(p)
        .key("diagram-menu")
        .absolute(x, y)
        .w(menu_w)
        .max_h((h - y - 10.0).max(40.0))
        .child(
            col()
                .key("diagram-menu-scroll")
                .w_full()
                .shrink()
                .min_h(0.0)
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .child(body),
        )
}

/// A recent drawing's thumbnail in the File menu: the Open dialog's 300×188 preview, smaller.
const RECENT_THUMB: [f32; 2] = [48.0, 30.0];

/// One recent drawing in the File menu: its thumbnail, its name and how long ago it was opened.
fn recent_row(p: &Palette, i: usize, preview: &Preview, thumbs: Option<&Assets>, now: u64) -> El {
    let path = preview.path.clone();
    let thumb = [
        p.sp(RECENT_THUMB[0]).max(36.0),
        p.sp(RECENT_THUMB[1]).max(22.0),
    ];
    row()
        .key(format!("menu-recent-{i}"))
        .px(p.sp(10.0).max(7.0))
        .py(p.sp(5.0).max(3.0))
        .gap(p.sp(8.0).max(5.0))
        .radius(p.sp(6.0).max(4.0))
        .center_y()
        .role("menuitem")
        .label(format!("Open {}", preview.label))
        .help(crate::app::files::display(&preview.path))
        .focusable(true)
        .on_press(move |s: &mut AppState| {
            s.popover = None;
            s.open_recent(path.clone());
        })
        .child(super::files::preview_box(
            preview, thumbs, thumb, 4.0, p, false,
        ))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .child(
                    text(preview.label.clone())
                        .font(p.font_body())
                        .color(p.ink)
                        .truncate(),
                )
                .child(small(p, crate::app::files::ago(preview.at, now))),
        )
}

/// The compact file menu under the title: New, Open, the recent drawings, Save, Save as, and Export.
#[allow(clippy::too_many_arguments)]
pub(super) fn file_menu(
    p: &Palette,
    scenes: bool,
    has_file: bool,
    previews: &[Preview],
    thumbs: Option<&Assets>,
    w: f32,
    h: f32,
) -> El {
    let item =
        |key: &'static str, label: &str, shortcut: &'static str| menu_item(p, key, label, shortcut);
    let mut body = col()
        .key("file-menu-list")
        .w_full()
        .padding(p.sp(6.0).max(4.0))
        .gap(1.0)
        .child(
            item("menu-new", "New", "Ctrl+N").on_press(|s: &mut AppState| {
                s.popover = None;
                s.new_document();
            }),
        )
        .child(item("menu-open", "Open…", "Ctrl+O").on_press(
            |s: &mut AppState, tx: &mut rune::Tx| {
                s.popover = None;
                s.open_file(tx);
            },
        ))
        .child(
            item("menu-import-document", "Import document…", "").on_press(
                |s: &mut AppState, tx: &mut rune::Tx| {
                    s.popover = None;
                    s.open_doc_import_picker(tx);
                },
            ),
        )
        .child(el().h(1.0).fill(p.border))
        .child(item("menu-templates", "Templates…", "").on_press(|s: &mut AppState| {
            s.popover = None;
            s.open_templates_mode();
        }))
        .child(item("menu-styles", "Styles…", "").on_press(|s: &mut AppState| {
            s.popover = None;
            s.open_styles_mode();
        }))
        .child(
            item("menu-commands", "Command palette…", "Ctrl+Shift+P").on_press(
                |s: &mut AppState| {
                    s.popover = None;
                    s.open_command_palette();
                },
            ),
        );
    if !previews.is_empty() {
        body = body.child(
            row()
                .px(p.sp(10.0).max(7.0))
                .pt(p.sp(4.0).max(2.0))
                .child(text("RECENT").font(p.font_label()).color(p.muted)),
        );
        let now = crate::app::files::now_secs();
        for (i, preview) in previews.iter().enumerate() {
            body = body.child(recent_row(p, i, preview, thumbs, now));
        }
        body = body.child(el().h(1.0).fill(p.border));
    }
    let mut body = body
        .child(
            item("menu-save", "Save", "Ctrl+S").on_press(|s: &mut AppState| {
                s.popover = None;
                s.save_drawing();
            }),
        )
        .child(item("menu-save-as", "Save as", "Ctrl+Shift+S").on_press(
            |s: &mut AppState, tx: &mut rune::Tx| {
                s.popover = None;
                s.save_as(tx);
            },
        ));
    if has_file {
        body = body.child(
            item("menu-reveal", "Reveal in file manager", "").on_press(|s: &mut AppState| {
                s.popover = None;
                s.reveal_current_drawing();
            }),
        );
    }
    let body = body
        .child(item("menu-merge", "Merge drawing…", "").on_press(
            |s: &mut AppState, tx: &mut rune::Tx| {
                s.popover = None;
                s.merge_drawing(tx, false);
            },
        ))
        .child(item("menu-compare", "Compare with…", "").on_press(
            |s: &mut AppState, tx: &mut rune::Tx| {
                s.popover = None;
                s.merge_drawing(tx, true);
            },
        ))
        .child(item("menu-share", "Share live…", "").on_press(
            |s: &mut AppState, tx: &mut rune::Tx| {
                s.popover = None;
                s.start_share(tx);
            },
        ))
        .child(
            item("menu-live-connections", "Live connections…", "").on_press(|s: &mut AppState| {
                s.popover = None;
                s.open_live_connections();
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
                "Shift+X",
            )
            .on_press(|s: &mut AppState| {
                s.popover = None;
                s.toggle_scenes_layer();
            }),
        )
        .child(el().h(1.0).fill(p.border))
        .child(
            item("menu-replay", "Replay drawing", "Ctrl+R").on_press(|s: &mut AppState| {
                s.popover = None;
                s.open_replay();
            }),
        )
        .child(
            item("menu-history", "History", "Ctrl+H").on_press(|s: &mut AppState| {
                s.popover = None;
                s.open_history();
            }),
        )
        .child(item("menu-present", "Present", "F5").on_press(
            |s: &mut AppState, tx: &mut rune::Tx| {
                s.popover = None;
                s.start_presenting(tx);
            },
        ))
        .child(
            item("menu-presentation-settings", "Presentation settings…", "").on_press(
                |s: &mut AppState| {
                    s.open_presentation_settings();
                },
            ),
        )
        .child(el().h(1.0).fill(p.border))
        .child(
            item("menu-export", "Export", "Ctrl+Shift+E").on_press(|s: &mut AppState| {
                s.popover = None;
                s.open_export(ExportFormat::Png);
            }),
        );
    let y = 92.0;
    let menu_w = p.sp(288.0).max(248.0).min((w - 16.0).max(180.0));
    let x = 20.0_f32.min((w - menu_w - 8.0).max(8.0));
    panel(p)
        .key("file-menu")
        .absolute(x, y)
        .w(menu_w)
        .max_h((h - y - 10.0).max(40.0))
        .child(super::scroll_body("file-menu-scroll", body))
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
        assert_eq!(shortcut("Stamps"), "B");
        assert_eq!(shortcut("Laser pointer"), "Q");
        assert_eq!(shortcut("Eyedropper"), "Y");
        assert_eq!(shortcut("Scene"), "X");
    }

    #[test]
    fn every_more_tool_has_its_own_icon() {
        let mut seen = std::collections::HashSet::new();
        for item in MORE_TOOLS {
            assert!(seen.insert(item.1), "{} shares its icon", item.2);
        }
        assert_eq!(MORE_TOOLS[0].1, "stamps");
    }

    #[test]
    fn insert_actions_are_not_repeated_in_the_tools_menu() {
        for name in ["Image", "Code card"] {
            assert!(
                MORE_TOOLS.iter().all(|item| item.2 != name),
                "{name} is offered by both Insert and the tools menu"
            );
        }
    }

    #[test]
    fn the_pen_button_draws_the_brush_in_use_and_names_it() {
        use crate::scene::Brush;
        let mut s = AppState::new();
        for (brush, glyph, name) in [
            (Brush::Pencil, "brush-pencil", "Pen · Pencil"),
            (Brush::Ink, "brush-ink", "Pen · Ink"),
            (Brush::Brush, "brush-ink", "Pen · Ink"),
            (Brush::Marker, "brush-marker", "Pen · Marker"),
        ] {
            s.defaults.brush = brush;
            let (got_glyph, got_name) = pen_face(&s);
            assert_eq!((got_glyph, got_name.as_str()), (glyph, name), "{brush:?}");
        }
    }

    #[test]
    fn the_brush_flyout_offers_pencil_ink_and_marker_and_not_the_highlighter() {
        use crate::scene::Brush;
        let names: Vec<&str> = BRUSHES.iter().map(|(_, _, name, _)| *name).collect();
        assert_eq!(names, ["Pencil", "Ink", "Marker"]);
        assert!(
            BRUSHES
                .iter()
                .all(|(brush, _, _, _)| *brush != Brush::Highlighter)
        );
    }
}
