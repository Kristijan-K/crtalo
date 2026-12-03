//! The panel for the selected elements.
use super::{Palette, button, panel, small};
use crate::app::{AppState, Modal};
use rune::{El, row};

pub(super) fn inspector(mut root: El, s: &AppState, p: &Palette) -> El {
    if !s.selected.is_empty() && s.modal == Modal::None {
        root = root.child(
            panel(p)
                .key("selection-inspector")
                .absolute(20.0, 130.0)
                .padding(10.0)
                .gap(5.0)
                .child(small(p, "FILL"))
                .child(
                    row()
                        .gap(4.0)
                        .child(
                            button(p, "Violet", false)
                                .on_press(|s: &mut AppState| s.set_fill("#eeebff")),
                        )
                        .child(
                            button(p, "Blue", false)
                                .on_press(|s: &mut AppState| s.set_fill("#e5f1ff")),
                        )
                        .child(
                            button(p, "Mint", false)
                                .on_press(|s: &mut AppState| s.set_fill("#e5f6ed")),
                        ),
                )
                .child(
                    button(p, "Delete", false)
                        .key("delete-selected")
                        .on_press(|s: &mut AppState| s.delete_selected()),
                ),
        );
    }
    root
}
