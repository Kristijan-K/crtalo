//! The template board bar: shown along the bottom when the active tab is a template board.
//! It names the template, offers Save template (no compile), and shows the last save status.
use super::{Palette, button, panel, small};
use crate::app::{AppState, Modal};
use rune::{El, col, row, text};

const BAR_W: f32 = 520.0;

/// The bar along the bottom edge, centred, while a template board is open and no dialog is up.
pub(super) fn bar(root: El, s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    if s.modal != Modal::None {
        return root;
    }
    let Some((_, name, is_shared)) = &s.template_bar.board else {
        return root;
    };
    let bar_w = (BAR_W * p.scale).round().min((w - 24.0).max(280.0));
    let left = ((w - bar_w) / 2.0).round().max(8.0);
    let top = (h - 84.0 * p.scale).round().max(76.0);
    let prefix = if *is_shared {
        "Project template"
    } else {
        "Template board"
    };
    let mut card = panel(p)
        .key("template-board-bar")
        .role("toolbar")
        .label("Template board")
        .w(bar_w)
        .padding(p.sp(8.0).max(6.0))
        .gap(6.0)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(8.0)
                .child(
                    text(format!("{prefix} · {name}"))
                        .font(p.font_body())
                        .color(p.ink)
                        .truncate()
                        .grow(1.0),
                )
                .child(
                    button(p, "Save template", true)
                        .key("template-board-save")
                        .on_press(|s: &mut AppState| s.save_template_board()),
                ),
        );
    if let Some(status) = &s.template_bar.status {
        card = card.child(small(p, status.clone()).wrap().key("template-board-status"));
    }
    root.child(col().absolute(left, top).child(card))
}
