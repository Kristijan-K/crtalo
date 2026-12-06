//! What a presentation shows on top of its slide: the soft matte around the focused scene, the
//! auto-hiding presenter HUD, and the replay's hint. The matte is drawn with `canvas`, so it is
//! purely visual and never blocks a click or a drag from reaching the drawing.
use super::{Palette, button, panel, small};
use crate::app::{AppState, Modal, Tool};
use rune::tok::type_;
use rune::{Color, El, Shape, canvas, col, el, row, text};
use std::time::Instant;

/// The HUD's width and height, and how far its bottom sits above the window's bottom edge.
const HUD_WIDTH: f32 = 420.0;
const HUD_HEIGHT: f32 = 44.0;
const HUD_BOTTOM: f32 = 20.0;

/// Four dimming strips around `rect`, plus a subtle border on the scene itself. Everything outside
/// the focused scene fades back so the scene pops; nothing here takes input.
fn matte(rect: [f32; 4], w: f32, h: f32, p: &Palette) -> Option<El> {
    let x0 = rect[0].clamp(0.0, w);
    let y0 = rect[1].clamp(0.0, h);
    let x1 = rect[2].clamp(0.0, w);
    let y1 = rect[3].clamp(0.0, h);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let color = Color::BLACK.alpha(if p.dark { 0.55 } else { 0.42 });
    let quad = |a: f32, b: f32, c: f32, d: f32| vec![[a, b], [c, b], [c, d], [a, d]];
    let mut shape = Shape::new()
        .fill(quad(0.0, 0.0, w, y0), color)
        .fill(quad(0.0, y1, w, h), color)
        .fill(quad(0.0, y0, x0, y1), color)
        .fill(quad(x1, y0, w, y1), color);
    // A crisp hairline where the matte meets the scene, so its edge reads cleanly.
    if x1 > x0 && y1 > y0 {
        shape = shape.stroke(
            vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1], [x0, y0]],
            1.0,
            p.border.alpha(0.7),
        );
    }
    Some(
        canvas(shape)
            .key("present-matte")
            .size(w, h)
            .absolute(0.0, 0.0),
    )
}

/// A HUD button: a glyph or short label, muted (and inert-looking) at an end of the deck, and
/// marked active for the laser toggle.
fn hud_button(
    p: &Palette,
    label: &str,
    key: &str,
    active: bool,
    enabled: bool,
    help: &'static str,
) -> El {
    button(p, label, active)
        .key(key)
        .label(help)
        .help(help)
        .opacity(if enabled { 1.0 } else { 0.4 })
}

pub(super) fn overlay(root: El, s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    let now = Instant::now();
    let mut root = root;
    if let Some(rect) = s.presented_focus_rect([w, h], now)
        && let Some(matte) = matte(rect, w, h, p)
    {
        root = root.child(matte);
    }
    let hud_y = h - HUD_HEIGHT - HUD_BOTTOM;
    if s.modal == Modal::Replay {
        root = root.child(
            col()
                .key("present-hint")
                .absolute(w / 2.0 - 170.0, hud_y - 36.0)
                .w(340.0)
                .center()
                .child(small(p, "Replay · Space pauses · Esc stops")),
        );
    }
    let Some(alpha) = s.hud_alpha(now) else {
        if let Some(presenting) = s.slideshow.as_ref() {
            presenting.hud_rect.set(None);
        }
        return root;
    };
    let Some((index, count, label)) = s.slide_position() else {
        return root;
    };
    let hud_x = (w - HUD_WIDTH) / 2.0;
    if let Some(presenting) = s.slideshow.as_ref() {
        presenting
            .hud_rect
            .set(Some([hud_x, hud_y, hud_x + HUD_WIDTH, hud_y + HUD_HEIGHT]));
    }
    let counter = match label.as_deref().map(str::trim).filter(|l| !l.is_empty()) {
        Some(label) => format!("{} / {} · {}", index + 1, count, label),
        None => format!("{} / {}", index + 1, count),
    };
    let laser = s.tool == Tool::Laser;
    let bar = row()
        .gap(4.0)
        .items_center()
        .px(8.0)
        .py(6.0)
        .w_full()
        .child(
            hud_button(p, "◀", "present-prev", false, index > 0, "Previous scene")
                .on_press(|s: &mut AppState| s.present_previous()),
        )
        .child(
            col()
                .grow(1.0)
                .center()
                .child(text(counter).font(type_::LABEL).color(p.muted)),
        )
        .child(
            hud_button(
                p,
                "▶",
                "present-next",
                false,
                index + 1 < count,
                "Next scene",
            )
            .on_press(|s: &mut AppState| s.present_next()),
        )
        .child(el().w(1.0).h(18.0).fill(p.border.alpha(alpha)))
        .child(
            hud_button(
                p,
                "Replay",
                "present-replay",
                false,
                true,
                "Replay this scene (R)",
            )
            .on_press(|s: &mut AppState| s.replay_slide()),
        )
        .child(
            hud_button(
                p,
                "Laser",
                "present-laser",
                laser,
                true,
                "Laser pointer (Q)",
            )
            .on_press(|s: &mut AppState| s.toggle_laser()),
        )
        .child(
            hud_button(
                p,
                "Exit",
                "present-exit",
                false,
                true,
                "Exit presentation (Esc)",
            )
            .on_press_tx(|s: &mut AppState, tx| s.stop_presenting(tx)),
        );
    root.child(
        panel(p)
            .key("present-hud")
            .absolute(hud_x, hud_y)
            .w(HUD_WIDTH)
            .fill(p.panel.alpha(alpha))
            .border(1.0, p.border.alpha(alpha))
            .child(bar),
    )
}
