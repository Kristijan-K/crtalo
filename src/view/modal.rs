//! Dialogs.
use super::{Palette, button, centred, guide, panel, scroll_body, small, title};
use crate::app::{AppState, Modal};
use crate::shortcut_text::shortcut_label;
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
    if s.modal == Modal::Updates {
        return super::updates::dialog(s, w, h, p);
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
        // The Updates dialog is returned by its own view above.
        Modal::Picker | Modal::InsertOptions | Modal::Updates => body,
        Modal::Settings => {
            let mut ai_section = col()
                .gap(8.0)
                .w_full()
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .items_center()
                        .child(small(p, "AI MODEL"))
                        .child(el().grow(1.0))
                        .child(
                            button(p, "Refresh", false)
                                .key("settings-models-refresh")
                                .label("Refresh models")
                                .help("Reload the model list from the OpenCode service")
                                .on_press(|s: &mut AppState| s.refresh_models()),
                        ),
                )
                .child(model_picker(s, p));
            if s.model_picker_open {
                ai_section = ai_section.child(model_dropdown(s, p));
            }
            if !s.model_message.is_empty()
                && (s.model_message.contains("unavailable") || s.model_message.contains("no tools"))
            {
                ai_section = ai_section.child(
                    text(s.model_message.clone())
                        .font(type_::LABEL)
                        .color(p.accent)
                        .w_full()
                        .wrap(),
                );
            }
            let variant = variant_section(s, p);
            if let Some(variant) = variant {
                ai_section = ai_section.child(variant);
            }

            let content = col()
                .gap(12.0)
                .w_full()
                .child(small(p, "SETTINGS"))
                .child(title(p, "Appearance"))
                .child(theme_section(s, p))
                .child(divider(p))
                .child(title(p, "AI & model"))
                .child(ai_section)
                .child(divider(p))
                .child(title(p, "OpenCode connection"))
                .child(
                    row()
                        .w_full()
                        .gap(10.0)
                        .items_center()
                        .child(
                            col()
                                .gap(2.0)
                                .grow(1.0)
                                .child(
                                    text("Let OpenCode chats draw here")
                                        .font(type_::BODY)
                                        .color(p.ink),
                                )
                                .child(small(
                                    p,
                                    "Remote chats may add and edit shapes in this window",
                                )),
                        )
                        .child(
                            button(
                                p,
                                if s.live.is_some() { "On" } else { "Off" },
                                s.live.is_some(),
                            )
                            .key("live-switch")
                            .label("Allow OpenCode chats to draw here")
                            .on_press(|s: &mut AppState| s.toggle_live()),
                        ),
                )
                .child(small(p, "Server URL"))
                .child(
                    text_input(&s.settings_server, type_::BODY)
                        .key("settings-server")
                        .label("Server URL")
                        .single_line()
                        .placeholder("Use local OpenCode service (default)", p.muted)
                        .on_edit(|s: &mut AppState| &mut s.settings_server)
                        .caret(p.accent, p.wash)
                        .color(p.ink)
                        .w_full()
                        .h(36.0)
                        .padding(8.0)
                        .radius(6.0)
                        .fill(p.wash),
                )
                .child(divider(p))
                .child(title(p, "Tools & setup"))
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .child(
                            button(p, "AI & chat setup", false)
                                .key("settings-setup")
                                .grow(1.0)
                                .h(38.0)
                                .on_press(|s: &mut AppState| s.open_setup_guide()),
                        )
                        .child(
                            button(p, "Handwriting calibration", false)
                                .key("settings-calibrate")
                                .grow(1.0)
                                .h(38.0)
                                .on_press(|s: &mut AppState| s.start_calibration()),
                        ),
                )
                .child(
                    row().w_full().gap(8.0).child(
                        button(p, "Check for updates…", false)
                            .key("settings-check-updates")
                            .grow(1.0)
                            .h(38.0)
                            .on_press(|s: &mut AppState| s.open_updates()),
                    ),
                );
            // The fields scroll; the buttons stay in view below them.
            let buttons = row()
                .w_full()
                .gap(8.0)
                .child(
                    button(p, s.guide.tutorial_label(), false)
                        .key("settings-tour")
                        .on_press(|s: &mut AppState| s.start_tour()),
                )
                .child(el().grow(1.0))
                .child(
                    button(p, "Cancel", false)
                        .key("settings-cancel")
                        .on_press(|s: &mut AppState| s.close_settings()),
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
                    .child(keycap(&shortcut_label(keys)))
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
                            .child(
                                button(p, "Check for updates…", false)
                                    .key("check-updates")
                                    .on_press(|s: &mut AppState| s.open_updates()),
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

/// A subtle rule between Settings sections.
fn divider(p: &Palette) -> El {
    el().h(1.0).w_full().fill(p.border)
}

/// The Settings model trigger: the current choice, with its provider/id beneath it.
fn model_picker(s: &AppState, p: &Palette) -> El {
    let selected = s.settings_model.text.trim();
    let base = selected.split('#').next().unwrap_or("");
    let current = s.models.iter().find(|m| m.id == base);
    let (name, subtitle) = if base.is_empty() {
        let subtitle = s.default_model.as_ref().map_or_else(
            || "The OpenCode service decides".to_owned(),
            |default| {
                format!(
                    "{} · {}",
                    default.id,
                    if default.vision {
                        "vision"
                    } else {
                        "text only"
                    }
                )
            },
        );
        ("Server default".to_owned(), subtitle)
    } else {
        (
            current.map_or_else(|| base.to_owned(), |m| m.name.clone()),
            base.to_owned(),
        )
    };
    row()
        .key("settings-model-picker")
        .w_full()
        .gap(10.0)
        .items_center()
        .px(12.0)
        .py(8.0)
        .radius(8.0)
        .fill(p.wash)
        .border(1.0, p.border)
        .hover_border(p.accent)
        .role("button")
        .label(format!("Model: {name}"))
        .checked(s.model_picker_open)
        .focusable(true)
        .help("Choose the AI model OpenDraw uses")
        .on_press(|s: &mut AppState| s.toggle_model_picker())
        .child(
            col()
                .gap(1.0)
                .grow(1.0)
                .child(text(name).font(type_::BODY).color(p.ink))
                .child(small(p, subtitle).truncate()),
        )
        .child(
            text(if s.model_picker_open { "▴" } else { "▾" })
                .font(type_::BODY)
                .color(p.muted),
        )
}

/// The expanded model picker: a filter field over a bounded list of models.
fn model_dropdown(s: &AppState, p: &Palette) -> El {
    let query = s.model_search.text.trim().to_lowercase();
    let matches: Vec<&crate::ai::Model> = s
        .models
        .iter()
        .filter(|m| {
            query.is_empty()
                || m.name.to_lowercase().contains(&query)
                || m.id.to_lowercase().contains(&query)
        })
        .collect();
    let total = matches.len();
    let default_subtitle = s.default_model.as_ref().map_or_else(
        || "Let the OpenCode service choose".to_owned(),
        |default| {
            format!(
                "{} · {}",
                default.id,
                if default.vision {
                    "vision"
                } else {
                    "text only"
                }
            )
        },
    );
    let active_default = s.settings_model.text.trim().is_empty();
    let mut list = col()
        .key("settings-model-list")
        .w_full()
        .gap(2.0)
        .max_h(200.0)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .child(
            model_option(
                p,
                "settings-model-option-default",
                "Server default",
                &default_subtitle,
                false,
                active_default,
            )
            .on_press(|s: &mut AppState| s.pick_server_default()),
        );
    if s.models.is_empty() {
        let note = if s.model_message.is_empty() {
            "No models loaded yet"
        } else {
            s.model_message.as_str()
        };
        list = list.child(small(p, note).w_full().wrap());
    } else if total == 0 {
        list = list.child(small(p, "No models match this filter").w_full().wrap());
    } else {
        let selected = s
            .settings_model
            .text
            .split('#')
            .next()
            .unwrap_or("")
            .to_owned();
        for model in matches.iter().take(60) {
            let active = model.id == selected;
            let id = model.id.clone();
            list = list.child(
                model_option(
                    p,
                    &format!("settings-model-{}", model.id),
                    &model.name,
                    &model.id,
                    model.vision,
                    active,
                )
                .on_press(move |s: &mut AppState| s.pick_model(&id)),
            );
        }
        if total > 60 {
            list = list.child(small(
                p,
                format!(
                    "{} more models · keep typing to narrow the list",
                    total - 60
                ),
            ));
        }
    }
    panel(p)
        .key("settings-model-dropdown")
        .w_full()
        .padding(8.0)
        .gap(6.0)
        .shadow(2.0, 8.0, p.shadow)
        .child(
            text_input(&s.model_search, type_::BODY)
                .key("settings-model-search")
                .label("Filter models")
                .single_line()
                .placeholder("Filter models by name or provider…", p.muted)
                .on_edit(|s: &mut AppState| &mut s.model_search)
                .caret(p.accent, p.wash)
                .color(p.ink)
                .w_full()
                .h(34.0)
                .padding(7.0)
                .radius(6.0)
                .fill(p.wash),
        )
        .child(list)
}

/// One row of the model picker: a friendly name, its id, a vision badge and a selected mark.
fn model_option(
    p: &Palette,
    key: &str,
    name: &str,
    subtitle: &str,
    vision: bool,
    active: bool,
) -> El {
    let mut heading = row().gap(6.0).items_center().child(
        text(name.to_owned())
            .font(type_::BODY)
            .color(if active { p.accent } else { p.ink }),
    );
    if vision {
        heading = heading.child(
            col()
                .px(5.0)
                .py(1.0)
                .radius(4.0)
                .fill(p.panel)
                .border(1.0, p.border)
                .child(text("vision").font(type_::LABEL).color(p.muted)),
        );
    }
    row()
        .key(key)
        .w_full()
        .gap(8.0)
        .items_center()
        .px(9.0)
        .py(6.0)
        .radius(7.0)
        .fill(if active { p.wash } else { Color::TRANSPARENT })
        .hover_fill(p.wash)
        .role("button")
        .label(name.to_owned())
        .checked(active)
        .focusable(true)
        .help(subtitle.to_owned())
        .child(
            col()
                .gap(1.0)
                .grow(1.0)
                .child(heading)
                .child(small(p, subtitle.to_owned()).truncate()),
        )
        .child(if active {
            text("✓").font(type_::BODY).color(p.accent)
        } else {
            el()
        })
}

/// The reasoning variants of the chosen model, as a row of chips. None when the model has none.
fn variant_section(s: &AppState, p: &Palette) -> Option<El> {
    let selected = s.settings_model.text.trim();
    let (base, variant) = selected
        .split_once('#')
        .map_or((selected, None), |(base, variant)| (base, Some(variant)));
    let model = s.models.iter().find(|m| m.id == base)?;
    if model.variants.is_empty() {
        return None;
    }
    let mut pills = row()
        .key("settings-variant-picker")
        .w_full()
        .gap(6.0)
        .flex_wrap()
        .child(
            variant_pill(p, "settings-variant-default", "Default", variant.is_none())
                .on_press(|s: &mut AppState| s.pick_variant(None)),
        );
    for choice in &model.variants {
        let id = choice.clone();
        pills = pills.child(
            variant_pill(
                p,
                &format!("settings-variant-{choice}"),
                choice,
                variant == Some(choice.as_str()),
            )
            .on_press(move |s: &mut AppState| s.pick_variant(Some(&id))),
        );
    }
    Some(
        col()
            .gap(6.0)
            .w_full()
            .child(small(p, "REASONING VARIANT"))
            .child(pills),
    )
}

/// One variant chip: the chosen one is raised on the panel's colour with an accent edge.
fn variant_pill(p: &Palette, key: &str, label: &str, active: bool) -> El {
    col()
        .key(key)
        .px(11.0)
        .py(5.0)
        .radius(999.0)
        .fill(if active { p.panel } else { p.wash })
        .border(1.0, if active { p.accent } else { p.border })
        .hover_border(p.accent)
        .role("button")
        .label(label.to_owned())
        .checked(active)
        .focusable(true)
        .child(text(label.to_owned()).font(type_::LABEL).color(if active {
            p.accent
        } else {
            p.muted
        }))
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
