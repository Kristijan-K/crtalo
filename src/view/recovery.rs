//! The banner that offers an unsaved drawing from a window that is gone: Recover or Discard.
//! It shows only on a blank, untitled drawing, so it never replaces work in progress.
use super::{Palette, button, panel, small};
use crate::app::AppState;
use rune::{El, col, row};

const WIDTH: f32 = 420.0;

pub(super) fn banner(root: El, s: &AppState, w: f32, p: &Palette) -> El {
    let Some(offer) = &s.recovery.offer else {
        return root;
    };
    if s.file.is_some() || s.store.revision > 0 {
        return root;
    }
    root.child(
        panel(p)
            .key("recovery-banner")
            .absolute((w - WIDTH) / 2.0, 72.0)
            .w(WIDTH)
            .padding(12.0)
            .child(
                row()
                    .gap(12.0)
                    .center_y()
                    .child(col().grow(1.0).child(small(
                        p,
                        format!(
                            "Recover unsaved drawing from {}?",
                            offer.when.format("%H:%M")
                        ),
                    )))
                    .child(
                        button(p, "Recover", true)
                            .key("recover-drawing")
                            .on_press(|s: &mut AppState| s.recover_offer()),
                    )
                    .child(
                        button(p, "Discard", false)
                            .key("discard-recovery")
                            .on_press(|s: &mut AppState| s.discard_offer()),
                    ),
            ),
    )
}
