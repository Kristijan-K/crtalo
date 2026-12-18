//! The style board bar: shown in place of nothing when the window's document is a style board. It names
//! the style, offers Save & compile, and shows the last compile's line. The state is in app/style_ui.rs.
use super::{Palette, button, panel, small};
use crate::app::style_ui::AI_DISCLOSURE;
use crate::app::{AppState, Modal};
use rune::{El, col, row, text};

const BAR_W: f32 = 600.0;

/// The bar along the bottom edge, centred, while a style board is open and no dialog is up. The
/// bottom corners keep the zoom and map controls.
pub(super) fn bar(root: El, s: &AppState, w: f32, _h: f32, p: &Palette) -> El {
    if s.modal != Modal::None {
        return root;
    }
    let Some((_, name)) = &s.style_bar.board else {
        return root;
    };
    let bar_w = (BAR_W * p.scale).round().min((w - 24.0).max(280.0));
    let left = ((w - bar_w) / 2.0).round().max(8.0);
    let bottom = (16.0 * p.scale).round().max(8.0);
    let mut card = panel(p)
        .key("style-board-bar")
        .role("toolbar")
        .label("Style board")
        .w(bar_w)
        .padding(p.sp(8.0).max(6.0))
        .gap(6.0)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(8.0)
                .child(
                    text(format!("Style board · {name}"))
                        .font(p.font_body())
                        .color(p.ink)
                        .truncate()
                        .grow(1.0),
                )
                .child(
                    button(p, "Rules only", false)
                        .key("style-board-rules-only")
                        .help("Saves and runs the rules pass locally; nothing is sent to AI")
                        .on_press(|s: &mut AppState| s.save_and_compile_rules_only()),
                )
                .child(
                    button(p, "Save & compile", true)
                        .key("style-board-compile")
                        .help("Saves, compiles the rules, then sends the board to the AI agent for the AI pass")
                        .on_press(|s: &mut AppState| s.save_and_compile()),
                ),
        )
        .child(
            small(p, AI_DISCLOSURE)
                .wrap()
                .key("style-board-disclosure"),
        );
    if let Some(hint) = &s.style_bar.hint {
        card = card.child(small(p, hint.clone()).wrap().key("style-board-hint"));
    }
    if let Some(status) = &s.style_bar.status {
        card = card.child(small(p, status.clone()).wrap().key("style-board-status"));
    }
    root.child(col().pin(Some(left), None, None, Some(bottom)).child(card))
}
