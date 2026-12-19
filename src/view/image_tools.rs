//! The image toolbar: shown above the one selected picture. Its tools edit the picture itself (crop,
//! redact, blur, pixelate, spotlight, reset). Pins, callouts, drawing over a picture and locking
//! use the normal tools and the right-click menu.
use super::{Palette, button, panel, small};
use crate::app::AppState;
use crate::app::annotate::Mode;
use crate::scene::OBSCURE_PRESETS;
use rune::{El, col, row};

/// Room the bar takes above the picture's top-left corner, in screen points.
const CLEARANCE: f32 = 52.0;
/// The top of the window the title bar and tools take up; the bar stays clear of it.
const ABOVE_CHROME: f32 = 120.0;
/// Estimated width of the whole bar, used only to keep it on screen.
const WIDTH: f32 = 460.0;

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
        Mode::Blur => Some("Drag over what to blur. Use Redact for secrets."),
        Mode::Pixelate => Some("Drag over what to pixelate. Use Redact for secrets."),
        Mode::Spotlight => Some("Drag over the area to keep lit"),
    }
}

pub(super) fn bar(s: &AppState, w: f32, p: &Palette) -> Option<El> {
    let picture = s.selected_picture()?;
    let anchor = s.world_to_screen(picture.x, picture.y);
    let mode = s.image_mode();
    // Reset is offered only when there is an edit to undo.
    let edited = picture.image.as_ref().is_some_and(|data| {
        data.crop.is_some()
            || !data.redact.is_empty()
            || !data.obscure.is_empty()
            || data.spotlight.is_some()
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
    let tools: [(&str, bool, Press); 5] = [
        ("Crop", mode == Mode::Crop, |s| s.set_image_mode(Mode::Crop)),
        ("Redact", mode == Mode::Redact, |s| {
            s.set_image_mode(Mode::Redact)
        }),
        ("Blur", mode == Mode::Blur, |s| s.set_image_mode(Mode::Blur)),
        ("Pixelate", mode == Mode::Pixelate, |s| {
            s.set_image_mode(Mode::Pixelate)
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
    if matches!(mode, Mode::Blur | Mode::Pixelate) {
        let strength = s.obscure_strength();
        let chips: [(&str, &str, f32, Press); 3] = [
            ("light", "Light", OBSCURE_PRESETS[0].1, |s| {
                s.set_obscure_strength(OBSCURE_PRESETS[0].1)
            }),
            ("medium", "Medium", OBSCURE_PRESETS[1].1, |s| {
                s.set_obscure_strength(OBSCURE_PRESETS[1].1)
            }),
            ("strong", "Strong", OBSCURE_PRESETS[2].1, |s| {
                s.set_obscure_strength(OBSCURE_PRESETS[2].1)
            }),
        ];
        let mut strengths = row().key("image-strengths").gap(4.0);
        for (name, label, value, press) in chips {
            strengths = strengths.child(
                button(p, label, (strength - value).abs() < 1e-6)
                    .key(format!("image-strength-{name}"))
                    .on_press(press),
            );
        }
        body = body.child(strengths);
    }
    if let Some(text) = hint(mode, s.crop_draft().is_some()) {
        body = body.child(small(p, text));
    }
    if matches!(mode, Mode::Redact | Mode::Blur | Mode::Pixelate) {
        body = body.child(small(p, "Alt+click a region to remove it"));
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
    fn the_bar_holds_crop_redact_blur_pixelate_and_spotlight_and_reset_only_when_there_is_an_edit()
    {
        use crate::app::tests::rt_for;
        let plain = rt_for(bar_state(|_| {}));
        assert_eq!(
            buttons(&plain),
            [
                "image-Crop",
                "image-Redact",
                "image-Blur",
                "image-Pixelate",
                "image-Spotlight"
            ],
            "an untouched picture offers only the five edits"
        );
        for edit in [
            (|d: &mut ImageData| d.crop = Some([0.1, 0.1, 0.5, 0.5])) as fn(&mut ImageData),
            |d| d.redact.push([0.0, 0.0, 0.2, 0.2]),
            |d| {
                d.obscure.push(crate::scene::Obscure {
                    rect: [0.0, 0.0, 0.2, 0.2],
                    kind: crate::scene::ObscureKind::Blur,
                    strength: 0.015,
                })
            },
            |d| d.spotlight = Some([0.1, 0.1, 0.5, 0.5]),
        ] {
            let edited = rt_for(bar_state(edit));
            assert_eq!(
                buttons(&edited),
                [
                    "image-Crop",
                    "image-Redact",
                    "image-Blur",
                    "image-Pixelate",
                    "image-Spotlight",
                    "image-Reset"
                ],
                "Reset appears once there is an edit to reset"
            );
        }
    }

    /// The keys of every button or group in the bar, in screen order.
    fn keys(rt: &rune::Runtime<AppState>) -> Vec<String> {
        rt.elements()
            .iter()
            .filter_map(|e| e.key.clone())
            .filter(|key| key.starts_with("image-"))
            .collect()
    }

    fn press(rt: &mut rune::Runtime<AppState>, key: &str) {
        let [x, y, w, h] = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} is not on screen"))
            .rect;
        let (x, y) = (x + w / 2.0, y + h / 2.0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.02);
    }

    #[test]
    fn blur_and_pixelate_show_the_three_strength_chips_and_choosing_one_sets_the_strength() {
        use crate::app::tests::rt_for;
        for mode in [Mode::Blur, Mode::Pixelate] {
            let mut s = bar_state(|_| {});
            s.set_image_mode(mode);
            let mut rt = rt_for(s);
            assert_eq!(
                keys(&rt)
                    .into_iter()
                    .filter(|key| key.starts_with("image-strength-"))
                    .collect::<Vec<_>>(),
                [
                    "image-strength-light",
                    "image-strength-medium",
                    "image-strength-strong"
                ],
                "the three strength chips appear for {mode:?}"
            );
            assert_eq!(
                rt.state.obscure_strength(),
                OBSCURE_PRESETS[1].1,
                "medium is the default"
            );
            press(&mut rt, "image-strength-strong");
            assert_eq!(
                rt.state.obscure_strength(),
                OBSCURE_PRESETS[2].1,
                "the Strong chip sets the strong preset"
            );
            assert_eq!(rt.state.image_mode(), mode, "the mode stays on");
        }
        for mode in [Mode::Off, Mode::Crop, Mode::Redact, Mode::Spotlight] {
            let mut s = bar_state(|_| {});
            s.set_image_mode(mode);
            let rt = rt_for(s);
            assert!(
                !keys(&rt)
                    .iter()
                    .any(|key| key.starts_with("image-strength-")),
                "no strength chips for {mode:?}"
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
            hint(Mode::Blur, false),
            Some("Drag over what to blur. Use Redact for secrets.")
        );
        assert_eq!(
            hint(Mode::Pixelate, false),
            Some("Drag over what to pixelate. Use Redact for secrets.")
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
