//! The Components library panel: a master picker with previews, the selected
//! instance's parameters and actions, the selected master's connection points,
//! design tokens, named styles, and shared library import (with its preview)
//! and export. Every button here ends in one AppState commit, so every change
//! is one undo step. Window state lives in AppState::components_panel.
use super::{Palette, button, panel, small, title};
use crate::app::AppState;
use crate::assets::Assets;
use crate::components::{self, ParamKind, ParamValue};
use crate::geometry;
use crate::render::{self, RenderContext};
use crate::scene::{Document, Element, Viewport};
use rune::{Color, El, col, el, row, text, text_input};

const PREVIEW: [f32; 2] = [96.0, 64.0];
const DANGER: &str = "#d1443c";

fn danger(p: &Palette) -> Color {
    rune::color::hex(DANGER).unwrap_or(p.accent)
}

fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

fn param_text(value: &ParamValue) -> String {
    match value {
        ParamValue::Text(s) => s.clone(),
        ParamValue::Number(n) => {
            if n.fract() == 0.0 && n.abs() < 1e15 {
                format!("{}", *n as i64)
            } else {
                format!("{n}")
            }
        }
        ParamValue::Bool(b) => b.to_string(),
    }
}

/// A labelled single-line field for the panel's half-typed names and values.
fn field(
    p: &Palette,
    key: &str,
    label: &str,
    placeholder: &str,
    edit: &rune::TextEdit,
    width: Option<f32>,
) -> El {
    let input = text_input(edit, p.font_label())
        .key(format!("{key}-input"))
        .label(label.to_owned())
        .single_line()
        .placeholder(placeholder.to_owned(), p.muted)
        .color(p.ink)
        .caret(p.accent, p.wash)
        .h(p.sp(28.0).max(22.0))
        .padding(p.sp(6.0).max(4.0))
        .radius(p.sp(6.0).max(4.0))
        .fill(p.wash)
        .border(1.0, p.border);
    match width {
        Some(w) => input.w(w),
        None => input.w_full(),
    }
}

/// A long hint paragraph: like `small`, but wraps inside the panel instead of
/// running past its edge.
fn note(p: &Palette, s: impl Into<String>) -> El {
    small(p, s).wrap()
}

fn section_label(p: &Palette, label: &str) -> El {
    small(p, label.to_owned()).key(format!("components-section-{label}"))
}

/// A small colour box for a resolved colour value, when it is one.
fn swatch(p: &Palette, key: &str, resolved: Option<&str>) -> El {
    let fill = resolved
        .and_then(rune::color::hex)
        .unwrap_or(Color::TRANSPARENT);
    el().key(key.to_owned())
        .w(p.sp(18.0).max(14.0))
        .h(p.sp(18.0).max(14.0))
        .radius(4.0)
        .fill(fill)
        .border(1.0, p.border)
}

pub(super) fn popover(s: &AppState, p: &Palette, w: f32, h: f32) -> El {
    let mut body = col()
        .key("components-list")
        .gap(p.sp(10.0).max(6.0))
        .w_full();
    if let Some(pending) = &s.components_panel.pending_import {
        body = body.child(import_preview(s, p, pending));
    }
    if let Some(info) = s.selected_component_instance() {
        body = body.child(instance_section(s, p, &info));
    }
    body = body.child(masters_section(s, p));
    if let Some(master) = s
        .components_panel
        .selected_master
        .as_ref()
        .and_then(|id| components::master(&s.store.document, id))
    {
        body = body.child(master_detail(s, p, master));
    }
    body = body.child(tokens_section(s, p));
    body = body.child(styles_section(s, p));
    body = body.child(library_section(s, p));
    let y = 20.0 + p.sp(76.0).max(60.0);
    let pop_w = p.sp(392.0).max(280.0).min((w - 16.0).max(220.0));
    let x = 24.0_f32.min((w - pop_w - 8.0).max(8.0));
    panel(p)
        .key("components-panel")
        .absolute(x, y)
        .w(pop_w)
        .max_h((h - y - 10.0).max(120.0))
        .padding(p.sp(14.0).max(10.0))
        .gap(p.sp(10.0).max(6.0))
        .child(
            row()
                .key("components-header")
                .w_full()
                .items_center()
                .gap(8.0)
                .child(el().grow(1.0).child(title(p, "Components")))
                .child(
                    button(p, "Close", false)
                        .key("components-close")
                        .on_press(|s: &mut AppState| s.popover = None),
                ),
        )
        .child(note(
            p,
            "Reusable masters with linked instances, tokens and named styles. Every change is one undo step.",
        ))
        .child(super::scroll_body("components-scroll", body))
}

/// The preview of a chosen library file: what it holds, where names clash,
/// which media is missing, and how conflicts are handled. Nothing is imported
/// until Import is pressed.
fn import_preview(
    s: &AppState,
    p: &Palette,
    pending: &crate::app::components::PendingLibraryImport,
) -> El {
    let document = &s.store.document;
    let file_name = pending
        .path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let sibling = {
        let mut name = pending.path.as_os_str().to_owned();
        name.push(".assets");
        std::path::PathBuf::from(name)
    };
    let assets = if sibling.is_dir() {
        Assets::at(sibling)
    } else {
        Assets::at(s.assets.folder().to_path_buf())
    };
    let mut body = col()
        .key("components-import-preview")
        .gap(6.0)
        .w_full()
        .padding(p.sp(10.0).max(8.0))
        .radius(p.sp(8.0).max(6.0))
        .fill(p.wash)
        .child(section_label(p, "IMPORT PREVIEW"))
        .child(text(file_name).font(p.font_body()).color(p.ink))
        .child(small(
            p,
            format!(
                "{} components · {} tokens · {} styles",
                pending.library.masters.len(),
                pending.library.tokens.len(),
                pending.library.named_styles.len()
            ),
        ));
    if !pending.missing_assets.is_empty() {
        body = body.child(
            text(format!(
                "Missing media: {}. Keep the library .assets folder beside the file, or this import will refuse.",
                pending.missing_assets.join(", ")
            ))
            .wrap()
            .font(p.font_label())
            .color(danger(p)),
        );
    }
    for master in &pending.library.masters {
        let clash = document
            .components
            .iter()
            .any(|m| m.id == master.id || same_name(&m.name, &master.name));
        let meta = format!(
            "{} parts · {}{}",
            master.elements.len(),
            master.ports.len(),
            if clash {
                " · name or id already in use"
            } else {
                " · new"
            }
        );
        body = body.child(
            row()
                .key(format!("import-master-{}", master.id))
                .gap(8.0)
                .items_center()
                .w_full()
                .child(master_preview(
                    p,
                    &master.elements,
                    &assets,
                    format!("import-preview-{}", master.id),
                ))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            text(master.name.clone())
                                .font(p.font_body())
                                .color(p.ink)
                                .truncate(),
                        )
                        .child(small(p, meta)),
                ),
        );
    }
    for token in &pending.library.tokens {
        if document
            .tokens
            .iter()
            .any(|t| same_name(&t.name, &token.name))
        {
            body = body.child(small(p, format!("Token {} already exists", token.name)));
        }
    }
    for style in &pending.library.named_styles {
        if document
            .named_styles
            .iter()
            .any(|x| x.id == style.id || same_name(&x.name, &style.name))
        {
            body = body.child(small(p, format!("Style {} already exists", style.name)));
        }
    }
    let conflict = s.components_panel.import_conflict;
    // Replace only applies to the same component (same id). A name that
    // belongs to a different component, an id/name pair belonging to two
    // different components, or a same-id change that would lose instance
    // edits or bindings makes the whole import refuse, so the preview must
    // say so instead of promising that instances will follow.
    let replace_blockers: Vec<String> = if conflict == components::ImportConflict::Replace {
        pending
            .library
            .masters
            .iter()
            .filter_map(|m| {
                components::replace_import_blocker(document, m)
                    .map(|reason| format!("{}: {reason}", m.name))
            })
            .collect()
    } else {
        Vec::new()
    };
    let strategy = |key: &str, label: &str, value: components::ImportConflict| {
        let on = conflict == value;
        button(p, label, on)
            .key(format!("import-conflict-{key}"))
            .on_press(move |s: &mut AppState| s.set_component_library_conflict(value))
    };
    body = body
        .child(small(p, "When a name already exists here:"))
        .child(
            row()
                .key("import-conflicts")
                .gap(6.0)
                .w_full()
                .child(strategy(
                    "rename",
                    "Keep both",
                    components::ImportConflict::Rename,
                ))
                .child(strategy(
                    "replace",
                    "Replace",
                    components::ImportConflict::Replace,
                ))
                .child(strategy(
                    "skip",
                    "Keep existing",
                    components::ImportConflict::Skip,
                )),
        )
        .child(note(
            p,
            match conflict {
                components::ImportConflict::Rename => {
                    "The imported copy gets a fresh name; nothing here changes.".to_owned()
                }
                components::ImportConflict::Replace => {
                    if replace_blockers.is_empty() {
                        "The imported definition replaces the same component here; its instances are updated and keep their manual edits.".to_owned()
                    } else {
                        format!(
                            "Replace is not available for this import — nothing will be imported. {} Use Keep both or Keep existing.",
                            replace_blockers.join(" ")
                        )
                    }
                }
                components::ImportConflict::Skip => {
                    "What is already here stays; the imported copy is left out.".to_owned()
                }
            },
        ))
        .child(
            row()
                .key("import-actions")
                .gap(6.0)
                .child(
                    button(p, "Import library", true)
                        .key("import-apply")
                        .on_press(|s: &mut AppState| s.apply_component_library_import()),
                )
                .child(
                    button(p, "Cancel", false)
                        .key("import-cancel")
                        .on_press(|s: &mut AppState| s.cancel_component_library_import()),
                ),
        );
    body
}

/// What the selection's instance is: its master's parameters to override, and
/// the update / adopt / reset / detach actions.
fn instance_section(s: &AppState, p: &Palette, info: &components::InstanceInfo) -> El {
    let document = &s.store.document;
    let master = components::master(document, &info.master_id);
    let mut body = col()
        .key("components-instance")
        .gap(6.0)
        .w_full()
        .padding(p.sp(10.0).max(8.0))
        .radius(p.sp(8.0).max(6.0))
        .fill(p.wash)
        .child(section_label(p, "SELECTED INSTANCE"));
    match master {
        None => {
            body = body
                .child(note(
                    p,
                    "Its master is not in this drawing, so it cannot be updated. Detaching keeps these shapes.",
                ))
                .child(
                    button(p, "Detach component", false)
                        .key("instance-detach-orphan")
                        .on_press(|s: &mut AppState| s.detach_selected_components()),
                );
            return body;
        }
        Some(master) => {
            body = body.child(
                text(master.name.clone())
                    .font(p.font_body())
                    .color(p.ink)
                    .truncate(),
            );
        }
    }
    let master = master.expect("present in this branch");
    if master.parameters.is_empty() {
        body = body.child(small(p, "This component has no parameters."));
    }
    for def in &master.parameters {
        let current = info
            .params
            .get(&def.name)
            .cloned()
            .unwrap_or_else(|| def.default.clone());
        let editing = s
            .components_panel
            .editing_param
            .as_ref()
            .is_some_and(|(root, name, _)| root == &info.root_id && name == &def.name);
        let def_name = def.name.clone();
        let root_id = info.root_id.clone();
        let mut row_body = col()
            .key(format!("instance-param-{}", def.name))
            .gap(4.0)
            .w_full()
            .child(
                row()
                    .key(format!("instance-param-head-{}", def.name))
                    .gap(6.0)
                    .items_center()
                    .w_full()
                    .child(text(def.name.clone()).font(p.font_body()).color(p.ink))
                    .child(small(
                        p,
                        format!("{} · drives {}", def.kind.name(), def.property),
                    ))
                    .child(el().grow(1.0)),
            );
        if editing {
            let edit = &s
                .components_panel
                .editing_param
                .as_ref()
                .expect("editing in this branch")
                .2;
            let name_input = def.name.clone();
            row_body = row_body.child(
                row()
                    .key(format!("instance-param-edit-{}", def.name))
                    .gap(6.0)
                    .items_center()
                    .w_full()
                    .child(
                        el().grow(1.0).min_w(0.0).child(
                            field(p, "param-value", "Parameter value", "Value", edit, None)
                                .on_edit(move |s: &mut AppState| {
                                    &mut s
                                        .components_panel
                                        .editing_param
                                        .as_mut()
                                        .expect("editing while shown")
                                        .2
                                })
                                .on_submit(|s: &mut AppState, _| s.apply_component_param_edit())
                                .on_input_key(|s: &mut AppState, key, _tx| {
                                    if matches!(key.key, rune::Key::Escape) {
                                        s.cancel_component_param_edit();
                                        true
                                    } else {
                                        false
                                    }
                                }),
                        ),
                    )
                    .child(
                        button(p, "Set", false)
                            .key(format!("param-set-{}", name_input))
                            .on_press(|s: &mut AppState| s.apply_component_param_edit()),
                    )
                    .child(
                        button(p, "Cancel", false)
                            .key(format!("param-cancel-{}", def_name))
                            .on_press(|s: &mut AppState| s.cancel_component_param_edit()),
                    ),
            );
        } else {
            let resolved = components::resolve_color(document, &param_text(&current)).ok();
            let mut value_row = row()
                .key(format!("instance-param-value-{}", def.name))
                .gap(6.0)
                .items_center()
                .w_full();
            if def.kind == ParamKind::Color {
                value_row = value_row.child(swatch(
                    p,
                    &format!("param-swatch-{}", def.name),
                    resolved.as_deref(),
                ));
            }
            value_row = value_row
                .child(
                    el().grow(1.0).min_w(0.0).child(
                        text(param_text(&current))
                            .font(p.font_label())
                            .color(p.ink)
                            .truncate(),
                    ),
                )
                .child(small(p, "master default applies until set"));
            if def.kind == ParamKind::Bool {
                let next_value = !current.as_bool().unwrap_or(false);
                value_row = value_row.child(
                    button(p, if next_value { "Turn on" } else { "Turn off" }, false)
                        .key(format!("param-toggle-{}", def.name))
                        .on_press(move |s: &mut AppState| {
                            s.set_component_param(
                                &root_id,
                                &def_name,
                                ParamValue::Bool(next_value),
                            );
                        }),
                );
            } else {
                let root_edit = info.root_id.clone();
                let name_edit = def.name.clone();
                value_row = value_row.child(
                    button(p, "Edit", false)
                        .key(format!("param-edit-{}", def.name))
                        .on_press(move |s: &mut AppState| {
                            s.begin_edit_component_param(&root_edit, &name_edit)
                        }),
                );
            }
            row_body = row_body.child(value_row);
        }
        body = body.child(row_body);
    }
    body = body.child(
        row()
            .key("instance-actions")
            .gap(6.0)
            .w_full()
            .child(
                button(p, "Update from master", false)
                    .key("instance-update")
                    .on_press(|s: &mut AppState| s.update_selected_components()),
            )
            .child(
                button(p, "Adopt to master", false)
                    .key("instance-adopt")
                    .help("Write this instance back into its master; every instance follows")
                    .on_press(|s: &mut AppState| s.adopt_selected_component()),
            ),
    );
    body = body.child(
        row()
            .key("instance-actions-2")
            .gap(6.0)
            .w_full()
            .child(
                button(p, "Reset to master", false)
                    .key("instance-reset")
                    .on_press(|s: &mut AppState| s.reset_selected_components()),
            )
            .child(
                button(p, "Detach", false)
                    .key("instance-detach")
                    .on_press(|s: &mut AppState| s.detach_selected_components()),
            ),
    );
    body = body.child(note(
        p,
        "Manual edits stay as overrides on update. Adopting writes this instance into the master for all of them.",
    ));
    body
}

/// The master picker: previews, insert, rename and delete, plus making a new
/// master from the selection under a chosen name.
fn masters_section(s: &AppState, p: &Palette) -> El {
    let document = &s.store.document;
    let mut body = col()
        .key("components-masters")
        .gap(6.0)
        .w_full()
        .child(section_label(p, "MASTERS"));
    body = body.child(
        row()
            .key("component-create-row")
            .gap(6.0)
            .items_center()
            .w_full()
            .child(
                el().grow(1.0).min_w(0.0).child(
                    field(
                        p,
                        "component-name",
                        "New component name",
                        "Name, e.g. Server (blank = auto)",
                        &s.components_panel.create_name,
                        None,
                    )
                    .on_edit(|s: &mut AppState| &mut s.components_panel.create_name)
                    .on_submit(|s: &mut AppState, _| {
                        let name = s.components_panel.create_name.text.clone();
                        s.create_component_from_selection_named(&name);
                    }),
                ),
            )
            .child(
                button(p, "Create from selection", s.can_create_component())
                    .key("component-create")
                    .on_press(|s: &mut AppState| {
                        let name = s.components_panel.create_name.text.clone();
                        s.create_component_from_selection_named(&name);
                    }),
            ),
    );
    if s.can_create_component() {
        body = body.child(note(
            p,
            "The selection becomes a linked instance; change the master once and every instance follows.",
        ));
    } else {
        body = body.child(note(p, "Select shapes to make a component from them."));
    }
    if document.components.is_empty() {
        body = body.child(note(
            p,
            "No components yet. Make one above, or import a shared library below.",
        ));
        return body;
    }
    if s.has_updatable_instance() {
        body = body.child(
            row().key("components-update-all").gap(6.0).child(
                button(p, "Update all components", false)
                    .key("components-update-all-button")
                    .on_press(|s: &mut AppState| s.update_all_components()),
            ),
        );
    }
    let mut instance_counts: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
    for info in components::instances(document, None) {
        *instance_counts.entry(info.master_id).or_default() += 1;
    }
    for master in &document.components {
        let count = instance_counts.get(&master.id).copied().unwrap_or(0);
        body = body.child(master_row(s, p, master, count));
    }
    body
}

fn master_row(
    s: &AppState,
    p: &Palette,
    master: &components::ComponentMaster,
    instance_count: usize,
) -> El {
    let selected = s.components_panel.selected_master.as_deref() == Some(master.id.as_str());
    let renaming = s
        .components_panel
        .renaming_master
        .as_ref()
        .is_some_and(|(id, _)| id == &master.id);
    let confirming =
        s.components_panel.confirm_delete_master.as_deref() == Some(master.id.as_str());
    let mut info_col = col()
        .key(format!("master-info-{}", master.id))
        .grow(1.0)
        .min_w(0.0)
        .gap(2.0);
    if renaming {
        let edit = &s
            .components_panel
            .renaming_master
            .as_ref()
            .expect("renaming in this branch")
            .1;
        info_col = info_col.child(
            field(p, "master-rename", "Component name", "Name", edit, None)
                .on_edit(|s: &mut AppState| {
                    &mut s
                        .components_panel
                        .renaming_master
                        .as_mut()
                        .expect("renaming while shown")
                        .1
                })
                .on_submit(|s: &mut AppState, _| s.apply_master_rename_edit())
                .on_input_key(|s: &mut AppState, key, _tx| {
                    if matches!(key.key, rune::Key::Escape) {
                        s.components_panel.renaming_master = None;
                        true
                    } else {
                        false
                    }
                }),
        );
    } else {
        info_col = info_col.child(
            text(master.name.clone())
                .font(p.font_body())
                .color(p.ink)
                .truncate(),
        );
    }
    if !master.description.trim().is_empty() {
        info_col = info_col.child(
            text(master.description.clone())
                .font(p.font_label())
                .color(p.muted)
                .truncate(),
        );
    }
    info_col = info_col.child(
        text(format!(
            "{} parts · {} ports · {} parameters · {} instances",
            master.elements.len(),
            master.ports.len(),
            master.parameters.len(),
            instance_count
        ))
        .font(p.font_label())
        .color(p.muted)
        .truncate(),
    );
    let id_insert = master.id.clone();
    let id_select = master.id.clone();
    let id_rename = master.id.clone();
    let id_delete = master.id.clone();
    let mut buttons = row()
        .key(format!("master-buttons-{}", master.id))
        .gap(6.0)
        .w_full();
    if renaming {
        buttons = buttons
            .child(
                button(p, "Save name", true)
                    .key(format!("master-rename-save-{}", master.id))
                    .on_press(|s: &mut AppState| s.apply_master_rename_edit()),
            )
            .child(
                button(p, "Cancel", false)
                    .key(format!("master-rename-cancel-{}", master.id))
                    .on_press(|s: &mut AppState| s.components_panel.renaming_master = None),
            );
    } else if confirming {
        buttons = buttons
            .child(
                text("Delete it? Instances stay as ordinary shapes.")
                    .font(p.font_label())
                    .color(danger(p))
                    .w_full()
                    .min_w(0.0)
                    .wrap_anywhere(),
            )
            .child(
                button(p, "Delete", true)
                    .key(format!("master-delete-confirm-{}", master.id))
                    .on_press(move |s: &mut AppState| s.delete_master_ui(&id_delete)),
            )
            .child(
                button(p, "Keep", false)
                    .key(format!("master-delete-keep-{}", master.id))
                    .on_press(|s: &mut AppState| s.components_panel.confirm_delete_master = None),
            );
    } else {
        buttons = buttons
            .child(
                button(p, "Insert", true)
                    .key(format!("master-insert-{}", master.id))
                    .on_press(move |s: &mut AppState| {
                        s.insert_component_at_view_centre(&id_insert)
                    }),
            )
            .child(
                button(p, "Details", selected)
                    .key(format!("master-select-{}", master.id))
                    .on_press(move |s: &mut AppState| {
                        s.components_panel.selected_master = Some(id_select.clone())
                    }),
            )
            .child(
                button(p, "Rename", false)
                    .key(format!("master-rename-{}", master.id))
                    .on_press(move |s: &mut AppState| s.begin_rename_master(&id_rename)),
            )
            .child(
                button(p, "Delete", false)
                    .key(format!("master-delete-{}", master.id))
                    .on_press(move |s: &mut AppState| {
                        s.components_panel.confirm_delete_master = Some(id_delete.clone())
                    }),
            );
    }
    col()
        .key(format!("master-{}", master.id))
        .gap(6.0)
        .w_full()
        .padding(p.sp(8.0).max(6.0))
        .radius(p.sp(8.0).max(6.0))
        .fill(if selected { p.wash } else { Color::TRANSPARENT })
        .border(
            1.0,
            if selected {
                p.border
            } else {
                Color::TRANSPARENT
            },
        )
        .child(
            row()
                .key(format!("master-head-{}", master.id))
                .gap(8.0)
                .items_center()
                .w_full()
                .child(master_preview(
                    p,
                    &master.elements,
                    &s.assets,
                    format!("master-preview-{}", master.id),
                ))
                .child(info_col),
        )
        .child(buttons)
}

/// The detail of the master the picker shows: its parameter defaults and its
/// named connection points, with the add / rename / remove point controls.
fn master_detail(s: &AppState, p: &Palette, master: &components::ComponentMaster) -> El {
    let mut body = col()
        .key(format!("master-detail-{}", master.id))
        .gap(6.0)
        .w_full()
        .padding(p.sp(10.0).max(8.0))
        .radius(p.sp(8.0).max(6.0))
        .fill(p.wash)
        .child(section_label(p, "SELECTED COMPONENT"))
        .child(
            text(format!("{} · revision {}", master.name, master.revision))
                .font(p.font_body())
                .color(p.ink)
                .truncate(),
        );
    if !master.description.trim().is_empty() {
        body = body.child(note(p, master.description.clone()));
    }
    body = body.child(small(p, "PARAMETERS (defaults)"));
    if master.parameters.is_empty() {
        body = body.child(note(
            p,
            "No parameters. One is added automatically for a label when a master is made from labelled text.",
        ));
    }
    for def in &master.parameters {
        body = body.child(
            row()
                .key(format!("master-param-{}", def.name))
                .gap(6.0)
                .items_center()
                .w_full()
                .child(text(def.name.clone()).font(p.font_label()).color(p.ink))
                .child(small(
                    p,
                    format!("{} · drives {}", def.kind.name(), def.property),
                ))
                .child(el().grow(1.0))
                .child(
                    text(param_text(&def.default))
                        .font(p.font_label())
                        .color(p.muted)
                        .truncate(),
                ),
        );
    }
    body = body.child(small(p, "CONNECTION POINTS"));
    if master.ports.is_empty() {
        body = body.child(small(p, "No connection points yet."));
    }
    for port in &master.ports {
        let template_name = master
            .elements
            .iter()
            .find(|e| e.id == port.template_id)
            .map(|e| template_label(e, master))
            .unwrap_or_else(|| port.template_id.clone());
        let renaming = s
            .components_panel
            .renaming_port
            .as_ref()
            .is_some_and(|(mid, old, _)| mid == &master.id && old == &port.name);
        let mut row_body = col().key(format!("port-{}", port.name)).gap(4.0).w_full();
        if renaming {
            let edit = &s
                .components_panel
                .renaming_port
                .as_ref()
                .expect("renaming in this branch")
                .2;
            row_body = row_body.child(
                row()
                    .key(format!("port-rename-row-{}", port.name))
                    .gap(6.0)
                    .items_center()
                    .w_full()
                    .child(
                        el().grow(1.0).min_w(0.0).child(
                            field(
                                p,
                                "port-rename",
                                "Connection point name",
                                "Name",
                                edit,
                                None,
                            )
                            .on_edit(|s: &mut AppState| {
                                &mut s
                                    .components_panel
                                    .renaming_port
                                    .as_mut()
                                    .expect("renaming while shown")
                                    .2
                            })
                            .on_submit(|s: &mut AppState, _| s.apply_port_rename_edit())
                            .on_input_key(
                                |s: &mut AppState, key, _tx| {
                                    if matches!(key.key, rune::Key::Escape) {
                                        s.components_panel.renaming_port = None;
                                        true
                                    } else {
                                        false
                                    }
                                },
                            ),
                        ),
                    )
                    .child(
                        button(p, "Save", true)
                            .key(format!("port-rename-save-{}", port.name))
                            .on_press(|s: &mut AppState| s.apply_port_rename_edit()),
                    )
                    .child(
                        button(p, "Cancel", false)
                            .key(format!("port-rename-cancel-{}", port.name))
                            .on_press(|s: &mut AppState| s.components_panel.renaming_port = None),
                    ),
            );
        } else {
            let master_id = master.id.clone();
            let port_name = port.name.clone();
            let master_id_remove = master.id.clone();
            let port_remove = port.name.clone();
            row_body = row_body.child(
                row()
                    .key(format!("port-row-{}", port.name))
                    .gap(6.0)
                    .items_center()
                    .w_full()
                    .child(text(port.name.clone()).font(p.font_label()).color(p.ink))
                    .child(small(
                        p,
                        format!(
                            "on {} · {:.2}, {:.2}",
                            template_name, port.at[0], port.at[1]
                        ),
                    ))
                    .child(el().grow(1.0))
                    .child(
                        button(p, "Rename", false)
                            .key(format!("port-rename-{}", port.name))
                            .on_press(move |s: &mut AppState| {
                                s.begin_rename_port(&master_id, &port_name)
                            }),
                    )
                    .child(
                        button(p, "Remove", false)
                            .key(format!("port-remove-{}", port.name))
                            .on_press(move |s: &mut AppState| {
                                s.remove_port_ui(&master_id_remove, &port_remove)
                            }),
                    ),
            );
        }
        body = body.child(row_body);
    }
    // The add-a-point form.
    let master_id = master.id.clone();
    let master_id_update = master.id.clone();
    let mut form = col()
        .key("port-add-form")
        .gap(6.0)
        .w_full()
        .child(small(p, "Add a connection point"));
    form = form.child(
        field(
            p,
            "port-name",
            "New connection point name",
            "Name, e.g. inlet",
            &s.components_panel.new_port_name,
            None,
        )
        .on_edit(|s: &mut AppState| &mut s.components_panel.new_port_name),
    );
    let mut chips = row()
        .key("port-template-chips")
        .gap(6.0)
        .w_full()
        .flex_wrap()
        .child(small(p, "on"));
    for template in &master.elements {
        let chosen = match &s.components_panel.new_port_template {
            Some(id) => id == &template.id,
            None => template.id == master.root_template_id,
        };
        let mut label = template_label(template, master);
        if template.id == master.root_template_id {
            label.push_str(" (root)");
        }
        let tid = template.id.clone();
        chips = chips.child(
            button(p, label, chosen)
                .key(format!("port-template-{}", template.id))
                .on_press(move |s: &mut AppState| s.choose_new_port_template(&tid)),
        );
    }
    form = form
        .child(chips)
        .child(
            row()
                .key("port-fraction-row")
                .gap(6.0)
                .items_center()
                .w_full()
                .child(small(p, "x"))
                .child(
                    field(
                        p,
                        "port-x",
                        "Point x fraction",
                        "1",
                        &s.components_panel.new_port_x,
                        Some(p.sp(64.0).max(52.0)),
                    )
                    .on_edit(|s: &mut AppState| &mut s.components_panel.new_port_x),
                )
                .child(small(p, "y"))
                .child(
                    field(
                        p,
                        "port-y",
                        "Point y fraction",
                        "0.5",
                        &s.components_panel.new_port_y,
                        Some(p.sp(64.0).max(52.0)),
                    )
                    .on_edit(|s: &mut AppState| &mut s.components_panel.new_port_y),
                ),
        )
        .child(note(
            p,
            "Fractions of that part (0-1); blank = right-middle.",
        ))
        .child(
            row()
                .key("port-add-actions")
                .gap(6.0)
                .child(
                    button(p, "Add connection point", false)
                        .key("port-add")
                        .on_press(move |s: &mut AppState| s.add_port_from_panel(&master_id)),
                )
                .child(
                    button(p, "Update all its instances", false)
                        .key("master-update-instances")
                        .on_press(move |s: &mut AppState| {
                            s.update_master_components(&master_id_update)
                        }),
                ),
        );
    body = body.child(form);
    body
}

/// A template element's display name in the port picker.
fn template_label(e: &Element, master: &components::ComponentMaster) -> String {
    if let Some(label) = e.label.as_deref().filter(|l| !l.trim().is_empty()) {
        return label.trim().to_owned();
    }
    let mut number = 0;
    for t in &master.elements {
        if t.kind == e.kind {
            number += 1;
        }
        if t.id == e.id {
            break;
        }
    }
    format!("{} {}", e.kind, number.max(1))
}

/// Design tokens: defined here, renamed or revalued in place, deleted when no
/// style uses them. A colour token shows its resolved swatch.
fn tokens_section(s: &AppState, p: &Palette) -> El {
    let document = &s.store.document;
    let mut body = col()
        .key("components-tokens")
        .gap(6.0)
        .w_full()
        .child(section_label(p, "DESIGN TOKENS"))
        .child(note(
            p,
            "Name a colour or text value once; styles refer to it as $name, and changing it re-resolves them.",
        ));
    if document.tokens.is_empty() {
        body = body.child(small(p, "No tokens yet."));
    }
    for token in document.tokens.clone() {
        body = body.child(token_row(s, p, &token));
    }
    let kind_label = if s.components_panel.new_token_is_color {
        "Colour"
    } else {
        "Text"
    };
    body = body.child(
        col()
            .key("token-create")
            .gap(6.0)
            .w_full()
            .child(
                field(
                    p,
                    "token-name",
                    "New token name",
                    "Name, e.g. brand",
                    &s.components_panel.new_token_name,
                    None,
                )
                .on_edit(|s: &mut AppState| &mut s.components_panel.new_token_name),
            )
            .child(
                row()
                    .key("token-create-row")
                    .gap(6.0)
                    .items_center()
                    .w_full()
                    .child(
                        el().grow(1.0).min_w(0.0).child(
                            field(
                                p,
                                "token-value",
                                "Token value",
                                if s.components_panel.new_token_is_color {
                                    "#5541bf or $other-token"
                                } else {
                                    "Text value"
                                },
                                &s.components_panel.new_token_value,
                                None,
                            )
                            .on_edit(|s: &mut AppState| &mut s.components_panel.new_token_value)
                            .on_submit(|s: &mut AppState, _| s.define_token_from_panel()),
                        ),
                    )
                    .child(
                        button(p, kind_label, false)
                            .key("token-kind")
                            .help("Switch between a colour token and a text token")
                            .on_press(|s: &mut AppState| s.toggle_new_token_is_color()),
                    )
                    .child(
                        button(p, "Define token", false)
                            .key("token-define")
                            .on_press(|s: &mut AppState| s.define_token_from_panel()),
                    ),
            ),
    );
    body
}

fn token_row(s: &AppState, p: &Palette, token: &components::DesignToken) -> El {
    let document = &s.store.document;
    let renaming = s
        .components_panel
        .renaming_token
        .as_ref()
        .is_some_and(|(name, _)| same_name(name, &token.name));
    let editing_value = s
        .components_panel
        .editing_token_value
        .as_ref()
        .is_some_and(|(name, _)| same_name(name, &token.name));
    let mut head = row()
        .key(format!("token-head-{}", token.name))
        .gap(6.0)
        .items_center()
        .w_full();
    if token.kind == components::TokenKind::Color {
        let resolved = components::resolve_token(document, &token.name).ok();
        head = head.child(swatch(
            p,
            &format!("token-swatch-{}", token.name),
            resolved.as_deref(),
        ));
    }
    if renaming {
        let edit = &s
            .components_panel
            .renaming_token
            .as_ref()
            .expect("renaming in this branch")
            .1;
        head = head
            .child(
                el().grow(1.0).min_w(0.0).child(
                    field(p, "token-rename", "Token name", "Name", edit, None)
                        .on_edit(|s: &mut AppState| {
                            &mut s
                                .components_panel
                                .renaming_token
                                .as_mut()
                                .expect("renaming while shown")
                                .1
                        })
                        .on_submit(|s: &mut AppState, _| s.apply_token_rename_edit())
                        .on_input_key(|s: &mut AppState, key, _tx| {
                            if matches!(key.key, rune::Key::Escape) {
                                s.components_panel.renaming_token = None;
                                true
                            } else {
                                false
                            }
                        }),
                ),
            )
            .child(
                button(p, "Save", true)
                    .key(format!("token-rename-save-{}", token.name))
                    .on_press(|s: &mut AppState| s.apply_token_rename_edit()),
            );
    } else {
        head = head
            .child(text(token.name.clone()).font(p.font_body()).color(p.ink))
            .child(small(
                p,
                match token.kind {
                    components::TokenKind::Color => "colour",
                    components::TokenKind::Text => "text",
                },
            ))
            .child(el().grow(1.0));
    }
    let name_edit = token.name.clone();
    let name_delete = token.name.clone();
    let name_value = token.name.clone();
    let mut buttons = row()
        .key(format!("token-buttons-{}", token.name))
        .gap(6.0)
        .w_full();
    if editing_value {
        let edit = &s
            .components_panel
            .editing_token_value
            .as_ref()
            .expect("editing in this branch")
            .1;
        buttons = buttons
            .child(
                el().grow(1.0).min_w(0.0).child(
                    field(p, "token-value-edit", "Token value", "Value", edit, None)
                        .on_edit(|s: &mut AppState| {
                            &mut s
                                .components_panel
                                .editing_token_value
                                .as_mut()
                                .expect("editing while shown")
                                .1
                        })
                        .on_submit(|s: &mut AppState, _| s.apply_token_value_edit())
                        .on_input_key(|s: &mut AppState, key, _tx| {
                            if matches!(key.key, rune::Key::Escape) {
                                s.components_panel.editing_token_value = None;
                                true
                            } else {
                                false
                            }
                        }),
                ),
            )
            .child(
                button(p, "Save value", true)
                    .key(format!("token-value-save-{}", token.name))
                    .on_press(|s: &mut AppState| s.apply_token_value_edit()),
            )
            .child(
                button(p, "Cancel", false)
                    .key(format!("token-value-cancel-{}", token.name))
                    .on_press(|s: &mut AppState| s.components_panel.editing_token_value = None),
            );
    } else {
        buttons = buttons
            .child(
                text(token.value.clone())
                    .font(p.font_label())
                    .color(p.muted)
                    .truncate(),
            )
            .child(el().grow(1.0))
            .child(
                button(p, "Edit value", false)
                    .key(format!("token-value-edit-{}", token.name))
                    .on_press(move |s: &mut AppState| s.begin_token_value_edit(&name_value)),
            )
            .child(
                button(p, "Rename", false)
                    .key(format!("token-rename-{}", token.name))
                    .on_press(move |s: &mut AppState| s.begin_rename_token(&name_edit)),
            )
            .child(
                button(p, "Delete", false)
                    .key(format!("token-delete-{}", token.name))
                    .on_press(move |s: &mut AppState| s.delete_token_ui(&name_delete)),
            );
    }
    col()
        .key(format!("token-{}", token.name))
        .gap(4.0)
        .w_full()
        .padding(p.sp(8.0).max(6.0))
        .radius(p.sp(8.0).max(6.0))
        .fill(p.wash)
        .child(head)
        .child(buttons)
}

/// Named styles: saved from the selection, applied to it, updated from it, or
/// deleted (elements keep their resolved look).
fn styles_section(s: &AppState, p: &Palette) -> El {
    let document = &s.store.document;
    let mut body = col()
        .key("components-styles")
        .gap(6.0)
        .w_full()
        .child(section_label(p, "NAMED STYLES"))
        .child(note(
            p,
            "A style saved once and applied anywhere; edit it here and everything using it follows.",
        ));
    body = body.child(
        row()
            .key("style-create-row")
            .gap(6.0)
            .items_center()
            .w_full()
            .child(
                el().grow(1.0)
                    .min_w(0.0)
                    .child(field(
                        p,
                        "style-name",
                        "New style name",
                        "Name, e.g. Brand outline",
                        &s.components_panel.new_style_name,
                        None,
                    ))
                    .on_edit(|s: &mut AppState| &mut s.components_panel.new_style_name)
                    .on_submit(|s: &mut AppState, _| s.define_named_style_from_panel()),
            )
            .child(
                button(p, "Save selection as style", false)
                    .key("style-define")
                    .on_press(|s: &mut AppState| s.define_named_style_from_panel()),
            ),
    );
    if document.named_styles.is_empty() {
        body = body.child(small(p, "No named styles yet."));
    }
    for style in document.named_styles.clone() {
        body = body.child(style_row(s, p, &style));
    }
    let has_ref = s.selected.iter().any(|id| {
        document
            .elements
            .iter()
            .any(|e| &e.id == id && e.style_ref.is_some())
    });
    if has_ref {
        body = body.child(
            button(p, "Remove style link from selection", false)
                .key("style-clear-selection")
                .on_press(|s: &mut AppState| s.clear_style_ref_of_selection()),
        );
    }
    body
}

fn style_row(s: &AppState, p: &Palette, style: &components::NamedStyle) -> El {
    let document = &s.store.document;
    let mut summary: Vec<String> = Vec::new();
    if let Some(v) = &style.stroke {
        summary.push(format!("stroke {v}"));
    }
    if let Some(v) = &style.fill {
        summary.push(format!("fill {v}"));
    }
    if let Some(v) = &style.text_color {
        summary.push(format!("text {v}"));
    }
    if let Some(w) = style.stroke_width {
        summary.push(format!("width {w}"));
    }
    let stroke_resolved = style
        .stroke
        .as_deref()
        .and_then(|v| components::resolve_color(document, v).ok());
    let fill_resolved = style
        .fill
        .as_deref()
        .and_then(|v| components::resolve_color(document, v).ok());
    let id_apply = style.id.clone();
    let id_update = style.id.clone();
    let id_delete = style.id.clone();
    col()
        .key(format!("style-{}", style.id))
        .gap(4.0)
        .w_full()
        .padding(p.sp(8.0).max(6.0))
        .radius(p.sp(8.0).max(6.0))
        .fill(p.wash)
        .child(
            row()
                .key(format!("style-head-{}", style.id))
                .gap(6.0)
                .items_center()
                .w_full()
                .child(swatch(
                    p,
                    &format!("style-stroke-{}", style.id),
                    stroke_resolved.as_deref(),
                ))
                .child(swatch(
                    p,
                    &format!("style-fill-{}", style.id),
                    fill_resolved.as_deref(),
                ))
                .child(
                    text(style.name.clone())
                        .font(p.font_body())
                        .color(p.ink)
                        .truncate(),
                )
                .child(el().grow(1.0)),
        )
        .child(small(
            p,
            if summary.is_empty() {
                "no fields set".to_string()
            } else {
                summary.join(" · ")
            },
        ))
        .child(
            row()
                .key(format!("style-buttons-{}", style.id))
                .gap(6.0)
                .w_full()
                .child(
                    button(p, "Apply to selection", false)
                        .key(format!("style-apply-{}", style.id))
                        .on_press(move |s: &mut AppState| {
                            s.apply_named_style_to_selection(&id_apply)
                        }),
                )
                .child(
                    button(p, "Update from selection", false)
                        .key(format!("style-update-{}", style.id))
                        .on_press(move |s: &mut AppState| {
                            s.update_named_style_from_selection(&id_update)
                        }),
                )
                .child(
                    button(p, "Delete", false)
                        .key(format!("style-delete-{}", style.id))
                        .on_press(move |s: &mut AppState| s.remove_named_style_ui(&id_delete)),
                ),
        )
}

/// Sharing the library: export the kit (and its media) to a file the project
/// keeps, and import one back through the preview above.
fn library_section(s: &AppState, p: &Palette) -> El {
    let document = &s.store.document;
    let mut body = col()
        .key("components-library")
        .gap(6.0)
        .w_full()
        .child(section_label(p, "SHARED LIBRARY"))
        .child(note(
            p,
            "Export a library file for the project (media travels beside it in a .assets folder), or import one. Imports preview first and change nothing until confirmed.",
        ));
    body = body.child(
        row()
            .key("library-actions")
            .gap(6.0)
            .w_full()
            .child(
                button(p, "Import library…", false)
                    .key("library-import")
                    .on_press(|s: &mut AppState, tx: &mut rune::Tx| {
                        s.choose_component_library_import(tx)
                    }),
            )
            .child(
                button(p, "Export whole library…", false)
                    .key("library-export-all")
                    .on_press(|s: &mut AppState, tx: &mut rune::Tx| {
                        s.export_component_library(tx, true, Vec::new())
                    }),
            ),
    );
    if let Some(id) = &s.components_panel.selected_master
        && let Some(master) = components::master(document, id)
    {
        let export_id = id.clone();
        body = body.child(
            row().key("library-export-selected").gap(6.0).child(
                button(p, format!("Export {}…", master.name), false)
                    .key("library-export-selected-button")
                    .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                        s.export_component_library(tx, false, vec![export_id.clone()])
                    }),
            ),
        );
    }
    body
}

/// A master's template elements scaled to fit the preview box, drawn with the
/// document renderer (as stamps preview theirs).
fn master_preview(p: &Palette, elements: &[Element], assets: &Assets, key: String) -> El {
    let mut document = Document {
        elements: elements.to_vec(),
        ..Document::default()
    };
    let mut viewport = Viewport::default();
    if let Some(b) = geometry::content_bounds(&document, |_| true) {
        let width = (b[2] - b[0]).max(1.0);
        let height = (b[3] - b[1]).max(1.0);
        let zoom = ((PREVIEW[0] - 8.0) / width)
            .min((PREVIEW[1] - 8.0) / height)
            .min(2.0);
        viewport.zoom = zoom;
        viewport.pan_x = 4.0 - b[0] * zoom;
        viewport.pan_y = 4.0 - b[1] * zoom;
    }
    document.viewport = viewport.clone();
    let context = RenderContext::new(&viewport, PREVIEW, p.dark, assets);
    let layer = render::document(
        el().key(key)
            .absolute(0.0, 0.0)
            .size(PREVIEW[0], PREVIEW[1]),
        &document,
        &context,
    );
    el().size(PREVIEW[0], PREVIEW[1])
        .radius(6.0)
        .fill(p.panel)
        .border(1.0, p.border)
        .child(layer)
}
#[cfg(test)]
mod tests {
    use crate::app::tests::state;
    use crate::app::{AppState, Popover};
    use crate::scene::Element;
    use rune::{Env, Runtime};

    fn rt_sized(s: AppState, w: f32, h: f32) -> Runtime<AppState> {
        let mut rt = Runtime::new(
            s,
            super::super::view,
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

    fn widget_state() -> (AppState, String) {
        let mut s = state();
        let mut bg = Element::new("rect", 180.0, 124.0);
        bg.id = "bg".into();
        let mut txt = Element::new("text", 180.0, 124.0);
        txt.id = "txt".into();
        txt.label = Some("Save".into());
        s.store.document.elements.push(bg);
        s.store.document.elements.push(txt);
        s.selected = vec!["bg".into(), "txt".into()];
        s.create_component_from_selection_named("Widget");
        let id = s.store.document.components[0].id.clone();
        (s, id)
    }

    #[test]
    fn the_panel_opens_from_insert_inserts_an_instance_and_detaches_it() {
        let (s, master_id) = widget_state();
        let mut rt = rt_sized(s, 1400.0, 1600.0);
        assert!(!has(&rt, "components-panel"));
        click(&mut rt, "diagram-menu-trigger");
        click(&mut rt, "insert-components");
        assert_eq!(rt.state.popover, Some(Popover::Components));
        assert!(has(&rt, "components-panel"));
        assert!(has(&rt, "components-masters"));
        assert!(has(&rt, &format!("master-insert-{master_id}")));
        assert!(has(&rt, "components-tokens"));
        assert!(has(&rt, "components-styles"));
        assert!(has(&rt, "components-library"));
        // The instance made by creating the component is selected: its section shows.
        assert!(has(&rt, "components-instance"));
        let before = rt.state.store.document.elements.len();
        click(&mut rt, &format!("master-insert-{master_id}"));
        assert!(rt.state.store.document.elements.len() > before);
        assert!(rt.state.has_selected_instance());
        click(&mut rt, "instance-detach");
        assert!(!rt.state.has_selected_instance());
        assert!(rt.state.error.is_none(), "{:?}", rt.state.error);
    }

    #[test]
    fn the_panel_fits_a_narrow_window() {
        let (mut s, _master_id) = widget_state();
        s.open_components_library();
        let rt = rt_sized(s, 700.0, 900.0);
        let rect = rect_of(&rt, "components-panel");
        assert!(rect[0] >= 0.0 && rect[0] + rect[2] <= 700.0, "{rect:?}");
        assert!(rect[1] >= 0.0 && rect[1] + rect[3] <= 900.0, "{rect:?}");
    }
}
