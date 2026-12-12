//! Dialogs.
use super::updates::last_checked_text;
use super::{Palette, button, centred, guide, panel, scroll_body, small, title};
use crate::agents::Agent;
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
        | Modal::Table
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
            let content = col()
                .gap(12.0)
                .w_full()
                .child(small(p, "SETTINGS"))
                .child(title(p, "Appearance"))
                .child(theme_section(s, p))
                .child(divider(p))
                .child(title(p, "AI & model"))
                .child(ai_summary(s, p))
                .child(divider(p))
                .child(title(p, "Agent connections"))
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
                        ),
                )
                .child(agent_connections(s, p))
                .child(divider(p))
                .child(title(p, "Tools & setup"))
                .child(
                    row().w_full().gap(8.0).child(
                        button(p, "Handwriting calibration", false)
                            .key("settings-calibrate")
                            .grow(1.0)
                            .h(38.0)
                            .on_press(|s: &mut AppState| s.start_calibration()),
                    ),
                )
                .child(
                    row().w_full().gap(8.0).child(
                        button(p, "Check for updates", false)
                            .key("settings-check-updates")
                            .grow(1.0)
                            .h(38.0)
                            .on_press(|s: &mut AppState| s.check_now()),
                    ),
                )
                .child(update_check_row(s, p));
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
                    .child(group(
                        "ACTIONS & ARRANGE",
                        &[
                            ("Space+drag", "Pan"),
                            ("Ctrl+Z", "Undo"),
                            ("Ctrl+Shift+Z", "Redo"),
                            ("Ctrl+K", "AI panel"),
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
                        ],
                    ))
                    .child(group(
                        "VIEW & FILES",
                        &[
                            ("Ctrl+= / -", "Zoom in / out"),
                            ("Ctrl+0", "Zoom 100%"),
                            ("Shift+L", "Layers panel"),
                            ("Alt+M", "Minimap"),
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
            .h(38.0)
            .on_press(|s: &mut AppState| s.open_setup_guide()),
    )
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
