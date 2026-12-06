//! The optional setup wizard: a model, a chat connection, and the way back to drawing.
//!
//! The view is a pure function of what the caller passes in: the current page, the two fields it
//! may edit, and the strings a preflight already collected. Rendering changes nothing and starts
//! no work; every control calls the app's own method through Actions.
use super::{Palette, button, panel, scroll_body, small, title};
use crate::app::AppState;
use rune::tok::{self, type_};
use rune::{Color, Current, El, Tx, col, el, row, text, text_input};

/// The pages of the guide, in order.
const STEPS: [Step; 3] = [
    Step {
        key: "ai",
        label: "AI model",
        title: "Choose a model",
    },
    Step {
        key: "chat",
        label: "Chat",
        title: "Connect a chat",
    },
    Step {
        key: "ready",
        label: "Ready",
        title: "You're ready",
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

/// Everything the wizard shows, and the app methods its controls call.
///
/// The caller owns the page number, the strings and all state: the fields live in AppState, and
/// every action is one of its methods (or a wrapper around one). Nothing here is saved or sent
/// from the view.
pub(super) struct SetupWizard<'a> {
    /// The page to show, counted from zero. Out-of-range values are clamped to the last page.
    pub(super) step: usize,
    /// The model field, usually AppState::settings_model.
    pub(super) model: &'a rune::TextEdit,
    /// The OpenCode server URL field, usually AppState::settings_server.
    pub(super) server: &'a rune::TextEdit,
    /// One line on the OpenCode installation or connection, from the preflight. Empty hides it.
    pub(super) opencode_status: &'a str,
    /// The model discovery message, such as "Loading models…" or "Models unavailable: …".
    /// Empty hides it.
    pub(super) model_status: &'a str,
    /// The chosen model, such as "3 of 12 · Model name · provider/model#variant". Empty means
    /// no model is chosen, and the ready page then leaves the model out of its summary. The
    /// view never picks a model: it shows the caption the caller's discovery produced.
    pub(super) model_caption: &'a str,
    /// Whether the server offers an enabled tool-capable model: Some(false) shows how to sign
    /// in and pick one, None shows nothing while discovery is still running.
    pub(super) model_ready: Option<bool>,
    /// One line on the local MCP service and the chat connection, from the preflight. Empty
    /// hides it.
    pub(super) mcp_status: &'a str,
    /// Safe, manual setup steps for the person's chat app. Empty hides the block.
    pub(super) mcp_instructions: &'a str,
    /// The entry the person can paste into their chat app, if the preflight prepared one. Empty
    /// hides the preview.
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
    /// The app methods the buttons call.
    pub(super) actions: Actions,
}

/// The app methods the wizard's controls call, all as plain function pointers.
pub(super) struct Actions {
    /// The model field to edit, as El::on_edit needs it.
    pub(super) edit_model: for<'a> fn(&'a mut AppState) -> &'a mut rune::TextEdit,
    /// The server URL field to edit.
    pub(super) edit_server: for<'a> fn(&'a mut AppState) -> &'a mut rune::TextEdit,
    /// Ask the server which models it offers.
    pub(super) refresh_models: fn(&mut AppState),
    /// Use the server's default model again.
    pub(super) default_model: fn(&mut AppState),
    /// Choose the model the picker currently shows.
    pub(super) select_model: fn(&mut AppState),
    /// Move the picker to the previous model.
    pub(super) previous_model: fn(&mut AppState),
    /// Move the picker to the next model.
    pub(super) next_model: fn(&mut AppState),
    /// Try the next variant of the chosen model.
    pub(super) next_variant: fn(&mut AppState),
    /// Save the model and server in OpenDraw's settings.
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
    let step = wizard.step.min(LAST_STEP);
    let page = STEPS[step];
    // A narrow window loses the margin first; the card's own padding keeps a readable column.
    let width = (w - 32.0).max(0.0).min(600.0);
    // A short window drops the hints and the progress chips first; the header still names the
    // step, and each field's placeholder keeps the short form of its hint.
    let compact = h < 560.0;
    let body = match step {
        0 => model_body(wizard, p, compact),
        1 => chat_body(wizard, p, compact),
        _ => ready_body(wizard, p),
    };
    let mut card = panel(p)
        .key("setup-wizard-card")
        .w(width)
        .max_h((h - 32.0).max(0.0))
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
        .child(scroll_body("setup-scroll", body).scroll_edge_fade(18.0))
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
        // Focus stays inside and the canvas is inert; Escape closes, a stray click does not.
        .modal(false, move |s: &mut AppState| close(s))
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

/// The three pages as a progress row: the current one carries aria-current="step".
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
                button(p, "Skip setup", false)
                    .key("setup-skip")
                    .help("Leave the guide; OpenDraw draws without AI")
                    .on_press(wizard.actions.skip),
            )
            .child(
                button(p, "Next", true)
                    .key("setup-next")
                    .on_press(wizard.actions.next_page),
            );
    } else {
        bar = bar.child(
            button(p, "Start drawing", true)
                .key("setup-done")
                .on_press(wizard.actions.close),
        );
    }
    bar
}

/// Page one: the optional model, its server, and the controls the Settings dialog already uses.
fn model_body(wizard: &SetupWizard<'_>, p: &Palette, compact: bool) -> El {
    let mut body = col()
        .key("setup-ai-body")
        .gap(9.0)
        .w_full()
        .child(note(
            p,
            "OpenDraw draws, saves and exports without a model. Add one when you want a chat to draw here.",
        ));
    if let Some(status) = status_line(
        p,
        "setup-opencode-status",
        "OpenCode",
        wizard.opencode_status,
    ) {
        body = body.child(status);
    }
    if wizard.model_ready == Some(false) {
        body = body.child(model_guidance(p));
    }
    // The model comes first, as it does in Settings: it is what this page is for.
    body = body
        .child(field(
            p,
            "model",
            "Model",
            "Blank uses the server's default. provider/model#variant pins one variant.",
            wizard.model,
            "Server default",
            compact,
            wizard.actions.edit_model,
        ))
        .child(field(
            p,
            "server",
            "Server URL",
            "Where OpenCode listens. Leave blank to use the default service.",
            wizard.server,
            "Leave blank for the default",
            compact,
            wizard.actions.edit_server,
        ))
        .child(
            row()
                .key("setup-model-controls")
                .gap(6.0)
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
                )
                .child(
                    button(p, "Variant", false)
                        .key("setup-variant")
                        .help("Try the chosen model's next variant")
                        .on_press(wizard.actions.next_variant),
                ),
        );
    if !wizard.model_caption.trim().is_empty() {
        body = body.child(
            small(p, wizard.model_caption)
                .key("setup-model-caption")
                .wrap()
                .w_full(),
        );
    }
    if let Some(status) = status_line(p, "setup-model-status", "Models", wizard.model_status) {
        body = body.child(status);
    }
    body = body
        .child(
            row()
                .key("setup-model-pick")
                .gap(6.0)
                .items_center()
                .w_full()
                .child(
                    button(p, "‹", false)
                        .key("setup-model-previous")
                        .label("Previous model")
                        .help("Previous model")
                        .on_press(wizard.actions.previous_model),
                )
                .child(
                    button(p, "›", false)
                        .key("setup-model-next")
                        .label("Next model")
                        .help("Next model")
                        .on_press(wizard.actions.next_model),
                )
                .child(
                    button(p, "Select", false)
                        .key("setup-model-select")
                        .help("Use the model shown above")
                        .on_press(wizard.actions.select_model),
                )
                .child(el().grow(1.0))
                .child(
                    button(p, "Save model", true)
                        .key("setup-save-model")
                        .help("Keep this model and server in OpenDraw's settings")
                        .on_press(wizard.actions.save_settings),
                ),
        )
        .child(
            small(
                p,
                "Save model keeps the server and model in OpenDraw's settings; continuing without saving leaves them as they are.",
            )
            .wrap()
            .w_full(),
        )
        .child(
            small(
                p,
                "Refresh only asks the server which models it offers: no model is called from this page, and OpenDraw never asks for provider credentials.",
            )
            .wrap()
            .w_full(),
        )
        .child(
            small(
                p,
                "When you use AI, your prompt and relevant drawing context are sent to the configured model provider.",
            )
            .wrap()
            .w_full(),
        );
    body
}

/// What to do when no enabled tool-capable model was found. The person signs in and picks a
/// model in OpenCode; OpenDraw itself never takes provider credentials.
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
            "No model can draw yet. In OpenCode, run /connect to sign in to a provider, then /models to choose one.",
        ))
        .child(
            small(
                p,
                "OpenDraw never asks for or stores provider credentials.",
            )
            .wrap()
            .w_full(),
        )
}

/// Page two: the local service and the separate, per-window permission to draw.
fn chat_body(wizard: &SetupWizard<'_>, p: &Palette, compact: bool) -> El {
    let (intro, service, window_note) = if compact {
        (
            "A chat can create separate drawings through the headless service, even with no editor window open.",
            "The MCP endpoint is local and token-authenticated; nothing is exposed to the network.",
            "Connecting is not permission to draw: chat drawing is a per-window switch, off by default and not remembered.",
        )
    } else {
        (
            "A chat can create separate drawings through the headless service, even when no editor window is open. Drawing in an open window requires that window's permission as well.",
            "OpenDraw keeps a small MCP endpoint on 127.0.0.1 for chat apps on this computer. Every request carries a private token, and nothing is exposed to the network.",
            "Connecting is not permission to draw. Chat drawing is a per-window switch, off by default and not remembered for the next window. While a chat draws, OpenDraw shows its progress and you can stop it.",
        )
    };
    let mut body = col()
        .key("setup-chat-body")
        .gap(9.0)
        .w_full()
        .child(note(p, intro))
        .child(section(p, "THE LOCAL SERVICE"))
        .child(note(p, service));
    if let Some(status) = status_line(p, "setup-mcp-status", "Connection", wizard.mcp_status) {
        body = body.child(status);
    }
    if !wizard.mcp_start_info.trim().is_empty() {
        body = if wizard.mcp_start_busy {
            body.child(note(p, "Starting the local service…"))
        } else if wizard.mcp_start_confirmation {
            body.child(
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
            )
        } else {
            body.child(
                row()
                    .w_full()
                    .child(
                        button(p, "Set up local service…", false)
                            .fill(p.wash)
                            .key("setup-start-review-button")
                            .help("Review the token and local service before starting anything")
                            .on_press(wizard.actions.review_start),
                    )
                    .child(el().grow(1.0)),
            )
        };
    }
    if !wizard.mcp_verify_warning.trim().is_empty() {
        body = if wizard.mcp_verify_busy {
            body.child(note(p, "Sending the token and checking the service…"))
        } else if wizard.mcp_verify_confirmation {
            body.child(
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
            )
        } else {
            body.child(
                row()
                    .w_full()
                    .child(
                        button(p, "Verify with token…", false)
                            .fill(p.wash)
                            .key("setup-verify-review-button")
                            .help(
                                "Check the service by sending the token; review the exposure first",
                            )
                            .on_press(wizard.actions.review_verify),
                    )
                    .child(el().grow(1.0)),
            )
        };
    }
    body = body
        .child(section(p, "THIS WINDOW IS SEPARATE"))
        .child(note(p, window_note));
    if !wizard.mcp_instructions.trim().is_empty() {
        body = body.child(section(p, "SET UP YOUR CHAT")).child(
            col()
                .key("setup-instructions")
                .w_full()
                .padding(10.0)
                .radius(8.0)
                .fill(p.wash)
                .border(1.0, p.border)
                .gap(2.0)
                .child(note(p, wizard.mcp_instructions.trim())),
        );
    }
    body = body.child(
        row()
            .key("setup-chat-controls")
            .gap(8.0)
            .w_full()
            .child(
                button(p, "Check connection", false)
                    .key("setup-check-mcp")
                    .help("Test whether the local service answers")
                    .on_press(wizard.actions.check_mcp),
            )
            .child(
                button(p, "Copy setup instructions", true)
                    .key("setup-copy")
                    .help("Copy the setup steps and the token-file reference")
                    .on_press_tx(wizard.actions.copy_instructions),
            ),
    );
    if !wizard.mcp_preview.trim().is_empty() {
        body = body
            .child(section(p, "WHAT YOU PASTE"))
            .child(
                col()
                    .key("setup-preview")
                    .w_full()
                    .padding(10.0)
                    .radius(8.0)
                    .fill(p.wash)
                    .border(1.0, p.border)
                    .child(
                        text(wizard.mcp_preview.trim())
                            .font(tok::TextStyle::new(12.0, 400.0).mono())
                            .color(p.ink)
                            .wrap_anywhere()
                            .w_full(),
                    ),
            )
            .child(
                small(
                    p,
                    "The token stays private in its file; this entry only refers to it.",
                )
                .wrap()
                .w_full(),
            );
    }
    body.child(
        small(
            p,
            "Copying only puts text on your clipboard. OpenDraw does not change your chat app's settings, and entries you already have stay as they are.",
        )
        .wrap()
        .w_full(),
    )
}

/// Page three: what works now, and what was chosen. It offers no new action.
fn ready_body(wizard: &SetupWizard<'_>, p: &Palette) -> El {
    let mut summary = col()
        .key("setup-summary")
        .gap(8.0)
        .w_full()
        .child(summary_row(
            p,
            "setup-summary-drawing",
            "DRAWING",
            "Local canvas, files and export on this computer.",
        ));
    if !wizard.model_caption.trim().is_empty() {
        summary = summary.child(summary_row(
            p,
            "setup-summary-model",
            "AI MODEL",
            wizard.model_caption,
        ));
    } else if wizard.model_ready == Some(false) {
        summary = summary.child(summary_row(
            p,
            "setup-summary-model",
            "AI MODEL",
            "Not set. Draw without one, or add one later in Settings.",
        ));
    }
    if !wizard.mcp_status.trim().is_empty() {
        summary = summary.child(summary_row(
            p,
            "setup-summary-chat",
            "CHAT CONNECTION",
            wizard.mcp_status,
        ));
    }
    col()
        .key("setup-ready-body")
        .gap(10.0)
        .w_full()
        .child(note(
            p,
            "Drawing already works. Nothing here is required to use the canvas.",
        ))
        .child(summary)
        .child(note(
            p,
            "Settings you saved are kept. Anything you skipped can be set up later in Settings.",
        ))
        .child(
            small(p, "Press R for a rectangle, or Ctrl+K to ask AI.")
                .wrap()
                .w_full(),
        )
}

fn summary_row(p: &Palette, key: &str, label: &str, value: &str) -> El {
    col()
        .key(key)
        .gap(1.0)
        .w_full()
        .child(text(label).font(type_::SECTION).color(p.muted))
        .child(note(p, value))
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
        .child(text(label).font(type_::SECTION).color(p.muted))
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
    if !compact {
        field = field.child(small(p, hint).wrap().w_full());
    }
    field
}

fn section(p: &Palette, label: &str) -> El {
    text(label).font(type_::SECTION).color(p.muted)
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

    // The test keeps the page in a field the wizard reads for nothing else, since the caller
    // owns the page in the app.
    fn next_page(s: &mut AppState) {
        s.model_index = (s.model_index + 1).min(LAST_STEP);
    }

    fn previous_page(s: &mut AppState) {
        s.model_index = s.model_index.saturating_sub(1);
    }

    fn closed(s: &mut AppState) {
        s.status = "wizard closed".into();
    }

    fn copied(_s: &mut AppState, tx: &mut Tx) {
        tx.copy("opendraw setup instructions");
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

    fn model_field(s: &mut AppState) -> &mut rune::TextEdit {
        &mut s.settings_model
    }

    fn server_field(s: &mut AppState) -> &mut rune::TextEdit {
        &mut s.settings_server
    }

    fn actions() -> Actions {
        Actions {
            edit_model: model_field,
            edit_server: server_field,
            refresh_models: nothing,
            default_model: nothing,
            select_model: nothing,
            previous_model: nothing,
            next_model: nothing,
            next_variant: nothing,
            save_settings: nothing,
            check_mcp: nothing,
            review_start,
            cancel_start,
            confirm_start,
            review_verify,
            cancel_verify,
            confirm_verify,
            copy_instructions: copied,
            previous_page,
            next_page,
            skip: closed,
            close: closed,
        }
    }

    fn wizard_for(s: &AppState) -> SetupWizard<'_> {
        SetupWizard {
            step: s.model_index.min(LAST_STEP),
            model: &s.settings_model,
            server: &s.settings_server,
            opencode_status: "OpenCode found on this computer",
            model_status: "Default: the server default",
            model_caption: "2 of 6 · Model name",
            model_ready: Some(true),
            mcp_status: "Local service ready on 127.0.0.1:7332",
            mcp_instructions: "In your chat app, add a remote MCP server named opendraw.",
            mcp_preview: "{\"opendraw\":{\"url\":\"http://127.0.0.1:7332/mcp\"}}",
            mcp_start_info: "Create or reuse a private token, then start the service. No config is changed.",
            mcp_start_confirmation: s.edit_id.as_deref() == Some("review-start"),
            mcp_start_busy: false,
            mcp_verify_warning: "The token will be sent to the program on 127.0.0.1:7332.",
            mcp_verify_confirmation: s.edit_id.as_deref() == Some("review-verify"),
            mcp_verify_busy: false,
            notice: s.status.as_str(),
            actions: actions(),
        }
    }

    /// The wizard alone, in a full-window root so the harness knows the window size.
    fn test_view(s: &AppState, cx: &mut rune::Cx<AppState>) -> El {
        let layout = cx.layout("root").unwrap_or([0.0, 0.0, 1200.0, 800.0]);
        let p = Palette::from_chrome(&Chrome::opendraw(false));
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
        let p = Palette::from_chrome(&Chrome::opendraw(false));
        let wizard = SetupWizard {
            opencode_status: "",
            model_status: "",
            model_caption: "",
            mcp_status: "",
            mcp_instructions: "",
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
            "setup-model",
            "setup-refresh",
            "setup-default",
            "setup-variant",
            "setup-model-previous",
            "setup-model-next",
            "setup-model-select",
            "setup-save-model",
            "setup-next",
            "setup-skip",
            "setup-close",
        ] {
            assert!(has(&rt, key), "{key} is on the first page");
        }
        assert!(!has(&rt, "setup-back"), "the first page has no Back");
        assert!(!has(&rt, "setup-done"), "the first page has no Done");
        assert!(!has(&rt, "setup-copy"), "MCP controls are on page two");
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
    fn next_and_back_walk_the_three_pages() {
        let mut rt = rt_sized(state(), 1200.0, 800.0);
        click(&mut rt, "setup-next");
        assert_eq!(rt.state.model_index, 1);
        for key in [
            "setup-back",
            "setup-mcp-status",
            "setup-instructions",
            "setup-preview",
            "setup-check-mcp",
            "setup-copy",
            "setup-next",
        ] {
            assert!(has(&rt, key), "{key} is on the connection page");
        }
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref().is_some_and(|t| {
                    t.contains("headless service") && t.contains("no editor window is open")
                }))
        );
        assert!(!has(&rt, "setup-save-model"), "the model controls are gone");

        click(&mut rt, "setup-next");
        assert_eq!(rt.state.model_index, 2);
        for key in [
            "setup-back",
            "setup-summary-drawing",
            "setup-summary-model",
            "setup-summary-chat",
            "setup-done",
        ] {
            assert!(has(&rt, key), "{key} is on the ready page");
        }
        assert!(!has(&rt, "setup-next"), "the last page has no Next");
        assert!(!has(&rt, "setup-skip"), "the last page has no Skip");

        click(&mut rt, "setup-back");
        assert_eq!(rt.state.model_index, 1);
        assert!(has(&rt, "setup-copy"));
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
        s.model_index = 1;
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
        s.model_index = 1;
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
                let p = Palette::from_chrome(&Chrome::opendraw(false));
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
            "setup-model-caption",
            "setup-model-status",
        ] {
            assert!(!has(&rt, key), "{key} is hidden when empty");
        }
        assert!(has(&rt, "setup-model"));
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
        let model = rect_of(&rt, "setup-model");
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
}
