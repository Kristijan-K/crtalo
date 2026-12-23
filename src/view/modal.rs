//! Dialogs.
use super::updates::last_checked_text;
use super::{Palette, button, centred, guide, panel, scroll_body, small, title};
use crate::agents::Agent;
use crate::ai::VoiceEngine;
use crate::app::{AppState, Modal};
use crate::shortcut_text::shortcut_label;
use crate::themes::Row as ThemeRow;
use rune::tok::type_;
use rune::{Color, Cursor, El, col, el, row, text};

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
    if matches!(
        s.modal,
        Modal::ShareChoice | Modal::PersistentLink | Modal::LiveConnections
    ) {
        return super::live_connections::dialog(s, w, h, p);
    }
    let mut shade = el()
        .key("modal-shade")
        .absolute(0.0, 0.0)
        .size(w, h)
        .fill(Color::BLACK.alpha(0.30))
        .on_press(|_: &mut AppState| {});
    // The shortcuts and settings cards size to their content, and never taller than the window.
    let help = s.modal == Modal::Help;
    let settings = s.modal == Modal::Settings;
    // Settings keeps desktop type sizes at any window size: the responsive chrome scale
    // that shrinks panel labels on a small window must not shrink this dialog's 13/12pt
    // body and label text. Reflow, wrapping and scrolling absorb small windows instead.
    // The person's interface size still applies, so the dialog itself previews the choice.
    let unscaled = p.with_scale(s.interface_scale());
    let p = if settings { &unscaled } else { p };
    // Settings keeps its familiar width (up to about 600pt when space permits);
    // Help uses 620pt so two columns of keycaps + labels sit cleanly without wrapping or clipping.
    let width = if settings {
        600.0_f32.min(w - 32.0)
    } else if help {
        620.0_f32.min(w - 32.0)
    } else {
        560.0_f32.min(w - 32.0)
    };
    let mut body = if help || settings {
        panel(p)
            .key(if help {
                "help-dialog"
            } else {
                "settings-dialog"
            })
            .w(width)
            // Settings is capped at about 90% of the window height, always leaving an
            // edge margin; Help may use nearly all of it.
            .max_h(if settings {
                (h * 0.9).min((h - 24.0).max(0.0)).max(0.0)
            } else {
                (h - 32.0).max(0.0)
            })
            // A short or merely non-tall window gets a tighter card, so more sections
            // show before scrolling (at 900px tall the Updates rows stay in view).
            .padding(if settings && h < 1000.0 { 14.0 } else { 22.0 })
            .gap(if settings && h < 1000.0 { 6.0 } else { 11.0 })
    } else {
        panel(p)
            .w(width)
            .max_h((h - 32.0).max(200.0))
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
        | Modal::DocImport
        | Modal::Timeline
        | Modal::Chart
        | Modal::Table
        | Modal::Tutorials
        | Modal::Setup
        | Modal::CommandPalette
        | Modal::Welcome => body,
        Modal::StampPalette => {
            let mut body = body
                .child(small(p, "STAMP COLOURS"))
                .child(title(p, "Edit stamp colours"))
                .child(super::muted_wrap(
                    p,
                    "New copies of this stamp take these names and colours. Placed copies keep theirs.",
                ));
            let mut rows_col = col().w_full().gap(8.0);
            if s.stamp_palette_edit.is_empty() {
                rows_col = rows_col.child(super::muted_wrap(p, "This stamp has no colours to edit."));
            }
            for (i, (name, colour)) in s.stamp_palette_edit.iter().enumerate() {
                rows_col = rows_col.child(
                    row()
                        .key(format!("stamp-palette-row-{i}"))
                        .w_full()
                        .gap(8.0)
                        .items_center()
                        .child(
                            super::single_line_input(
                                p,
                                name,
                                format!("stamp-palette-name-{i}"),
                                "Colour name",
                            )
                            .on_edit(move |s: &mut AppState| &mut s.stamp_palette_edit[i].0)
                            .grow(1.0)
                            .h(36.0)
                            .padding(8.0)
                            .radius(6.0)
                            .fill(p.wash),
                        )
                        .child(
                            super::single_line_input(
                                p,
                                colour,
                                format!("stamp-palette-hex-{i}"),
                                "Default colour",
                            )
                            .on_edit(move |s: &mut AppState| &mut s.stamp_palette_edit[i].1)
                            .w(120.0)
                            .h(36.0)
                            .padding(8.0)
                            .radius(6.0)
                            .fill(p.wash),
                        )
                        .child(hex_preview(
                            format!("stamp-palette-swatch-{i}"),
                            &colour.text,
                            p,
                        )),
                );
            }
            body = body.child(scroll_body("stamp-palette-scroll", rows_col));
            body.child(
                row()
                    .gap(8.0)
                    .child(
                        button(p, "Cancel", false)
                            .key("stamp-palette-cancel")
                            .on_press(|s: &mut AppState| s.close_stamp_palette()),
                    )
                    .child(
                        button(p, "Save colours", true)
                            .key("stamp-palette-save")
                            .on_press(|s: &mut AppState| s.confirm_stamp_palette()),
                    ),
            )
        }
        Modal::StampName => {
            let mut body = body
                .child(small(p, "STAMP"))
                .child(title(
                    p,
                    if s.stamp_target.is_some() {
                        "Rename stamp"
                    } else {
                        "Save as stamp"
                    },
                ))
                .child(super::muted_wrap(
                    p,
                    "Stamps are kept on this computer and listed under More → Stamps.",
                ));
            // Saving shows what the selection is and the colours it will keep; renaming does not.
            if s.stamp_target.is_none() {
                let preview = s.stamp_preview();
                body = body
                    .child(super::muted_wrap(p, preview.detail.clone()).key("stamp-name-detail"))
                    .child(super::stamps::palette_row(
                        p,
                        &preview.palette,
                        "stamp-name-swatch",
                    ));
            }
            body.child(
                super::single_line_input(p, &s.stamp_name, "stamp-name", "Name")
                    .on_edit(|s: &mut AppState| &mut s.stamp_name)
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
            )
        }
        // The Updates dialog is returned by its own view above.
        Modal::Picker | Modal::InsertOptions | Modal::Updates => body,
        Modal::Settings => {
            // Seven existing categories, one at a time. The title and a compact,
            // keyboard-accessible category selector stay fixed above the scrolling
            // fields, so any category is one press away at any window size; the fields
            // scroll inside the card and the footer buttons stay put below them,
            // reachable on a short window too. No setting is removed: each category
            // keeps its fields and its save-on-press behaviour.
            let content = settings_category(s, p, s.settings_section.min(SETTINGS_SECTIONS.len() - 1));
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
                .child(settings_category_nav(s, p))
                .child(scroll_body("settings-scroll", content))
                .child(buttons)
        }
        Modal::Help => {
            let content = match s.help.tab {
                crate::app::help::HelpTab::Shortcuts => shortcuts_content(p, width),
                crate::app::help::HelpTab::WhatsNew => super::help::whats_new_body(s, p),
            };
            let scroll_key = match s.help.tab {
                crate::app::help::HelpTab::Shortcuts => "help-scroll",
                crate::app::help::HelpTab::WhatsNew => "help-whats-new-scroll",
            };
            body.child(super::help::tabs(s, p))
                .child(scroll_body(scroll_key, content))
                .child(help_footer(s, p))
        }
        Modal::DropChoice => super::merge::drop_card(body, s, p),
        Modal::ShareChoice | Modal::PersistentLink | Modal::LiveConnections => body,
        Modal::DiscardEdits => {
            let unconfirmed = s.merge.as_ref().and_then(|r| r.reconnect).unwrap_or(0);
            body.child(small(p, "RECONNECTED"))
                .child(
                    title(
                        p,
                        format!(
                            "Discard {unconfirmed} unconfirmed change{}?",
                            if unconfirmed == 1 { "" } else { "s" }
                        ),
                    )
                    .w_full()
                    .min_w(0.0)
                    .wrap_anywhere(),
                )
                .child(super::muted_wrap(
                    p,
                    "These edits were made while the connection was down and are not in the shared drawing yet.",
                ))
                .child(
                    row()
                        .gap(8.0)
                        .child(
                            button(p, "Keep reviewing", false)
                                .key("merge-discard-keep")
                                .on_press(|s: &mut AppState| s.keep_reviewing()),
                        )
                        .child(
                            button(p, format!("Discard {unconfirmed}"), true)
                                .key("merge-discard-confirm")
                                .on_press(|s: &mut AppState| s.discard_reconnect_edits()),
                        ),
                )
        }
        Modal::CopyChoice => body
            .child(small(p, "LOCAL COPY SAVED"))
            .child(title(p, "Open the local copy?"))
            .child(super::muted_wrap(
                p,
                "Opening the copy leaves this live session. From then on the copy and the shared drawing are two different files.",
            ))
            .child(
                row()
                    .gap(8.0)
                    .child(
                        button(p, "Stay in the live session", false)
                            .key("copy-choice-stay")
                            .on_press(|s: &mut AppState| s.stay_in_live_session()),
                    )
                    .child(
                        button(p, "Open the local copy", true)
                            .key("copy-choice-open")
                            .on_press(|s: &mut AppState| s.open_copy_from_choice()),
                    ),
            ),
        Modal::ConfirmDiscard => {
            let mut body = body
                .child(small(p, "UNSAVED DRAWING"))
                .child(title(p, "Save before closing?"))
                .child(super::muted_wrap(
                    p,
                    format!("Discarding loses unsaved changes to {}.", s.image_title(s.active_image())),
                ));
            if let Some(error) = &s.error {
                body = body.child(
                    text(error.clone())
                        .w_full()
                        .min_w(0.0)
                        .wrap_anywhere()
                        .font(p.font_label())
                        .color(p.ink),
                );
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
                        button(p, "Save", true)
                            .key("discard-save")
                            .on_press(|s: &mut AppState| s.confirm_document_action(true)),
                    ),
            )
        }
        Modal::SceneFlows => {
            let scene_id = s.scene_flows_for.clone().unwrap_or_default();
            let scene_name = s
                .store
                .document
                .elements
                .iter()
                .find(|e| e.id == scene_id && e.kind == "scene")
                .map(|e| {
                    e.label
                        .as_deref()
                        .map(str::trim)
                        .filter(|label| !label.is_empty())
                        .map(str::to_owned)
                        .unwrap_or_else(|| match e.scene.as_ref().map(|sc| sc.order) {
                            Some(order) => format!("Scene {order}"),
                            None => "Scene".into(),
                        })
                })
                .unwrap_or_else(|| "this scene".into());
            let flows: Vec<(String, String, bool, String)> = s
                .store
                .document
                .elements
                .iter()
                .filter(|e| {
                    !e.hidden
                        && crate::geometry::is_connector(e)
                        && e.style.flow.is_some()
                })
                .filter_map(|e| {
                    let flow = e.style.flow.as_ref()?;
                    let name = e
                        .label
                        .as_deref()
                        .map(str::trim)
                        .filter(|label| !label.is_empty())
                        .map(str::to_owned)
                        .unwrap_or_else(|| e.id.clone());
                    let member = s.flow_runs_in_scene(&e.id, &scene_id);
                    let look = match flow.look {
                        crate::scene::FlowLook::Dots => "Dots",
                        crate::scene::FlowLook::Dashes => "Dashes",
                        crate::scene::FlowLook::Comet => "Comet",
                        crate::scene::FlowLook::Pulse => "Pulse",
                        crate::scene::FlowLook::Surge => "Surge",
                        crate::scene::FlowLook::Beam => "Beam",
                        crate::scene::FlowLook::Chevrons => "Chevrons",
                        crate::scene::FlowLook::Tracer => "Tracer",
                        crate::scene::FlowLook::Glow => "Glow",
                    };
                    let state = if flow.scenes.is_empty() {
                        "runs in every scene"
                    } else if member {
                        "runs in this scene"
                    } else {
                        "not in this scene"
                    };
                    let detail = if flow.delay > 0.0 {
                        format!("{look} · {state} · {:.1}s delay", flow.delay)
                    } else {
                        format!("{look} · {state}")
                    };
                    Some((e.id.clone(), name, member, detail))
                })
                .collect();
            let effects: Vec<(String, String, bool, String)> = s
                .store
                .document
                .elements
                .iter()
                .filter(|e| !e.hidden && e.kind != "scene" && e.style.effect.is_some())
                .filter_map(|e| {
                    let effect = e.style.effect.as_ref()?;
                    let name = e
                        .label
                        .as_deref()
                        .map(str::trim)
                        .filter(|label| !label.is_empty())
                        .map(str::to_owned)
                        .unwrap_or_else(|| e.id.clone());
                    let member = s.effect_runs_in_scene(&e.id, &scene_id);
                    let kind = effect.kind.name();
                    let state = if effect.scenes.is_empty() {
                        "runs in every scene"
                    } else if member {
                        "runs in this scene"
                    } else {
                        "not in this scene"
                    };
                    let detail = if effect.delay > 0.0 {
                        format!("Effect: {kind} · {state} · {:.1}s delay", effect.delay)
                    } else {
                        format!("Effect: {kind} · {state}")
                    };
                    Some((e.id.clone(), name, member, detail))
                })
                .collect();
            let mut list = col().gap(6.0).w_full();
            if flows.is_empty() && effects.is_empty() {
                list = list.child(super::muted_wrap(
                    p,
                    "No connectors have flow or elements have effects yet. Open More in the style panel and choose a look under FLOW or EFFECT.",
                ));
            }
            for (i, (id, name, member, detail)) in flows.into_iter().enumerate() {
                let toggle_id = id.clone();
                let scene_for_toggle = scene_id.clone();
                list = list.child(
                    row()
                        .key(format!("scene-flow-row-{i}"))
                        .w_full()
                        .gap(8.0)
                        .items_center()
                        .px(8.0)
                        .py(6.0)
                        .radius(6.0)
                        .fill(p.wash.alpha(0.6))
                        .child(
                            button(p, if member { "✓" } else { "—" }, member)
                                .key(format!("scene-flow-toggle-{id}"))
                                .label(format!("{name} in this scene"))
                                .help(if member {
                                    "Exclude this connector's flow from this scene"
                                } else {
                                    "Run this connector's flow in this scene"
                                })
                                .on_press(move |s: &mut AppState| {
                                    s.toggle_flow_in_scene(&toggle_id, &scene_for_toggle);
                                }),
                        )
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(0.0)
                                .gap(1.0)
                                .child(text(name).font(p.font_body()).color(p.ink).truncate())
                                .child(small(p, detail)),
                        ),
                );
            }
            for (i, (id, name, member, detail)) in effects.into_iter().enumerate() {
                let toggle_id = id.clone();
                let scene_for_toggle = scene_id.clone();
                list = list.child(
                    row()
                        .key(format!("scene-effect-row-{i}"))
                        .w_full()
                        .gap(8.0)
                        .items_center()
                        .px(8.0)
                        .py(6.0)
                        .radius(6.0)
                        .fill(p.wash.alpha(0.6))
                        .child(
                            button(p, if member { "✓" } else { "—" }, member)
                                .key(format!("scene-effect-toggle-{id}"))
                                .label(format!("{name} effect in this scene"))
                                .help(if member {
                                    "Exclude this element's effect from this scene"
                                } else {
                                    "Run this element's effect in this scene"
                                })
                                .on_press(move |s: &mut AppState| {
                                    s.toggle_effect_in_scene(&toggle_id, &scene_for_toggle);
                                }),
                        )
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(0.0)
                                .gap(1.0)
                                .child(text(name).font(p.font_body()).color(p.ink).truncate())
                                .child(small(p, detail)),
                        ),
                );
            }
            body.child(small(p, "FLOWS & EFFECTS"))
                .child(title(p, format!("Flows & effects in {scene_name}")))
                .child(super::muted_wrap(
                    p,
                    "Choose which flowing connectors and element effects run while this scene is on screen. An empty scene list runs in every scene; unticking one here makes its scene list explicit.",
                ))
                .child(scroll_body("scene-flows-scroll", list))
                .child(
                    row().w_full().gap(8.0).child(el().grow(1.0)).child(
                        button(p, "Done", true)
                            .key("scene-flows-close")
                            .on_press(|s: &mut AppState| s.close_scene_flows()),
                    ),
                )
        }
        Modal::None | Modal::LinkEditor | Modal::ConfirmOpenLink => body,
    };
    shade = shade.child(centred(w, h, body));
    shade
}

/// The colour a hex field's text names, as the swatch beside it shows it. `None` when the text is
/// not a colour (still being typed, or wrong), so its swatch stays empty.
fn typed_colour(text: &str) -> Option<rune::Color> {
    crate::app::style::hex_value(text).and_then(|value| rune::color::hex(&value))
}

/// A small swatch beside a stamp colour's hex field, in the same size and corner as the other
/// swatches: the colour as it is typed now, or an empty outlined square when it is not a colour.
fn hex_preview(key: String, text: &str, p: &Palette) -> El {
    let mut swatch = el()
        .key(key)
        .w(20.0)
        .h(20.0)
        .radius(6.0)
        .border(1.0, p.border)
        .label("Colour preview");
    if let Some(colour) = typed_colour(text) {
        swatch = swatch.fill(colour);
    }
    swatch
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
            super::single_line_input(p, edit, field, label)
                .on_edit(move |s: &mut AppState| {
                    let options = s.insert_options.as_mut().expect("insert dialog is open");
                    if secondary {
                        &mut options.secondary
                    } else {
                        &mut options.primary
                    }
                })
                .on_submit(|s: &mut AppState, _| s.confirm_insert_options())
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
    content = content.child(super::muted_wrap(p, hint));
    if let Some(error) = &options.error {
        content = content.child(
            text(error.clone())
                .font(p.font_label())
                .color(p.accent)
                .w_full()
                .min_w(0.0)
                .wrap_anywhere(),
        );
    } else {
        let limits = if let Some((label, _, low, high)) = second {
            format!("{first}: {min}–{max} · {label}: {low}–{high}")
        } else {
            format!("{first}: {min}–{max}")
        };
        content = content.child(super::muted_wrap(p, limits));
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

/// The keyboard reference body shown on Help's Shortcuts tab.
fn shortcuts_content(p: &Palette, width: f32) -> El {
    // Explicit two-column grid rows: keycap badges in a fixed-width column, truncating
    // labels in the remaining space, so no keycap ever overflows or overlaps another row.
    let inner = (width - 44.0).max(120.0);
    let columns: usize = if inner >= 490.0 { 2 } else { 1 };
    let key_w = 112.0_f32;
    let keycap = |keys: &str| -> El {
        row().w(key_w).shrink_by(0.0).child(
            row()
                .px(6.0)
                .py(2.0)
                .radius(5.0)
                .fill(p.wash)
                .border(1.0, p.border)
                .shrink_by(0.0)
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
            .grow(1.0)
            .min_w(0.0)
            .center_y()
            .gap(8.0)
            .child(keycap(&shortcut_label(keys)))
            .child(
                text(label)
                    .font(type_::BODY)
                    .color(p.ink)
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate(),
            )
    };
    let group = |heading: &str, rows: &[(&str, &str)]| -> El {
        let mut grid = col().w_full().gap(6.0);
        for chunk in rows.chunks(columns) {
            let mut line = row().w_full().gap(12.0).items_center();
            for (keys, label) in chunk {
                line = line.child(entry(keys, label));
            }
            if chunk.len() < columns {
                line = line.child(el().grow(1.0).min_w(0.0));
            }
            grid = grid.child(line);
        }
        col().w_full().gap(6.0).child(small(p, heading)).child(grid)
    };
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
                ("S", "Sticky note"),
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
                ("Shift+S", "Elements drawer"),
                ("Shift+G", "Diagram (Mermaid/D2)"),
                ("Shift+U", "UML"),
                ("Shift+M", "Markdown note"),
                ("Backtick", "Code card"),
                ("I", "Image"),
            ],
        ))
        .child({
            // Scripts row hidden while SHOW_AUTOMATION_UI is false (see automation.rs).
            let mut arrange: Vec<(&str, &str)> = vec![
                ("Ctrl+Shift+P", "Command palette"),
                ("Ctrl+F", "Find & replace"),
                ("Space+drag", "Pan"),
                ("Ctrl+Z", "Undo"),
                ("Ctrl+Shift+Z", "Redo (also Ctrl+Y)"),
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
                ("Alt+Shift+U / I", "Union / Intersect"),
                ("Alt+Shift+S / O", "Subtract / XOR"),
            ]);
            group("ACTIONS & ARRANGE", &arrange)
        })
        .child(group(
            "VIEW & FILES",
            &[
                ("= / -", "Zoom in / out (also Ctrl)"),
                ("Shift+0", "Zoom 100% (also Ctrl+0)"),
                ("Shift+1", "Fit drawing"),
                ("Shift+2", "Fit selection"),
                ("Shift+L", "Layers panel"),
                ("Alt+M", "Minimap"),
                ("Alt+I", "Quality inspector"),
                ("Alt+J / K", "Next / previous finding"),
                ("Shift+X", "Show scenes"),
                ("Ctrl+N / O", "New / Open"),
                ("Ctrl+Tab", "Next image"),
                ("Ctrl+Shift+Tab", "Previous image"),
                ("Ctrl+1–9", "Switch to image"),
                ("Ctrl+W", "Close image"),
                ("Ctrl+S", "Save"),
                ("Ctrl+Shift+E", "Export"),
                ("Ctrl+R", "Replay"),
                ("Ctrl+H", "History"),
                ("Ctrl+,", "Settings"),
            ],
        ))
}

/// Help's fixed footer, so tutorials, the tour, setup and Close stay reachable on both tabs.
fn help_footer(s: &AppState, p: &Palette) -> El {
    col()
        .w_full()
        .gap(8.0)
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

/// A Settings section heading: smaller than the dialog title, keyed as before.
fn section_heading(p: &Palette, label: &str, key: &'static str) -> El {
    text(label.to_owned())
        .key(key)
        .font(p.font_label())
        .color(p.ink)
}

/// The Settings categories in selector order: chip key, section-heading key, label.
/// The keys are the ones the old jump strip used, so the selector stays findable.
const SETTINGS_SECTIONS: [(&str, &str, &str); 7] = [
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
        "Advanced",
    ),
];

/// The one Settings category on show: its heading and its existing fields, nothing
/// else. Every category from the old long list is here, with the same controls,
/// keys and save-on-press semantics.
fn settings_category(s: &AppState, p: &Palette, section: usize) -> El {
    let (_, heading_key, label) = SETTINGS_SECTIONS[section];
    let mut content = col()
        .gap(9.0)
        .w_full()
        .child(section_heading(p, label, heading_key));
    content = match section {
        0 => content.child(theme_section(s, p)),
        1 => content.child(drawing_section(s, p)),
        2 => content
            .child(ai_summary(s, p))
            .child(el().h(1.0).w_full().fill(p.border))
            .child(section_heading(p, "Narration voice", "settings-section-voice"))
            .child(voice_section(s, p)),
        3 => content.child(live_row(s, p)).child(agent_connections(s, p)),
        4 => content.child(files_section(s, p)),
        5 => content.child(updates_section(s, p)),
        _ => content.child(advanced_section(s, p)),
    };
    content
}

/// The compact category selector above the scrolling Settings fields: one chip per
/// category, in section order, each showing that category alone. The chips are
/// keyboard-focusable buttons, wrap rather than shrink (so every name stays whole
/// at any card width), and the row itself never scrolls away.
fn settings_category_nav(s: &AppState, p: &Palette) -> El {
    let mut nav = row()
        .key("settings-jump-nav")
        .w_full()
        .gap(6.0)
        .flex_wrap()
        .items_center()
        .child(small(p, "Section:"));
    for (index, (key, _, label)) in SETTINGS_SECTIONS.iter().enumerate() {
        nav = nav.child(category_chip(
            p,
            key,
            label,
            index,
            s.settings_section.min(SETTINGS_SECTIONS.len() - 1) == index,
        ));
    }
    nav
}

/// One category chip: a small secondary button in label-sized type; the category on
/// show is tinted and checked, and pressing a chip shows that category.
fn category_chip(
    p: &Palette,
    key: &'static str,
    label: &'static str,
    index: usize,
    active: bool,
) -> El {
    col()
        .key(key)
        .center()
        .px(p.sp(7.0).max(5.0))
        .py(p.sp(3.0).max(2.0))
        .radius(p.sp(6.0).max(4.0))
        .fill(if active {
            p.accent.alpha(0.18)
        } else {
            p.wash.alpha(0.80)
        })
        .border(1.0, if active { p.accent } else { p.border })
        .hover_fill(p.wash)
        .hover_border(p.accent.alpha(0.55))
        .cursor(Cursor::Pointer)
        .role("button")
        .label(format!("Show {label} settings"))
        .checked(active)
        .help(format!("Show {label} settings"))
        .focusable(true)
        .child(
            text(label)
                .font(p.font_label())
                .color(if active { p.accent } else { p.ink }),
        )
        .on_press(move |s: &mut AppState| s.settings_section = index)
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
                .min_w(0.0)
                .child(super::body_wrap(p, "Let agent chats draw in this window"))
                .child(super::muted_wrap(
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
                .min_w(0.0)
                .child(text("Smart snap").font(p.font_body()).color(p.ink))
                .child(super::muted_wrap(
                    p,
                    "Alignment and equal spacing for moves, resizes and shape draws. Alt during a move: free move · Ctrl/Cmd during a move: grid snap · Shift/Alt/Ctrl/Cmd: off for a resize or shape draw. Alt+Shift+N toggles. Saves at once.",
                )),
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
/// line, rectangle, triangle, circle, oval or diamond into that shape on release (see `AppState::set_hold_to_shape`).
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
                .min_w(0.0)
                .child(text("Hold to shape").font(p.font_body()).color(p.ink))
                .child(super::muted_wrap(
                    p,
                    "Off by default. When on, pausing for 420 ms at the end of a pen stroke turns a recognised line, rectangle, triangle, circle, oval or diamond into that shape and gently tidies other freeform shapes on release (hold Alt to keep freehand). Shift at release snaps immediately even when off. Alt+Shift+G toggles. Saves at once.",
                )),
        )
        .child(
            button(p, if on { "On" } else { "Off" }, on)
                .key("settings-hold-to-shape")
                .label("Hold to shape for pen strokes")
                .help("Toggle hold to shape (Alt+Shift+G); saves immediately")
                .on_press(|s: &mut AppState| s.toggle_hold_to_shape()),
        )
}

fn pen_pressure_row(s: &AppState, p: &Palette) -> El {
    let on = s.settings.pen_pressure;
    row()
        .w_full()
        .gap(10.0)
        .items_center()
        .child(
            col()
                .gap(2.0)
                .grow(1.0)
                .min_w(0.0)
                .child(text("Pen pressure").font(p.font_body()).color(p.ink))
                .child(super::muted_wrap(
                    p,
                    "On by default. When on, stylus pressure varies stroke width (and Pencil darkness) and tilt widens Pencil strokes. When off, tablet strokes keep uniform tool width. Saves at once.",
                )),
        )
        .child(
            button(p, if on { "On" } else { "Off" }, on)
                .key("settings-pen-pressure")
                .label("Stylus pen pressure")
                .help("Toggle stylus pressure recording; saves immediately")
                .on_press(|s: &mut AppState| s.toggle_pen_pressure()),
        )
}

fn stroke_smoothing_row(s: &AppState, p: &Palette) -> El {
    let on = s.settings.stroke_smoothing;
    row()
        .w_full()
        .gap(10.0)
        .items_center()
        .child(
            col()
                .gap(2.0)
                .grow(1.0)
                .min_w(0.0)
                .child(text("Stroke smoothing").font(p.font_body()).color(p.ink))
                .child(super::muted_wrap(
                    p,
                    "On by default. Smooths recorded pen strokes with a Catmull-Rom fit. Turn off to keep raw recorded points and sharp turns. Also toggleable per stroke in the style panel. Saves at once.",
                )),
        )
        .child(
            button(p, if on { "On" } else { "Off" }, on)
                .key("settings-stroke-smoothing")
                .label("Stroke smoothing for pen strokes")
                .help("Toggle pen stroke smoothing; saves immediately")
                .on_press(|s: &mut AppState| s.toggle_stroke_smoothing()),
        )
}

/// The animate-connector-flow switch: particles stay drawn but frozen when off. On by default.
fn animate_flow_row(s: &AppState, p: &Palette) -> El {
    let on = s.settings.animate_flow;
    row()
        .w_full()
        .gap(10.0)
        .items_center()
        .child(
            col()
                .gap(2.0)
                .grow(1.0)
                .min_w(0.0)
                .child(text("Animate flows & effects").font(p.font_body()).color(p.ink))
                .child(super::muted_wrap(
                    p,
                    "On by default. Particles move along connectors in the editor and presentations. Turn off to keep them still. Saves at once.",
                )),
        )
        .child(
            button(p, if on { "On" } else { "Off" }, on)
                .key("settings-animate-flow")
                .label("Animate flows & effects")
                .help("Toggle connector flow animation; saves immediately")
                .on_press(|s: &mut AppState| s.toggle_animate_flow()),
        )
}

/// Which look newly inserted icon-pack shapes start in: faithful Picture or hand-drawn Ink.
fn icon_look_row(s: &AppState, p: &Palette) -> El {
    let look = s.settings.icon_look;
    row()
        .w_full()
        .gap(10.0)
        .items_center()
        .child(
            col()
                .gap(2.0)
                .grow(1.0)
                .min_w(0.0)
                .child(text("Icon look").font(p.font_body()).color(p.ink))
                .child(super::muted_wrap(
                    p,
                    "How icon-pack shapes are inserted from the Elements drawer: Picture keeps the SVG faithful; Ink converts it to a hand-drawn outline with a marker wash. Also switchable in the Elements drawer. Saves at once.",
                )),
        )
        .child(
            row()
                .gap(4.0)
                .child(
                    button(p, "Picture", look == crate::ai::IconLook::Picture)
                        .key("settings-icon-look-picture")
                        .on_press(|s: &mut AppState| {
                            s.set_icon_look(crate::ai::IconLook::Picture)
                        }),
                )
                .child(
                    button(p, "Ink", look == crate::ai::IconLook::Ink)
                        .key("settings-icon-look-ink")
                        .on_press(|s: &mut AppState| s.set_icon_look(crate::ai::IconLook::Ink)),
                ),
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
        .child(pen_pressure_row(s, p))
        .child(stroke_smoothing_row(s, p))
        .child(animate_flow_row(s, p))
        .child(icon_look_row(s, p))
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
                super::muted_wrap(p, format!("Drawing: {}", path.display()))
                    .key("settings-current-file"),
            );
        }
        None => {
            lines = lines.child(
                super::muted_wrap(p, "Drawing: Untitled — not saved to a file yet")
                    .key("settings-current-file"),
            );
        }
    }
    let recents = s.recents.files.len();
    lines = lines.child(super::muted_wrap(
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
    lines = lines.child(super::muted_wrap(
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
        section = section.child(super::muted_wrap(
            p,
            format!(
                "A recovery copy of an untitled drawing from {} is waiting.",
                offer.when
            ),
        ));
        if super::recovery::can_recover(s) {
            section = section.child(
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
        } else {
            // Recovery must not overwrite work in progress: explain that instead of
            // offering a Recover button that cannot run here.
            section = section.child(super::muted_wrap(p, super::recovery::MUST_RETURN_TO_BLANK));
        }
    } else if s.recovery.path.is_some() {
        section = section.child(super::muted_wrap(
            p,
            "A recovery copy of this untitled drawing is kept automatically while you edit.",
        ));
    }
    section = section.child(super::muted_wrap(
        p,
        format!(
            "{} project{} indexed. Folders holding .crtalo/drawings join the list when you open or save in them (in the editor or through an agent), and are found again by scanning the roots below.",
            s.projects.projects.len(),
            if s.projects.projects.len() == 1 { "" } else { "s" }
        ),
    ));
    let scan_on = s.settings.project_scan_enabled;
    section = section.child(
        row()
            .w_full()
            .gap(10.0)
            .items_center()
            .child(
                col()
                    .gap(2.0)
                    .grow(1.0)
                    .min_w(0.0)
                    .child(text("Scan for projects in the background").font(p.font_body()).color(p.ink))
                    .child(super::muted_wrap(
                        p,
                        "On launch, look under the folders below for .crtalo/drawings (hidden, dependency, build and linked folders are skipped). Saves at once.",
                    )),
            )
            .child(
                button(p, if scan_on { "On" } else { "Off" }, scan_on)
                    .key("settings-project-scan")
                    .label("Scan home folders for Crtalo projects in the background")
                    .help("Toggle the background project scan; saves immediately")
                    .on_press(|s: &mut AppState| s.toggle_project_scan()),
            ),
    );
    let effective = crate::app::projects::effective_scan_roots(&s.settings.project_scan_roots);
    let mut roots_row = row()
        .key("settings-project-roots")
        .w_full()
        .gap(6.0)
        .items_center()
        .flex_wrap()
        .child(small(p, "Scan roots"));
    for (root, label, key) in [
        ("~/dev", "~/dev", "settings-project-root-dev"),
        (
            "~/Documents",
            "~/Documents",
            "settings-project-root-documents",
        ),
        ("~/Desktop", "~/Desktop", "settings-project-root-desktop"),
    ] {
        let included = effective.iter().any(|r| r == root);
        roots_row = roots_row.child(
            button(p, label, included)
                .key(key)
                .label(format!("Scan {root} for projects"))
                .on_press(move |s: &mut AppState| s.toggle_project_scan_root(root)),
        );
    }
    section = section
        .child(roots_row)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(
                    button(p, "Scan now", false)
                        .key("settings-project-scan-now")
                        .help("Scan the folders above for projects now; Open (Ctrl+O) → Projects lists what is found")
                        .grow(1.0)
                        .h(34.0)
                        .on_press(|s: &mut AppState| {
                            s.scan_projects_now();
                            s.status = "Scanning home folders for projects…".into();
                        }),
                )
                .child(
                    button(p, "Open projects…", false)
                        .key("settings-open-projects")
                        .help("Close Settings and open the Projects view in the Open dialog")
                        .h(34.0)
                        .on_press(|s: &mut AppState, tx: &mut rune::Tx| {
                            s.modal = Modal::None;
                            s.open_projects_dialog(tx);
                        }),
                ),
        );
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
        section = section.child(super::muted_wrap(
            p,
            format!(
                "Version {} is skipped: the launch check stays quiet about it. Checking manually above still shows it.",
                s.settings.skipped_update
            ),
        ));
    }
    section
}

/// Voice: the narration engine used by narrated videos. Saved on this computer, never in
/// drawings. A non-loopback speech server needs explicit permission before Test or a voice-list
/// request may reach it.
fn voice_section(s: &AppState, p: &Palette) -> El {
    let danger = p.danger;
    let engine = s.voice_ui.draft.engine;
    let mut section = col().gap(8.0).w_full().child(
        super::muted_wrap(
            p,
            "Narration voice for narrated videos. Saved on this computer, never in drawings. Nothing leaves this machine unless you choose a local program or allow a speech server host.",
        )
        .key("settings-voice-intro"),
    );
    let mut engines = row()
        .key("settings-voice-engines")
        .gap(6.0)
        .items_center()
        .flex_wrap()
        .child(small(p, "Engine"));
    for (value, label, key) in [
        (VoiceEngine::None, "None", "settings-voice-engine-none"),
        (
            VoiceEngine::Command,
            "Local program",
            "settings-voice-engine-command",
        ),
        (
            VoiceEngine::Http,
            "Speech server",
            "settings-voice-engine-http",
        ),
    ] {
        engines = engines.child(
            button(p, label, engine == value)
                .key(key)
                .label(format!("Use {label} voice engine"))
                .on_press(move |s: &mut AppState| s.voice_ui_set_engine(value)),
        );
    }
    section = section.child(engines);

    // Cache PATH probing for installed voice presets so rendering Settings never scans $PATH per frame.
    static AVAILABLE_PRESETS: std::sync::OnceLock<Vec<&'static crate::voice::presets::VoicePreset>> =
        std::sync::OnceLock::new();
    let presets = AVAILABLE_PRESETS.get_or_init(|| {
        crate::voice::presets::presets()
            .iter()
            .filter(|preset| preset.available())
            .collect()
    });
    if !presets.is_empty() {
        let mut preset_row = row()
            .key("settings-voice-presets")
            .gap(6.0)
            .items_center()
            .flex_wrap()
            .child(small(p, "Presets"));
        for preset in presets.iter().copied() {
            let id = preset.id;
            preset_row = preset_row.child(
                button(p, preset.name, s.voice_ui.preset_active(preset))
                    .key(format!("settings-voice-preset-{id}"))
                    .label(format!("Use the {} preset", preset.name))
                    .help("Fill the fields below from this preset; they stay editable")
                    .on_press(move |s: &mut AppState| s.apply_voice_preset(id)),
            );
        }
        section = section.child(preset_row);
    }

    match engine {
        VoiceEngine::None => {
            section = section.child(
                super::muted_wrap(
                    p,
                    "Voice is off. Narrated videos will be silent and narration is never spoken until you choose an engine.",
                )
                .key("settings-voice-off-note"),
            );
        }
        VoiceEngine::Command => {
            section = section
                .child(
                    super::single_line_input(
                        p,
                        &s.voice_ui.program,
                        "settings-voice-program",
                        "Voice program",
                    )
                    .on_edit(|s: &mut AppState| &mut s.voice_ui.program)
                    .placeholder("Program on PATH, e.g. piper", p.muted)
                    .w_full()
                    .h(34.0)
                    .padding(7.0)
                    .radius(6.0)
                    .fill(p.wash),
                )
                .child(
                    col()
                        .key("settings-voice-args-scroll")
                        .w_full()
                        .min_h(56.0)
                        .max_h(110.0)
                        .radius(7.0)
                        .fill(p.wash)
                        .scroll(rune::ScrollSpec {
                            stick_bottom: false,
                        })
                        .child(
                            rune::text_input(&s.voice_ui.args, p.font_body())
                                .key("settings-voice-args")
                                .label("Voice program arguments")
                                .on_edit(|s: &mut AppState| &mut s.voice_ui.args)
                                .placeholder("One argument per line", p.muted)
                                .caret(p.accent, p.accent.alpha(0.3))
                                .color(p.ink)
                                .w_full()
                                .padding(8.0)
                                .reveal_caret_on_focus(true),
                        ),
                )
                .child(
                    super::muted_wrap(
                        p,
                        "One argument per line. Placeholders: {out} (WAV path to write), {voice}, {rate}, {inv_rate}, {wpm}, {text_file}, {out_aiff}. Text is also written to stdin. No shell is involved.",
                    )
                    .key("settings-voice-args-hint"),
                );
        }
        VoiceEngine::Http => {
            section = section
                .child(
                    super::single_line_input(
                        p,
                        &s.voice_ui.base_url,
                        "settings-voice-base-url",
                        "Speech server URL",
                    )
                    .on_edit(|s: &mut AppState| &mut s.voice_ui.base_url)
                    .placeholder("http://127.0.0.1:8880/v1", p.muted)
                    .w_full()
                    .h(34.0)
                    .padding(7.0)
                    .radius(6.0)
                    .fill(p.wash),
                )
                .child(
                    super::single_line_input(
                        p,
                        &s.voice_ui.model,
                        "settings-voice-model",
                        "Speech model",
                    )
                    .on_edit(|s: &mut AppState| &mut s.voice_ui.model)
                    .placeholder("gpt-4o-mini-tts or kokoro", p.muted)
                    .w_full()
                    .h(34.0)
                    .padding(7.0)
                    .radius(6.0)
                    .fill(p.wash),
                )
                .child(
                    super::single_line_input(
                        p,
                        &s.voice_ui.key_env,
                        "settings-voice-key-env",
                        "Key environment variable",
                    )
                    .on_edit(|s: &mut AppState| &mut s.voice_ui.key_env)
                    .placeholder("OPENAI_API_KEY (optional; the key is never saved)", p.muted)
                    .w_full()
                    .h(34.0)
                    .padding(7.0)
                    .radius(6.0)
                    .fill(p.wash),
                );
            if let Some(host) = s.voice_ui.consent_host() {
                let allowed = s.voice_ui.allowed_host_matches();
                section = section
                    .child(
                        text(format!("Narration text is sent to {host}."))
                            .key("settings-voice-host-warning")
                            .font(p.font_label())
                            .color(danger)
                            .w_full()
                            .wrap(),
                    )
                    .child(settings_checkbox(
                        p,
                        "settings-voice-allow-host",
                        format!("Allow sending narration text to {host}"),
                        allowed,
                        |s| s.toggle_voice_allow_host(),
                    ));
                if !allowed {
                    section = section.child(super::muted_wrap(
                        p,
                        format!(
                            "Refused until this host is allowed: narration text and voice-list requests are not sent to {host}."
                        ),
                    ).key("settings-voice-host-refused"));
                }
            } else if let Some((_host, true)) =
                crate::app::voice_ui::base_url_host(&s.voice_ui.base_url.text)
            {
                section = section.child(
                    super::muted_wrap(
                        p,
                        "Local server on this computer; no narration text leaves this machine.",
                    )
                    .key("settings-voice-host-local"),
                );
            } else {
                section = section.child(
                    super::muted_wrap(
                        p,
                        "Enter an http:// or https:// URL. A server on another host needs your permission below once a valid URL is entered.",
                    )
                    .key("settings-voice-host-hint"),
                );
            }
        }
    }

    if engine != VoiceEngine::None {
        let mut default_row = row()
            .key("settings-voice-default-row")
            .gap(6.0)
            .items_center()
            .w_full()
            .child(small(p, "Default voice"))
            .child(
                super::single_line_input(
                    p,
                    &s.voice_ui.default_voice,
                    "settings-voice-default",
                    "Default voice",
                )
                .on_edit(|s: &mut AppState| &mut s.voice_ui.default_voice)
                .placeholder("Engine default (optional)", p.muted)
                .grow(1.0)
                .min_w(0.0)
                .h(34.0)
                .padding(7.0)
                .radius(6.0)
                .fill(p.wash),
            )
            .child(
                button(
                    p,
                    if s.voice_ui.settings_voices_loading {
                        "Loading\u{2026}"
                    } else {
                        "List voices"
                    },
                    false,
                )
                .key("settings-voice-list")
                .label("List available voices")
                .help("Ask the selected voice engine for its voices")
                .on_press(|s: &mut AppState| s.refresh_settings_voices()),
            );
        if !s.voice_ui.default_voice.text.trim().is_empty() {
            default_row = default_row.child(
                button(p, "Clear", false)
                    .key("settings-voice-default-clear")
                    .label("Clear default voice")
                    .on_press(|s: &mut AppState| s.set_settings_default_voice(None)),
            );
        }
        section = section.child(default_row);
        if let Some(message) = &s.voice_ui.settings_voices_message {
            section = section.child(
                small(p, message.clone())
                    .key("settings-voice-list-status")
                    .w_full()
                    .wrap(),
            );
        } else if s.voice_ui.settings_voices_loading {
            section = section.child(
                small(p, "Loading voices\u{2026}")
                    .key("settings-voice-list-status")
                    .w_full()
                    .wrap(),
            );
        }
        if !s.voice_ui.settings_voices.is_empty() {
            let current_voice = s.voice_ui.default_voice.text.trim().to_owned();
            let mut chips = row().w_full().gap(4.0).flex_wrap().items_center();
            for (index, voice) in s.voice_ui.settings_voices.iter().enumerate() {
                let active = current_voice.eq_ignore_ascii_case(voice.trim());
                let chosen = voice.clone();
                chips = chips.child(
                    button(p, voice.clone(), active)
                        .key(format!("settings-voice-option-{index}"))
                        .label(format!("Use default voice {voice}"))
                        .px(7.0)
                        .py(3.0)
                        .on_press(move |s: &mut AppState| {
                            s.set_settings_default_voice(Some(&chosen))
                        }),
                );
            }
            section = section.child(
                col()
                    .key("settings-voice-options")
                    .role("listbox")
                    .label("Available voices")
                    .w_full()
                    .max_h(92.0)
                    .radius(7.0)
                    .scroll(rune::ScrollSpec {
                        stick_bottom: false,
                    })
                    .child(chips),
            );
        }
    }

    let status = match &s.voice_ui.test_status {
        Some(status) => text(status.clone())
            .key("settings-voice-test-status")
            .font(p.font_label())
            .color(if s.voice_ui.test_ok { p.ink } else { danger })
            .w_full()
            .min_w(0.0)
            .wrap_anywhere(),
        None => small(
            p,
            "Test speaks \u{201c}Crtalo voice test\u{201d} and reports its length or the error.",
        )
        .key("settings-voice-test-status")
        .w_full()
        .wrap(),
    };
    section
        .child(
            row()
                .key("settings-voice-test-row")
                .gap(8.0)
                .items_center()
                .w_full()
                .child(
                    button(
                        p,
                        if s.voice_ui.testing {
                            "Testing\u{2026}"
                        } else {
                            "Test"
                        },
                        false,
                    )
                    .key("settings-voice-test")
                    .label("Test the voice")
                    .help("Speak a short test line and report seconds or the error")
                    .on_press(|s: &mut AppState| s.test_voice_settings()),
                ),
        )
        .child(status)
}

fn settings_checkbox(
    p: &Palette,
    key: &'static str,
    label: impl Into<String>,
    on: bool,
    press: impl Fn(&mut AppState) + 'static,
) -> El {
    let label = label.into();
    row()
        .key(key)
        .w_full()
        .center_y()
        .gap(8.0)
        .px(4.0)
        .py(3.0)
        .cursor(Cursor::Pointer)
        .role("checkbox")
        .checked(on)
        .label(label.clone())
        .focusable(true)
        .child(
            col()
                .w(16.0)
                .h(16.0)
                .radius(4.0)
                .border(1.0, if on { p.accent } else { p.border })
                .fill(if on { p.accent } else { p.panel })
                .center()
                .child(
                    text(if on { "\u{2713}" } else { " " })
                        .font(p.font_label())
                        .color(p.on(p.accent)),
                ),
        )
        .child(
            text(label)
                .font(p.font_body())
                .color(p.ink)
                .min_w(0.0)
                .wrap_anywhere(),
        )
        .on_press(press)
}

/// Advanced: the local agent port and build, the keyboard-shortcut reference (which
/// also links the tutorial library and the guided tour), and a refit of the drawing
/// into the part of the canvas no panel covers. Theme choices and the switches above
/// save at once, so leaving Settings here loses nothing unsaved.
///
/// While `SHOW_AUTOMATION_UI` is false the scripting status, guidance and copyable
/// opt-in instructions are not shown here at all (see automation.rs); the block's
/// code stays for when the flag is set true again.
fn advanced_section(s: &AppState, p: &Palette) -> El {
    let mut section = col().gap(8.0).w_full().child(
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
    );
    if crate::app::automation::SHOW_AUTOMATION_UI {
        section = section.child(scripting_block(p));
    }
    section.child(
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
/// editor process and its engine setting. Free scripts in the Automation panel run
/// in this window only when this process opted in with CRTALO_SCRIPT=1; Ask AI's
/// script tool is on by default for agent runs (explicit off values turn it off).
/// Recipes run by their Preview button here without any service.
/// The copyable instructions cover both processes and enable nothing by themselves.
fn scripting_block(p: &Palette) -> El {
    let on = crate::canvas_api::script::enabled();
    let agent_on = crate::canvas_api::scoped_script::agent_enabled();
    let engine = crate::canvas_api::script::engine_setting();
    let engine_line = if engine.is_empty() {
        "engine: unset (TypeScript when a runtime is found, else the Rust fallback)".to_owned()
    } else {
        format!("engine: CRTALO_SCRIPT_ENGINE={engine}")
    };
    let status = format!(
        "This editor window: free scripts {} (CRTALO_SCRIPT {engine_line}); Ask AI's script tool {}.",
        if on { "on" } else { "off" },
        if agent_on { "on" } else { "off" }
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
                "The Automation panel (Ctrl+Alt+A, or Scripts at top right) runs PsychoScript in this window against a scoped preview: Run draws the proposal on the canvas, Apply lands it as one undo step, Discard throws it away. Free scripts need CRTALO_SCRIPT=1 for this editor process (relaunch Crtalo with it); Ask AI's script tool is already on unless CRTALO_SCRIPT is an explicit off value (0/false/off/no). Built-in and saved recipes run by Preview here with no headless service. Engine: TypeScript by default (Bun 1.4+, Node 24+, or CRTALO_SCRIPT_RUNTIME) with a Rust fallback; CRTALO_SCRIPT_ENGINE=rust forces the fallback. It is not a sandbox: only run scripts you trust.",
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
            // Shown only while SHOW_AUTOMATION_UI is true (the caller gates the
            // whole block); while false, none of this reaches Settings.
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
                    .on_press(|s: &mut AppState, tx: &mut rune::Tx| {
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
    let head = "Crtalo scripting (free scripts off by default; Ask AI's script tool on by default — opt in or out per process, nothing runs by copying this):";
    let editor = "Editor window (free scripts in the Automation panel need CRTALO_SCRIPT=1; Ask AI's script tool is already on unless CRTALO_SCRIPT is an explicit off value): quit Crtalo, then relaunch it with: CRTALO_SCRIPT=1 crtalo (free scripts) — or with CRTALO_SCRIPT=0 to turn Ask AI's script tool off and use the direct editing tools";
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
        list = list.child(super::muted_wrap(
            p,
            "No other agent was found on PATH. Install Claude Code, Codex, Antigravity or Gemini CLI, then reopen Settings.",
        ));
    }
    for agent in s.setup.agents.iter().copied() {
        list = list.child(agent_row(s, p, agent));
    }
    if let Some(message) = &s.setup.agent_message {
        list = list.child(super::muted_wrap(p, message.clone()));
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
        .min_w(0.0)
        .child(super::body_wrap(p, "Check for updates when Crtalo opens"))
        .child(super::muted_wrap(
            p,
            "At most once a day. Nothing installs without you.",
        ));
    if let Some(last) = last_checked_text(s.settings.last_update_check, now) {
        lines = lines.child(super::muted_wrap(p, last));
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

/// The colour theme choice: the selected theme on one row, opening a bounded,
/// searchable, scrollable chooser. Each row shows the theme's name and a few of its
/// colours; the chosen one carries a visible "Current" marker as well as its tint.
/// Choosing a theme saves at once, as before, and closes the chooser.
fn theme_section(s: &AppState, p: &Palette) -> El {
    let resolved = s.resolved_theme(s.system_dark.get());
    let choice = s.themes.choice().clone();
    let choice_label = s
        .themes
        .rows(s.system_dark.get())
        .into_iter()
        .find(|row| row.choice == choice)
        .map_or_else(|| resolved.name.clone(), |row| row.label);
    let mut section = col().gap(6.0).w_full().child(
        row()
            .w_full()
            .gap(10.0)
            .items_center()
            .child(
                col()
                    .gap(2.0)
                    .grow(1.0)
                    .min_w(0.0)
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
                        .key("settings-theme-current")
                        .truncate(),
                    )
                    .child(super::muted_wrap(
                        p,
                        "Auto follows Omarchy, else system light or dark",
                    )),
            )
            .child(
                button(
                    p,
                    format!(
                        "Theme: {choice_label} {}",
                        if s.settings_theme_open { "▴" } else { "▾" }
                    ),
                    s.settings_theme_open,
                )
                .key("settings-theme-picker")
                .label(format!("Theme: {choice_label}"))
                .help("Choose the colour theme")
                .h(34.0)
                .on_press(|s: &mut AppState| {
                    s.settings_theme_open = !s.settings_theme_open;
                    if s.settings_theme_open {
                        s.settings_theme_search = rune::TextEdit::new("");
                    }
                }),
            ),
    );
    if s.settings_theme_open {
        section = section.child(theme_chooser(s, p));
    }
    section = section.child(interface_size_row(s, p));
    section
}

/// The interface size row: the chrome (panels, toolbar, dialogs, labels) renders at
/// the chosen percentage of its standard size, for dense displays at 100% OS scaling.
/// Canvas content keeps world units. Saves at once, like the other settings here.
fn interface_size_row(s: &AppState, p: &Palette) -> El {
    let current = s.interface_scale();
    let mut options = row().gap(6.0).items_center();
    for scale in AppState::INTERFACE_SCALES {
        let percent = (scale * 100.0).round() as u32;
        let active = (current - scale).abs() < f32::EPSILON;
        options = options.child(
            button(p, format!("{percent}%"), active)
                .key(format!("settings-interface-{percent}"))
                .label(format!("Interface size {percent}%"))
                .help(
                    "Magnify the panels, toolbar, dialogs and labels; canvas content is unaffected",
                )
                .on_press(move |s: &mut AppState| s.choose_interface_scale(scale)),
        );
    }
    row()
        .w_full()
        .gap(10.0)
        .items_center()
        .child(
            col()
                .gap(2.0)
                .grow(1.0)
                .min_w(0.0)
                .child(text("Interface size").font(type_::BODY).color(p.ink))
                .child(
                    small(
                        p,
                        "Panels, toolbar, dialogs and labels, as a percentage of standard size. Canvas content keeps world units. Saves at once.",
                    )
                    .w_full()
                    .wrap(),
                ),
        )
        .child(options)
}

/// The expanded theme chooser: a search field over a bounded scrollable list of
/// every catalogued theme (Auto, System, then the named themes), filtered by name.
fn theme_chooser(s: &AppState, p: &Palette) -> El {
    let query = s.settings_theme_search.text.trim().to_lowercase();
    let mut list = col()
        .key("theme-list")
        .role("list")
        .label("Colour themes")
        .w_full()
        .max_h(220.0)
        .gap(3.0)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        });
    for theme in s.themes.rows(s.system_dark.get()) {
        if !query.is_empty() && !theme.label.to_lowercase().contains(&query) {
            continue;
        }
        let active = *s.themes.choice() == theme.choice;
        list = list.child(theme_row(p, &theme, active));
    }
    col()
        .key("settings-theme-chooser")
        .gap(6.0)
        .w_full()
        .child(
            super::single_line_input(
                p,
                &s.settings_theme_search,
                "settings-theme-search",
                "Search themes",
            )
            .placeholder("Search themes…", p.muted)
            .on_edit(settings_theme_search_edit)
            .on_input_key(close_theme_chooser_on_escape)
            .w_full()
            .h(34.0)
            .padding(7.0)
            .radius(6.0)
            .fill(p.wash),
        )
        .child(list)
}

fn settings_theme_search_edit(s: &mut AppState) -> &mut rune::TextEdit {
    &mut s.settings_theme_search
}

fn close_theme_chooser_on_escape(
    s: &mut AppState,
    ev: &rune::KeyEvent,
    _tx: &mut rune::Tx,
) -> bool {
    if !matches!(ev.key, rune::Key::Escape) {
        return false;
    }
    if s.settings_theme_open {
        s.settings_theme_open = false;
        s.settings_theme_search = rune::TextEdit::new("");
        return true;
    }
    false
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
        .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
            s.choose_theme(choice.clone(), tx);
            s.settings_theme_open = false;
            s.settings_theme_search = rune::TextEdit::new("");
        })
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
    fn every_settings_category_and_existing_flow_is_present_at_a_small_size() {
        let mut s = state();
        s.modal = Modal::Settings;
        s.setup.agents = vec![crate::agents::Agent::Claude, crate::agents::Agent::Codex];
        let mut rt = rt_sized(s, 920.0, 640.0);
        let dialog = rect_of(&rt, "settings-dialog");
        assert!(
            dialog[0] >= 0.0
                && dialog[1] >= 0.0
                && dialog[0] + dialog[2] <= 920.0
                && dialog[1] + dialog[3] <= 640.0,
            "dialog {dialog:?} escapes the 920x640 window"
        );
        assert!(
            dialog[2] >= 580.0 && dialog[2] <= 600.0,
            "Settings keeps a 560-600pt width when space permits: {dialog:?}"
        );
        assert!(
            dialog[3] <= 640.0 * 0.9 + 1.0,
            "Settings is capped at about 90% of the window height: {dialog:?}"
        );
        // Appearance is the category on show: the selected theme on one row, its
        // chooser closed until asked for, and no other category's fields.
        for key in [
            "settings-scroll",
            "settings-theme-picker",
            "settings-theme-current",
            "settings-section-appearance",
        ] {
            assert!(has(&rt, key), "{key} is missing from Settings");
        }
        assert!(
            !has(&rt, "theme-list") && !has(&rt, "settings-smart-snap"),
            "only the Appearance category is shown, with its chooser closed"
        );
        for key in [
            "settings-interface-100",
            "settings-interface-125",
            "settings-interface-150",
            "settings-interface-200",
        ] {
            assert!(has(&rt, key), "{key} is missing from Appearance");
        }
        for key in ["settings-tour", "settings-cancel", "settings-save"] {
            assert!(
                inside(dialog, rect_of(&rt, key)),
                "{key} escapes the dialog at 920x640"
            );
        }
        // Open the bounded, searchable theme chooser (theme choice is System here).
        click(&mut rt, "settings-theme-picker");
        for key in [
            "settings-theme-search",
            "theme-list",
            "theme-auto",
            "theme-system",
            "theme-current",
        ] {
            assert!(has(&rt, key), "{key} is missing from the theme chooser");
        }
        assert!(
            inside(rect_of(&rt, "theme-system"), rect_of(&rt, "theme-current")),
            "the Current marker is not on the active (System) theme row"
        );
        let list = rect_of(&rt, "theme-list");
        assert!(
            list[3] <= 230.0,
            "the theme chooser is bounded, not a full-height nested scroll: {list:?}"
        );
        // A search that matches nothing empties the list; clearing it brings themes back.
        rt.update(|s, _| {
            s.settings_theme_search = rune::TextEdit::new("zzzz-no-such-theme");
        });
        rt.frame(0.02);
        assert!(
            !has(&rt, "theme-auto"),
            "searching filters the theme chooser"
        );
        rt.update(|s, _| s.settings_theme_search = rune::TextEdit::new(""));
        rt.frame(0.02);
        assert!(
            has(&rt, "theme-auto"),
            "clearing the search restores the themes"
        );

        // Each remaining category shows its existing fields — and only its own.
        let categories: [(&str, &str, &[&str], &str); 6] = [
            (
                "settings-jump-drawing",
                "settings-section-drawing",
                &[
                    "settings-smart-snap",
                    "settings-hold-to-shape",
                    "settings-calibrate",
                ],
                "settings-theme-picker",
            ),
            (
                "settings-jump-ai",
                "settings-section-ai",
                &[
                    "settings-setup",
                    "settings-section-voice",
                    "settings-voice-engine-none",
                    "settings-voice-engine-command",
                    "settings-voice-engine-http",
                    "settings-voice-test",
                ],
                "settings-smart-snap",
            ),
            (
                "settings-jump-agents",
                "settings-section-agents",
                &["live-switch", "connect-claude", "connect-codex"],
                "settings-setup",
            ),
            (
                "settings-jump-files",
                "settings-section-files",
                &["settings-current-file", "settings-history"],
                "live-switch",
            ),
            (
                "settings-jump-updates",
                "settings-section-updates",
                &["settings-check-updates", "settings-auto-update"],
                "settings-history",
            ),
            (
                "settings-jump-advanced",
                "settings-section-advanced",
                &["settings-shortcuts", "settings-fit-view"],
                "settings-check-updates",
            ),
        ];
        assert!(
            !has(&rt, "settings-jump-voice"),
            "Voice is now inside AI & models rather than a standalone tab"
        );
        for (jump, heading, keys, absent) in categories {
            click(&mut rt, jump);
            assert!(has(&rt, heading), "{heading} is shown after {jump}");
            assert!(
                !has(&rt, "settings-section-appearance"),
                "only one category shows at a time ({jump})"
            );
            for key in keys {
                assert!(has(&rt, key), "{key} is missing after {jump}");
            }
            assert!(!has(&rt, absent), "{absent} is not shown in this category");
        }
    }

    #[test]
    fn voice_settings_section_offers_engines_presets_consent_and_test() {
        let mut s = state();
        s.open_settings();
        s.settings_section = 2;
        let mut rt = rt_sized(s, 1200.0, 1500.0);
        assert!(
            !has(&rt, "settings-jump-voice"),
            "standalone Voice jump chip should be removed"
        );
        for key in [
            "settings-section-ai",
            "settings-section-voice",
            "settings-voice-engine-none",
            "settings-voice-engine-command",
            "settings-voice-engine-http",
            "settings-voice-preset-kokoro",
            "settings-voice-preset-openai",
            "settings-voice-test",
            "settings-voice-test-status",
        ] {
            assert!(has(&rt, key), "{key} is missing from Voice settings");
        }
        // Local program shows its program, args, default voice and List voices button.
        click(&mut rt, "settings-voice-engine-command");
        for key in [
            "settings-voice-program",
            "settings-voice-args",
            "settings-voice-default",
            "settings-voice-list",
        ] {
            assert!(
                has(&rt, key),
                "{key} is missing for the local program engine"
            );
        }
        // Speech server: loopback needs no consent; a remote host must be allowed explicitly.
        click(&mut rt, "settings-voice-engine-http");
        rt.update(|s, _| {
            s.voice_ui.base_url = rune::TextEdit::new("http://127.0.0.1:8880/v1");
            s.voice_ui.model = rune::TextEdit::new("kokoro");
        });
        rt.frame(0.02);
        for key in [
            "settings-voice-base-url",
            "settings-voice-model",
            "settings-voice-key-env",
            "settings-voice-default",
            "settings-voice-list",
        ] {
            assert!(has(&rt, key), "{key} is missing for the speech server");
        }
        assert!(!has(&rt, "settings-voice-allow-host"));
        rt.update(|s, _| {
            s.voice_ui.base_url = rune::TextEdit::new("https://api.openai.com/v1");
            s.voice_ui.model = rune::TextEdit::new("gpt-4o-mini-tts");
        });
        rt.frame(0.02);
        assert!(has(&rt, "settings-voice-host-warning"));
        assert!(any_text_contains(
            &rt,
            "Narration text is sent to api.openai.com"
        ));
        assert!(has(&rt, "settings-voice-allow-host"));
        click(&mut rt, "settings-voice-allow-host");
        assert_eq!(
            rt.state.voice_ui.draft.http.allowed_host.as_deref(),
            Some("api.openai.com")
        );
        let saved = rt.state.voice_ui.settings_from_edits();
        assert_eq!(saved.http.allowed_host.as_deref(), Some("api.openai.com"));
        // Changing the host drops the old consent and the checkbox appears unchecked.
        rt.update(|s, _| {
            s.voice_ui.base_url = rune::TextEdit::new("https://speech.example.com/v1");
        });
        rt.frame(0.02);
        assert!(has(&rt, "settings-voice-host-refused"));
        assert_eq!(
            rt.state.voice_ui.settings_from_edits().http.allowed_host,
            None
        );
        // Test against the remote host is refused before any synthesis or network call.
        click(&mut rt, "settings-voice-test");
        assert!(!rt.state.voice_ui.testing);
        assert!(
            rt.state
                .voice_ui
                .test_status
                .as_deref()
                .is_some_and(|status| status.contains("not allowed")),
            "{:?}",
            rt.state.voice_ui.test_status
        );
    }

    #[test]
    fn interface_size_choice_applies_at_once_without_touching_the_settings_file() {
        let mut s = state();
        // Snapshots keep settings in memory, so this click must not reach the disk.
        s.snapshot_only = true;
        s.modal = Modal::Settings;
        let mut rt = rt_sized(s, 1200.0, 1600.0);
        click(&mut rt, "settings-interface-150");
        assert_eq!(rt.state.settings.interface_scale, 1.5);
        assert_eq!(rt.state.interface_scale(), 1.5);
        assert_eq!(rt.state.status, "Interface size: 150%");
    }

    #[test]
    fn the_fit_to_visible_area_button_closes_settings_and_fits_clear_of_the_panels() {
        let mut s = state();
        s.modal = Modal::Settings;
        s.store.document.elements.push(rect_at("a", 0.0, 0.0));
        s.store.document.elements.push(rect_at("b", 700.0, 0.0));
        let mut rt = rt_sized(s, 1200.0, 1600.0);
        click(&mut rt, "settings-jump-advanced");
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
        click(&mut rt, "settings-jump-files");
        click(&mut rt, "settings-history");
        assert_eq!(rt.state.modal, Modal::None);
        assert!(rt.state.versions.open, "history did not open");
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
        click(&mut rt, "settings-jump-drawing");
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
        // Single-category dialog: the Drawing & input fields need their jump first.
        click(&mut rt, "settings-jump-drawing");
        for needle in [
            "Off by default",
            "420 ms",
            "keep freehand",
            "Alt+Shift+G",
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
    fn pen_pressure_and_stroke_smoothing_switches_default_on_and_toggle() {
        let mut s = state();
        s.modal = Modal::Settings;
        assert!(s.settings.pen_pressure);
        assert!(s.settings.stroke_smoothing);
        let mut rt = rt_sized(s, 1200.0, 1600.0);
        click(&mut rt, "settings-jump-drawing");

        click(&mut rt, "settings-pen-pressure");
        assert!(!rt.state.settings.pen_pressure);
        assert_eq!(rt.state.status, "Pen pressure off");
        click(&mut rt, "settings-pen-pressure");
        assert!(rt.state.settings.pen_pressure);

        click(&mut rt, "settings-stroke-smoothing");
        assert!(!rt.state.settings.stroke_smoothing);
        assert_eq!(rt.state.status, "Stroke smoothing off");
        click(&mut rt, "settings-stroke-smoothing");
        assert!(rt.state.settings.stroke_smoothing);
    }

    #[test]
    fn category_selector_shows_one_category_at_a_time_and_the_footer_stays_reachable() {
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
        ] {
            assert!(has(&rt, key), "{key} is missing from Settings");
        }
        assert!(
            !has(&rt, "settings-jump-voice"),
            "standalone Voice jump chip should be removed"
        );
        for heading in [
            "settings-section-drawing",
            "settings-section-ai",
            "settings-section-agents",
            "settings-section-files",
            "settings-section-updates",
            "settings-section-advanced",
            "settings-section-voice",
        ] {
            assert!(
                !has(&rt, heading),
                "{heading} is not shown while Appearance is the selected category"
            );
        }
        // The footer is outside the scroll, so it stays inside the card at 640px tall.
        for key in ["settings-tour", "settings-cancel", "settings-save"] {
            assert!(
                inside(dialog, rect_of(&rt, key)),
                "{key} escapes the dialog at 920x640"
            );
        }
        let scroll = rect_of(&rt, "settings-scroll");
        click(&mut rt, "settings-jump-advanced");
        assert!(has(&rt, "settings-section-advanced"));
        assert!(!has(&rt, "settings-section-appearance"));
        let advanced = rect_of(&rt, "settings-section-advanced");
        assert!(
            inside(rect_of(&rt, "settings-scroll"), advanced),
            "the selected category's heading is in the scroll viewport: {advanced:?} in {scroll:?}"
        );
        assert!(
            any_text_contains(&rt, "Advanced") && !any_text_contains(&rt, "Advanced & scripting"),
            "the category is named Advanced, without the scripting suffix"
        );
        click(&mut rt, "settings-jump-drawing");
        assert!(has(&rt, "settings-section-drawing"));
        assert!(!has(&rt, "settings-section-advanced"));
        click(&mut rt, "settings-jump-appearance");
        assert!(has(&rt, "settings-section-appearance"));
    }

    #[test]
    fn settings_type_does_not_shrink_with_the_window() {
        // The category chips are label-sized controls: at 920x640 the responsive
        // chrome scale would shrink their type to about 9.5pt. Settings keeps its
        // desktop sizes, so the chip is as tall as on a large window.
        let mut s = state();
        s.modal = Modal::Settings;
        let small = rt_sized(s, 920.0, 640.0);
        let mut s = state();
        s.modal = Modal::Settings;
        let large = rt_sized(s, 1400.0, 900.0);
        let small_h = rect_of(&small, "settings-jump-appearance")[3];
        let large_h = rect_of(&large, "settings-jump-appearance")[3];
        assert!(
            small_h >= large_h - 1.0,
            "Settings labels shrink at 920x640 ({small_h}) vs 1400x900 ({large_h})"
        );
    }

    #[test]
    fn settings_stays_operable_at_a_very_small_window() {
        let mut s = state();
        s.modal = Modal::Settings;
        let mut rt = rt_sized(s, 420.0, 350.0);
        let dialog = rect_of(&rt, "settings-dialog");
        assert!(
            dialog[0] >= 0.0
                && dialog[1] >= 0.0
                && dialog[0] + dialog[2] <= 420.0
                && dialog[1] + dialog[3] <= 350.0,
            "dialog {dialog:?} escapes a 420x350 window"
        );
        for key in [
            "settings-jump-nav",
            "settings-section-appearance",
            "settings-theme-picker",
            "settings-tour",
            "settings-cancel",
            "settings-save",
        ] {
            assert!(
                inside(dialog, rect_of(&rt, key)),
                "{key} is not operable inside the dialog at 420x350"
            );
        }
        click(&mut rt, "settings-jump-updates");
        rt.frame(0.02);
        assert!(has(&rt, "settings-section-updates"));
        let dialog = rect_of(&rt, "settings-dialog");
        let save = rect_of(&rt, "settings-save");
        assert!(
            inside(dialog, save),
            "settings-save {save:?} escapes dialog {dialog:?} at 420x350"
        );
    }

    #[test]
    fn scripting_ui_is_hidden_from_every_editor_entry_point() {
        let hidden = !crate::app::automation::SHOW_AUTOMATION_UI;
        // Settings: no scripting status, guidance, opt-in instructions or panel button,
        // in any category (Advanced is where the block lived).
        let mut s = state();
        s.modal = Modal::Settings;
        let mut rt = rt_sized(s, 1400.0, 900.0);
        click(&mut rt, "settings-jump-advanced");
        for key in [
            "settings-scripting-status",
            "settings-scripting-guidance",
            "settings-scripting-instructions",
            "settings-copy-scripting-instructions",
            "settings-open-automation",
        ] {
            assert_eq!(
                has(&rt, key),
                !hidden,
                "{key} follows SHOW_AUTOMATION_UI in Settings"
            );
        }
        if hidden {
            assert!(
                !any_text_contains(&rt, "Scripting & Automation"),
                "no scripting block is shown in Settings"
            );
            assert!(
                !any_text_contains(&rt, "CRTALO_SCRIPT=1"),
                "no copyable opt-in instructions are shown in Settings"
            );
        }
        // The gated agent/headless paths are untouched: the copyable instructions
        // still exist as internal text for agent/developer documentation.
        let instructions = super::scripting_launcher_instructions();
        assert!(
            instructions.contains("CRTALO_SCRIPT=1 crtalo"),
            "the internal opt-in instructions remain: {instructions:?}"
        );
        // The Help reference has no Automation row while the UI is hidden, and the
        // top-right Scripts pill is gone (asserted in panel_tests for every size).
        let mut s = state();
        s.modal = Modal::Help;
        let rt = rt_sized(s, 1400.0, 900.0);
        assert_eq!(
            any_text_contains(&rt, "Automation panel"),
            !hidden,
            "the help row follows SHOW_AUTOMATION_UI"
        );
    }

    #[test]
    fn ctrl_alt_a_opens_no_hidden_panel_and_does_not_select_all() {
        use rune::{Key, KeyEvent, Mods};
        let mut s = state();
        s.store.document.elements.push(rect_at("a", 0.0, 0.0));
        s.store.document.elements.push(rect_at("b", 300.0, 0.0));
        let mut rt = rt_sized(s, 1200.0, 800.0);
        // Drive the app's own key handler directly with Ctrl+Alt+A.
        rt.update(|s, tx| {
            crate::app::on_key(
                s,
                &KeyEvent {
                    key: Key::Command('a'),
                    mods: Mods {
                        ctrl: true,
                        cmd: true,
                        alt: true,
                        ..Default::default()
                    },
                },
                tx,
            );
        });
        rt.frame(0.02);
        if crate::app::automation::SHOW_AUTOMATION_UI {
            assert!(rt.state.automation.open, "Ctrl+Alt+A toggles the panel");
        } else {
            assert!(
                !rt.state.automation.open,
                "there is no secret shortcut to the hidden Automation panel"
            );
            assert!(
                rt.state.selected.is_empty(),
                "Ctrl+Alt+A does not fall through to select-all"
            );
        }
    }

    #[test]
    fn the_shortcuts_button_opens_the_help_reference() {
        let mut s = state();
        s.modal = Modal::Settings;
        let mut rt = rt_sized(s, 1200.0, 1600.0);
        click(&mut rt, "settings-jump-advanced");
        click(&mut rt, "settings-shortcuts");
        assert_eq!(rt.state.modal, Modal::Help);
        assert!(has(&rt, "help-dialog"));
    }

    #[test]
    fn each_stamp_colour_row_has_a_swatch_showing_the_colour_typed_in_its_hex_field() {
        use super::typed_colour;
        use rune::TextEdit;
        assert!(typed_colour("#111827").is_some());
        assert!(
            typed_colour("111827").is_some(),
            "bare hex digits are read as a colour"
        );
        assert!(
            typed_colour("#11z").is_none(),
            "text that is not a colour has an empty swatch"
        );
        assert!(typed_colour("").is_none());

        let mut s = state();
        s.modal = Modal::StampPalette;
        s.stamp_palette_edit = vec![
            (TextEdit::new("Ink"), TextEdit::new("#111827")),
            (TextEdit::new("Typo"), TextEdit::new("#11z")),
        ];
        let rt = rt_sized(s, 1200.0, 1600.0);
        assert!(has(&rt, "stamp-palette-swatch-0"), "a colour gets a swatch");
        assert!(
            has(&rt, "stamp-palette-swatch-1"),
            "a colour still being typed keeps its (empty) swatch"
        );
    }
}

#[cfg(test)]
mod flow_setting_tests {
    use super::*;
    use crate::app::tests::state;
    use rune::{Env, Runtime};

    fn has(rt: &Runtime<AppState>, key: &str) -> bool {
        rt.elements().iter().any(|e| e.key.as_deref() == Some(key))
    }

    fn press(rt: &mut Runtime<AppState>, key: &str) {
        let [x, y, w, h] = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} is not on screen"))
            .rect;
        rt.pointer_down(x + w / 2.0, y + h / 2.0);
        rt.pointer_up(x + w / 2.0, y + h / 2.0);
        rt.frame(0.02);
    }

    #[test]
    fn animate_connector_flow_defaults_on_and_toggles_in_drawing_settings() {
        let mut s = state();
        assert!(s.settings.animate_flow, "flow animation defaults on");
        s.modal = Modal::Settings;
        s.settings_section = 1;
        let mut rt = Runtime::new(
            s,
            crate::view::view,
            (1200.0, 1600.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.on_key = Some(crate::app::on_key);
        rt.frame(0.0);
        assert!(has(&rt, "settings-animate-flow"), "the switch is present");
        press(&mut rt, "settings-animate-flow");
        assert!(!rt.state.settings.animate_flow);
        assert_eq!(rt.state.status, "Connector flow animation off");
        press(&mut rt, "settings-animate-flow");
        assert!(rt.state.settings.animate_flow);
        assert_eq!(rt.state.status, "Connector flow animation on");
    }
}
