//! What a presentation shows on top of its slide: the slide counter, and the replay's hint.
use super::{Palette, small};
use crate::app::{AppState, Modal};
use rune::tok::type_;
use rune::{El, col, text};
use std::time::Instant;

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
        root = root.child(
            col()
                .key("present-counter")
                .absolute(w / 2.0 - 36.0, h - 60.0)
                .w(72.0)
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
