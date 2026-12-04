//! The chooser beside the last paste: the other readings of the same text, the current one
//! highlighted. Escape, the next edit or eight seconds dismiss it.
use super::{Palette, panel, small};
use crate::app::AppState;
use crate::app::paste::PasteChoice;
use rune::tok::type_;
use rune::{El, col, row, text};

pub(super) fn paste_chooser(s: &AppState, w: f32, h: f32, p: &Palette) -> Option<El> {
    let choice: &PasteChoice = s.paste_choice.as_ref().filter(|c| !c.expired())?;
    let anchor = s.world_to_screen(choice.at[0], choice.at[1]);
    let width = 180.0_f32;
    let height = 44.0 + 36.0 * choice.alternatives().len() as f32;
    let x = (anchor[0] + 16.0).min((w - width - 8.0).max(8.0));
    let y = (anchor[1] + 16.0).min((h - height - 8.0).max(8.0));
    let current = PasteChoice::row_of(choice.chosen);
    let mut body = col().key("paste-chooser-list").padding(6.0).gap(1.0);
    body = body.child(small(p, "Read the paste as"));
    for (label, format) in choice.alternatives() {
        let active = label == current;
        body = body.child(
            row()
                .key(format!("paste-choice-{label}"))
                .px(10.0)
                .py(7.0)
                .radius(6.0)
                .fill(if active { p.wash } else { p.panel })
                .role("menuitem")
                .label(label)
                .focusable(true)
                .child(
                    text(label)
                        .font(type_::BODY)
                        .color(if active { p.accent } else { p.ink }),
                )
                .on_press(move |s: &mut AppState| s.choose_paste(format)),
        );
    }
    Some(
        panel(p)
            .key("paste-chooser")
            .absolute(x, y)
            .w(width)
            .child(body),
    )
}
