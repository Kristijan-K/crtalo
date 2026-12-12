//! Dialogs.
use super::updates::last_checked_text;
use super::{Palette, button, centred, guide, panel, scroll_body, small, title};
use crate::agents::Agent;
use crate::app::{AppState, Modal};
use crate::shortcut_text::shortcut_label;
use crate::themes::Row as ThemeRow;
use rune::tok::type_;
use rune::{Color, Cursor, El, col, el, row, text, text_input};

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
            // A short or merely non-tall window gets a tighter card, so more sections
            // show before scrolling (at 900px tall the Updates rows stay in view).
            .padding(if settings && h < 1000.0 { 14.0 } else { 22.0 })
            .gap(if settings && h < 1000.0 { 6.0 } else { 11.0 })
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
        | Modal::Table
        | Modal::Tutorials
        | Modal::Setup
        | Modal::CommandPalette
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
            // Seven sections, in the order they are asked for below. The title and a
            // compact jump row stay fixed above the scrolling fields, so any section is
            // one press away at any window size; the fields scroll inside the card and
            // the footer buttons stay put below them, reachable on a short window too.
            let content = col()
                .gap(if h < 1000.0 { 4.0 } else { 9.0 })
                .w_full()
                .child(section_heading(
                    p,
                    "Appearance",
                    "settings-section-appearance",
                ))
                .child(theme_section(s, p, h))
                .child(divider(p))
                .child(section_heading(
                    p,
                    "Drawing & input",
                    "settings-section-drawing",
                ))
                .child(drawing_section(s, p))
                .child(divider(p))
                .child(section_heading(p, "AI & models", "settings-section-ai"))
                .child(ai_summary(s, p))
                .child(divider(p))
                .child(section_heading(
                    p,
                    "Agent connections",
                    "settings-section-agents",
                ))
                .child(live_row(s, p))
                .child(agent_connections(s, p))
                .child(divider(p))
                .child(section_heading(
                    p,
                    "Files & recovery",
                    "settings-section-files",
                ))
                .child(files_section(s, p))
                .child(divider(p))
                .child(section_heading(p, "Updates", "settings-section-updates"))
                .child(updates_section(s, p))
                .child(divider(p))
                .child(section_heading(
                    p,
                    "Advanced & scripting",
                    "settings-section-advanced",
                ))
                .child(advanced_section(s, p));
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
            body.child(title(p, "Settings"))
                .child(settings_jump_nav(p))
                .child(scroll_body("settings-scroll", content))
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
                            ("1 / 2 / 3", "Pencil / Ink / Marker"),
                            ("[ / ]", "Stroke width"),
                            ("R", "Rectangle"),
                            ("O", "Ellipse"),
                            ("A", "Arrow"),
                            ("T", "Text"),
                            ("B", "Stamps"),
                            ("X", "Scene"),
                            ("Z", "Region"),
                        ],
                    ))
                    .child(group(
                        "INSERT",
                        &[
                            ("/", "Open Insert menu"),
                            ("Alt+H / V", "Swimlanes H / V"),
                            ("Shift+D", "Database cylinder"),
                            ("Shift+E", "ERD table"),
                            ("Shift+T", "Table"),
                            ("Alt+T", "Timeline"),
                            ("Alt+C", "Chart"),
                            ("Shift+M", "Markdown note"),
                            ("Backtick", "Code card"),
                            ("U", "UI component"),
                            ("I", "Image"),
                        ],
                    ))
                    .child({
                        // Scripts row hidden while SHOW_AUTOMATION_UI is false (see automation.rs).
                        let mut arrange: Vec<(&str, &str)> = vec![
                            ("Space+drag", "Pan"),
                            ("Ctrl+Z", "Undo"),
                            ("Ctrl+Shift+Z", "Redo"),
                            ("Ctrl+K", "AI panel"),
                            ("Alt+Shift+L", "Auto-layout panel"),
                            ("Alt+Shift+R", "Reroute connectors"),
                        ];
                        if crate::app::automation::SHOW_AUTOMATION_UI {
                            arrange.push(("Ctrl+Alt+A", "Automation panel"));
                        }
                        arrange.extend([
                            ("Shift+Esc", "Stop AI job"),
                            ("Ctrl+E", "Edit source"),
                            ("Shift+H / V", "Flip H / V"),
                            ("Ctrl+Shift+L", "Lock / unlock"),
                            ("Ctrl+Shift+H", "Hide / show"),
                            ("Alt+Arrows", "Align / move lane"),
                            (
                                "Alt+Shift+U / I / S / O",
                                "Union / Intersect / Subtract / XOR shapes",
                            ),
                        ]);
                        group("ACTIONS & ARRANGE", &arrange)
                    })
                    .child(group(
                        "VIEW & FILES",
                        &[
                            ("Ctrl+= / -", "Zoom in / out"),
                            ("Ctrl+0", "Zoom 100%"),
                            ("Shift+L", "Layers panel"),
                            ("Alt+M", "Minimap"),
                            ("Alt+I", "Quality inspector"),
                            ("Alt+J / K", "Next / previous finding"),
                            ("Shift+S", "Show scenes"),
                            ("Ctrl+N / O", "New / Open"),
                            ("Ctrl+S", "Save"),
                            ("Ctrl+Shift+E", "Export"),
                            ("Ctrl+R", "Replay"),
                            ("Ctrl+H", "History"),
                            ("Ctrl+,", "Settings"),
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

/// A subtle rule between Settings sections.
fn divider(p: &Palette) -> El {
    el().h(1.0).w_full().fill(p.border)
}

/// A Settings section heading: smaller than the dialog title, so seven sections fit a
/// short window's scroll without shouting over each other. Keyed, so the jump row can
/// scroll its section to the top of the settings scroll viewport.
fn section_heading(p: &Palette, label: &str, key: &'static str) -> El {
    text(label.to_owned())
        .key(key)
        .font(p.font_label())
        .color(p.ink)
}

/// The compact jump row above the scrolling Settings fields: one chip per section,
/// in section order, each scrolling that section to the top of the viewport. The
/// chips wrap rather than shrink, so every section name stays whole at any card
/// width, and the row itself never scrolls away.
fn settings_jump_nav(p: &Palette) -> El {
    const SECTIONS: [(&str, &str, &str); 7] = [
        (
            "settings-jump-appearance",
            "settings-section-appearance",
            "Appearance",
        ),
        (
            "settings-jump-drawing",
            "settings-section-drawing",
            "Drawing & input",
        ),
        ("settings-jump-ai", "settings-section-ai", "AI & models"),
        (
            "settings-jump-agents",
            "settings-section-agents",
            "Agent connections",
        ),
        (
            "settings-jump-files",
            "settings-section-files",
            "Files & recovery",
        ),
        (
            "settings-jump-updates",
            "settings-section-updates",
            "Updates",
        ),
        (
            "settings-jump-advanced",
            "settings-section-advanced",
            "Advanced & scripting",
        ),
    ];
    let mut nav = row()
        .key("settings-jump-nav")
        .w_full()
        .gap(6.0)
        .flex_wrap()
        .items_center()
        .child(small(p, "Jump to:"));
    for (key, target, label) in SECTIONS {
        nav = nav.child(jump_chip(p, key, target, label));
    }
    nav
}

/// One jump chip: a small secondary button (label-sized type, so two rows hold all
/// seven sections on the usual card) that places its section heading at the top of
/// the settings scroll viewport.
fn jump_chip(p: &Palette, key: &'static str, target: &'static str, label: &'static str) -> El {
    col()
        .key(key)
        .center()
        .px(p.sp(7.0).max(5.0))
        .py(p.sp(3.0).max(2.0))
        .radius(p.sp(6.0).max(4.0))
        .fill(p.wash.alpha(0.80))
        .border(1.0, p.border)
        .hover_fill(p.wash)
        .hover_border(p.accent.alpha(0.55))
        .cursor(Cursor::Pointer)
        .role("button")
        .label(format!("Go to {label} settings section"))
        .help(format!("Scroll to {label}"))
        .focusable(true)
        .child(text(label).font(p.font_label()).color(p.ink))
        .on_press_tx(move |_s: &mut AppState, tx| tx.scroll_key_to(target, 0.0))
}

/// The switch for agent chats drawing in this window (Agent connections).
fn live_row(s: &AppState, p: &Palette) -> El {
    row()
        .w_full()
        .gap(10.0)
        .items_center()
        .child(
            col()
                .gap(2.0)
                .grow(1.0)
                .child(
                    text("Let agent chats draw in this window")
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
            .label("Allow agent chats to draw in this window")
            .on_press(|s: &mut AppState| s.toggle_live()),
        )
}

/// The smart-snap switch: the same persisted setting Alt+Shift+N toggles, saving at
/// once (see `AppState::set_smart_snap`). The guidance names the modifier that
/// bypasses or replaces it for one drag; Ctrl/Cmd grid snapping on a move is separate
/// and keeps working while this is off.
fn smart_snap_row(s: &AppState, p: &Palette) -> El {
    let on = s.settings.smart_snap;
    row()
        .w_full()
        .gap(10.0)
        .items_center()
        .child(
            col()
                .gap(2.0)
                .grow(1.0)
                .child(text("Smart snap").font(type_::BODY).color(p.ink))
                .child(
                    small(
                        p,
                        "Alignment and equal spacing for moves, resizes and shape draws. Alt during a move: free move · Ctrl/Cmd during a move: grid snap · Shift/Alt/Ctrl/Cmd: off for a resize or shape draw. Alt+Shift+N toggles. Saves at once.",
                    )
                    .w_full()
                    .wrap(),
                ),
        )
        .child(
            button(p, if on { "On" } else { "Off" }, on)
                .key("settings-smart-snap")
                .label("Smart snap for pointer drags")
                .help("Toggle smart snap (Alt+Shift+N); saves immediately")
                .on_press(|s: &mut AppState| s.toggle_smart_snap()),
        )
}

/// The hold-to-shape switch: whether pausing at the end of a pen stroke turns a recognised
/// line, rectangle or ellipse into that shape on release (see `AppState::set_hold_to_shape`).
/// Off by default, so a held stroke stays freehand exactly as drawn; turning it on saves at
/// once. This is separate from smart snap above.
fn hold_to_shape_row(s: &AppState, p: &Palette) -> El {
    let on = s.settings.hold_to_shape;
    row()
        .w_full()
        .gap(10.0)
        .items_center()
        .child(
            col()
                .gap(2.0)
                .grow(1.0)
                .child(text("Hold to shape").font(type_::BODY).color(p.ink))
                .child(
                    small(
                        p,
                        "Off by default. When on, pausing for 420 ms at the end of a pen stroke turns a recognised line, rectangle or ellipse into that shape on release, and the Pen tool stays selected for the next stroke. When off, the stroke stays freehand. Saves at once.",
                    )
                    .w_full()
                    .wrap(),
                ),
        )
        .child(
            button(p, if on { "On" } else { "Off" }, on)
                .key("settings-hold-to-shape")
                .label("Hold to shape for pen strokes")
                .help("Toggle hold to shape; saves immediately")
                .on_press(|s: &mut AppState| s.toggle_hold_to_shape()),
        )
}

/// Drawing & input: the smart-snap and hold-to-shape switches, whether a calibrated hand
/// is loaded, the starting widths a new stroke, shape and connector begin with, and the
/// calibration flow itself. The brush, colours, fill and hand of a new element are changed
/// in the style panel and toolbar, so this section states where those live instead of
/// duplicating them here.
fn drawing_section(s: &AppState, p: &Palette) -> El {
    let hand = if s.mine_hand.is_some() {
        "A calibrated handwriting profile is loaded and shapes hand-drawn strokes."
    } else {
        "No calibrated handwriting profile is loaded. Calibrate once to teach Crtalo your hand."
    };
    let d = &s.defaults;
    let starts = format!(
        "New strokes: width {}, {}% opacity · shapes {}, connectors {} · stroke {}. Brush, colour, fill and hand: style panel and toolbar.",
        d.width,
        (d.opacity * 100.0).round(),
        d.shape.width,
        d.connector.width,
        d.stroke
    );
    col()
        .gap(6.0)
        .w_full()
        .child(smart_snap_row(s, p))
        .child(hold_to_shape_row(s, p))
        .child(small(p, hand).w_full().wrap())
        .child(small(p, starts).w_full().wrap())
        .child(
            row().w_full().gap(8.0).child(
                button(p, "Handwriting calibration", false)
                    .key("settings-calibrate")
                    .help("Draw six short strokes to teach Crtalo your handwriting")
                    .grow(1.0)
                    .h(34.0)
                    .on_press(|s: &mut AppState| s.start_calibration()),
            ),
        )
}

/// Files & recovery: the drawing this window holds, its recent-list and version counts,
/// the History flow, and — only when one is actually waiting — the recovery-copy offer
/// that the banner would otherwise show. Recovering closes Settings first so the
/// recovered drawing is what the person returns to; discarding keeps Settings open.
fn files_section(s: &AppState, p: &Palette) -> El {
    let mut lines = col().gap(2.0).w_full();
    match &s.file {
        Some(path) => {
            lines = lines.child(
                small(p, format!("Drawing: {}", path.display()))
                    .key("settings-current-file")
                    .w_full()
                    .wrap(),
            );
        }
        None => {
            lines = lines.child(
                small(p, "Drawing: Untitled — not saved to a file yet")
                    .key("settings-current-file"),
            );
        }
    }
    let recents = s.recents.files.len();
    lines = lines.child(small(
        p,
        if recents == 0 {
            "No recent drawings yet.".to_owned()
        } else {
            format!(
                "{recents} recent drawing{} in the File menu.",
                if recents == 1 { "" } else { "s" }
            )
        },
    ));
    let versions = s.versions.list.len();
    lines = lines.child(small(
        p,
        if versions == 0 {
            "Saved drawings keep dated versions beside the file, in History.".to_owned()
        } else {
            format!(
                "{versions} saved version{} beside this drawing.",
                if versions == 1 { "" } else { "s" }
            )
        },
    ));
    let mut section = col().gap(8.0).w_full().child(lines).child(
        row().w_full().gap(8.0).child(
            button(p, "Version history…", false)
                .key("settings-history")
                .help("Open the saved versions of this drawing (Ctrl+H)")
                .grow(1.0)
                .h(34.0)
                .on_press(|s: &mut AppState| {
                    s.close_settings();
                    s.open_history();
                }),
        ),
    );
    if let Some(offer) = &s.recovery.offer {
        section = section
            .child(small(
                p,
                format!(
                    "A recovery copy of an untitled drawing from {} is waiting.",
                    offer.when
                ),
            ))
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .child(
                        button(p, "Recover drawing", true)
                            .key("settings-recover-offer")
                            .grow(1.0)
                            .h(34.0)
                            .on_press(|s: &mut AppState| {
                                s.close_settings();
                                s.recover_offer();
                            }),
                    )
                    .child(
                        button(p, "Discard copy", false)
                            .key("settings-discard-offer")
                            .grow(1.0)
                            .h(34.0)
                            .on_press(|s: &mut AppState| s.discard_offer()),
                    ),
            );
    } else if s.recovery.path.is_some() {
        section = section.child(small(
            p,
            "A recovery copy of this untitled drawing is kept automatically while you edit.",
        ));
    }
    section
}

/// Updates: the on-demand check, the launch-check switch with its last-checked line,
/// and — when the person has skipped a version — what that skip means.
fn updates_section(s: &AppState, p: &Palette) -> El {
    let mut section = col()
        .gap(8.0)
        .w_full()
        .child(
            row().w_full().gap(8.0).child(
                button(p, "Check for updates", false)
                    .key("settings-check-updates")
                    .grow(1.0)
                    .h(34.0)
                    .on_press(|s: &mut AppState| s.check_now()),
            ),
        )
        .child(update_check_row(s, p));
    if !s.settings.skipped_update.is_empty() {
        section = section.child(small(
            p,
            format!(
                "Version {} is skipped: the launch check stays quiet about it. Checking manually above still shows it.",
                s.settings.skipped_update
            ),
        ));
    }
    section
}

/// Advanced & scripting: the local agent port and build, the experimental scripting
/// status and how to opt the separate headless service in, the keyboard-shortcut
/// reference (which also links the tutorial library and the guided tour), and a refit
/// of the drawing into the part of the canvas no panel covers. Theme choices and the
/// switches above save at once, so leaving Settings here loses nothing unsaved.
fn advanced_section(s: &AppState, p: &Palette) -> El {
    col()
        .gap(8.0)
        .w_full()
        .child(
            small(
                p,
                format!(
                    "Crtalo {} · local agent connections on port {}.",
                    crate::version::long(),
                    s.settings.mcp_port
                ),
            )
            .key("settings-build")
            .w_full()
            .wrap(),
        )
        .child(scripting_block(p))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(
                    button(p, "Keyboard shortcuts…", false)
                        .key("settings-shortcuts")
                        .grow(1.0)
                        .h(34.0)
                        .on_press(|s: &mut AppState| s.modal = Modal::Help),
                )
                .child(
                    button(p, "Fit to visible area", false)
                        .key("settings-fit-view")
                        .help("Close Settings and fit the drawing clear of every open panel")
                        .grow(1.0)
                        .h(34.0)
                        .on_press(|s: &mut AppState| {
                            s.close_settings();
                            s.fit(false);
                        }),
                ),
        )
}

/// Scripting & Automation, reported read-only: whether CRTALO_SCRIPT is on in this
/// editor process and its engine setting. Free scripts in the Automation panel (and
/// Ask AI's script tool) run in this window only when this process opted in with
/// CRTALO_SCRIPT=1; recipes run by their Preview button here without any service.
/// The copyable instructions cover both processes and enable nothing by themselves.
fn scripting_block(p: &Palette) -> El {
    let on = crate::canvas_api::script::enabled();
    let engine = crate::canvas_api::script::engine_setting();
    let engine_line = if engine.is_empty() {
        "engine: unset (TypeScript when a runtime is found, else the Rust fallback)".to_owned()
    } else {
        format!("engine: CRTALO_SCRIPT_ENGINE={engine}")
    };
    let status = format!(
        "This editor window: CRTALO_SCRIPT is {} in this process ({engine_line}).",
        if on { "on" } else { "off" }
    );
    col()
        .gap(6.0)
        .w_full()
        .child(
            text("Scripting & Automation")
                .font(p.font_label())
                .color(p.ink),
        )
        .child(small(p, status).key("settings-scripting-status").w_full().wrap())
        .child(
            small(
                p,
                "The Automation panel (Ctrl+Alt+A, or Scripts at top right) runs PsychoScript in this window against a scoped preview: Run draws the proposal on the canvas, Apply lands it as one undo step, Discard throws it away. Free scripts need CRTALO_SCRIPT=1 for this editor process (relaunch Crtalo with it); built-in and saved recipes run by Preview here with no headless service. Engine: TypeScript by default (Bun 1.4+, Node 24+, or CRTALO_SCRIPT_RUNTIME) with a Rust fallback; CRTALO_SCRIPT_ENGINE=rust forces the fallback. It is not a sandbox: only run scripts you trust.",
            )
            .key("settings-scripting-guidance")
            .w_full()
            .wrap(),
        )
        .child(
            small(p, scripting_launcher_note())
                .key("settings-scripting-instructions")
                .w_full()
                .wrap(),
        )
        .child({
            // The Automation shortcut button stays hidden while
            // SHOW_AUTOMATION_UI is false (see automation.rs); the copyable
            // opt-in instructions below stay put.
            let mut row = row().w_full().gap(8.0);
            if crate::app::automation::SHOW_AUTOMATION_UI {
                row = row.child(
                    button(p, "Open Automation panel…", false)
                        .key("settings-open-automation")
                        .help("Close Settings and open the Automation panel (Ctrl+Alt+A)")
                        .grow(1.0)
                        .h(34.0)
                        .on_press(|s: &mut AppState| {
                            s.close_settings();
                            s.open_automation_panel();
                        }),
                );
            }
            row.child(
                button(p, "Copy opt-in instructions", false)
                    .key("settings-copy-scripting-instructions")
                    .help("Copy how to opt this editor and the headless service in (enables nothing by itself)")
                    .grow(1.0)
                    .h(34.0)
                    .on_press_tx(|s: &mut AppState, tx| {
                        tx.copy(scripting_launcher_instructions());
                        s.status = "Scripting opt-in instructions copied.".into();
                    }),
            )
        })
}

/// How to opt each process into scripting on this platform, in one wrapped line for
/// the section. The copyable form is scripting_launcher_instructions.
fn scripting_launcher_note() -> &'static str {
    if cfg!(target_os = "linux") {
        "Opt in: relaunch Crtalo as CRTALO_SCRIPT=1 crtalo for free scripts in this window. For the headless service, add Environment=CRTALO_SCRIPT=1 as its own systemd drop-in (see the copied instructions — an existing drop-in is left alone), then daemon-reload, restart crtalo-headless.service, and reload the chat's tools."
    } else if cfg!(target_os = "macos") {
        "Opt in: relaunch Crtalo as CRTALO_SCRIPT=1 crtalo for free scripts in this window. For the headless service, add CRTALO_SCRIPT=1 to EnvironmentVariables in ~/Library/LaunchAgents/app.crtalo.headless.plist, then launchctl bootout gui/$(id -u)/app.crtalo.headless and launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/app.crtalo.headless.plist, and reload the chat's tools."
    } else {
        "Opt in: relaunch Crtalo with CRTALO_SCRIPT=1 in its environment for free scripts in this window. For the headless service, set CRTALO_SCRIPT=1 in that service's own environment, restart it, and reload the chat's tools. A terminal setting only affects processes started from that terminal."
    }
}

/// The copyable opt-in instructions for this editor and the headless service.
/// Copying them runs and enables nothing; the person runs them in their own
/// terminal or service definition.
fn scripting_launcher_instructions() -> String {
    let tail = "Recipes in the Automation panel need neither: Preview runs them in this window. Engine: TypeScript by default (Bun 1.4+, Node 24+, or CRTALO_SCRIPT_RUNTIME) with the Rust fallback; CRTALO_SCRIPT_ENGINE=rust forces the fallback. Not a sandbox: enable only for code you trust.";
    let head =
        "Crtalo scripting (off by default; opt in per process — nothing runs by copying this):";
    let editor = "Editor window (free scripts in the Automation panel, and Ask AI's script tool): quit Crtalo, then relaunch it with: CRTALO_SCRIPT=1 crtalo";
    let reload = "Then reload the agent chat's tool list so the script tool appears.";
    let service_head = "Headless service (script tool for agent chats):";
    if cfg!(target_os = "linux") {
        [
            head,
            editor,
            "",
            service_head,
            "mkdir -p ~/.config/systemd/user/crtalo-headless.service.d",
            "if [ -e ~/.config/systemd/user/crtalo-headless.service.d/script.conf ]; then echo \"script.conf already exists — add Environment=CRTALO_SCRIPT=1 to it instead of overwriting it (the copy deliberately does not clobber an existing drop-in)\"; else printf '[Service]\\nEnvironment=CRTALO_SCRIPT=1\\n' > ~/.config/systemd/user/crtalo-headless.service.d/script.conf; fi",
            "systemctl --user daemon-reload",
            "systemctl --user restart crtalo-headless.service",
            "",
            reload,
            "To turn it off: remove Environment=CRTALO_SCRIPT=1 (the whole script.conf if you created it), then daemon-reload and restart the service.",
            tail,
        ]
        .join("\n")
    } else if cfg!(target_os = "macos") {
        [
            head,
            editor,
            "",
            service_head,
            "In ~/Library/LaunchAgents/app.crtalo.headless.plist, add to EnvironmentVariables:",
            "<key>CRTALO_SCRIPT</key>",
            "<string>1</string>",
            "launchctl bootout gui/$(id -u)/app.crtalo.headless",
            "launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/app.crtalo.headless.plist",
            "",
            reload,
            "To turn it off: remove those two entries, then bootout and bootstrap again as above.",
            tail,
        ]
        .join("\n")
    } else {
        [
            head,
            editor,
            "",
            service_head,
            "Set CRTALO_SCRIPT=1 in the headless service's own environment (its service definition, or the shell that launches crtalo --serve), restart the service.",
            "Setting it in a terminal only affects processes started from that terminal.",
            reload,
            "To turn it off: remove CRTALO_SCRIPT=1 and restart the service.",
            tail,
        ]
        .join("\n")
    }
}

/// The agents on PATH that Settings can connect, one row each, with the exact command and a Connect
/// button. The press runs the command; nothing runs before it.
fn agent_connections(s: &AppState, p: &Palette) -> El {
    let mut list = col().gap(10.0).w_full();
    if s.setup.agents.is_empty() {
        list = list.child(small(
            p,
            "No other agent was found on PATH. Install Claude Code, Codex, Antigravity or Gemini CLI, then reopen Settings.",
        ));
    }
    for agent in s.setup.agents.iter().copied() {
        list = list.child(agent_row(s, p, agent));
    }
    if let Some(message) = &s.setup.agent_message {
        list = list.child(small(p, message.clone()));
    }
    list
}

fn agent_row(s: &AppState, p: &Palette, agent: Agent) -> El {
    let busy = s.setup.agent_busy == Some(agent);
    let command = crate::connect::shown_command(agent, &crate::paths::launcher_path());
    row()
        .w_full()
        .gap(10.0)
        .items_center()
        .child(
            // The command can be long; it is cut short so the Connect button always shows.
            col()
                .gap(2.0)
                .grow(1.0)
                .min_w(0.0)
                .child(text(agent.name()).font(type_::BODY).color(p.ink))
                .child(small(p, command).truncate()),
        )
        .child(
            button(p, if busy { "Connecting…" } else { "Connect" }, true)
                .key(agent_key(agent))
                .on_press(move |s: &mut AppState| s.connect_agent(agent)),
        )
}

/// A stable key per agent, so each row's button can be found by the tests and the UI.
fn agent_key(agent: Agent) -> &'static str {
    match agent {
        Agent::OpenCode => "connect-opencode",
        Agent::Claude => "connect-claude",
        Agent::Codex => "connect-codex",
        Agent::Agy => "connect-agy",
        Agent::Gemini => "connect-gemini",
    }
}

/// The switch for the check on launch, with the day of the last check under it.
fn update_check_row(s: &AppState, p: &Palette) -> El {
    let on = s.settings.update_check_on_launch;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut lines = col()
        .gap(2.0)
        .grow(1.0)
        .child(
            text("Check for updates when Crtalo opens")
                .font(type_::BODY)
                .color(p.ink),
        )
        .child(small(
            p,
            "At most once a day. Nothing installs without you.",
        ));
    if let Some(last) = last_checked_text(s.settings.last_update_check, now) {
        lines = lines.child(small(p, last));
    }
    row().w_full().gap(10.0).items_center().child(lines).child(
        button(p, if on { "On" } else { "Off" }, on)
            .key("settings-auto-update")
            .label("Check for updates when Crtalo opens")
            .on_press(|s: &mut AppState| s.toggle_update_check()),
    )
}

/// The AI model and server, read only: the guided setup is where they change, so Settings
/// shows what is configured and opens that journey.
fn ai_summary(s: &AppState, p: &Palette) -> El {
    let agent = s.settings.agent;
    let opencode = agent == crate::agents::Agent::OpenCode;
    let model = if opencode {
        s.settings_model.text.trim()
    } else {
        s.settings.agent_model.trim()
    };
    let model = match (model.is_empty(), opencode) {
        (true, true) => "Server default",
        (true, false) => "default",
        (false, _) => model,
    };
    let line = format!("Agent: {} · {model}", agent.name());
    let mut lines = col()
        .gap(2.0)
        .w_full()
        .child(text(line).font(type_::BODY).color(p.ink).truncate());
    if opencode {
        let server = s.settings_server.text.trim();
        let server = if server.is_empty() {
            "Default OpenCode service".to_owned()
        } else {
            server.to_owned()
        };
        lines = lines.child(small(p, format!("Server: {server}")).truncate());
    }
    col().gap(8.0).w_full().child(lines).child(
        button(p, "AI & chat setup…", true)
            .key("settings-setup")
            .w_full()
            .h(34.0)
            .on_press(|s: &mut AppState| s.open_setup_guide()),
    )
}

/// The colour theme list: Auto, System, then every catalogued theme. Each row shows the theme's
/// name and a few of its colours; the chosen one carries a visible "Current" marker as well
/// as its tint. The list scrolls inside its own height, which shrinks on a short window so
/// the outer Settings scroll is not fighting a tall nested one.
fn theme_section(s: &AppState, p: &Palette, h: f32) -> El {
    // The tiers shrink at short heights so the sections below (Updates included)
    // stay reachable without scrolling the card first; the list itself scrolls.
    let list_height = if h < 620.0 {
        60.0
    } else if h < 950.0 {
        68.0
    } else if h < 1200.0 {
        124.0
    } else {
        184.0
    };
    let mut list = col()
        .key("theme-list")
        .role("list")
        .label("Colour themes")
        .w_full()
        .h(list_height)
        .gap(3.0)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        });
    for theme in s.themes.rows(s.system_dark.get()) {
        let active = *s.themes.choice() == theme.choice;
        list = list.child(theme_row(p, &theme, active));
    }
    let resolved = s.resolved_theme(s.system_dark.get());
    col()
        .gap(6.0)
        .w_full()
        .child(
            small(
                p,
                format!(
                    "Current: {} ({})",
                    resolved.name,
                    if resolved.chrome.dark {
                        "dark"
                    } else {
                        "light"
                    }
                ),
            )
            .key("settings-theme-current"),
        )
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
    let mut row_el = row()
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
        );
    if active {
        // The tint alone is easy to miss, so the chosen theme also says so in words.
        row_el = row_el.child(el().grow(1.0)).child(
            text("Current")
                .key("theme-current")
                .font(p.font_label())
                .color(p.accent),
        );
    }
    row_el
}

#[cfg(test)]
mod settings_tests {
    use crate::app::tests::{rect_at, state};
    use crate::app::{AppState, Modal};
    use crate::view;
    use rune::{Env, Runtime};

    fn rt_sized(s: AppState, w: f32, h: f32) -> Runtime<AppState> {
        let mut rt = Runtime::new(
            s,
            view::view,
            (w, h),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.on_key = Some(crate::app::on_key);
        rt.frame(0.0);
        rt
    }

    fn has(rt: &Runtime<AppState>, key: &str) -> bool {
        rt.elements().iter().any(|e| e.key.as_deref() == Some(key))
    }

    fn rect_of(rt: &Runtime<AppState>, key: &str) -> [f32; 4] {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} is not on screen"))
            .rect
    }

    fn click(rt: &mut Runtime<AppState>, key: &str) {
        let [x, y, w, h] = rect_of(rt, key);
        rt.pointer_down(x + w / 2.0, y + h / 2.0);
        rt.pointer_up(x + w / 2.0, y + h / 2.0);
        rt.frame(0.02);
    }

    fn inside(outer: [f32; 4], inner: [f32; 4]) -> bool {
        inner[0] >= outer[0]
            && inner[1] >= outer[1]
            && inner[0] + inner[2] <= outer[0] + outer[2]
            && inner[1] + inner[3] <= outer[1] + outer[3]
    }

    #[test]
    fn every_settings_section_and_existing_flow_is_present_at_a_small_size() {
        let mut s = state();
        s.modal = Modal::Settings;
        s.setup.agents = vec![crate::agents::Agent::Claude, crate::agents::Agent::Codex];
        let rt = rt_sized(s, 920.0, 640.0);
        let dialog = rect_of(&rt, "settings-dialog");
        assert!(
            dialog[0] >= 0.0
                && dialog[1] >= 0.0
                && dialog[0] + dialog[2] <= 920.0
                && dialog[1] + dialog[3] <= 640.0,
            "dialog {dialog:?} escapes the 920x640 window"
        );
        // Appearance (theme choice in the test state is System).
        for key in [
            "settings-scroll",
            "theme-list",
            "theme-auto",
            "theme-system",
            "settings-theme-current",
            "theme-current",
        ] {
            assert!(has(&rt, key), "{key} is missing from Settings");
        }
        assert!(
            inside(rect_of(&rt, "theme-system"), rect_of(&rt, "theme-current")),
            "the Current marker is not on the active (System) theme row"
        );
        // Drawing & input, AI & models, Agent connections.
        for key in [
            "settings-smart-snap",
            "settings-hold-to-shape",
            "settings-calibrate",
            "settings-setup",
            "live-switch",
            "connect-claude",
            "connect-codex",
        ] {
            assert!(has(&rt, key), "{key} is missing from Settings");
        }
        // Files & recovery, Updates, Advanced & scripting, and the footer flows.
        for key in [
            "settings-current-file",
            "settings-history",
            "settings-check-updates",
            "settings-auto-update",
            "settings-shortcuts",
            "settings-fit-view",
            "settings-scripting-status",
            "settings-scripting-guidance",
            "settings-scripting-instructions",
            "settings-copy-scripting-instructions",
            "settings-tour",
            "settings-cancel",
            "settings-save",
        ] {
            assert!(has(&rt, key), "{key} is missing from Settings");
        }
    }

    #[test]
    fn the_fit_to_visible_area_button_closes_settings_and_fits_clear_of_the_panels() {
        let mut s = state();
        s.modal = Modal::Settings;
        s.store.document.elements.push(rect_at("a", 0.0, 0.0));
        s.store.document.elements.push(rect_at("b", 700.0, 0.0));
        let mut rt = rt_sized(s, 1200.0, 1600.0);
        click(&mut rt, "settings-fit-view");
        assert_eq!(rt.state.modal, Modal::None);
        let rect = rt.state.unobstructed_canvas_rect();
        for e in rt.state.store.document.elements.clone() {
            for (x, y) in [(e.x, e.y), (e.x + e.w, e.y + e.h)] {
                let [sx, sy] = rt.state.world_to_screen(x, y);
                assert!(
                    sx >= rect[0] && sx <= rect[2] && sy >= rect[1] && sy <= rect[3],
                    "element {e_id} corner ({sx}, {sy}) outside the unobstructed rect {rect:?}",
                    e_id = e.id
                );
            }
        }
    }

    #[test]
    fn the_history_button_closes_settings_and_opens_history() {
        let mut s = state();
        s.modal = Modal::Settings;
        let mut rt = rt_sized(s, 1200.0, 1600.0);
        click(&mut rt, "settings-history");
        assert_eq!(rt.state.modal, Modal::None);
        assert!(rt.state.versions.open, "history did not open");
    }

    fn text_of(rt: &Runtime<AppState>, key: &str) -> String {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} is not on screen"))
            .text
            .unwrap_or_default()
    }

    fn any_text_contains(rt: &Runtime<AppState>, needle: &str) -> bool {
        rt.elements()
            .into_iter()
            .filter_map(|e| e.text)
            .any(|t| t.contains(needle))
    }

    #[test]
    fn the_smart_snap_switch_toggles_the_setting_with_its_modifier_guidance() {
        let mut s = state();
        s.modal = Modal::Settings;
        assert!(s.settings.smart_snap, "smart snap defaults on");
        let mut rt = rt_sized(s, 1200.0, 1600.0);
        // The guidance names the per-drag bypasses, the grid replacement and the key.
        for needle in [
            "Alt during a move: free move",
            "Ctrl/Cmd during a move: grid snap",
            "Alt+Shift+N",
            "Saves at once",
        ] {
            assert!(
                any_text_contains(&rt, needle),
                "smart snap guidance is missing {needle:?}"
            );
        }
        click(&mut rt, "settings-smart-snap");
        assert!(
            !rt.state.settings.smart_snap,
            "the switch did not turn it off"
        );
        assert_eq!(rt.state.status, "Smart snap off");
        click(&mut rt, "settings-smart-snap");
        assert!(
            rt.state.settings.smart_snap,
            "the switch did not turn it back on"
        );
        assert_eq!(rt.state.status, "Smart snap on");
    }

    #[test]
    fn the_hold_to_shape_switch_defaults_off_and_toggles_the_setting() {
        let mut s = state();
        s.modal = Modal::Settings;
        assert!(
            !s.settings.hold_to_shape,
            "hold to shape defaults off, so a held stroke stays freehand"
        );
        let mut rt = rt_sized(s, 1200.0, 1600.0);
        for needle in [
            "Off by default",
            "420 ms",
            "stays freehand",
            "Saves at once",
        ] {
            assert!(
                any_text_contains(&rt, needle),
                "hold-to-shape guidance is missing {needle:?}"
            );
        }
        click(&mut rt, "settings-hold-to-shape");
        assert!(
            rt.state.settings.hold_to_shape,
            "the switch did not turn hold to shape on"
        );
        assert_eq!(rt.state.status, "Hold to shape on");
        click(&mut rt, "settings-hold-to-shape");
        assert!(
            !rt.state.settings.hold_to_shape,
            "the switch did not turn hold to shape back off"
        );
        assert_eq!(rt.state.status, "Hold to shape off");
    }

    #[test]
    fn jump_nav_scrolls_a_section_into_view_and_the_footer_stays_reachable() {
        let mut s = state();
        s.modal = Modal::Settings;
        let mut rt = rt_sized(s, 920.0, 640.0);
        let dialog = rect_of(&rt, "settings-dialog");
        for key in [
            "settings-jump-nav",
            "settings-jump-appearance",
            "settings-jump-drawing",
            "settings-jump-ai",
            "settings-jump-agents",
            "settings-jump-files",
            "settings-jump-updates",
            "settings-jump-advanced",
            "settings-section-appearance",
            "settings-section-drawing",
            "settings-section-ai",
            "settings-section-agents",
            "settings-section-files",
            "settings-section-updates",
            "settings-section-advanced",
        ] {
            assert!(has(&rt, key), "{key} is missing from Settings");
        }
        // The footer is outside the scroll, so it stays inside the card at 640px tall.
        for key in ["settings-tour", "settings-cancel", "settings-save"] {
            assert!(
                inside(dialog, rect_of(&rt, key)),
                "{key} escapes the dialog at 920x640"
            );
        }
        let scroll = rect_of(&rt, "settings-scroll");
        let advanced = rect_of(&rt, "settings-section-advanced");
        assert!(
            advanced[1] >= scroll[1] + scroll[3],
            "advanced heading {advanced:?} starts inside the scroll viewport {scroll:?} at 920x640, so a jump proves nothing"
        );
        click(&mut rt, "settings-jump-advanced");
        rt.frame(0.02);
        let scroll = rect_of(&rt, "settings-scroll");
        let advanced = rect_of(&rt, "settings-section-advanced");
        assert!(
            advanced[1] >= scroll[1] - 1.0 && advanced[1] < scroll[1] + scroll[3],
            "jump did not bring Advanced & scripting into view: heading {advanced:?}, viewport {scroll:?}"
        );
        click(&mut rt, "settings-jump-drawing");
        rt.frame(0.02);
        let scroll = rect_of(&rt, "settings-scroll");
        let drawing = rect_of(&rt, "settings-section-drawing");
        assert!(
            drawing[1] >= scroll[1] - 1.0 && drawing[1] < scroll[1] + scroll[3],
            "jump did not bring Drawing & input into view: heading {drawing:?}, viewport {scroll:?}"
        );
        click(&mut rt, "settings-jump-appearance");
        rt.frame(0.02);
        let scroll = rect_of(&rt, "settings-scroll");
        let appearance = rect_of(&rt, "settings-section-appearance");
        assert!(
            appearance[1] >= scroll[1] - 1.0 && appearance[1] < scroll[1] + scroll[3],
            "jump did not bring Appearance back into view: heading {appearance:?}, viewport {scroll:?}"
        );
    }

    #[test]
    fn scripting_status_reports_this_process_and_copying_enables_nothing() {
        let mut s = state();
        s.modal = Modal::Settings;
        let mut rt = rt_sized(s, 1200.0, 1600.0);
        let on = crate::canvas_api::script::enabled();
        let status = text_of(&rt, "settings-scripting-status");
        let expected = if on {
            "CRTALO_SCRIPT is on in this process"
        } else {
            "CRTALO_SCRIPT is off in this process"
        };
        assert!(
            status.contains(expected),
            "status {status:?} does not report this process"
        );
        // The guidance names the editor's own Automation panel (not the old
        // headless-only story) and the per-process opt-in.
        for needle in [
            "Automation panel (Ctrl+Alt+A",
            "CRTALO_SCRIPT=1",
            "Bun 1.4+",
            "not a sandbox",
            "no headless service",
        ] {
            assert!(
                any_text_contains(&rt, needle),
                "scripting guidance is missing {needle:?}"
            );
        }
        let instructions = text_of(&rt, "settings-scripting-instructions");
        assert!(
            instructions.contains("CRTALO_SCRIPT=1"),
            "launcher instructions {instructions:?} never set CRTALO_SCRIPT=1"
        );
        let copied_instructions = super::scripting_launcher_instructions();
        assert!(
            copied_instructions.contains("reload"),
            "the copyable instructions do not say to reload the chat tools"
        );
        assert!(
            copied_instructions.contains("CRTALO_SCRIPT=1 crtalo"),
            "the copyable instructions do not opt the editor itself in: {copied_instructions:?}"
        );
        if cfg!(target_os = "linux") {
            assert!(
                copied_instructions.contains("already exists"),
                "Linux instructions would clobber an existing drop-in: {copied_instructions:?}"
            );
        }
        if cfg!(target_os = "macos") {
            assert!(
                copied_instructions.contains("bootout")
                    && copied_instructions.contains("bootstrap"),
                "macOS instructions must reload the plist with bootout/bootstrap: {copied_instructions:?}"
            );
        }
        let clipboard = rune::clipboard::memory();
        rt.use_clipboard(&clipboard);
        click(&mut rt, "settings-copy-scripting-instructions");
        let copied = clipboard.text().expect("copy wrote to the clipboard");
        assert!(
            copied.contains("CRTALO_SCRIPT=1"),
            "copied {copied:?} lacks the opt-in"
        );
        assert_eq!(
            crate::canvas_api::script::enabled(),
            on,
            "copying the instructions changed this process"
        );
        // The section links to the panel itself when that entry point is shown;
        // while SHOW_AUTOMATION_UI is false the button must be gone entirely.
        if crate::app::automation::SHOW_AUTOMATION_UI {
            click(&mut rt, "settings-open-automation");
            assert_eq!(rt.state.modal, Modal::None);
            assert!(
                rt.state.automation.open,
                "the Automation panel opened from Settings"
            );
            assert!(has(&rt, "automation-panel"));
        } else {
            assert!(
                !has(&rt, "settings-open-automation"),
                "Settings must not link the hidden Automation panel"
            );
        }
    }
    #[test]
    fn the_shortcuts_button_opens_the_help_reference() {
        let mut s = state();
        s.modal = Modal::Settings;
        let mut rt = rt_sized(s, 1200.0, 1600.0);
        click(&mut rt, "settings-shortcuts");
        assert_eq!(rt.state.modal, Modal::Help);
        assert!(has(&rt, "help-dialog"));
    }
}
