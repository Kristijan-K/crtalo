//! The notice shown while another holder has this drawing's writer lease: an AI chat is editing it,
//! or another Crtalo window has it open. Take over makes this window the writer. See app/lease.rs.
use super::{Palette, button, panel};
use crate::app::AppState;
use crate::file_lease::Holder;
use rune::{El, col, row};

const WIDTH: f32 = 480.0;

pub(super) fn banner(root: El, s: &AppState, w: f32, p: &Palette) -> El {
    let Some(held) = &s.lease_notice else {
        return root;
    };
    if s.file.is_none() {
        return root;
    }
    let text = match held.holder {
        Holder::Headless => {
            "An AI chat (headless) is editing this drawing. Its next change will stop with a conflict if you edit here."
        }
        Holder::Window => {
            "Another Crtalo window has this drawing open. Take over to make this window its writer."
        }
    };
    let width = WIDTH.min((w - 24.0).max(200.0));
    root.child(
        panel(p)
            .key("lease-banner")
            .absolute(((w - width) / 2.0).max(12.0), 72.0)
            .w(width)
            .padding(12.0)
            .child(
                row()
                    .w_full()
                    .gap(12.0)
                    .center_y()
                    .child(col().grow(1.0).min_w(0.0).child(super::muted_wrap(p, text)))
                    .child(
                        button(p, "Take over", true)
                            .key("take-over-lease")
                            .on_press(|s: &mut AppState| s.take_over_lease()),
                    ),
            ),
    )
}
