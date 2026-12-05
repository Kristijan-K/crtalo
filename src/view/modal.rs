//! Dialogs.
use super::{Palette, button, centred, panel, scroll_body, small, title};
use crate::app::{AppState, Modal};
use rune::tok::type_;
use rune::{Color, El, col, el, row, text, text_input};

pub(super) fn modal(s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    let mut shade = el()
        .key("modal-shade")
        .absolute(0.0, 0.0)
        .size(w, h)
        .fill(Color::BLACK.alpha(0.30))
        .on_press(|_: &mut AppState| {});
    let width = 560.0_f32.min(w - 32.0);
    let left = (w - width) / 2.0;
    let height = if s.modal == Modal::Settings {
        530.0
    } else {
        300.0
    };
    let top = (h - height) / 2.0;
    // The shortcuts card sizes to its rows, and never taller than the window.
    let help = s.modal == Modal::Help;
    let mut body = if help {
        panel(p)
            .key("help-dialog")
            .w(width)
            .max_h((h - 32.0).max(0.0))
            .padding(22.0)
            .gap(11.0)
    } else {
        panel(p)
            .absolute(left, top)
            .size(width, height)
            .padding(22.0)
            .gap(11.0)
    };
    body = match s.modal {
        // These are drawn over the canvas by their own view, not as a dialog.
        Modal::Text
        | Modal::Replay
        | Modal::Calibrate
        | Modal::Export
        | Modal::Timeline
        | Modal::Chart => body,
        Modal::StampName => body
            .child(small(p, "STAMP"))
            .child(title(
                p,
                if s.stamp_target.is_some() {
                    "Rename stamp"
                } else {
                    "Save as stamp"
                },
            ))
            .child(small(
                p,
                "Stamps are kept on this computer and listed under More → Stamps.",
            ))
            .child(
                text_input(&s.stamp_name, type_::BODY)
                    .key("stamp-name")
                    .label("Name")
                    .single_line()
                    .on_edit(|s: &mut AppState| &mut s.stamp_name)
                    .caret(p.accent, p.wash)
                    .color(p.ink)
                    .w_full()
                    .h(36.0)
                    .padding(8.0)
                    .radius(6.0)
                    .fill(p.wash),
            )
            .child(
                row()
                    .gap(8.0)
                    .child(
                        button(p, "Cancel", false)
                            .key("stamp-cancel")
                            .on_press(|s: &mut AppState| s.close_stamp_name()),
                    )
                    .child(
                        button(p, "Save stamp", true)
                            .key("stamp-save")
                            .on_press(|s: &mut AppState| s.confirm_stamp_name()),
                    ),
            ),
        Modal::Picker => body
            .child(small(p, "UI PRIMITIVES"))
            .child(title(p, "Add a component"))
            .child(small(p, "Placed under your pointer"))
            .child(
                row()
                    .gap(8.0)
                    .child(button(p, "Button  B", false).key("ui-button").on_press(
                        |s: &mut AppState| {
                            s.modal = Modal::None;
                            s.insert("ui_button");
                        },
                    ))
                    .child(button(p, "Input  I", false).key("ui-input").on_press(
                        |s: &mut AppState| {
                            s.modal = Modal::None;
                            s.insert("ui_input");
                        },
                    ))
                    .child(button(p, "Card  K", false).key("ui-card").on_press(
                        |s: &mut AppState| {
                            s.modal = Modal::None;
                            s.insert("ui_card");
                        },
                    ))
                    .child(button(p, "Navbar  N", false).key("ui-navbar").on_press(
                        |s: &mut AppState| {
                            s.modal = Modal::None;
                            s.insert("ui_navbar");
                        },
                    )),
            )
            .child(
                button(p, "Modal", false)
                    .key("ui-modal")
                    .on_press(|s: &mut AppState| {
                        s.modal = Modal::None;
                        s.insert("ui_modal");
                    }),
            ),
        Modal::Settings => {
            body.child(small(p, "SETTINGS"))
                .child(title(p, "OpenCode connection"))
                .child(
                    row()
                        .gap(8.0)
                        .child(small(p, "Let OpenCode chats draw in this window"))
                        .child(
                            button(
                                p,
                                if s.live.is_some() { "On" } else { "Off" },
                                s.live.is_some(),
                            )
                            .key("live-switch")
                            .on_press(|s: &mut AppState| s.toggle_live()),
                        ),
                )
                .child(small(
                    p,
                    "Model · blank = server default · provider/model#variant",
                ))
                .child(
                    text_input(&s.settings_model, type_::BODY)
                        .key("settings-model")
                        .label("Model")
                        .single_line()
                        .on_edit(|s: &mut AppState| &mut s.settings_model)
                        .caret(p.accent, p.wash)
                        .color(p.ink)
                        .w_full()
                        .h(36.0)
                        .padding(8.0)
                        .radius(6.0)
                        .fill(p.wash),
                )
                .child(small(
                    p,
                    "Server URL  ·  leave blank to use the existing service",
                ))
                .child(
                    text_input(&s.settings_server, type_::BODY)
                        .key("settings-server")
                        .label("Server URL")
                        .single_line()
                        .on_edit(|s: &mut AppState| &mut s.settings_server)
                        .caret(p.accent, p.wash)
                        .color(p.ink)
                        .w_full()
                        .h(36.0)
                        .padding(8.0)
                        .radius(6.0)
                        .fill(p.wash),
                )
                .child(small(p, &s.model_message))
                .child(
                    button(p, "Teach OpenDraw your hand…", false)
                        .key("settings-calibrate")
                        .on_press(|s: &mut AppState| s.start_calibration()),
                )
                .child(
                    row()
                        .gap(4.0)
                        .child(button(p, "Default", false).on_press(|s: &mut AppState| {
                            s.settings_model = rune::TextEdit::new("")
                        }))
                        .child(
                            button(p, "Refresh", false)
                                .on_press(|s: &mut AppState| s.refresh_models()),
                        )
                        .child(button(p, "−10", false).on_press(|s: &mut AppState| {
                            s.model_index = s.model_index.saturating_sub(10)
                        }))
                        .child(button(p, "‹", false).on_press(|s: &mut AppState| {
                            s.model_index = s.model_index.saturating_sub(1)
                        }))
                        .child(button(p, "›", false).on_press(|s: &mut AppState| {
                            if s.model_index + 1 < s.models.len() {
                                s.model_index += 1;
                            }
                        }))
                        .child(button(p, "+10", false).on_press(|s: &mut AppState| {
                            if !s.models.is_empty() {
                                s.model_index = (s.model_index + 10).min(s.models.len() - 1);
                            }
                        })),
                )
                .child(small(
                    p,
                    s.models
                        .get(s.model_index)
                        .map(|m| {
                            format!(
                                "{} / {} · {} · {}",
                                s.model_index + 1,
                                s.models.len(),
                                m.name,
                                m.id
                            )
                        })
                        .unwrap_or_else(|| "No tool-capable models loaded".into()),
                ))
                .child(
                    row()
                        .gap(8.0)
                        .child(
                            button(p, "Select model", false)
                                .on_press(|s: &mut AppState| s.choose_model()),
                        )
                        .child(
                            button(p, "Next variant", false)
                                .on_press(|s: &mut AppState| s.next_variant()),
                        ),
                )
                .child(
                    row()
                        .gap(8.0)
                        .child(
                            button(p, "Cancel", false)
                                .on_press(|s: &mut AppState| s.modal = Modal::None),
                        )
                        .child(
                            button(p, "Save settings", true)
                                .key("settings-save")
                                .on_press(|s: &mut AppState| s.apply_settings()),
                        ),
                )
        }
        Modal::Help => body
            .child(scroll_body(
                "help-scroll",
                col()
                    .gap(11.0)
                    .child(small(p, "SHORTCUTS"))
                    .child(title(p, "Draw without breaking flow"))
                    .child(small(
                        p,
                        "R  Rectangle      O  Ellipse       D / P  Pen       A  Arrow",
                    ))
                    .child(small(
                        p,
                        "T  Text                 U  UI primitive                 V  Select",
                    ))
                    .child(small(
                        p,
                        "Ctrl+K  Generate              Ctrl+Enter / Shift+C  Beautify",
                    ))
                    .child(small(
                        p,
                        "Ctrl+Z  Undo                     Ctrl+Shift+Z  Redo",
                    ))
                    .child(small(
                        p,
                        "Ctrl+E  Edit the selected ERD, timeline or Markdown source",
                    ))
                    .child(small(
                        p,
                        "Ctrl+N  New          Ctrl+O  Open          Ctrl+S  Save",
                    ))
                    .child(small(
                        p,
                        "Z  Region: mark part of the canvas, then Tidy it or Ask AI",
                    ))
                    .child(small(
                        p,
                        "Space+drag  Pan          A / L  click, click: connector between two points",
                    ))
                    .child(small(p, "Ctrl+Shift+S  Save as")),
            ))
            .child(
                button(p, "Close", true)
                    .key("help-close")
                    .on_press(|s: &mut AppState| s.modal = Modal::None),
            ),
        Modal::ConfirmDiscard => {
            let mut body = body
                .child(small(p, "UNSAVED DRAWING"))
                .child(title(p, "Save your drawing first?"))
                .child(small(
                    p,
                    "Your unsaved drawing will be lost if you continue without saving.",
                ));
            if let Some(error) = &s.error {
                body = body.child(text(error.clone()).wrap().font(type_::LABEL).color(p.ink));
            }
            body.child(
                row()
                    .gap(8.0)
                    .child(
                        button(p, "Cancel", false)
                            .key("discard-cancel")
                            .on_press(|s: &mut AppState| s.cancel_document_action()),
                    )
                    .child(
                        button(p, "Discard", false)
                            .key("discard-confirm")
                            .on_press(|s: &mut AppState| s.confirm_document_action(false)),
                    )
                    .child(
                        button(p, "Save & continue", true)
                            .key("discard-save")
                            .on_press(|s: &mut AppState| s.confirm_document_action(true)),
                    ),
            )
        }
        Modal::None => body,
    };
    shade = shade.child(if help { centred(w, h, body) } else { body });
    shade
}
