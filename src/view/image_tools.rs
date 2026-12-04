//! The image toolbar: shown above the one selected picture. Its tools draw on the picture (crop,
//! redact, spotlight, steps, callouts) or change it at once (trace, lock, reset, renumber).
use super::{Palette, button, panel, small};
use crate::app::AppState;
use crate::app::annotate::Mode;
use rune::{El, col, row};

/// Room the bar takes above the picture's top-left corner, in screen points.
const CLEARANCE: f32 = 52.0;
/// The top of the window the title bar and tools take up; the bar stays clear of it.
const ABOVE_CHROME: f32 = 120.0;
/// Estimated width of the whole bar, used only to keep it on screen.
const WIDTH: f32 = 800.0;

type Press = fn(&mut AppState);

pub(super) fn bar(s: &AppState, w: f32, p: &Palette) -> Option<El> {
    let picture = s.selected_picture()?;
    let anchor = s.world_to_screen(picture.x, picture.y);
    let mode = s.image_mode();
    let traced = picture
        .image
        .as_ref()
        .is_some_and(|data| data.trace.is_some());
    let locked = picture.locked;
    let x = anchor[0].min(w - WIDTH - 8.0).max(8.0);
    // Above the picture when there is room under the title bar, else just below it.
    let bottom = s.world_to_screen(picture.x, picture.y + picture.h)[1];
    let y = if anchor[1] - CLEARANCE >= ABOVE_CHROME {
        anchor[1] - CLEARANCE
    } else {
        bottom + 10.0
    };
    let tools: [(&str, bool, Press); 9] = [
        ("Crop", mode == Mode::Crop, |s| s.set_image_mode(Mode::Crop)),
        ("Redact", mode == Mode::Redact, |s| {
            s.set_image_mode(Mode::Redact)
        }),
        ("Trace", traced, |s| {
            s.image_action(crate::app::annotate::Action::Trace)
        }),
        ("Steps", mode == Mode::Steps, |s| {
            s.set_image_mode(Mode::Steps)
        }),
        ("Callout", mode == Mode::Callout, |s| {
            s.set_image_mode(Mode::Callout)
        }),
        ("Spotlight", mode == Mode::Spotlight, |s| {
            s.set_image_mode(Mode::Spotlight)
        }),
        ("Lock", locked, |s| {
            s.image_action(crate::app::annotate::Action::Lock)
        }),
        ("Reset", false, |s| {
            s.image_action(crate::app::annotate::Action::Reset)
        }),
        ("Renumber", false, |s| {
            s.image_action(crate::app::annotate::Action::Renumber)
        }),
    ];
    let mut row_ = row().gap(4.0);
    for (label, active, press) in tools {
        row_ = row_.child(
            button(p, label, active)
                .key(format!("image-{label}"))
                .on_press(press),
        );
    }
    let mut body = col()
        .key("image-tools-list")
        .padding(6.0)
        .gap(4.0)
        .child(row_);
    if s.crop_draft().is_some() {
        body = body.child(small(p, "Enter applies the crop · Esc cancels"));
    }
    Some(panel(p).key("image-tools").absolute(x, y).child(body))
}
