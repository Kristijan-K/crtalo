//! The image toolbar: shown above the one selected picture. Its tools edit the picture itself (crop,
//! redact, spotlight, reset). Pins, callouts, drawing over a picture and locking use the normal
//! tools and the right-click menu.
use super::{Palette, button, panel, small};
use crate::app::AppState;
use crate::app::annotate::Mode;
use rune::{El, col, row};

/// Room the bar takes above the picture's top-left corner, in screen points.
const CLEARANCE: f32 = 52.0;
/// The top of the window the title bar and tools take up; the bar stays clear of it.
const ABOVE_CHROME: f32 = 120.0;
/// Estimated width of the whole bar, used only to keep it on screen.
const WIDTH: f32 = 400.0;

type Press = fn(&mut AppState);

/// What the hint line under the buttons says for the mode in use, if a mode is in use.
fn hint(mode: Mode, draft: bool) -> Option<&'static str> {
    if draft {
        return Some("Enter applies the crop · Esc cancels");
    }
    match mode {
        Mode::Off => None,
        Mode::Crop => Some("Drag over the area to keep"),
        Mode::Redact => Some("Drag over the area to hide"),
        Mode::Spotlight => Some("Drag over the area to keep lit"),
    }
}

pub(super) fn bar(s: &AppState, w: f32, p: &Palette) -> Option<El> {
    let picture = s.selected_picture()?;
    let anchor = s.world_to_screen(picture.x, picture.y);
    let mode = s.image_mode();
    // Reset is offered only when there is an edit to undo.
    let edited = picture.image.as_ref().is_some_and(|data| {
        data.crop.is_some() || !data.redact.is_empty() || data.spotlight.is_some()
    });
    // Kept between the open side panels, so the bar never covers the style panel (its Colours and
    // Convert to shapes) or a panel on the right, even when the picture sits at the window's edge.
    let (left, right) = super::region_bar::clear_span(s, w, p);
    let x = anchor[0].clamp(left, (right - WIDTH).max(left));
    // Above the picture when there is room under the title bar, else just below it.
    let bottom = s.world_to_screen(picture.x, picture.y + picture.h)[1];
    let y = if anchor[1] - CLEARANCE >= ABOVE_CHROME {
        anchor[1] - CLEARANCE
    } else {
        bottom + 10.0
    };
    let tools: [(&str, bool, Press); 3] = [
        ("Crop", mode == Mode::Crop, |s| s.set_image_mode(Mode::Crop)),
        ("Redact", mode == Mode::Redact, |s| {
            s.set_image_mode(Mode::Redact)
        }),
        ("Spotlight", mode == Mode::Spotlight, |s| {
            s.set_image_mode(Mode::Spotlight)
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
    if edited {
        row_ = row_.child(
            button(p, "Reset", false)
                .key("image-Reset")
                .on_press(|s: &mut AppState| s.reset_selected_picture()),
        );
    }
    let mut body = col()
        .key("image-tools-list")
        .padding(6.0)
        .gap(4.0)
        .child(row_);
    if let Some(text) = hint(mode, s.crop_draft().is_some()) {
        body = body.child(small(p, text));
    }
    Some(panel(p).key("image-tools").absolute(x, y).child(body))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::ImageData;

    /// The buttons of the bar, by key, that are on screen now.
    fn buttons(rt: &rune::Runtime<AppState>) -> Vec<String> {
        rt.elements()
            .iter()
            .filter_map(|e| e.key.clone())
            .filter(|key| {
                key.strip_prefix("image-")
                    .is_some_and(|label| label.starts_with(char::is_uppercase))
            })
            .collect()
    }

    /// A picture on an empty drawing, selected, with the edits `edit` makes to it.
    fn bar_state(edit: impl FnOnce(&mut ImageData)) -> AppState {
        use crate::app::tests::state;
        use crate::scene::Element;
        let mut s = state();
        let mut picture = Element::new("image", 100.0, 100.0);
        (picture.x, picture.y, picture.w, picture.h) = (100.0, 100.0, 200.0, 200.0);
        picture.id = "img".into();
        let mut data = ImageData {
            asset: "sha256-0000000000000000000000000000000000000000000000000000000000000000.png"
                .into(),
            natural: [200.0, 200.0],
            ..ImageData::default()
        };
        edit(&mut data);
        picture.image = Some(data);
        s.store.document.elements.push(picture);
        s.selected = vec!["img".into()];
        s
    }

    #[test]
    fn the_bar_holds_crop_redact_and_spotlight_and_reset_only_when_there_is_an_edit() {
        use crate::app::tests::rt_for;
        let plain = rt_for(bar_state(|_| {}));
        assert_eq!(
            buttons(&plain),
            ["image-Crop", "image-Redact", "image-Spotlight"],
            "an untouched picture offers only the three edits"
        );
        for edit in [
            (|d: &mut ImageData| d.crop = Some([0.1, 0.1, 0.5, 0.5])) as fn(&mut ImageData),
            |d| d.redact.push([0.0, 0.0, 0.2, 0.2]),
            |d| d.spotlight = Some([0.1, 0.1, 0.5, 0.5]),
        ] {
            let edited = rt_for(bar_state(edit));
            assert_eq!(
                buttons(&edited),
                [
                    "image-Crop",
                    "image-Redact",
                    "image-Spotlight",
                    "image-Reset"
                ],
                "Reset appears once there is an edit to reset"
            );
        }
    }

    #[test]
    fn each_mode_says_what_to_drag_and_a_pending_crop_says_how_to_finish() {
        assert_eq!(hint(Mode::Off, false), None);
        assert_eq!(hint(Mode::Crop, false), Some("Drag over the area to keep"));
        assert_eq!(
            hint(Mode::Redact, false),
            Some("Drag over the area to hide")
        );
        assert_eq!(
            hint(Mode::Spotlight, false),
            Some("Drag over the area to keep lit")
        );
        assert_eq!(
            hint(Mode::Crop, true),
            Some("Enter applies the crop · Esc cancels"),
            "a crop waiting for Enter wins over the mode"
        );
    }
}
