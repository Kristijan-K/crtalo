//! What a presentation shows on top of its slide: the slide counter, and the replay's hint.
use super::{Palette, small};
use crate::app::{AppState, Modal};
use rune::tok::type_;
use rune::{El, col, text};
use std::time::Instant;

const COUNTER_WIDTH: f32 = 72.0;
/// From the right edge of the window.
const COUNTER_EDGE: f32 = 16.0;
/// From the bottom edge of the window; the counter is about 28 points tall.
const COUNTER_BOTTOM: f32 = 40.0;

pub(super) fn overlay(root: El, s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    let mut root = root;
    if s.modal == Modal::Replay {
        root = root.child(
            col()
                .key("present-hint")
                .absolute(w / 2.0 - 140.0, h - 44.0)
                .w(280.0)
                .center()
                .child(small(p, "Replay · Space pauses · Esc stops")),
        );
    }
    if let Some((index, count, alpha)) = s.slide_counter(Instant::now()) {
        // The bottom-right corner, inside the margin the slide leaves on every side, so the counter
        // never covers the slide or its border.
        root = root.child(
            col()
                .key("present-counter")
                .absolute(w - COUNTER_WIDTH - COUNTER_EDGE, h - COUNTER_BOTTOM)
                .w(COUNTER_WIDTH)
                .center()
                .py(5.0)
                .radius(12.0)
                .fill(p.panel.alpha(alpha))
                .child(
                    text(format!("{} / {}", index + 1, count))
                        .font(type_::LABEL)
                        .color(p.muted.alpha(alpha)),
                ),
        );
    }
    root
}
