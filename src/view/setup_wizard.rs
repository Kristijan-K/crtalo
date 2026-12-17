//! The optional setup wizard: a model, then a chat connection.
//!
//! The view is a pure function of what the caller passes in: the current page, the two fields it
//! may edit, and the strings a preflight already collected. Rendering changes nothing and starts
//! no work; every control calls the app's own method through Actions.
use super::{Palette, button, panel, scroll_body, small, title};
use crate::app::AppState;
use rune::tok::{self, type_};
use rune::{Color, Current, El, Tx, col, el, row, text, text_input};

/// The pages of the guide, in order.
const STEPS: [Step; 2] = [
    Step {
        key: "ai",
        label: "AI model",
        title: "AI model",
    },
    Step {
        key: "chat",
        label: "Chat MCP",
        title: "Connect a chat",
    },
];

/// The index of the last page, for a caller that keeps the page itself.
pub(super) const LAST_STEP: usize = STEPS.len() - 1;

/// One page of the guide, as the progress row names it.
#[derive(Clone, Copy)]
struct Step {
    key: &'static str,
    label: &'static str,
    title: &'static str,
}

/// The maximum number of filtered models shown in the expanded dropdown at once.
const MAX_DROPDOWN_MODELS: usize = 60;

/// Everything the wizard shows, and the app methods its controls call.
///
/// The caller owns the page number, the strings and all state: the fields live in AppState, and
/// every action is one of its methods (or a wrapper around one). Nothing here is saved or sent
/// from the view.
pub(super) struct SetupWizard<'a> {
    /// The page to show, counted from zero. Out-of-range values are clamped to the last page.
    pub(super) step: usize,
    /// The model field, usually AppState::settings_model. For OpenCode it is `provider/model`; for
    /// the other agents it is that agent's model name, and empty means its default.
    pub(super) model: &'a rune::TextEdit,
    /// The OpenCode server URL field, usually AppState::settings_server. Shown for OpenCode only.
    pub(super) server: &'a rune::TextEdit,
    /// The agent the AI panel will run, as chosen on this page.
    pub(super) agent: crate::agents::Agent,
    /// The agents whose program is on PATH. Marks each choice on the page.
    pub(super) agents_found: &'a [crate::agents::Agent],
    /// One line on the OpenCode installation or connection, from the preflight. Empty hides it.
    pub(super) opencode_status: &'a str,
    /// The model discovery message, such as "Loading models…" or "Models unavailable: …".
    /// Empty hides it.
    pub(super) model_status: &'a str,
    /// The models discovered for the chosen agent.
    pub(super) models: &'a [crate::ai::Model],
    /// The server or agent's default model, when discovery returned one.
    pub(super) default_model: Option<&'a crate::ai::Model>,
    /// Whether the searchable model dropdown is expanded.
    pub(super) model_picker_open: bool,
    /// The filter or custom model name typed into the expanded dropdown.
    pub(super) model_search: &'a rune::TextEdit,
    /// Whether the server offers an enabled tool-capable model: Some(false) shows how to sign
    /// in and pick one, None shows nothing while discovery is still running.
    pub(super) model_ready: Option<bool>,
    /// One line on the local MCP service and the chat connection, from the preflight. Empty
    /// hides it.
    pub(super) mcp_status: &'a str,
    /// The JSON entry the person can paste into their chat app, if the preflight prepared one.
    /// Empty hides the preview.
    pub(super) mcp_preview: &'a str,
    /// What the optional service helper will create and start; empty hides the helper.
    pub(super) mcp_start_info: &'a str,
    /// The person has asked to review the helper's effects but has not approved them yet.
    pub(super) mcp_start_confirmation: bool,
    /// The explicitly approved start operation is still in progress.
    pub(super) mcp_start_busy: bool,
    /// The warning for the separate check that sends the token; empty hides the control.
    pub(super) mcp_verify_warning: &'a str,
    /// The person is reviewing what the token check exposes but has not approved it.
    pub(super) mcp_verify_confirmation: bool,
    /// The explicitly approved token check is still in progress.
    pub(super) mcp_verify_busy: bool,
    /// A result or refusal from an earlier action. Empty hides the line.
    pub(super) notice: &'a str,
    /// The person has opened the raw manual steps and JSON config on the chat page.
    pub(super) show_manual: bool,
    /// The app methods the buttons call.
    pub(super) actions: Actions,
}

/// The app methods the wizard's controls call, all as plain function pointers.
pub(super) struct Actions {
    /// The model filter / custom input field to edit.
    pub(super) edit_model_search: for<'a> fn(&'a mut AppState) -> &'a mut rune::TextEdit,
    /// The server URL field to edit.
    pub(super) edit_server: for<'a> fn(&'a mut AppState) -> &'a mut rune::TextEdit,
    /// Choose the next agent the AI panel can run.
    pub(super) cycle_agent: fn(&mut AppState),
    /// Expand or collapse the model dropdown.
    pub(super) toggle_model_picker: fn(&mut AppState),
    /// Choose a model from the dropdown by id.
    pub(super) pick_model: fn(&mut AppState, &str),
    /// Choose whatever custom model name is typed in the dropdown filter.
    pub(super) pick_custom_model: fn(&mut AppState),
    /// Choose a reasoning variant of the current model, or None for its default.
    pub(super) pick_variant: fn(&mut AppState, Option<&str>),
    /// Ask the server which models it offers.
    pub(super) refresh_models: fn(&mut AppState),
    /// Use the server's default model again.
    pub(super) default_model: fn(&mut AppState),
    /// Save the model and server in Crtalo's settings.
    pub(super) save_settings: fn(&mut AppState),
    /// Run the MCP preflight again and update the status the caller passes in.
    pub(super) check_mcp: fn(&mut AppState),
    /// Review the optional helper's effects without creating anything.
    pub(super) review_start: fn(&mut AppState),
    /// Close the review without creating or starting anything.
    pub(super) cancel_start: fn(&mut AppState),
    /// Create or reuse a safe token and start the service after explicit approval.
    pub(super) confirm_start: fn(&mut AppState),
    /// Review what sending the token to the listener exposes.
    pub(super) review_verify: fn(&mut AppState),
    /// Close the token-check review without sending anything.
    pub(super) cancel_verify: fn(&mut AppState),
    /// Send the token to the local listener after explicit approval.
    pub(super) confirm_verify: fn(&mut AppState),
    /// Put the setup instructions and the token-file reference on the clipboard; never a bearer token.
    pub(super) copy_instructions: fn(&mut AppState, &mut Tx),
    /// Show or hide the raw manual steps and JSON config.
    pub(super) toggle_manual: fn(&mut AppState),
    /// Show the previous page.
    pub(super) previous_page: fn(&mut AppState),
    /// Show the next page.
    pub(super) next_page: fn(&mut AppState),
    /// Leave the guide and remember that it was skipped, if the caller wants that.
    pub(super) skip: fn(&mut AppState),
    /// Close the guide without changing anything.
    pub(super) close: fn(&mut AppState),
}

/// Draws the wizard over the window: a focus-trapping dialog that Escape closes.
///
/// The caller appends it last, on top of the canvas and the chrome:
/// root.child(setup_wizard::view(w, h, &p, &wizard)).
pub(super) fn view(w: f32, h: f32, p: &Palette, wizard: &SetupWizard<'_>) -> El {
    // Setup keeps desktop type sizes at any window size: the responsive chrome scale
    // must not shrink this dialog's text. Reflow and scrolling absorb small windows.
    let unscaled = p.with_scale(1.0);
    let p = &unscaled;
    let step = wizard.step.min(LAST_STEP);
    let page = STEPS[step];
    // A narrow window loses the margin first; the card's own padding keeps a readable column.
    let width = (w - 32.0).clamp(0.0, 600.0);
    // The frame height is stable across page changes and across the model picker
    // opening: a modest height derived only from the window, clamped to it with a
    // margin on every side, with the page scrolling inside. Opening the bounded
    // picker therefore never grows or recentres the frame toward the screen edges.
    let card_height = (h - 32.0).clamp(0.0, 560.0);
    // A short window drops the hints and the progress chips first; the header still names the
    // step, and each field's placeholder keeps the short form of its hint.
    let compact = h < 560.0;
    let body = if step == 0 {
        model_body(wizard, p, compact)
    } else {
        chat_body(wizard, p)
    };
    let mut card = panel(p)
        .key("setup-wizard-card")
        .w(width)
        .h(card_height)
        .padding(18.0)
        .gap(10.0)
        .child(header(p, page, step, wizard.actions.close));
    if h >= 480.0 {
        card = card.child(progress(p, step));
    }
    if let Some(notice) = status_line(p, "setup-notice", "Status", wizard.notice) {
        card = card.child(notice);
    }
    // The page scrolls; the progress row and the footer stay in view, and the edge fades
    // while more of the page is hidden below or above.
    let card = card
        .child(
            scroll_body("setup-scroll", body)
                .grow(1.0)
                .scroll_edge_fade(18.0),
        )
        .child(footer(p, wizard, step));
    let close = wizard.actions.close;
    col()
        .key("setup-wizard")
        .absolute(0.0, 0.0)
        .size(w, h)
        .fill(Color::BLACK.alpha(0.30))
        .center()
        .role("dialog")
        .label("Set up AI and chat access")
        // Focus stays inside and the canvas is inert; a stray click does not close.
        // Escape first collapses an expanded model picker, then closes the guide.
        .modal(false, move |s: &mut AppState| {
            if s.model_picker_open {
                s.model_picker_open = false;
            } else {
                close(s);
            }
        })
        .child(card)
}

fn header(p: &Palette, page: Step, step: usize, close: fn(&mut AppState)) -> El {
    row()
        .key("setup-header")
        .gap(10.0)
        .items_center()
        .w_full()
        .child(
            col()
                .gap(2.0)
                .grow(1.0)
                .child(
                    text(format!("SETUP  ·  STEP {} OF {}", step + 1, STEPS.len()))
                        .font(type_::SECTION)
                        .color(p.accent),
                )
                .child(title(p, page.title).wrap()),
        )
        .child(
            button(p, "×", false)
                .key("setup-close")
                .label("Close setup")
                .help("Close setup (Escape)")
                .on_press(close),
        )
}

/// The pages as a progress row: the current one carries aria-current="step".
fn progress(p: &Palette, current: usize) -> El {
    let mut bar = row()
        .key("setup-steps")
        .role("list")
        .label("Setup steps")
        .gap(6.0)
        .w_full();
    for (i, page) in STEPS.iter().enumerate() {
        let here = i == current;
        let mut chip = row()
            .key(format!("setup-step-{}", page.key))
            .role("listitem")
            .label(format!("Step {} of {}: {}", i + 1, STEPS.len(), page.label))
            .gap(6.0)
            .items_center()
            .grow(1.0)
            .px(8.0)
            .py(5.0)
            .radius(6.0)
            .fill(if here { p.wash } else { Color::TRANSPARENT })
            .child(
                text(format!("{}", i + 1))
                    .font(type_::SECTION)
                    .color(if here { p.accent } else { p.muted }),
            )
            .child(
                text(page.label)
                    .font(type_::LABEL)
                    .color(if here { p.ink } else { p.muted })
                    .wrap(),
            );
        if here {
            chip = chip.current(Current::Step);
        }
        bar = bar.child(chip);
    }
    bar
}

fn footer(p: &Palette, wizard: &SetupWizard<'_>, step: usize) -> El {
    let mut bar = row().key("setup-footer").gap(8.0).items_center().w_full();
    if step > 0 {
        bar = bar.child(
            button(p, "Back", false)
                .key("setup-back")
                .on_press(wizard.actions.previous_page),
        );
    }
    bar = bar.child(el().grow(1.0));
    if step < LAST_STEP {
        bar = bar
            .child(
                button(p, "Skip", false)
                    .key("setup-skip")
                    .help("Leave the guide; Crtalo draws without AI")
                    .on_press(wizard.actions.skip),
            )
            .child(
                button(p, "Next", true)
                    .key("setup-next")
                    .on_press(wizard.actions.next_page),
            );
    } else {
        bar = bar.child(
            button(p, "Done", true)
                .key("setup-done")
                .help("Close setup and return to the canvas")
                .on_press(wizard.actions.close),
        );
    }
    bar
}

/// Page one: the optional model, its server, and a tidy bar of model actions.
fn model_body(wizard: &SetupWizard<'_>, p: &Palette, compact: bool) -> El {
    let opencode = wizard.agent == crate::agents::Agent::OpenCode;
    let mut body = col()
        .key("setup-ai-body")
        .gap(9.0)
        .w_full()
        .child(note(p, "Optional — choose a model for the AI panel."))
        .child(agent_row(p, wizard));
    if let Some(status) = status_line(
        p,
        "setup-opencode-status",
        "OpenCode",
        wizard.opencode_status,
    ) {
        body = body.child(status);
    }
    if opencode && wizard.model_ready == Some(false) {
        body = body.child(model_guidance(p));
    }
    // The model comes first, as it does in Settings: it is what this page is for.
    body = body.child(
        col()
            .key("setup-model-field")
            .gap(4.0)
            .w_full()
            .child(text("Model").font(type_::SECTION).color(p.muted))
            .child(model_picker(wizard, p)),
    );
    if wizard.model_picker_open {
        body = body.child(model_dropdown(wizard, p));
    }
    if let Some(variant) = variant_section(wizard, p) {
        body = body.child(variant);
    }
    if opencode {
        body = body.child(field(
            p,
            "server",
            "Server URL",
            "",
            wizard.server,
            "Default OpenCode server",
            compact,
            wizard.actions.edit_server,
        ));
    }
    let model_status = model_status_text(wizard.model_status);
    if let Some(status) = status_line(p, "setup-model-status", "Models", &model_status) {
        body = body.child(status);
    }
    let actions = row()
        .key("setup-model-actions")
        .gap(6.0)
        .items_center()
        .flex_wrap()
        .w_full()
        .child(
            button(p, "Refresh", false)
                .key("setup-refresh")
                .help("Ask the server which models it offers")
                .on_press(wizard.actions.refresh_models),
        )
        .child(
            button(p, "Default", false)
                .key("setup-default")
                .help("Use the server's own default model")
                .on_press(wizard.actions.default_model),
        );
    body.child(
        actions.child(el().grow(1.0)).child(
            button(p, "Save", true)
                .key("setup-save-model")
                .help("Keep this model and server in Crtalo's settings")
                .on_press(wizard.actions.save_settings),
        ),
    )
    .child(
        small(
            p,
            "Prompts and drawing context are sent only when you run AI.",
        )
        .key("setup-ai-note")
        .wrap()
        .w_full(),
    )
}

/// The default model's display name and subtitle for the active agent.
fn default_model_labels(wizard: &SetupWizard<'_>) -> (&'static str, String) {
    let opencode = wizard.agent == crate::agents::Agent::OpenCode;
    let title = if opencode {
        "Server default"
    } else {
        "Agent default"
    };
    let subtitle = wizard.default_model.map_or_else(
        || {
            if opencode {
                "Let the OpenCode service choose".to_owned()
            } else {
                format!("Let {} choose its default model", wizard.agent.name())
            }
        },
        |default| {
            let vis = if default.vision {
                "vision"
            } else {
                "text only"
            };
            if default.id.is_empty() {
                format!("{} · {vis}", default.name)
            } else {
                format!("{} · {vis}", default.id)
            }
        },
    );
    (title, subtitle)
}

/// The clickable model trigger: shows the chosen model's name and id, and opens the dropdown.
fn model_picker(wizard: &SetupWizard<'_>, p: &Palette) -> El {
    let selected = wizard.model.text.trim();
    let base = selected.split('#').next().unwrap_or("");
    let current = wizard.models.iter().find(|m| m.id == base);
    let (name, subtitle) = if base.is_empty() {
        let (title, sub) = default_model_labels(wizard);
        (title.to_owned(), sub)
    } else {
        (
            current.map_or_else(|| base.to_owned(), |m| m.name.clone()),
            selected.to_owned(),
        )
    };
    row()
        .key("setup-model-picker")
        .w_full()
        .gap(10.0)
        .items_center()
        .px(12.0)
        .py(8.0)
        .radius(8.0)
        .fill(p.wash)
        .border(1.0, p.border)
        .hover_border(p.accent)
        .cursor(rune::Cursor::Pointer)
        .role("button")
        .label(format!("Model: {name}"))
        .checked(wizard.model_picker_open)
        .focusable(true)
        .help("Choose the AI model Crtalo uses")
        .on_press(wizard.actions.toggle_model_picker)
        .child(
            col()
                .gap(1.0)
                .grow(1.0)
                .child(text(name).font(type_::BODY).color(p.ink).truncate())
                .child(small(p, subtitle).truncate()),
        )
        .child(
            text(if wizard.model_picker_open {
                "▴"
            } else {
                "▾"
            })
            .font(type_::BODY)
            .color(p.muted),
        )
}

/// The expanded model picker: a filter/custom input over a scrollable list of models.
fn model_dropdown(wizard: &SetupWizard<'_>, p: &Palette) -> El {
    let opencode = wizard.agent == crate::agents::Agent::OpenCode;
    let raw = wizard.model_search.text.trim();
    let query = raw.to_lowercase();
    let matches: Vec<&crate::ai::Model> = wizard
        .models
        .iter()
        .filter(|m| {
            query.is_empty()
                || m.name.to_lowercase().contains(&query)
                || m.id.to_lowercase().contains(&query)
        })
        .collect();
    let total = matches.len();
    let (default_title, default_subtitle) = default_model_labels(wizard);
    let active_default = wizard.model.text.trim().is_empty();
    let mut list = col()
        .key("setup-model-list")
        .w_full()
        .gap(2.0)
        .max_h(200.0)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        });
    if query.is_empty()
        || default_title.to_lowercase().contains(&query)
        || "default".contains(&query)
    {
        list = list.child(
            model_option(
                p,
                "setup-model-option-default",
                default_title,
                &default_subtitle,
                false,
                active_default,
            )
            .on_press(wizard.actions.default_model),
        );
    }
    if !raw.is_empty() && !matches.iter().any(|m| m.id.eq_ignore_ascii_case(raw)) {
        let custom_subtitle = if opencode {
            "Custom provider/model#variant"
        } else {
            "Custom model name"
        };
        list = list.child(
            model_option(
                p,
                "setup-model-option-custom",
                &format!("Use \"{raw}\""),
                custom_subtitle,
                false,
                wizard.model.text.trim() == raw,
            )
            .on_press(wizard.actions.pick_custom_model),
        );
    }
    if wizard.models.is_empty() && raw.is_empty() {
        let note = if !opencode {
            "Type any model name above, or use the agent default.".to_owned()
        } else if wizard.model_status.trim().is_empty() {
            "No models loaded yet".to_owned()
        } else {
            model_status_text(wizard.model_status)
        };
        list = list.child(small(p, note).w_full().wrap());
    } else if !matches.is_empty() {
        let selected = wizard
            .model
            .text
            .trim()
            .split('#')
            .next()
            .unwrap_or("")
            .to_owned();
        let pick_model = wizard.actions.pick_model;
        for model in matches.iter().take(MAX_DROPDOWN_MODELS) {
            let active = model.id == selected;
            let id = model.id.clone();
            list = list.child(
                model_option(
                    p,
                    &format!("setup-model-{}", model.id),
                    &model.name,
                    &model.id,
                    model.vision,
                    active,
                )
                .on_press(move |s: &mut AppState| pick_model(s, &id)),
            );
        }
        if total > MAX_DROPDOWN_MODELS {
            list = list.child(super::muted_wrap(
                p,
                format!(
                    "{} more models · keep typing to narrow the list",
                    total - MAX_DROPDOWN_MODELS
                ),
            ));
        }
    }
    let mut search = text_input(wizard.model_search, type_::BODY)
        .key("setup-model-search")
        .label("Filter models")
        .single_line()
        .placeholder(
            if wizard.models.is_empty() {
                "Type a model name…"
            } else {
                "Filter models by name or provider…"
            },
            p.muted,
        )
        .on_edit(wizard.actions.edit_model_search)
        .caret(p.accent, p.wash)
        .color(p.ink)
        .w_full()
        .h(34.0)
        .padding(7.0)
        .radius(6.0)
        .fill(p.wash);
    if !raw.is_empty() {
        if let Some(first) = matches.first().filter(|_| !raw.contains('#')) {
            let id = first.id.clone();
            let pick_model = wizard.actions.pick_model;
            search = search.on_submit(move |s: &mut AppState, _| pick_model(s, &id));
        } else {
            let pick_custom = wizard.actions.pick_custom_model;
            search = search.on_submit(move |s: &mut AppState, _| pick_custom(s));
        }
    }
    panel(p)
        .key("setup-model-dropdown")
        .w_full()
        .padding(8.0)
        .gap(6.0)
        .shadow(2.0, 8.0, p.shadow)
        .child(search)
        .child(list)
}

/// One row of the model dropdown: friendly name, id, vision badge, and a selected mark.
fn model_option(
    p: &Palette,
    key: &str,
    name: &str,
    subtitle: &str,
    vision: bool,
    active: bool,
) -> El {
    let mut heading = row().gap(6.0).items_center().w_full().child(
        text(name.to_owned())
            .font(type_::BODY)
            .color(if active { p.accent } else { p.ink })
            .truncate()
            .grow(1.0),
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
        .cursor(rune::Cursor::Pointer)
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
fn variant_section(wizard: &SetupWizard<'_>, p: &Palette) -> Option<El> {
    let selected = wizard.model.text.trim();
    let (base, variant) = selected
        .split_once('#')
        .map_or((selected, None), |(base, variant)| (base, Some(variant)));
    let model = wizard.models.iter().find(|m| m.id == base)?;
    if model.variants.is_empty() {
        return None;
    }
    let pick_variant = wizard.actions.pick_variant;
    let mut pills = row()
        .key("setup-variant-picker")
        .w_full()
        .gap(6.0)
        .flex_wrap()
        .child(
            variant_pill(p, "setup-variant-default", "Default", variant.is_none())
                .on_press(move |s: &mut AppState| pick_variant(s, None)),
        );
    for choice in &model.variants {
        let id = choice.clone();
        pills = pills.child(
            variant_pill(
                p,
                &format!("setup-variant-{choice}"),
                choice,
                variant == Some(choice.as_str()),
            )
            .on_press(move |s: &mut AppState| pick_variant(s, Some(&id))),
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
        .cursor(rune::Cursor::Pointer)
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

/// The agent choice: a button that moves to the next agent, and which agents are on this computer.
/// The found list is only a hint; a missing program is reported when the AI panel runs.
fn agent_row(p: &Palette, wizard: &SetupWizard<'_>) -> El {
    let found = wizard.agents_found.contains(&wizard.agent);
    let label = format!(
        "{} · {}",
        wizard.agent.name(),
        if found { "found" } else { "not found" }
    );
    let names: Vec<&str> = wizard.agents_found.iter().map(|a| a.name()).collect();
    let line = if names.is_empty() {
        "No agent program is on PATH. OpenCode still works with its own server.".to_owned()
    } else {
        format!("On this computer: {}", names.join(", "))
    };
    col()
        .key("setup-agent")
        .gap(4.0)
        .w_full()
        .child(
            row()
                .gap(8.0)
                .items_center()
                .w_full()
                .child(small(p, "Agent"))
                .child(el().grow(1.0))
                .child(
                    button(p, &label, false)
                        .key("setup-agent-cycle")
                        .label("Agent the AI panel runs")
                        .help("Choose the agent the AI panel runs")
                        .on_press(wizard.actions.cycle_agent),
                ),
        )
        .child(small(p, line).key("setup-agent-found").wrap().w_full())
}

/// What to do when no enabled tool-capable model was found: run OpenCode's own commands.
fn model_guidance(p: &Palette) -> El {
    col()
        .key("setup-model-guidance")
        .gap(4.0)
        .w_full()
        .padding(9.0)
        .radius(7.0)
        .fill(p.wash)
        .border(1.0, p.border)
        .role("group")
        .label("How to enable a model")
        .child(note(
            p,
            "No model ready yet. Run /connect and /models in OpenCode, then click Refresh.",
        ))
}

/// The model discovery line in plain words: a missing CLI is not a Rust error in the window.
fn model_status_text(message: &str) -> String {
    let message = message.trim();
    let lower = message.to_ascii_lowercase();
    if lower.contains("no such file or directory")
        || lower.contains("os error 2")
        || lower.contains("cannot run opencode")
    {
        "OpenCode CLI not found — install OpenCode or enter a Server URL.".into()
    } else {
        message.into()
    }
}

/// Page two: connect a chat through the local service, with the raw steps tucked away.
fn chat_body(wizard: &SetupWizard<'_>, p: &Palette) -> El {
    let mut body = col().key("setup-chat-body").gap(9.0).w_full().child(note(
        p,
        "Connect external chats (like OpenCode) via Crtalo's local MCP service.",
    ));
    if let Some(status) = status_line(p, "setup-mcp-status", "Connection", wizard.mcp_status) {
        body = body.child(status);
    }
    // The actions people came for sit right under the status, in one row.
    let start_ready = !wizard.mcp_start_info.trim().is_empty()
        && !wizard.mcp_start_confirmation
        && !wizard.mcp_start_busy;
    let verify_ready = !wizard.mcp_verify_warning.trim().is_empty()
        && !wizard.mcp_verify_confirmation
        && !wizard.mcp_verify_busy;
    let mut actions = row()
        .key("setup-mcp-actions")
        .gap(6.0)
        .items_center()
        .flex_wrap()
        .w_full();
    if start_ready {
        actions = actions.child(
            button(p, "Start local service", false)
                .fill(p.wash)
                .key("setup-start-review-button")
                .help("Review the token and local service before starting anything")
                .on_press(wizard.actions.review_start),
        );
    }
    if verify_ready {
        actions = actions.child(
            button(p, "Verify with token", false)
                .fill(p.wash)
                .key("setup-verify-review-button")
                .help("Check the service by sending the token; review the exposure first")
                .on_press(wizard.actions.review_verify),
        );
    }
    body = body.child(
        actions
            .child(
                button(p, "Check", false)
                    .key("setup-check-mcp")
                    .help("Test whether the local service answers")
                    .on_press(wizard.actions.check_mcp),
            )
            .child(
                button(p, "Copy MCP config", true)
                    .key("setup-copy")
                    .help("Copy the setup steps and the token-file reference")
                    .on_press_tx(wizard.actions.copy_instructions),
            ),
    );
    if wizard.mcp_start_busy {
        body = body.child(note(p, "Starting the local service…"));
    }
    if wizard.mcp_verify_busy {
        body = body.child(note(p, "Sending the token and checking the service…"));
    }
    if wizard.mcp_start_confirmation {
        body = body.child(
            col()
                .key("setup-start-review")
                .gap(8.0)
                .w_full()
                .padding(10.0)
                .radius(8.0)
                .fill(p.wash)
                .border(1.0, p.border)
                .child(note(p, wizard.mcp_start_info.trim()))
                .child(
                    row()
                        .gap(8.0)
                        .w_full()
                        .child(
                            button(p, "Cancel", false)
                                .key("setup-start-cancel")
                                .on_press(wizard.actions.cancel_start),
                        )
                        .child(
                            button(p, "Create token & start", true)
                                .key("setup-start-confirm")
                                .on_press(wizard.actions.confirm_start),
                        ),
                ),
        );
    }
    if wizard.mcp_verify_confirmation {
        body = body.child(
            col()
                .key("setup-verify-review")
                .gap(8.0)
                .w_full()
                .padding(10.0)
                .radius(8.0)
                .fill(p.wash)
                .border(1.0, p.border)
                .child(note(p, wizard.mcp_verify_warning.trim()))
                .child(
                    row()
                        .gap(8.0)
                        .w_full()
                        .child(
                            button(p, "Cancel", false)
                                .key("setup-verify-cancel")
                                .on_press(wizard.actions.cancel_verify),
                        )
                        .child(
                            button(p, "Send token and verify", true)
                                .key("setup-verify-confirm")
                                .on_press(wizard.actions.confirm_verify),
                        ),
                ),
        );
    }
    if !wizard.mcp_preview.trim().is_empty() {
        body = body.child(
            row()
                .key("setup-manual")
                .w_full()
                .child(
                    button(
                        p,
                        if wizard.show_manual {
                            "Hide MCP config ▾"
                        } else {
                            "Show MCP config ▸"
                        },
                        false,
                    )
                    .key("setup-toggle-manual")
                    .on_press(wizard.actions.toggle_manual),
                )
                .child(el().grow(1.0)),
        );
    }
    if wizard.show_manual && !wizard.mcp_preview.trim().is_empty() {
        body = body.child(
            col()
                .key("setup-preview")
                .w_full()
                .padding(10.0)
                .radius(8.0)
                .fill(p.wash)
                .border(1.0, p.border)
                .gap(6.0)
                .child(
                    small(p, "Add under mcp.servers in opencode.json:")
                        .wrap()
                        .w_full(),
                )
                .child(
                    text(wizard.mcp_preview.trim())
                        .font(tok::TextStyle::new(12.0, 400.0).mono())
                        .color(p.ink)
                        .wrap_anywhere()
                        .w_full(),
                ),
        );
    }
    body.child(
        small(
            p,
            "Live drawing in this window stays off until you allow it. Crtalo never edits your chat config.",
        )
        .key("setup-chat-note")
        .wrap()
        .w_full(),
    )
}

/// A labelled text field. The field itself is keyed setup-<key>. In a short window the hint
/// goes, since the placeholder says the same in fewer words.
#[allow(clippy::too_many_arguments)]
fn field(
    p: &Palette,
    key: &str,
    label: &str,
    hint: &str,
    edit: &rune::TextEdit,
    placeholder: &str,
    compact: bool,
    action: for<'a> fn(&'a mut AppState) -> &'a mut rune::TextEdit,
) -> El {
    let mut field = col()
        .key(format!("setup-{key}-field"))
        .gap(4.0)
        .w_full()
        .child(text(label).font(p.font_section()).color(p.muted))
        .child(
            text_input(edit, type_::BODY)
                .key(format!("setup-{key}"))
                .label(label)
                .single_line()
                .on_edit(action)
                .placeholder(placeholder, p.muted)
                .caret(p.accent, p.wash)
                .color(p.ink)
                .w_full()
                .h(34.0)
                .padding(8.0)
                .radius(7.0)
                .fill(p.wash),
        );
    if !compact && !hint.is_empty() {
        field = field.child(small(p, hint).wrap().w_full());
    }
    field
}

/// A status line from the preflight, with a neutral dot. Empty text shows nothing.
fn status_line(p: &Palette, key: &str, prefix: &str, message: &str) -> Option<El> {
    let message = message.trim();
    if message.is_empty() {
        return None;
    }
    Some(
        row()
            .key(key)
            .role("status")
            .label(format!("{prefix}: {message}"))
            .gap(6.0)
            .items_center()
            .w_full()
            .child(col().size(6.0, 6.0).radius(3.0).fill(p.muted))
            .child(small(p, message).wrap().grow(1.0)),
    )
}

/// Body text: wrapped, full width, and readable in a narrow window.
fn note(p: &Palette, s: impl Into<String>) -> El {
    text(s.into())
        .font(type_::BODY)
        .color(p.ink)
        .wrap()
        .w_full()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::state;
    use crate::themes::Chrome;
    use rune::{Env, Key, KeyEvent, Mods, Runtime};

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

    fn overlaps(a: [f32; 4], b: [f32; 4]) -> bool {
        a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
    }

    fn next_page(s: &mut AppState) {
        s.setup.step = (s.setup.step + 1).min(LAST_STEP);
    }

    fn previous_page(s: &mut AppState) {
        s.setup.step = s.setup.step.saturating_sub(1);
    }

    fn closed(s: &mut AppState) {
        s.status = "wizard closed".into();
    }

    fn copied(_s: &mut AppState, tx: &mut Tx) {
        tx.copy("crtalo setup instructions");
    }

    fn nothing(_s: &mut AppState) {}

    fn review_start(s: &mut AppState) {
        s.edit_id = Some("review-start".into());
    }

    fn cancel_start(s: &mut AppState) {
        s.edit_id = None;
    }

    fn confirm_start(s: &mut AppState) {
        s.edit_id = None;
        s.status = "start approved".into();
    }

    fn toggle_manual(s: &mut AppState) {
        s.edit_id = if s.edit_id.as_deref() == Some("manual") {
            None
        } else {
            Some("manual".into())
        };
    }

    fn review_verify(s: &mut AppState) {
        s.edit_id = Some("review-verify".into());
    }

    fn cancel_verify(s: &mut AppState) {
        s.edit_id = None;
    }

    fn confirm_verify(s: &mut AppState) {
        s.edit_id = None;
        s.status = "verify approved".into();
    }

    fn model_search_field(s: &mut AppState) -> &mut rune::TextEdit {
        &mut s.model_search
    }

    fn server_field(s: &mut AppState) -> &mut rune::TextEdit {
        &mut s.settings_server
    }

    fn nothing_id(_s: &mut AppState, _id: &str) {}
    fn nothing_variant(_s: &mut AppState, _variant: Option<&str>) {}

    fn actions() -> Actions {
        Actions {
            edit_model_search: model_search_field,
            edit_server: server_field,
            cycle_agent: nothing,
            toggle_model_picker: nothing,
            pick_model: nothing_id,
            pick_custom_model: nothing,
            pick_variant: nothing_variant,
            refresh_models: nothing,
            default_model: nothing,
            save_settings: nothing,
            check_mcp: nothing,
            review_start,
            cancel_start,
            confirm_start,
            review_verify,
            cancel_verify,
            confirm_verify,
            copy_instructions: copied,
            toggle_manual,
            previous_page,
            next_page,
            skip: closed,
            close: closed,
        }
    }

    fn wizard_for(s: &AppState) -> SetupWizard<'_> {
        SetupWizard {
            step: s.setup.step.min(LAST_STEP),
            model: &s.settings_model,
            server: &s.settings_server,
            agent: crate::agents::Agent::OpenCode,
            agents_found: &[],
            opencode_status: "OpenCode found on this computer",
            model_status: "Default: the server default",
            models: &s.models,
            default_model: s.default_model.as_ref(),
            model_picker_open: s.model_picker_open,
            model_search: &s.model_search,
            model_ready: Some(true),
            mcp_status: "Local service ready on 127.0.0.1:7332",
            mcp_preview: "{\"crtalo\":{\"url\":\"http://127.0.0.1:7332/mcp\"}}",
            mcp_start_info: "Create or reuse a private token, then start the service. No config is changed.",
            mcp_start_confirmation: s.edit_id.as_deref() == Some("review-start"),
            mcp_start_busy: false,
            mcp_verify_warning: "The token will be sent to the program on 127.0.0.1:7332.",
            mcp_verify_confirmation: s.edit_id.as_deref() == Some("review-verify"),
            mcp_verify_busy: false,
            notice: s.status.as_str(),
            show_manual: s.edit_id.as_deref() == Some("manual"),
            actions: actions(),
        }
    }

    /// The wizard alone, in a full-window root so the harness knows the window size.
    fn test_view(s: &AppState, cx: &mut rune::Cx<AppState>) -> El {
        let layout = cx.layout("root").unwrap_or([0.0, 0.0, 1200.0, 800.0]);
        let p = Palette::from_chrome(&Chrome::crtalo(false));
        el().key("root")
            .w_full()
            .h_full()
            // The app's root lands inserts and removals at once, so the test does too.
            .instant_changes()
            .child(view(layout[2], layout[3], &p, &wizard_for(s)))
    }

    /// The same page with every optional string absent.
    fn bare_view(s: &AppState, cx: &mut rune::Cx<AppState>) -> El {
        let layout = cx.layout("root").unwrap_or([0.0, 0.0, 1200.0, 800.0]);
        let p = Palette::from_chrome(&Chrome::crtalo(false));
        let wizard = SetupWizard {
            opencode_status: "",
            model_status: "",
            mcp_status: "",
            mcp_preview: "",
            ..wizard_for(s)
        };
        el().key("root")
            .w_full()
            .h_full()
            .instant_changes()
            .child(view(layout[2], layout[3], &p, &wizard))
    }

    fn rt_with(
        s: AppState,
        w: f32,
        h: f32,
        view: fn(&AppState, &mut rune::Cx<AppState>) -> El,
    ) -> Runtime<AppState> {
        let mut rt = Runtime::new(
            s,
            view,
            (w, h),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.on_key = Some(crate::app::on_key);
        rt.frame(0.0);
        rt.frame(0.0);
        rt
    }

    fn rt_sized(s: AppState, w: f32, h: f32) -> Runtime<AppState> {
        rt_with(s, w, h, test_view)
    }

    #[test]
    fn the_first_page_shows_the_model_fields_and_no_back_button() {
        let rt = rt_sized(state(), 1200.0, 800.0);
        for key in [
            "setup-wizard-card",
            "setup-step-ai",
            "setup-server",
            "setup-model-picker",
            "setup-refresh",
            "setup-default",
            "setup-save-model",
            "setup-next",
            "setup-skip",
            "setup-close",
        ] {
            assert!(has(&rt, key), "{key} is on the first page");
        }
        assert!(
            !has(&rt, "setup-model-dropdown"),
            "the dropdown starts closed"
        );
        assert!(!has(&rt, "setup-back"), "the first page has no Back");
        assert!(!has(&rt, "setup-done"), "the first page has no Done");
        assert!(!has(&rt, "setup-copy"), "MCP controls are on page two");
        let scroll = rect_of(&rt, "setup-scroll");
        let note = rect_of(&rt, "setup-ai-note");
        assert!(
            note[1] + note[3] <= scroll[1] + scroll[3] + 0.5,
            "the whole first page fits without scrolling: note {note:?} in {scroll:?}"
        );
        let card = rect_of(&rt, "setup-wizard-card");
        assert!(
            card[0] >= 0.0 && card[1] >= 0.0,
            "{card:?} is in the window"
        );
        assert!(
            card[0] + card[2] <= 1200.0 && card[1] + card[3] <= 800.0,
            "{card:?} is in the window"
        );
    }

    #[test]
    fn next_and_back_walk_the_two_pages() {
        let mut rt = rt_sized(state(), 1200.0, 800.0);
        click(&mut rt, "setup-next");
        assert_eq!(rt.state.setup.step, 1);
        for key in [
            "setup-back",
            "setup-mcp-status",
            "setup-check-mcp",
            "setup-copy",
            "setup-toggle-manual",
            "setup-done",
        ] {
            assert!(has(&rt, key), "{key} is on the connection page");
        }
        // The JSON config stays behind the toggle, so the page opens on the short copy.
        assert!(!has(&rt, "setup-preview"), "the JSON starts collapsed");
        assert!(
            rt.elements().iter().any(|e| e
                .text
                .as_deref()
                .is_some_and(|t| t.contains("Crtalo's local MCP service"))),
            "one short line introduces the page"
        );
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref().is_some_and(|t| t == "Done")),
            "the last page closes with Done"
        );
        assert!(!has(&rt, "setup-save-model"), "the model controls are gone");
        assert!(!has(&rt, "setup-next"), "the last page has no Next");
        assert!(!has(&rt, "setup-skip"), "the last page has no Skip");

        let scroll = rect_of(&rt, "setup-scroll");
        let note = rect_of(&rt, "setup-chat-note");
        assert!(
            note[1] + note[3] <= scroll[1] + scroll[3] + 0.5,
            "the collapsed page fits without scrolling: note {note:?} in {scroll:?}"
        );

        click(&mut rt, "setup-toggle-manual");
        assert!(has(&rt, "setup-preview"), "the toggle shows the JSON");

        click(&mut rt, "setup-toggle-manual");
        assert!(!has(&rt, "setup-preview"), "the toggle hides it again");

        click(&mut rt, "setup-back");
        assert_eq!(rt.state.setup.step, 0);
        assert!(has(&rt, "setup-save-model"));
        assert_eq!(LAST_STEP, 1, "the guide has two pages");
    }

    #[test]
    fn the_close_button_and_escape_ask_the_app_to_close() {
        let mut rt = rt_sized(state(), 1200.0, 800.0);
        click(&mut rt, "setup-close");
        assert_eq!(rt.state.status, "wizard closed");

        let mut rt = rt_sized(state(), 1200.0, 800.0);
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        rt.frame(0.05);
        assert_eq!(rt.state.status, "wizard closed");
    }

    #[test]
    fn starting_the_service_needs_a_separate_review_and_confirmation() {
        let mut s = state();
        s.setup.step = 1;
        let mut rt = rt_sized(s, 1200.0, 1100.0);

        click(&mut rt, "setup-start-review-button");
        assert!(has(&rt, "setup-start-review"));
        assert_ne!(rt.state.status, "start approved");
        click(&mut rt, "setup-start-cancel");
        assert!(!has(&rt, "setup-start-review"));
        assert_ne!(rt.state.status, "start approved");

        click(&mut rt, "setup-start-review-button");
        click(&mut rt, "setup-start-confirm");
        assert_eq!(rt.state.status, "start approved");
    }

    #[test]
    fn the_token_check_needs_its_own_review_and_confirmation() {
        let mut s = state();
        s.setup.step = 1;
        let mut rt = rt_sized(s, 1200.0, 1100.0);

        click(&mut rt, "setup-verify-review-button");
        assert!(has(&rt, "setup-verify-review"));
        assert_ne!(rt.state.status, "verify approved");
        click(&mut rt, "setup-verify-cancel");
        assert!(!has(&rt, "setup-verify-review"));
        assert_ne!(rt.state.status, "verify approved");

        click(&mut rt, "setup-verify-review-button");
        click(&mut rt, "setup-verify-confirm");
        assert_eq!(rt.state.status, "verify approved");
    }

    #[test]
    fn the_invitation_to_sign_in_appears_only_without_a_tool_model() {
        let rt = rt_sized(state(), 1200.0, 800.0);
        assert!(!has(&rt, "setup-model-guidance"));

        let mut rt = Runtime::new(
            state(),
            |s: &AppState, cx: &mut rune::Cx<AppState>| {
                let layout = cx.layout("root").unwrap_or([0.0, 0.0, 1200.0, 800.0]);
                let p = Palette::from_chrome(&Chrome::crtalo(false));
                let wizard = SetupWizard {
                    model_ready: Some(false),
                    ..wizard_for(s)
                };
                el().key("root")
                    .w_full()
                    .h_full()
                    .instant_changes()
                    .child(view(layout[2], layout[3], &p, &wizard))
            },
            (1200.0, 800.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.frame(0.0);
        rt.frame(0.0);
        assert!(has(&rt, "setup-model-guidance"));
    }

    #[test]
    fn optional_strings_are_left_out_when_they_are_empty() {
        let rt = rt_with(state(), 1200.0, 800.0, bare_view);
        for key in [
            "setup-opencode-status",
            "setup-model-status",
            "setup-model-dropdown",
            "setup-variant-picker",
        ] {
            assert!(!has(&rt, key), "{key} is hidden when empty");
        }
        assert!(has(&rt, "setup-model-picker"));
        assert!(has(&rt, "setup-refresh"), "the action bar stays");
        assert!(has(&rt, "setup-save-model"));
    }

    #[test]
    fn the_first_page_is_one_line_and_one_subtle_note() {
        let rt = rt_sized(state(), 1200.0, 800.0);
        let body: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
        assert!(
            body.iter()
                .any(|t| t == "Optional — choose a model for the AI panel."),
            "the page opens with one short line"
        );
        assert!(
            body.iter()
                .any(|t| t == "Prompts and drawing context are sent only when you run AI."),
            "one subtle note replaces the stacked disclaimers"
        );
        assert!(
            !body.iter().any(|t| t.contains("Refresh only asks")),
            "the long Refresh disclaimer is gone"
        );
        assert!(
            !body
                .iter()
                .any(|t| t.contains("never asks for or stores provider credentials")),
            "the duplicated credentials line is gone"
        );
    }

    #[test]
    fn a_missing_opencode_cli_is_explained_in_plain_words() {
        assert_eq!(
            model_status_text(
                "Models unavailable: Cannot run opencode: No such file or directory (os error 2)"
            ),
            "OpenCode CLI not found — install OpenCode or enter a Server URL."
        );
        assert_eq!(
            model_status_text("os error 2"),
            "OpenCode CLI not found — install OpenCode or enter a Server URL."
        );
        assert_eq!(model_status_text("3 models"), "3 models");

        let mut rt = Runtime::new(
            state(),
            |s: &AppState, cx: &mut rune::Cx<AppState>| {
                let layout = cx.layout("root").unwrap_or([0.0, 0.0, 1200.0, 800.0]);
                let p = Palette::from_chrome(&Chrome::crtalo(false));
                let wizard = SetupWizard {
                    model_status: "Models unavailable: Cannot run opencode: No such file or directory (os error 2)",
                    ..wizard_for(s)
                };
                el().key("root")
                    .w_full()
                    .h_full()
                    .instant_changes()
                    .child(view(layout[2], layout[3], &p, &wizard))
            },
            (1200.0, 800.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.frame(0.0);
        rt.frame(0.0);
        let status = rt
            .elements()
            .iter()
            .filter_map(|e| e.label.as_deref())
            .find(|label| label.starts_with("Models:"))
            .unwrap_or_else(|| panic!("the model status line is on screen"))
            .to_owned();
        assert!(
            status.contains("OpenCode CLI not found"),
            "the raw OS error is replaced: {status}"
        );
        assert!(!status.contains("os error 2"), "{status}");
    }

    #[test]
    fn the_wizard_fits_a_short_window_and_scrolls_its_page() {
        let mut rt = rt_sized(state(), 420.0, 350.0);
        let card = rect_of(&rt, "setup-wizard-card");
        assert!(
            card[0] >= -0.5 && card[1] >= -0.5,
            "{card:?} starts in the window"
        );
        assert!(
            card[0] + card[2] <= 420.5 && card[1] + card[3] <= 350.5,
            "{card:?} ends in the window"
        );
        let scroll = rect_of(&rt, "setup-scroll");
        assert!(scroll[3] > 0.0, "the page has room to scroll: {scroll:?}");
        assert!(
            !overlaps(scroll, rect_of(&rt, "setup-footer")),
            "the footer stays out of the scrolling page"
        );
        let next = rect_of(&rt, "setup-next");
        assert!(
            next[0] + next[2] <= card[0] + card[2] + 0.5,
            "Next is inside the card: {next:?} in {card:?}"
        );
        // A very short window drops the chips (the header still names the step) and the field
        // hints, so the model field itself stays in view.
        assert!(
            !has(&rt, "setup-step-ai"),
            "the header carries the step in a short window"
        );
        let model = rect_of(&rt, "setup-model-picker");
        assert!(
            model[1] + model[3] <= scroll[1] + scroll[3] + 0.5,
            "the model field is in the scrolling page: {model:?} in {scroll:?}"
        );

        // The connection page's longer copy fits the same window, scrolled.
        click(&mut rt, "setup-next");
        assert!(has(&rt, "setup-copy"));
        let card = rect_of(&rt, "setup-wizard-card");
        assert!(card[1] + card[3] <= 350.5, "{card:?} ends in the window");
    }

    #[test]
    fn the_card_height_is_stable_across_steps_and_the_model_picker_opening() {
        let closed = rt_sized(state(), 1200.0, 800.0);
        let closed_h = rect_of(&closed, "setup-wizard-card")[3];

        let mut s = state();
        s.model_picker_open = true;
        s.models = vec![crate::ai::Model {
            id: "provider/a-very-long-model-name-for-testing".into(),
            name: "A very long model name that must truncate inside the picker row".into(),
            tools: true,
            vision: true,
            variants: Vec::new(),
        }];
        let open = rt_sized(s, 1200.0, 800.0);
        assert!(has(&open, "setup-model-dropdown"), "the picker is expanded");
        let open_card = rect_of(&open, "setup-wizard-card");
        assert!(
            (open_card[3] - closed_h).abs() < 1.0,
            "opening the model picker grew the frame: {} -> {}",
            closed_h,
            open_card[3]
        );
        assert!(
            open_card[1] >= 24.0 && open_card[1] + open_card[3] <= 800.0 - 24.0,
            "the frame keeps a margin from the screen edges: {open_card:?}"
        );
        assert!(
            inside_window(&open, "setup-footer", 1200.0, 800.0),
            "the footer stays operable with the picker open"
        );
        let list = rect_of(&open, "setup-model-list");
        assert!(
            list[3] <= 205.0,
            "the model list viewport is bounded: {list:?}"
        );

        let mut s = state();
        s.setup.step = 1;
        let second = rt_sized(s, 1200.0, 800.0);
        let second_h = rect_of(&second, "setup-wizard-card")[3];
        assert!(
            (second_h - closed_h).abs() < 1.0,
            "the second page changed the frame height: {closed_h} -> {second_h}"
        );
    }

    fn inside_window(rt: &Runtime<AppState>, key: &str, w: f32, h: f32) -> bool {
        let r = rect_of(rt, key);
        r[0] >= 0.0 && r[1] >= 0.0 && r[0] + r[2] <= w && r[1] + r[3] <= h
    }

    #[test]
    fn escape_collapses_the_model_picker_before_closing_the_guide() {
        let mut s = state();
        s.model_picker_open = true;
        let mut rt = rt_sized(s, 1200.0, 800.0);
        assert!(has(&rt, "setup-model-dropdown"));
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        rt.frame(0.05);
        assert!(
            !rt.state.model_picker_open,
            "Escape collapsed the picker instead of closing the guide"
        );
        assert_ne!(
            rt.state.status, "wizard closed",
            "the guide is still open after the first Escape"
        );
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        rt.frame(0.05);
        assert_eq!(
            rt.state.status, "wizard closed",
            "a second Escape closes the guide"
        );
    }

    #[test]
    fn both_setup_steps_fit_920x640_and_a_very_small_window() {
        for (w, h) in [(920.0, 640.0), (420.0, 350.0)] {
            let mut s = state();
            s.model_picker_open = true;
            let rt = rt_sized(s, w, h);
            let card = rect_of(&rt, "setup-wizard-card");
            assert!(
                card[0] >= 0.0
                    && card[1] >= 0.0
                    && card[0] + card[2] <= w
                    && card[1] + card[3] <= h,
                "{w}x{h}: card {card:?} escapes the window with the picker open"
            );
            assert!(
                inside_window(&rt, "setup-next", w, h),
                "{w}x{h}: Next/footer operable with the picker open"
            );
            assert!(
                inside_window(&rt, "setup-close", w, h),
                "{w}x{h}: Close operable with the picker open"
            );

            let mut s = state();
            s.setup.step = 1;
            s.edit_id = Some("review-start".into());
            let mut rt = rt_sized(s, w, h);
            let card = rect_of(&rt, "setup-wizard-card");
            assert!(
                card[0] + card[2] <= w && card[1] + card[3] <= h,
                "{w}x{h}: second-page card {card:?} escapes the window"
            );
            // The service-start consent stays readable and reachable (scrolled to).
            assert!(has(&rt, "setup-start-review"), "the review is present");
            assert!(has(&rt, "setup-start-confirm"));
            click(&mut rt, "setup-start-cancel");
            assert!(!has(&rt, "setup-start-review"));
        }
    }
}
