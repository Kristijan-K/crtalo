//! Dialogs.
use super::{Palette, button, centred, guide, panel, scroll_body, small, title};
use crate::app::{AppState, Modal};
use crate::themes::Row as ThemeRow;
use rune::tok::type_;
use rune::{Color, El, col, el, row, text, text_input};

pub(super) fn modal(s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    if s.modal == Modal::Welcome {
        return guide::welcome(s, w, h, p);
    }
    if s.modal == Modal::Picker {
        return component_picker(w, h, p);
    }
    if s.modal == Modal::InsertOptions {
        return insert_options_dialog(s, w, h, p);
    }
    let mut shade = el()
        .key("modal-shade")
        .absolute(0.0, 0.0)
        .size(w, h)
        .fill(Color::BLACK.alpha(0.30))
        .on_press(|_: &mut AppState| {});
    let width = 560.0_f32.min(w - 32.0);
    let left = (w - width) / 2.0;
    let height = 300.0_f32;
    let top = (h - height) / 2.0;
    // The shortcuts and settings cards size to their content, and never taller than the window.
    let help = s.modal == Modal::Help;
    let settings = s.modal == Modal::Settings;
    let mut body = if help || settings {
        panel(p)
            .key(if help {
                "help-dialog"
            } else {
                "settings-dialog"
            })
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
        | Modal::Files
        | Modal::Timeline
        | Modal::Chart
        | Modal::Tutorials
        | Modal::Setup
        | Modal::Welcome => body,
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
        Modal::Picker | Modal::InsertOptions => body,
        Modal::Settings => {
            let content = col()
                .gap(11.0)
                .child(small(p, "SETTINGS"))
                .child(title(p, "Theme"))
                .child(theme_section(s, p))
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
                    button(p, "Set up AI and chat…", false)
                        .key("settings-setup")
                        .on_press(|s: &mut AppState| s.open_setup_guide()),
                )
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
                );
            // The fields scroll; the buttons stay in view below them.
            let buttons = row()
                .gap(8.0)
                .child(
                    button(p, s.guide.tutorial_label(), false)
                        .key("settings-tour")
                        .on_press(|s: &mut AppState| s.start_tour()),
                )
                .child(el().grow(1.0))
                .child(
                    button(p, "Cancel", false).on_press(|s: &mut AppState| s.modal = Modal::None),
                )
                .child(
                    button(p, "Save settings", true)
                        .key("settings-save")
                        .on_press(|s: &mut AppState| s.apply_settings()),
                );
            body.child(scroll_body("settings-scroll", content))
                .child(buttons)
        }
        Modal::Help => {
            // A real two-column grid: keycap badges in one aligned column, crisp labels in the
            // other. Two entries share a row when the card is wide enough; one column when not.
            let inner = (width - 44.0).max(120.0);
            let columns = if inner >= 470.0 { 2.0 } else { 1.0 };
            let entry_w = ((inner - 10.0 * (columns - 1.0)) / columns).max(120.0);
            let key_w = if entry_w >= 240.0 { 94.0 } else { 90.0 };
            let keycap = |keys: &str| -> El {
                row().w(key_w).child(
                    row()
                        .px(6.0)
                        .py(2.0)
                        .radius(5.0)
                        .fill(p.wash)
                        .border(1.0, p.border)
                        .child(
                            text(keys)
                                .font(rune::tok::TextStyle::new(11.0, 600.0).mono())
                                .color(p.ink)
                                .max_lines(1),
                        ),
                )
            };
            let entry = |keys: &str, label: &str| -> El {
                row()
                    .w(entry_w)
                    .center_y()
                    .gap(10.0)
                    .child(keycap(keys))
                    .child(text(label).font(type_::BODY).color(p.ink).truncate())
            };
            let group = |heading: &str, rows: &[(&str, &str)]| -> El {
                let mut grid = row().w_full().gap(8.0).flex_wrap();
                for (keys, label) in rows {
                    grid = grid.child(entry(keys, label));
                }
                col().w_full().gap(6.0).child(small(p, heading)).child(grid)
            };
            body.child(scroll_body(
                "help-scroll",
                col()
                    .w_full()
                    .gap(12.0)
                    .child(small(p, "KEYS"))
                    .child(title(p, "Shortcuts at a glance"))
                    .child(group(
                        "TOOLS",
                        &[
                            ("V", "Select"),
                            ("D / P", "Pen"),
                            ("R", "Rectangle"),
                            ("O", "Ellipse"),
                            ("A", "Arrow"),
                            ("T", "Text"),
                            ("U", "UI component"),
                            ("Z", "Region"),
                        ],
                    ))
                    .child(group(
                        "ACTIONS",
                        &[
                            ("Space+drag", "Pan"),
                            ("Ctrl+Z", "Undo"),
                            ("Ctrl+Shift+Z", "Redo"),
                            ("Ctrl+K", "AI panel"),
                            ("Ctrl+Enter", "Beautify"),
                            ("Ctrl+E", "Edit source"),
                            ("Ctrl+N", "New drawing"),
                            ("Ctrl+O", "Open"),
                            ("Ctrl+S", "Save"),
                        ],
                    )),
            ))
            // A hairline separates the reference list above from the actions below, so the
            // footer reads as a row of buttons rather than as more body text.
            .child(el().h(1.0).w_full().fill(p.border))
            .child(
                // Two rows so every entry stays inside the card at the smallest window.
                col()
                    .gap(8.0)
                    .w_full()
                    .child(
                        row()
                            .gap(8.0)
                            .w_full()
                            .child(
                                button(p, "Tutorial library", false)
                                    .key("help-tutorials")
                                    .on_press(|s: &mut AppState| s.open_tutorial_library()),
                            )
                            .child(
                                button(p, s.guide.tutorial_label(), false)
                                    .key("help-tour")
                                    .on_press(|s: &mut AppState| s.start_tour()),
                            )
                            .child(el().grow(1.0)),
                    )
                    .child(
                        row()
                            .gap(8.0)
                            .w_full()
                            .child(
                                button(p, "AI & chat setup", false)
                                    .key("help-setup")
                                    .on_press(|s: &mut AppState| s.open_setup_guide()),
                            )
                            .child(el().grow(1.0))
                            .child(
                                button(p, "Close", true)
                                    .key("help-close")
                                    .on_press(|s: &mut AppState| s.modal = Modal::None),
                            ),
                    ),
            )
        }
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
    shade = shade.child(if help || settings {
        centred(w, h, body)
    } else {
        body
    });
    shade
}

/// A compact, consistently sized picker with all component choices and an obvious way out.
fn component_picker(w: f32, h: f32, p: &Palette) -> El {
    let width = 500.0_f32.min((w - 24.0).max(0.0));
    let item_width = (width - 52.0) / 2.0;
    let item =
        |key: &'static str, name: &'static str, shortcut: &'static str, kind: &'static str| {
            row()
                .key(key)
                .w(item_width)
                .h(44.0)
                .px(12.0)
                .items_center()
                .radius(7.0)
                .fill(p.wash)
                .role("button")
                .label(format!("{name} ({shortcut})"))
                .focusable(true)
                .help(format!("Insert {name}"))
                .child(text(name).font(type_::BODY).color(p.ink))
                .child(el().grow(1.0))
                .child(small(p, shortcut))
                .on_press(move |s: &mut AppState| {
                    s.modal = Modal::None;
                    s.insert(kind);
                })
        };
    let content = col()
        .gap(8.0)
        .w_full()
        .child(
            row()
                .gap(8.0)
                .child(item("ui-button", "Button", "B", "ui_button"))
                .child(item("ui-input", "Input", "I", "ui_input")),
        )
        .child(
            row()
                .gap(8.0)
                .child(item("ui-card", "Card", "K", "ui_card"))
                .child(item("ui-navbar", "Navigation bar", "N", "ui_navbar")),
        )
        .child(
            row()
                .gap(8.0)
                .child(item("ui-modal", "Modal", "M", "ui_modal")),
        );
    let card = panel(p)
        .key("ui-picker")
        .w(width)
        .max_h((h - 24.0).max(0.0))
        .padding(18.0)
        .gap(8.0)
        .child(title(p, "Insert UI component"))
        .child(
            small(p, "Choose a component or press its shortcut.")
                .w_full()
                .wrap(),
        )
        .child(scroll_body("ui-picker-scroll", content))
        .child(
            row().child(el().grow(1.0)).child(
                button(p, "Cancel", false)
                    .key("ui-picker-cancel")
                    .on_press(|s: &mut AppState| s.modal = Modal::None),
            ),
        );
    el().key("modal-shade")
        .absolute(0.0, 0.0)
        .size(w, h)
        .fill(Color::BLACK.alpha(0.30))
        .on_press(|_: &mut AppState| {})
        .child(centred(w, h, card))
}

fn insert_count_row(
    p: &Palette,
    label: &'static str,
    edit: &rune::TextEdit,
    secondary: bool,
) -> El {
    let (less, field, more) = if secondary {
        (
            "insert-count-secondary-less",
            "insert-count-secondary",
            "insert-count-secondary-more",
        )
    } else {
        (
            "insert-count-primary-less",
            "insert-count-primary",
            "insert-count-primary-more",
        )
    };
    row()
        .gap(7.0)
        .items_center()
        .w_full()
        .child(small(p, label).grow(1.0))
        .child(
            button(p, "−", false)
                .key(less)
                .label(format!("Fewer {label}"))
                .on_press(move |s: &mut AppState| s.step_insert_count(secondary, -1)),
        )
        .child(
            text_input(edit, type_::BODY)
                .key(field)
                .label(label)
                .single_line()
                .on_edit(move |s: &mut AppState| {
                    let options = s.insert_options.as_mut().expect("insert dialog is open");
                    if secondary {
                        &mut options.secondary
                    } else {
                        &mut options.primary
                    }
                })
                .on_submit(|s: &mut AppState, _| s.confirm_insert_options())
                .caret(p.accent, p.wash)
                .color(p.ink)
                .w(58.0)
                .h(34.0)
                .padding(7.0)
                .radius(6.0)
                .fill(p.wash),
        )
        .child(
            button(p, "+", false)
                .key(more)
                .label(format!("More {label}"))
                .on_press(move |s: &mut AppState| s.step_insert_count(secondary, 1)),
        )
}

fn insert_options_dialog(s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    let Some(options) = &s.insert_options else {
        return el();
    };
    let (first, _, min, max, second) = options.kind.counts();
    let width = 450.0_f32.min((w - 24.0).max(0.0));
    let mut content =
        col()
            .gap(8.0)
            .w_full()
            .child(insert_count_row(p, first, &options.primary, false));
    if let Some((label, _, _, _)) = second {
        content = content.child(insert_count_row(p, label, &options.secondary, true));
    }
    let hint = match options.kind {
        crate::app::InsertKind::Lanes(_) => "Each lane is editable and can contain shapes.",
        crate::app::InsertKind::Erd => "Fields can be renamed, added or removed later.",
        crate::app::InsertKind::Table => "The first row is the header. Edit the cells afterwards.",
        crate::app::InsertKind::Timeline => "The timeline source opens after inserting.",
    };
    content = content.child(small(p, hint).w_full().wrap());
    if let Some(error) = &options.error {
        content = content.child(
            text(error.clone())
                .font(type_::LABEL)
                .color(p.accent)
                .w_full()
                .wrap(),
        );
    } else {
        let limits = if let Some((label, _, low, high)) = second {
            format!("{first}: {min}–{max} · {label}: {low}–{high}")
        } else {
            format!("{first}: {min}–{max}")
        };
        content = content.child(small(p, limits));
    }
    let card = panel(p)
        .key("insert-options-dialog")
        .w(width)
        .max_h((h - 24.0).max(0.0))
        .padding(18.0)
        .gap(9.0)
        .child(title(p, options.kind.title()))
        .child(scroll_body("insert-options-scroll", content))
        .child(
            row()
                .gap(8.0)
                .child(el().grow(1.0))
                .child(
                    button(p, "Cancel", false)
                        .key("insert-options-cancel")
                        .on_press(|s: &mut AppState| s.cancel_insert_options()),
                )
                .child(
                    button(p, "Insert", true)
                        .key("insert-options-confirm")
                        .on_press(|s: &mut AppState| s.confirm_insert_options()),
                ),
        );
    el().key("modal-shade")
        .absolute(0.0, 0.0)
        .size(w, h)
        .fill(Color::BLACK.alpha(0.30))
        .on_press(|_: &mut AppState| {})
        .child(centred(w, h, card))
}

/// The height of the theme list. It scrolls, so long lists fit beside the other settings.
const THEME_LIST_HEIGHT: f32 = 200.0;

/// The colour theme list: Auto, System, then every catalogued theme. Each row shows the theme's
/// name and a few of its colours; the chosen one is marked.
fn theme_section(s: &AppState, p: &Palette) -> El {
    let mut list = col()
        .key("theme-list")
        .role("list")
        .label("Colour themes")
        .w_full()
        .h(THEME_LIST_HEIGHT)
        .gap(3.0)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        });
    for theme in s.themes.rows(s.system_dark.get()) {
        let active = *s.themes.choice() == theme.choice;
        list = list.child(theme_row(p, &theme, active));
    }
    col()
        .gap(6.0)
        .w_full()
        .child(small(
            p,
            "Auto follows Omarchy when installed, else system light or dark",
        ))
        .child(list)
}

fn theme_row(p: &Palette, theme: &ThemeRow, active: bool) -> El {
    let colors = theme.colors;
    let choice = theme.choice.clone();
    let mut swatches = row().gap(3.0);
    for color in [
        colors.background,
        colors.foreground,
        colors.accent,
        colors.red,
        colors.green,
        colors.blue,
    ] {
        swatches = swatches.child(
            col()
                .size(14.0, 14.0)
                .radius(3.0)
                .fill(color.color())
                .border(1.0, p.border),
        );
    }
    row()
        .key(format!("theme-{}", choice.to_setting()))
        .gap(10.0)
        .px(10.0)
        .py(6.0)
        .radius(7.0)
        .fill(if active { p.wash } else { p.panel })
        .role("button")
        .label(theme.label.clone())
        .checked(active)
        .focusable(true)
        .on_press_tx(move |s: &mut AppState, tx| s.choose_theme(choice.clone(), tx))
        .child(swatches)
        .child(
            text(theme.label.clone())
                .font(type_::BODY)
                .color(if active { p.accent } else { p.ink }),
        )
}
