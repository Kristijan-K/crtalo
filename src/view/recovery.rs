//! The recovery offer: an unsaved drawing from a window that is gone, offered as Recover or
//! Discard. When the quick-start card is showing, the offer sits inside the top of that card
//! (see quick_start.rs, which calls `offer_row`); otherwise it is the standalone banner
//! below. Either way it shows only on a blank, untitled drawing, so recovering never
//! overwrites work in progress — where recovery cannot run, the offer says so instead of
//! presenting an inert Recover button.
use super::{Palette, button, panel};
use crate::app::AppState;
use rune::{El, col, row};

const WIDTH: f32 = 420.0;

/// Why an offer cannot be recovered right now, shown wherever the offer is presented but
/// the guarded recovery path would refuse to run.
pub(super) const MUST_RETURN_TO_BLANK: &str = "Return to a blank drawing to recover this copy.";

/// Whether the offered copy can be recovered here: a blank, untitled canvas. This mirrors
/// the guard in `AppState::recover_offer`.
pub(super) fn can_recover(s: &AppState) -> bool {
    s.file.is_none() && s.store.revision == 0
}

/// The recovery offer as one in-flow row: its timestamp, then Recover and Discard when
/// recovery can run here, or the explanation and Discard when it cannot. `None` when no
/// copy is waiting. Discard affects only the offered copy and may reveal the next one.
pub(super) fn offer_row(s: &AppState, p: &Palette) -> Option<El> {
    let offer = s.recovery.offer.as_ref()?;
    let when = offer.when.format("%H:%M").to_string();
    let message = if can_recover(s) {
        format!("Recover unsaved drawing from {when}?")
    } else {
        format!("Unsaved drawing from {when}. {MUST_RETURN_TO_BLANK}")
    };
    let mut line = row()
        .key("recovery-offer")
        .w_full()
        .gap(12.0)
        .center_y()
        .child(col().grow(1.0).min_w(0.0).child(super::muted_wrap(p, message)));
    if can_recover(s) {
        line = line.child(
            button(p, "Recover", true)
                .key("recover-drawing")
                .help("Recover this unsaved drawing as the current untitled drawing")
                .on_press(|s: &mut AppState| s.recover_offer()),
        );
    }
    line = line.child(
        button(p, "Discard", false)
            .key("discard-recovery")
            .help("Discard only this copy; another waiting copy may be offered next")
            .on_press(|s: &mut AppState| s.discard_offer()),
    );
    Some(line)
}

/// The standalone banner, shown only when the quick-start card is not: dismissing the card
/// never dismisses this offer. Bounded to the window at any size.
pub(super) fn banner(root: El, s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    if s.recovery.offer.is_none() || !can_recover(s) || s.quick_start_visible() {
        return root;
    }
    let width = WIDTH.min((w - 24.0).max(160.0));
    let x = ((w - width) / 2.0).max(12.0);
    let y = 72.0_f32.min((h - 76.0).max(12.0));
    let Some(offer) = offer_row(s, p) else {
        return root;
    };
    root.child(
        panel(p)
            .key("recovery-banner")
            .absolute(x, y)
            .w(width)
            .padding(12.0)
            .child(offer),
    )
}
