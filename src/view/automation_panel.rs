//! The Automation panel on the right: a script editor with scopes, console and session
//! variables, and a searchable recipe gallery with a validated parameter form. Mirrors
//! the Ask AI panel's layout; the run/proposal logic lives in app/automation.rs.
use super::{Palette, button, panel, small, title};
use crate::app::automation::{FieldState, ParamState};
use crate::app::{AppState, AutomationScope, AutomationTab};
use crate::recipes::ParamKind;
use rune::{El, Key, col, el, row, text, text_input};

pub(super) const PANEL_W: f32 = 380.0;

pub(super) fn panel_width(w: f32, scale: f32) -> f32 {
    (PANEL_W * scale)
        .round()
        .clamp(258.0, PANEL_W)
        .min((w - 24.0).max(220.0))
}

/// One text field in a wash scroll box (the AI prompt's shape, parameterised).
#[allow(clippy::too_many_arguments)]
fn text_field(
    p: &Palette,
    edit: &rune::TextEdit,
    key: &str,
    label: &str,
    placeholder: &str,
    min_h: f32,
    max_h: f32,
    mono: bool,
) -> El {
    let style = if mono {
        rune::tok::TextStyle::new((12.5 * p.scale).max(10.0), 400.0).mono()
    } else {
        p.font_body()
    };
    col()
        .key(format!("{key}-scroll"))
        .w_full()
        .min_h(min_h)
        .max_h(max_h)
        .radius(p.sp(8.0).max(6.0))
        .fill(p.wash)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .child(
            text_input(edit, style)
                .key(key.to_owned())
                .label(label.to_owned())
                .on_input_key(close_on_escape)
                .placeholder(placeholder.to_owned(), p.muted)
                .caret(p.accent, p.accent.alpha(0.3))
                .color(p.ink)
                .w_full()
                .min_h(min_h)
                .padding(p.sp(10.0).max(7.0))
                .reveal_caret_on_focus(true),
        )
}

/// Escape closes the panel from inside any of its fields.
fn close_on_escape(s: &mut AppState, ev: &rune::KeyEvent, _tx: &mut rune::Tx) -> bool {
    if !matches!(ev.key, Key::Escape) {
        return false;
    }
    s.close_automation_panel();
    true
}

/// Mounts the panel on the root when it is open; returns the root unchanged otherwise.
pub(super) fn panel_view(
    root: El,
    s: &AppState,
    w: f32,
    h: f32,
    minimap_shown: bool,
    p: &Palette,
) -> El {
    if !s.automation.open {
        return root;
    }
    let panel_w = panel_width(w, p.scale);
    let pad = p.sp(14.0).max(10.0);
    let gap = p.sp(10.0).max(6.0);
    let small_gap = p.sp(8.0).max(4.0);

    let header = row()
        .key("automation-header")
        .gap(small_gap)
        .w_full()
        .items_start()
        .child(
            col()
                .gap(2.0)
                .grow(1.0)
                .child(small(p, "CRTALO  /  AUTOMATION"))
                .child(title(p, "Automation")),
        )
        .child(
            button(p, "×", false)
                .key("automation-close")
                .on_press(|s: &mut AppState| s.close_automation_panel()),
        );

    // Scope chips: what a run may touch, on the same claim Ask AI takes.
    let mut scopes = row()
        .key("automation-scopes")
        .gap(p.sp(6.0).max(4.0))
        .flex_wrap();
    for (choice, key) in [
        (AutomationScope::Auto, "automation-scope-auto"),
        (AutomationScope::Selection, "automation-scope-selection"),
        (AutomationScope::Region, "automation-scope-region"),
        (AutomationScope::Whole, "automation-scope-whole"),
    ] {
        scopes = scopes.child(
            button(p, choice.label(), s.automation.scope == choice)
                .key(key)
                .on_press(move |s: &mut AppState| s.automation.scope = choice),
        );
    }
    let scope_line = match s.automation.scope {
        AutomationScope::Auto => match s.scope_name() {
            Some(name) if s.region.is_some() => format!("{name} · runs stay inside it"),
            Some(name) => format!("{name} · plus room around it"),
            None => "Whole canvas".to_owned(),
        },
        AutomationScope::Selection => {
            if s.selected.is_empty() {
                "Nothing selected — select first, or choose Whole".to_owned()
            } else {
                format!(
                    "Selection · {} objects · plus room around it",
                    s.selected.len()
                )
            }
        }
        AutomationScope::Region => match s.scope_name() {
            Some(name) => format!("{name} · runs stay inside it"),
            None => "No region marked — drag one with the Region tool".to_owned(),
        },
        AutomationScope::Whole => "Whole canvas".to_owned(),
    };
    let scripting_line = if s.automation_scripting_on() {
        "Free scripts on here (this editor: CRTALO_SCRIPT=1). Recipes run by Preview either way."
    } else {
        "Free scripts off here — relaunch with CRTALO_SCRIPT=1 crtalo. Recipes still run by Preview."
    };

    let tabs = row()
        .key("automation-tabs")
        .gap(small_gap)
        .w_full()
        .child(
            button(p, "Script", s.automation.tab == AutomationTab::Script)
                .key("automation-tab-script")
                .on_press(|s: &mut AppState| {
                    s.automation.tab = AutomationTab::Script;
                    s.automation.script.focused = true;
                }),
        )
        .child(
            button(p, "Recipes", s.automation.tab == AutomationTab::Recipes)
                .key("automation-tab-recipes")
                .on_press(|s: &mut AppState| {
                    s.automation.tab = AutomationTab::Recipes;
                    s.automation.script.focused = false;
                }),
        );

    let mut body = col()
        .key("automation-panel-body")
        .gap(gap)
        .w_full()
        .child(header)
        .child(scopes)
        .child(
            small(p, scope_line)
                .key("automation-scope-line")
                .w_full()
                .wrap(),
        )
        .child(small(p, scripting_line).w_full().wrap())
        .child(tabs)
        // The outcome (running/proposal/console) sits under the tabs so Apply and
        // Discard are in view the moment a run finishes, at any panel height.
        .child(outcome_section(s, p));
    body = match s.automation.tab {
        AutomationTab::Script => body.child(script_section(s, p)),
        AutomationTab::Recipes => body.child(recipes_section(s, p)),
    };

    let x = (w - panel_w - 20.0).max(8.0);
    let top_y = if super::toolbar::placement(w).y >= 60.0 {
        130.0
    } else if s.updates.restart_needed() {
        126.0
    } else {
        78.0
    };
    let bottom_reserve = if minimap_shown {
        20.0 + super::minimap::MINIMAP_H + 12.0
    } else {
        20.0 + 44.0 + 12.0
    };
    let max_h = (h - top_y - bottom_reserve).max(120.0);
    let scroll = col()
        .key("automation-panel-scroll")
        .w_full()
        .shrink()
        .min_h(0.0)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .child(body);
    root.child(
        panel(p)
            .key("automation-panel")
            .absolute(x, top_y)
            .w(panel_w)
            .max_h(max_h)
            .padding(pad)
            .child(scroll),
    )
}

/// The Script page: editor, Run controls, session variables/library, save-as-recipe.
fn script_section(s: &AppState, p: &Palette) -> El {
    let editor = text_field(
        p,
        &s.automation.script,
        "automation-script-input",
        "Automation script (PsychoScript)",
        "canvas.shapes({ shapes: [{ id: 'box', kind: 'rect', at: [40, 40], box: [160, 80], label: 'Hi' }] })",
        (110.0 * p.scale).round().max(72.0),
        (210.0 * p.scale).round().max(110.0),
        true,
    )
    .on_edit(|s: &mut AppState| &mut s.automation.script)
    .return_inserts_newline(true)
    .on_submit(|s: &mut AppState, _tx| s.run_automation_script());

    let memory = if s.automation.memory_keys.is_empty() {
        "No variables yet — memory.set('name', value) leaves them here.".to_owned()
    } else {
        format!(
            "Variables (memory): {}",
            s.automation.memory_keys.join(", ")
        )
    };
    let library = text_field(
        p,
        &s.automation.library,
        "automation-library-input",
        "Session library — helpers run before each script",
        "function step(i) { return { id: 'step' + i, kind: 'rect', at: [40 + i * 220, 40], box: [160, 48] } }",
        (44.0 * p.scale).round().max(36.0),
        (96.0 * p.scale).round().max(64.0),
        true,
    )
    .on_edit(|s: &mut AppState| &mut s.automation.library);

    col()
        .key("automation-script-section")
        .gap(p.sp(8.0).max(4.0))
        .w_full()
        .child(editor)
        .child(
            row()
                .gap(p.sp(8.0).max(4.0))
                .flex_wrap()
                .child(
                    button(p, "Run  ⌃↵", true)
                        .key("automation-run")
                        .on_press(|s: &mut AppState| s.run_automation_script()),
                )
                .child(
                    button(p, "Run selection", false)
                        .key("automation-run-selection")
                        .on_press(|s: &mut AppState| s.run_automation_selection()),
                ),
        )
        .child(super::muted_wrap(
            p,
            "Ctrl+Enter runs the whole script; Enter is a newline. A run previews on the canvas first.",
        ))
        .child(small(p, "SESSION — VARIABLES & LIBRARY").key("automation-session"))
        .child(small(p, memory).w_full().wrap())
        .child(library)
        .child(
            row().gap(p.sp(8.0).max(4.0)).flex_wrap().child(
                button(p, "Clear session", false)
                    .key("automation-clear-session")
                    .on_press(|s: &mut AppState| s.clear_automation_session()),
            ),
        )
        .child(small(p, "SAVE THIS SCRIPT AS A RECIPE"))
        .child(
            text_field(
                p,
                &s.automation.recipe_title,
                "automation-recipe-title-input",
                "Recipe title",
                "My steps",
                30.0,
                44.0,
                false,
            )
            .on_edit(|s: &mut AppState| &mut s.automation.recipe_title),
        )
        .child(
            row().gap(p.sp(8.0).max(4.0)).flex_wrap().child(
                button(p, "Save as recipe", false)
                    .key("automation-save-recipe")
                    .on_press(|s: &mut AppState| s.save_automation_script_as_recipe()),
            ),
        )
}

/// The Recipes page: search, gallery rows with thumbnail tiles, and the selected
/// recipe's parameter form and Preview controls.
fn recipes_section(s: &AppState, p: &Palette) -> El {
    let mut list = col()
        .key("automation-recipes-list")
        .gap(p.sp(6.0).max(4.0))
        .w_full();
    let visible = s.visible_recipe_ids();
    if visible.is_empty() {
        list = list.child(super::muted_wrap(
            p,
            "No recipes match. Clear the search to see all.",
        ));
    }
    for id in &visible {
        if let Some(def) = s.automation.recipes.iter().find(|d| &d.id == id) {
            list = list.child(recipe_row(s, def, p));
        }
    }

    let mut section = col()
        .key("automation-recipes-section")
        .gap(p.sp(8.0).max(4.0))
        .w_full()
        .child(
            text_field(
                p,
                &s.automation.recipe_search,
                "automation-recipe-search-input",
                "Search recipes",
                "Search title, category, description…",
                30.0,
                44.0,
                false,
            )
            .on_edit(|s: &mut AppState| &mut s.automation.recipe_search),
        )
        .child(list);
    for warning in &s.automation.recipe_warnings {
        section = section.child(
            text(warning.clone())
                .font(p.font_label())
                .color(p.accent)
                .key("automation-recipe-warning")
                .w_full()
                .wrap(),
        );
    }
    if let Some(def) = s.automation.selected_recipe_def() {
        section = section.child(recipe_detail(s, &def, p));
    }
    section
}

/// One gallery row: a thumbnail tile drawn from the recipe's bundled SVG colours,
/// its title and category/source. Clicking selects it for the parameter form.
fn recipe_row(s: &AppState, def: &crate::recipes::RecipeDefinition, p: &Palette) -> El {
    let id = def.id.clone();
    let selected = s.automation.selected_recipe.as_deref() == Some(def.id.as_str());
    row()
        .key(format!("automation-recipe-{}", def.id))
        .w_full()
        .gap(p.sp(8.0).max(5.0))
        .items_center()
        .px(p.sp(7.0).max(5.0))
        .py(p.sp(6.0).max(4.0))
        .radius(p.sp(8.0).max(6.0))
        .fill(if selected {
            p.accent.alpha(0.14)
        } else {
            p.wash
        })
        .role("button")
        .label(def.title.clone())
        .focusable(true)
        .on_press(move |s: &mut AppState| s.select_recipe(&id))
        .child(thumb_tile(def, p, 56.0, 38.0))
        .child(
            col()
                .grow(1.0)
                .gap(2.0)
                .child(
                    text(def.title.clone())
                        .font(p.font_body())
                        .color(p.ink)
                        .truncate(),
                )
                .child(small(
                    p,
                    format!(
                        "{} · {}",
                        if def.category.is_empty() {
                            "Recipe"
                        } else {
                            &def.category
                        },
                        def.source.name()
                    ),
                )),
        )
}

/// A recipe thumbnail tile: bars in the bundled thumbnail SVG's own fill colours
/// (first the paper, then the accent shapes), or a title initial for user recipes
/// saved without one. It never runs the recipe.
fn thumb_tile(def: &crate::recipes::RecipeDefinition, p: &Palette, w: f32, h: f32) -> El {
    let colors = def
        .thumbnail_svg
        .as_deref()
        .map(crate::app::automation::thumb_colors)
        .unwrap_or_default();
    let mut tile = el()
        .w(w)
        .h(h)
        .radius(6.0)
        .fill(p.panel)
        .border(1.0, p.border)
        .clip_soft(0.0);
    if colors.is_empty() {
        let initial = def.title.chars().next().unwrap_or('?').to_string();
        tile = tile
            .center()
            .child(text(initial).font(p.font_heading()).color(p.accent));
    } else {
        let mut bars = col().w_full().h_full();
        let bar_h = (h / 3.0).max(4.0);
        for color in colors.iter().take(3) {
            let fill = rune::color::hex(color).unwrap_or(p.wash);
            bars = bars.child(el().w_full().h(bar_h).fill(fill));
        }
        tile = tile.child(bars);
    }
    tile
}

/// The selected recipe: description, its parameter form, its problems, and buttons.
fn recipe_detail(s: &AppState, def: &crate::recipes::RecipeDefinition, p: &Palette) -> El {
    let mut detail = col()
        .key(format!("automation-recipe-detail-{}", def.id))
        .gap(p.sp(8.0).max(4.0))
        .w_full()
        .child(title(p, def.title.clone()))
        .child(small(
            p,
            format!("{} · {}", def.category, def.source.name()),
        ));
    if !def.description.is_empty() {
        detail = detail.child(small(p, def.description.clone()).w_full().wrap());
    }
    if let Some(form) = &s.automation.form
        && form.recipe_id == def.id
    {
        for (index, _param) in def.params.iter().enumerate() {
            if let Some(state) = form.values.get(index) {
                detail = detail.child(param_field(s, def, index, state, p));
            }
        }
        if def.id == "selected-table-to-linked-chart" {
            detail = detail.child(
                row().gap(p.sp(8.0).max(4.0)).flex_wrap().child(
                    button(p, "Use selected table", false)
                        .key("automation-recipe-use-table")
                        .on_press(|s: &mut AppState| s.prefill_linked_table()),
                ),
            );
        }
    }
    for problem in &s.automation.form_errors {
        detail = detail.child(
            text(problem.clone())
                .font(p.font_body())
                .color(p.accent)
                .key("automation-form-error")
                .w_full()
                .wrap(),
        );
    }
    let mut actions = row()
        .gap(p.sp(8.0).max(4.0))
        .flex_wrap()
        .child(
            button(p, "Preview on canvas", true)
                .key("automation-recipe-run")
                .on_press(|s: &mut AppState| s.run_automation_recipe()),
        )
        .child(
            button(p, "Load code in editor", false)
                .key("automation-recipe-load")
                .on_press(|s: &mut AppState| s.load_selected_recipe_into_editor()),
        );
    if def.source == crate::recipes::RecipeSource::User {
        actions = actions.child(
            button(p, "Delete recipe", false)
                .key("automation-recipe-delete")
                .on_press(|s: &mut AppState| s.delete_selected_recipe()),
        );
    }
    detail.child(actions)
}

/// One parameter's form control, by its kind. Labels come from the recipe definition.
fn param_field(
    _s: &AppState,
    def: &crate::recipes::RecipeDefinition,
    index: usize,
    state: &ParamState,
    p: &Palette,
) -> El {
    let param = &def.params[index];
    let label = if param.label.is_empty() {
        param.name.clone()
    } else {
        param.label.clone()
    };
    let key = format!("automation-param-{}", param.name);
    let mut body = col()
        .key(format!("{key}-field"))
        .gap(p.sp(4.0).max(2.0))
        .w_full()
        .child(small(p, label.clone()));
    if !param.help.is_empty() {
        body = body.child(small(p, param.help.clone()).w_full().wrap());
    }
    match (param.kind, state) {
        (ParamKind::Boolean, ParamState::Bool(on)) => {
            body = body.child(
                button(p, if *on { "On" } else { "Off" }, *on)
                    .key(key.clone())
                    .on_press(move |s: &mut AppState| s.toggle_recipe_bool(index)),
            );
        }
        (ParamKind::Select, ParamState::Choice(choice)) => {
            let mut options = row().gap(p.sp(6.0).max(4.0)).flex_wrap();
            for option in &param.options {
                let value = option.clone();
                let option_key = format!("{key}-{option}");
                options = options.child(
                    button(p, option.clone(), choice == option)
                        .key(option_key)
                        .on_press(move |s: &mut AppState| {
                            s.set_recipe_choice(index, value.clone())
                        }),
                );
            }
            body = body.child(options);
        }
        (ParamKind::StringList, ParamState::List(items)) => {
            for (item_index, item) in items.iter().enumerate() {
                let item_key = format!("{key}-{item_index}");
                body = body.child(
                    row()
                        .gap(p.sp(6.0).max(4.0))
                        .w_full()
                        .items_center()
                        .child(
                            text_field(
                                p,
                                item,
                                &item_key,
                                "List item",
                                "One line…",
                                28.0,
                                40.0,
                                false,
                            )
                            .grow(1.0)
                            .on_edit(move |s: &mut AppState| {
                                s.recipe_list_text_mut(index, item_index)
                            }),
                        )
                        .child(
                            button(p, "×", false)
                                .key(format!("{item_key}-remove"))
                                .on_press(move |s: &mut AppState| {
                                    s.remove_recipe_list_item(index, item_index)
                                }),
                        ),
                );
            }
            body = body.child(
                button(p, "Add line", false)
                    .key(format!("{key}-add"))
                    .on_press(move |s: &mut AppState| s.add_recipe_list_item(index)),
            );
        }
        (ParamKind::ObjectList, ParamState::Objects(items)) => {
            for (item_index, item) in items.iter().enumerate() {
                let mut group = col()
                    .key(format!("{key}-item-{item_index}"))
                    .gap(p.sp(4.0).max(2.0))
                    .w_full()
                    .px(p.sp(8.0).max(5.0))
                    .py(p.sp(6.0).max(4.0))
                    .radius(p.sp(8.0).max(6.0))
                    .fill(p.wash)
                    .child(
                        row()
                            .w_full()
                            .items_center()
                            .child(small(p, format!("Item {}", item_index + 1)).grow(1.0))
                            .child(
                                button(p, "Remove", false)
                                    .key(format!("{key}-{item_index}-remove"))
                                    .on_press(move |s: &mut AppState| {
                                        s.remove_recipe_object_item(index, item_index)
                                    }),
                            ),
                    );
                for (field_index, field_def) in param.item_fields.iter().enumerate() {
                    if let Some(field_state) = item.get(field_index) {
                        group = group.child(object_field_row(
                            def,
                            index,
                            item_index,
                            field_index,
                            field_def,
                            field_state,
                            p,
                        ));
                    }
                }
                body = body.child(group);
            }
            body = body.child(
                button(p, "Add item", false)
                    .key(format!("{key}-add"))
                    .on_press(move |s: &mut AppState| s.add_recipe_object_item(index)),
            );
        }
        (ParamKind::Color, ParamState::Text(edit)) => {
            let fill = rune::color::hex(&edit.text).unwrap_or(p.wash);
            body = body.child(
                row()
                    .gap(p.sp(8.0).max(5.0))
                    .w_full()
                    .items_center()
                    .child(
                        text_field(p, edit, &key, &label, "#rrggbb", 28.0, 40.0, true)
                            .grow(1.0)
                            .on_edit(move |s: &mut AppState| s.recipe_text_mut(index)),
                    )
                    .child(
                        el().key(format!("{key}-swatch"))
                            .w(22.0)
                            .h(22.0)
                            .radius(5.0)
                            .fill(fill)
                            .border(1.0, p.border),
                    ),
            );
        }
        (ParamKind::Textarea | ParamKind::Csv, ParamState::Text(edit)) => {
            body = body.child(
                text_field(
                    p,
                    edit,
                    &key,
                    &label,
                    "…",
                    56.0,
                    110.0,
                    param.kind == ParamKind::Csv,
                )
                .on_edit(move |s: &mut AppState| s.recipe_text_mut(index)),
            );
        }
        (_, ParamState::Text(edit)) => {
            use crate::recipes::ParamKind as K;
            let mono = matches!(param.kind, K::Color);
            body = body.child(
                text_field(p, edit, &key, &label, "…", 28.0, 40.0, mono)
                    .on_edit(move |s: &mut AppState| s.recipe_text_mut(index)),
            );
        }
        (_, ParamState::Bool(on)) => {
            body = body.child(
                button(p, if *on { "On" } else { "Off" }, *on)
                    .key(key.clone())
                    .on_press(move |s: &mut AppState| s.toggle_recipe_bool(index)),
            );
        }
        (_, ParamState::Choice(choice)) => {
            let mut options = row().gap(p.sp(6.0).max(4.0)).flex_wrap();
            for option in &param.options {
                let value = option.clone();
                options = options.child(
                    button(p, option.clone(), choice == option)
                        .key(format!("{key}-{option}"))
                        .on_press(move |s: &mut AppState| {
                            s.set_recipe_choice(index, value.clone())
                        }),
                );
            }
            body = body.child(options);
        }
        (_, ParamState::List(_)) | (_, ParamState::Objects(_)) => {
            body = body.child(super::muted_wrap(
                p,
                "This parameter is edited as a list in the panel.",
            ));
        }
    }
    body
}

/// One object-list item field: label plus the control for its kind.
fn object_field_row(
    def: &crate::recipes::RecipeDefinition,
    param: usize,
    item: usize,
    field: usize,
    field_def: &crate::recipes::FieldDef,
    state: &FieldState,
    p: &Palette,
) -> El {
    let label = if field_def.label.is_empty() {
        field_def.name.clone()
    } else {
        field_def.label.clone()
    };
    let name = &def.params[param].name;
    let key = format!("automation-param-{name}-{item}-{}", field_def.name);
    let mut body = col()
        .gap(p.sp(3.0).max(2.0))
        .w_full()
        .child(small(p, label.clone()));
    match (field_def.kind, state) {
        (ParamKind::Boolean, FieldState::Bool(on)) => {
            body = body.child(
                button(p, if *on { "On" } else { "Off" }, *on)
                    .key(key)
                    .on_press(move |s: &mut AppState| {
                        s.toggle_recipe_object_bool(param, item, field)
                    }),
            );
        }
        (ParamKind::Select, FieldState::Choice(choice)) => {
            let mut options = row().gap(p.sp(6.0).max(4.0)).flex_wrap();
            for option in &field_def.options {
                let value = option.clone();
                options = options.child(
                    button(p, option.clone(), choice == option)
                        .key(format!("{key}-{option}"))
                        .on_press(move |s: &mut AppState| {
                            s.set_recipe_object_choice(param, item, field, value.clone())
                        }),
                );
            }
            body = body.child(options);
        }
        (_, FieldState::Text(edit)) => {
            let tall = field_def.kind == ParamKind::Textarea;
            body = body.child(
                text_field(
                    p,
                    edit,
                    &key,
                    &label,
                    "…",
                    if tall { 48.0 } else { 28.0 },
                    if tall { 90.0 } else { 40.0 },
                    false,
                )
                .on_edit(move |s: &mut AppState| s.recipe_object_text_mut(param, item, field)),
            );
        }
        (_, FieldState::Bool(on)) => {
            body = body.child(
                button(p, if *on { "On" } else { "Off" }, *on)
                    .key(key)
                    .on_press(move |s: &mut AppState| {
                        s.toggle_recipe_object_bool(param, item, field)
                    }),
            );
        }
        (_, FieldState::Choice(choice)) => {
            let mut options = row().gap(p.sp(6.0).max(4.0)).flex_wrap();
            for option in &field_def.options {
                let value = option.clone();
                options = options.child(
                    button(p, option.clone(), choice == option)
                        .key(format!("{key}-{option}"))
                        .on_press(move |s: &mut AppState| {
                            s.set_recipe_object_choice(param, item, field, value.clone())
                        }),
                );
            }
            body = body.child(options);
        }
    }
    body
}

/// The shared outcome strip under both pages: running state, the pending proposal's
/// Apply/Discard, the applied Undo, and the console.
fn outcome_section(s: &AppState, p: &Palette) -> El {
    let mut section = col()
        .key("automation-outcome")
        .gap(p.sp(8.0).max(4.0))
        .w_full();

    if s.automation.running.is_some() {
        section = section.child(
            row()
                .key("automation-running")
                .gap(p.sp(8.0).max(4.0))
                .w_full()
                .items_center()
                .child(super::muted_wrap(p, "Running… (the canvas stays responsive)").grow(1.0))
                .child(
                    button(p, "Cancel", false)
                        .key("automation-cancel-run")
                        .on_press(|s: &mut AppState| s.cancel_automation_run()),
                ),
        );
    }

    if let Some(proposal) = &s.automation.proposal {
        let mut card = col()
            .key("automation-proposal")
            .gap(p.sp(6.0).max(4.0))
            .w_full()
            .px(p.sp(10.0).max(7.0))
            .py(p.sp(8.0).max(6.0))
            .radius(p.sp(8.0).max(6.0))
            .fill(p.accent.alpha(0.12))
            .border(1.0, p.accent.alpha(0.55))
            .child(small(p, "PREVIEW ON CANVAS — NOT APPLIED YET"))
            .child(small(p, proposal.label.clone()))
            .child(
                small(
                    p,
                    format!(
                        "{} change{} · Apply lands it as one undo step; Discard throws it away.",
                        proposal.changed_count(),
                        if proposal.changed_count() == 1 {
                            ""
                        } else {
                            "s"
                        }
                    ),
                )
                .w_full()
                .wrap(),
            );
        if let Some(block) = s.automation_apply_block() {
            card = card.child(
                text(block)
                    .font(p.font_body())
                    .color(p.accent)
                    .key("automation-stale")
                    .w_full()
                    .wrap(),
            );
        }
        section = section.child(
            card.child(
                row()
                    .gap(p.sp(8.0).max(4.0))
                    .flex_wrap()
                    .child(
                        button(p, "Apply", true)
                            .key("automation-apply")
                            .on_press(|s: &mut AppState| s.apply_automation_proposal()),
                    )
                    .child(
                        button(p, "Discard", false)
                            .key("automation-discard")
                            .on_press(|s: &mut AppState| s.discard_automation_proposal()),
                    ),
            ),
        );
    }

    if s.automation.applied {
        section = section.child(
            row()
                .key("automation-applied")
                .gap(p.sp(8.0).max(4.0))
                .w_full()
                .items_center()
                .child(small(p, "Applied as one step.").grow(1.0))
                .child(
                    button(p, "Undo", false)
                        .key("automation-undo")
                        .on_press(|s: &mut AppState| s.undo_automation_apply()),
                ),
        );
    }

    let mut console = col()
        .key("automation-console")
        .gap(2.0)
        .w_full()
        .child(small(p, "CONSOLE"));
    if s.automation.console.is_empty() {
        console = console.child(super::muted_wrap(
            p,
            "Nothing yet — Run leaves its console.log lines here.",
        ));
    } else {
        let start = s.automation.console.len().saturating_sub(12);
        for line in &s.automation.console[start..] {
            console = console.child(small(p, line.clone()).w_full().wrap());
        }
    }
    if let Some(error) = &s.automation.last_error {
        console = console.child(
            text(error.clone())
                .font(p.font_body())
                .color(p.accent)
                .key("automation-error")
                .w_full()
                .wrap(),
        );
    }
    section.child(console)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::state;
    use rune::{Env, Runtime};

    fn rt(s: AppState, w: f32, h: f32) -> Runtime<AppState> {
        let mut rt = Runtime::new(
            s,
            crate::view::view,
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

    #[test]
    fn the_panel_shows_the_editor_scopes_and_run_controls() {
        let mut s = state();
        s.open_automation_panel();
        let rt = rt(s, 1200.0, 800.0);
        for key in [
            "automation-panel",
            "automation-script-input",
            "automation-run",
            "automation-run-selection",
            "automation-scope-auto",
            "automation-scope-selection",
            "automation-scope-region",
            "automation-scope-whole",
            "automation-console",
            "automation-tab-recipes",
        ] {
            assert!(has(&rt, key), "{key} is missing");
        }
        assert!(
            !rt.state.automation.script.text.trim().is_empty(),
            "the seeded example is in the editor"
        );
    }

    #[test]
    fn the_panel_fits_a_small_window() {
        let mut s = state();
        s.open_automation_panel();
        let rt = rt(s, 700.0, 500.0);
        let [x, y, w, h] = rect_of(&rt, "automation-panel");
        assert!(
            x >= 0.0 && x + w <= 701.0,
            "panel {x}..{} escapes a 700 window",
            x + w
        );
        assert!(
            y >= 0.0 && y + h <= 501.0,
            "panel {y}..{} escapes a 500 window",
            y + h
        );
        assert!(has(&rt, "automation-run"));
    }

    #[test]
    fn the_gallery_lists_every_builtin_and_opens_the_parameter_form() {
        let mut s = state();
        s.open_automation_panel();
        let mut rt = rt(s, 1400.0, 2800.0);
        click(&mut rt, "automation-tab-recipes");
        for id in [
            "three-tier-application",
            "event-driven-architecture",
            "salesforce-integration",
            "deployment-diagram",
            "slide-title",
            "slide-comparison",
            "metrics-dashboard",
            "process-walkthrough",
            "csv-to-dashboard",
            "selected-table-to-linked-chart",
            "timeline-from-events",
        ] {
            assert!(
                has(&rt, &format!("automation-recipe-{id}")),
                "{id} row missing"
            );
        }
        click(&mut rt, "automation-recipe-slide-title");
        assert_eq!(
            rt.state.automation.selected_recipe.as_deref(),
            Some("slide-title"),
            "selection took (recipes: {})",
            rt.state.automation.recipes.len()
        );
        assert!(rt.state.automation.form.is_some(), "form built");
        let param_keys: Vec<String> = rt
            .elements()
            .iter()
            .filter_map(|e| e.key.clone())
            .filter(|k| k.contains("automation-param") || k.contains("automation-recipe"))
            .collect();
        for key in [
            "automation-param-title",
            "automation-param-slide_w",
            "automation-recipe-run",
        ] {
            assert!(
                has(&rt, key),
                "{key} missing from the form; present: {param_keys:?}"
            );
        }
    }
}
