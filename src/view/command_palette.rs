//! The command palette modal: a searchable list of every action, Find & replace for the
//! drawing's text, and the templates library, in one card. Ctrl+Shift+P opens it, Ctrl+F opens
//! it in Find mode, Tab moves between modes while it is open. The view only draws state; all
//! decisions live in app/command_palette.rs and app/action_registry.rs.
use super::{Palette, button, panel, small, title};
use crate::app::AppState;
use crate::app::command_palette::PaletteMode;
use crate::app::style_ui::StyleRowKind;
use crate::shortcut_text::shortcut_label;
use rune::tok::type_;
use rune::{Color, El, TextEdit, col, el, row, text, text_input};

pub(super) fn palette(s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    let width = 640.0_f32.min((w - 24.0).max(280.0));
    let mut card = panel(p)
        .key("palette-dialog")
        .w(width)
        .max_h((h - 24.0).max(200.0))
        .padding(p.sp(16.0).max(10.0))
        .gap(p.sp(10.0).max(6.0))
        .role("dialog")
        .label("Command palette");
    card = card
        .child(
            row()
                .w_full()
                .items_center()
                .gap(8.0)
                .child(small(p, "COMMANDS"))
                .child(el().grow(1.0))
                .child(small(p, &*shortcut_label("Ctrl+Shift+P"))),
        )
        .child(
            row()
                .key("palette-tabs")
                .w_full()
                .gap(6.0)
                .child(tab(
                    p,
                    s,
                    PaletteMode::Commands,
                    "palette-tab-commands",
                    PaletteMode::Commands.label(),
                ))
                .child(tab(
                    p,
                    s,
                    PaletteMode::Find,
                    "palette-tab-find",
                    PaletteMode::Find.label(),
                ))
                .child(tab(
                    p,
                    s,
                    PaletteMode::Templates,
                    "palette-tab-templates",
                    PaletteMode::Templates.label(),
                ))
                .child(tab(
                    p,
                    s,
                    PaletteMode::Styles,
                    "palette-tab-styles",
                    PaletteMode::Styles.label(),
                )),
        );
    card = match s.command_palette.mode {
        PaletteMode::Commands => card.child(commands(s, p, h)),
        PaletteMode::Find => card.child(find(s, p, h)),
        PaletteMode::Templates => card.child(templates(s, p, h)),
        PaletteMode::Styles => card.child(styles(s, p, h)),
    };
    if let Some(status) = &s.command_palette.status {
        card = card.child(
            text(status.clone())
                .font(type_::LABEL)
                .color(p.accent)
                .w_full()
                .wrap(),
        );
    }
    card = card.child(small(
        p,
        &*shortcut_label("↑↓ navigate · Enter run · Tab switch · Esc close · Ctrl+F find"),
    ));
    el().key("palette-shade")
        .absolute(0.0, 0.0)
        .size(w, h)
        .fill(Color::BLACK.alpha(0.30))
        .on_press(|s: &mut AppState| s.close_command_palette())
        .child(col().absolute(0.0, 0.0).size(w, h).center().child(card))
}

fn tab(p: &Palette, s: &AppState, mode: PaletteMode, key: &'static str, label: &'static str) -> El {
    let active = s.command_palette.mode == mode;
    button(p, label, active)
        .key(key)
        .h(32.0)
        .on_press(move |s: &mut AppState| s.switch_palette_mode(mode))
}

fn field(
    p: &Palette,
    edit: &TextEdit,
    key: &'static str,
    label: &'static str,
    placeholder: &'static str,
    on_edit: fn(&mut AppState) -> &mut TextEdit,
) -> El {
    text_input(edit, type_::BODY)
        .key(key)
        .label(label)
        .single_line()
        .autofocus()
        .on_edit(on_edit)
        .placeholder(placeholder, p.muted)
        .caret(p.accent, p.wash)
        .color(p.ink)
        .grow(1.0)
        .min_w(0.0)
        .h(38.0)
        .padding(8.0)
        .radius(8.0)
        .fill(p.wash)
}

fn list_max_h(h: f32, p: &Palette) -> f32 {
    // The card's fixed rows (tabs, fields, buttons, hints) take roughly 460 units, so the
    // list gets a third of the window height at most and the whole card still fits.
    (h * 0.34).clamp(p.sp(120.0).max(100.0), 340.0)
}

/// The slice of a list to draw: a window of 'size' rows around the selected one. The palette
/// lists are windowed rather than scrollable because a scroll container first realized with
/// one content does not lay out different rows added later (typing a search swaps the rows);
/// a plain window that follows the selection always realizes, and the keyboard drives it.
fn window_range(total: usize, selected: usize, size: usize) -> (usize, usize) {
    if total == 0 {
        return (0, 0);
    }
    let size = size.min(total);
    let start = selected.saturating_sub(size / 2).min(total - size);
    (start, start + size)
}

/// A bounded home for a windowed result list, sized to the rows actually drawn.
fn list_box(h: f32, p: &Palette, visible_rows: usize, row_h: f32, body: El) -> El {
    let height = ((visible_rows as f32 * row_h) + 8.0).clamp(56.0, list_max_h(h, p));
    col().w_full().h(height).child(body)
}

/// How many rows of `row_h` fit in the list's height budget at this window height.
/// The windowed lists must stop there: their box is height-capped, but a column of
/// taller content draws straight past the cap (and past the card) instead of clipping.
fn fitting_rows(h: f32, p: &Palette, row_h: f32, cap: usize) -> usize {
    let fit = ((list_max_h(h, p) - 8.0) / row_h).floor().max(1.0) as usize;
    fit.min(cap)
}

fn commands(s: &AppState, p: &Palette, h: f32) -> El {
    let rows = s.palette_rows();
    let selected = s.command_palette.selected.min(rows.len().saturating_sub(1));
    let mut body = col().key("palette-list").w_full().padding(4.0).gap(1.0);
    if rows.is_empty() {
        body = body.child(small(p, "No actions match that search."));
    }
    let (from, to) = window_range(rows.len(), selected, fitting_rows(h, p, 34.0, 12));
    for (index, entry) in rows.iter().enumerate().skip(from).take(to - from) {
        let disabled = !entry.enabled();
        let mut line = row()
            .key(format!("palette-action-{}", entry.action.id))
            .w_full()
            .items_center()
            .gap(8.0)
            .px(p.sp(10.0).max(7.0))
            .py(p.sp(7.0).max(5.0))
            .radius(7.0)
            .fill(if index == selected {
                p.wash
            } else {
                Color::TRANSPARENT
            })
            .role("menuitem")
            .label(entry.action.title.clone())
            .focusable(true)
            .child(
                text(entry.action.title.clone())
                    .font(p.font_body())
                    .color(if disabled { p.muted } else { p.ink })
                    .max_lines(1),
            )
            .child(el().grow(1.0));
        if let Some(reason) = &entry.reason {
            line = line.child(small(p, reason.clone()).truncate());
        } else if let Some(shortcut) = &entry.action.shortcut {
            line = line.child(
                row()
                    .px(6.0)
                    .py(1.0)
                    .radius(5.0)
                    .fill(p.wash)
                    .border(1.0, p.border)
                    .child(
                        text(shortcut_label(shortcut).into_owned())
                            .font(rune::tok::TextStyle::new(11.0, 600.0).mono())
                            .color(p.muted)
                            .max_lines(1),
                    ),
            );
        }
        line = line.child(small(p, entry.action.category.clone()));
        line = line.on_press_tx(move |s: &mut AppState, tx| {
            s.command_palette.selected = index;
            s.execute_selected(tx);
        });
        body = body.child(line);
    }
    col()
        .w_full()
        .gap(8.0)
        .child(field(
            p,
            &s.command_palette.query,
            "palette-query",
            "Search commands",
            "Search every action…",
            palette_query_edit,
        ))
        .child(list_box(h, p, to - from, 34.0, body))
}

fn find(s: &AppState, p: &Palette, h: f32) -> El {
    let search = &s.command_palette.search;
    let hits = &s.command_palette.hits;
    let editable = hits.iter().filter(|hit| hit.editable()).count();
    let current = if hits.is_empty() {
        0
    } else {
        s.command_palette.current_hit + 1
    };
    let counts = if search.query.is_empty() {
        "Type to search every label, note, code card and table in this drawing.".to_owned()
    } else if hits.is_empty() {
        format!("No matches for “{}”", search.query)
    } else {
        format!(
            "{} {} · hit {} of {} · {} editable{}",
            hits.len(),
            if hits.len() == 1 { "match" } else { "matches" },
            current,
            hits.len(),
            editable,
            if editable < hits.len() {
                " (locked and in-use text is protected)"
            } else {
                ""
            }
        )
    };
    let mut list = col().key("palette-hits").w_full().padding(4.0).gap(1.0);
    let (from, to) = window_range(
        hits.len(),
        s.command_palette.current_hit,
        fitting_rows(h, p, 36.0, 9),
    );
    for (index, hit) in hits.iter().enumerate().skip(from).take(to - from) {
        let mut line = row()
            .key(format!("palette-hit-{index}-{}", hit.element_id))
            .w_full()
            .items_center()
            .gap(8.0)
            .px(p.sp(10.0).max(7.0))
            .py(p.sp(6.0).max(4.0))
            .radius(7.0)
            .fill(if index == s.command_palette.current_hit {
                p.wash
            } else {
                Color::TRANSPARENT
            })
            .role("menuitem")
            .label(hit.snippet.clone())
            .focusable(true)
            .child(
                text(hit.snippet.clone())
                    .font(p.font_body())
                    .color(p.ink)
                    .max_lines(1),
            )
            .child(el().grow(1.0))
            .child(small(p, hit.field.label()));
        if let Some(reason) = hit.skip_reason() {
            line = line.child(small(p, reason.to_owned()).truncate());
        }
        line = line.on_press(move |s: &mut AppState| {
            s.command_palette.current_hit = index;
            s.jump_to_current_hit();
        });
        list = list.child(line);
    }
    if hits.is_empty() {
        // A hint line stands in while there are no hits, so the list is never empty.
        list = list.child(small(
            p,
            if search.query.is_empty() {
                "No hits yet — type above to search the drawing."
            } else {
                "Try a shorter search, or another scope."
            },
        ));
    }
    col()
        .w_full()
        .gap(8.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(title(p, "Find in drawing")),
        )
        .child(
            field(
                p,
                &s.command_palette.query,
                "palette-find-query",
                "Find",
                "Text to find…",
                palette_find_query_edit,
            ),
        )
        .child(
            field(
                p,
                &s.command_palette.replace,
                "palette-find-replace",
                "Replace with",
                "Replace with…",
                palette_replace_edit,
            ),
        )
        .child(
            row()
                .key("palette-find-options")
                .w_full()
                .gap(6.0)
                .items_center()
                .child(
                    button(p, format!("Scope: {}", search.scope.label()), false)
                        .key("palette-find-scope")
                        .help("Cycle: all drawing, selection, visible, marked region")
                        .on_press(|s: &mut AppState| s.cycle_search_scope()),
                )
                .child(
                    button(p, "Aa case", search.case_sensitive)
                        .key("palette-find-case")
                        .help("Match case exactly")
                        .on_press(|s: &mut AppState| s.toggle_case_sensitive()),
                )
                .child(
                    button(p, "Whole word", search.whole_word)
                        .key("palette-find-whole")
                        .help("Only whole words, not parts of words")
                        .on_press(|s: &mut AppState| s.toggle_whole_word()),
                ),
        )
        .child(small(p, counts))
        .child(list_box(h, p, to - from, 36.0, list))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(
                    button(p, "Previous", false)
                        .key("palette-hit-prev")
                        .grow(1.0)
                        .on_press(|s: &mut AppState| s.step_hit(false)),
                )
                .child(
                    button(p, "Next · Enter", false)
                        .key("palette-hit-next")
                        .grow(1.0)
                        .on_press(|s: &mut AppState| s.step_hit(true)),
                ),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(
                    button(p, "Replace · Alt+Enter", false)
                        .key("palette-replace-one")
                        .grow(1.0)
                        .on_press(|s: &mut AppState| s.replace_current_hit()),
                )
                .child(
                    button(p, "Replace all · Ctrl+Enter", true)
                        .key("palette-replace-all")
                        .grow(1.0)
                        .on_press(|s: &mut AppState| s.replace_all_hits()),
                ),
        )
        .child(small(
            p,
            &*shortcut_label("Tab switches Find / Replace. Replace all is one undo; locked text and AI-owned text are skipped."),
        ))
}

fn templates(s: &AppState, p: &Palette, h: f32) -> El {
    use crate::app::command_palette::TemplateRowKind;
    let rows = s.template_rows();
    let selected = s.command_palette.selected.min(rows.len().saturating_sub(1));
    let armed_delete = s.command_palette.template_delete_armed.clone();
    let mut body = col()
        .key("palette-templates")
        .w_full()
        .padding(4.0)
        .gap(1.0);
    if rows.is_empty() {
        body = body.child(small(p, "No templates match that search."));
    }
    let (from, to) = window_range(rows.len(), selected, fitting_rows(h, p, 52.0, 8));
    for (index, entry) in rows.iter().enumerate().skip(from).take(to - from) {
        let disabled = entry.reason.is_some();
        let deleting = match &entry.kind {
            TemplateRowKind::User(slug) => armed_delete.as_deref() == Some(slug.as_str()),
            _ => false,
        };
        let sub = if deleting {
            format!("Press Alt+Delete again to delete {}", entry.title)
        } else {
            entry.sub.clone()
        };
        let mut name_line = row().w_full().items_center().gap(6.0).child(
            text(entry.title.clone())
                .font(p.font_body())
                .color(if disabled { p.muted } else { p.ink })
                .max_lines(1),
        );
        if matches!(entry.kind, TemplateRowKind::Builtin(_)) {
            name_line = name_line.child(small(p, "built-in"));
        }
        let mut line = row()
            .key(format!("palette-template-{}", index))
            .w_full()
            .items_center()
            .gap(8.0)
            .px(p.sp(10.0).max(7.0))
            .py(p.sp(8.0).max(5.0))
            .radius(7.0)
            .fill(if index == selected {
                p.wash
            } else {
                Color::TRANSPARENT
            })
            .role("menuitem")
            .label(entry.title.clone())
            .focusable(true)
            .child(
                col()
                    .gap(1.0)
                    .grow(1.0)
                    .child(name_line)
                    .child(small(p, sub).max_lines(1)),
            );
        if let Some(reason) = &entry.reason {
            line = line.child(small(p, reason.clone()).truncate());
        } else if index == selected && entry.kind != TemplateRowKind::New {
            line = line.child(small(p, "Enter inserts"));
        }
        line = line.on_press_tx(move |s: &mut AppState, tx| {
            s.command_palette.selected = index;
            s.execute_selected(tx);
        });
        body = body.child(line);
    }
    let mut out = col()
        .w_full()
        .gap(8.0)
        .child(title(p, "Templates"))
        .child(small(
            p,
            "Templates are pre-configured canvases. Enter inserts at pointer; Alt+N starts a new drawing; Alt+E edits the board.",
        ))
        .child(
            field(
                p,
                &s.command_palette.query,
                "palette-template-query",
                "Search templates",
                "Search templates…",
                palette_query_edit,
            ),
        );
    match &s.command_palette.shared_project_label {
        Some(label) => {
            out = out.child(
                small(p, format!("{label} (.crtalo/templates)"))
                    .wrap()
                    .key("palette-shared-project"),
            );
        }
        None => {
            out = out.child(
                small(
                    p,
                    "No project here: shared templates need a drawing in <project>/.crtalo/drawings, or a chosen project.",
                )
                .wrap()
                .key("palette-shared-project"),
            );
        }
    }
    if let Some(error) = &s.command_palette.shared_error {
        out = out.child(
            small(p, error.clone())
                .truncate()
                .key("palette-shared-error"),
        );
    }
    let shared_dest = s.command_palette.template_dest_shared;
    let overwriting = s.command_palette.shared_overwrite_slug.is_some();
    if s.command_palette.template_naming {
        out = out
            .child(
                small(
                    p,
                    if shared_dest {
                        "Name the new project template. Its blank board opens next in .crtalo/templates:"
                    } else {
                        "Name the new template. Its blank board opens next:"
                    },
                )
                .wrap(),
            )
            .child(
                row()
                    .key("palette-template-naming")
                    .w_full()
                    .gap(8.0)
                    .items_center()
                    .child(field(
                        p,
                        &s.command_palette.template_name,
                        "palette-template-name",
                        "Template name",
                        "Template name…",
                        palette_template_name_edit,
                    ))
                    .child(
                        button(
                            p,
                            if shared_dest && overwriting {
                                "Replace project template"
                            } else {
                                "Create template"
                            },
                            true,
                        )
                        .key("palette-template-create")
                        .on_press(|s: &mut AppState| s.confirm_new_template_board()),
                    ),
            )
            .child(
                row()
                    .key("palette-template-destination-row")
                    .w_full()
                    .gap(8.0)
                    .items_center()
                    .child(
                        button(
                            p,
                            if shared_dest {
                                "Save to: Project (Alt+S)"
                            } else {
                                "Save to: My templates (Alt+S)"
                            },
                            false,
                        )
                        .key("palette-template-destination")
                        .on_press(|s: &mut AppState| s.toggle_template_destination()),
                    ),
            );
    } else if s.command_palette.save_template_armed {
        out = out
            .child(
                small(
                    p,
                    if shared_dest {
                        "Save the selection (or the whole drawing) to the project library. Anyone with this project can read that file:"
                    } else {
                        "Save the selection (or the whole drawing) as your template:"
                    },
                )
                .wrap(),
            )
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .items_center()
                    .child(field(
                        p,
                        &s.command_palette.template_name,
                        "palette-template-name",
                        "Template name",
                        "Template name…",
                        palette_template_name_edit,
                    ))
                    .child(
                        button(
                            p,
                            if shared_dest && overwriting {
                                "Replace project template"
                            } else if shared_dest {
                                "Save to project"
                            } else {
                                "Save template"
                            },
                            true,
                        )
                        .key("palette-template-save")
                        .on_press(|s: &mut AppState| s.confirm_save_template()),
                    ),
            )
            .child(
                row().key("palette-template-destination-row").w_full().gap(8.0).items_center().child(
                    button(
                        p,
                        if shared_dest {
                            "Save to: Project (Alt+S)"
                        } else {
                            "Save to: My templates (Alt+S)"
                        },
                        false,
                    )
                    .key("palette-template-destination")
                    .on_press(|s: &mut AppState| s.toggle_template_destination()),
                ),
            );
    } else {
        out = out.child(
            row()
                .w_full()
                .gap(8.0)
                .child(
                    button(p, "Save selection as template…", false)
                        .key("palette-template-save-open")
                        .on_press(|s: &mut AppState| s.open_save_template_mode()),
                )
                .child(
                    button(p, "Save selection to project…", false)
                        .key("palette-template-save-shared-open")
                        .on_press(|s: &mut AppState| s.open_save_shared_template_mode()),
                ),
        );
    }
    let copy_label = match rows.get(selected).map(|r| &r.kind) {
        Some(TemplateRowKind::User(_)) => "Copy to project (Alt+C)",
        Some(TemplateRowKind::Shared(_)) => "Copy to My templates (Alt+C)",
        _ => "Copy template… (Alt+C)",
    };
    out = out
        .child(
            row()
                .key("palette-template-copy-row")
                .w_full()
                .gap(8.0)
                .child(
                    button(p, "New drawing from template (Alt+N)", false)
                        .key("palette-template-new-drawing")
                        .on_press(|s: &mut AppState| s.new_drawing_from_selected_template()),
                )
                .child(
                    button(p, copy_label, false)
                        .key("palette-template-copy")
                        .on_press(|s: &mut AppState| s.copy_selected_template()),
                ),
        )
        .child(small(
            p,
            "Enter insert · Alt+N new drawing · Alt+E edit board · Alt+D duplicate · Alt+C copy · Alt+Delete twice to delete",
        ));
    out.child(list_box(h, p, to - from, 52.0, body).key("palette-templates-list"))
}

/// Styles mode: Default, the person's styles with their badges, then New style…. The name field
/// appears under the list once New style… is chosen.
fn styles(s: &AppState, p: &Palette, h: f32) -> El {
    let rows = s.style_rows();
    let selected = s.command_palette.selected.min(rows.len().saturating_sub(1));
    let armed = s.command_palette.style_delete_armed.clone();
    let mut body = col().key("palette-styles").w_full().padding(4.0).gap(1.0);
    if rows.is_empty() {
        body = body.child(small(p, "No styles match that search."));
    }
    let (from, to) = window_range(rows.len(), selected, fitting_rows(h, p, 52.0, 8));
    for (index, entry) in rows.iter().enumerate().skip(from).take(to - from) {
        let deleting = match &entry.kind {
            StyleRowKind::Style(slug) => armed.as_deref() == Some(slug.as_str()),
            StyleRowKind::New => false,
        };
        let sub = if deleting {
            format!("Press Alt+Delete again to delete {}", entry.title)
        } else {
            entry.sub.clone()
        };
        let mut name_line = row().w_full().items_center().gap(6.0).child(
            text(entry.title.clone())
                .font(p.font_body())
                .color(p.ink)
                .max_lines(1),
        );
        if entry.is_default {
            name_line = name_line.child(small(p, "default"));
        }
        if let Some(badge) = entry.badge {
            name_line = name_line.child(small(p, badge));
        }
        let line = row()
            .key(format!("palette-style-{}", index))
            .w_full()
            .items_center()
            .gap(8.0)
            .px(p.sp(10.0).max(7.0))
            .py(p.sp(8.0).max(5.0))
            .radius(7.0)
            .fill(if index == selected {
                p.wash
            } else {
                Color::TRANSPARENT
            })
            .role("menuitem")
            .label(entry.title.clone())
            .focusable(true)
            .child(
                col()
                    .gap(1.0)
                    .grow(1.0)
                    .child(name_line)
                    .child(small(p, sub).max_lines(1)),
            )
            .on_press_tx(move |s: &mut AppState, tx| {
                s.command_palette.selected = index;
                s.execute_selected(tx);
            });
        body = body.child(line);
    }
    let mut out = col()
        .w_full()
        .gap(8.0)
        .child(title(p, "Styles"))
        .child(small(
            p,
            "A style is a guide the AI reads before it draws. Enter asks AI with that style chosen.",
        ))
        .child(field(
            p,
            &s.command_palette.query,
            "palette-style-query",
            "Search styles",
            "Search styles…",
            palette_query_edit,
        ));
    if s.command_palette.style_naming {
        out = out
            .child(small(p, "Name the new style. Its board opens next."))
            .child(
                row()
                    .key("palette-style-naming")
                    .w_full()
                    .gap(8.0)
                    .items_center()
                    .child(field(
                        p,
                        &s.command_palette.style_name,
                        "palette-style-name",
                        "Style name",
                        "Style name…",
                        palette_style_name_edit,
                    ))
                    .child(
                        button(p, "Create style", true)
                            .key("palette-style-create")
                            .on_press(|s: &mut AppState| s.confirm_new_style()),
                    ),
            );
    }
    out = out.child(small(
        p,
        "Alt+S set default · Alt+E edit board · Alt+D duplicate · Alt+Delete twice to delete",
    ));
    out.child(list_box(h, p, to - from, 52.0, body).key("palette-styles-list"))
}

fn palette_style_name_edit(s: &mut AppState) -> &mut TextEdit {
    &mut s.command_palette.style_name
}

fn palette_query_edit(s: &mut AppState) -> &mut TextEdit {
    s.command_palette.selected = 0;
    &mut s.command_palette.query
}

fn palette_find_query_edit(s: &mut AppState) -> &mut TextEdit {
    s.command_palette.current_hit = 0;
    s.refresh_find_hits();
    &mut s.command_palette.query
}

fn palette_replace_edit(s: &mut AppState) -> &mut TextEdit {
    &mut s.command_palette.replace
}

fn palette_template_name_edit(s: &mut AppState) -> &mut TextEdit {
    // A new name is a new destination: a replace armed for the old name is off.
    s.command_palette.shared_overwrite_slug = None;
    &mut s.command_palette.template_name
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Modal;
    use crate::app::tests::{rect_at, state};
    use rune::{Env, Key, KeyEvent, Mods, Runtime};

    fn rt_sized(s: AppState, w: f32, h: f32) -> Runtime<AppState> {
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

    fn send_key(rt: &mut Runtime<AppState>, ev: KeyEvent) {
        // Through the Runtime, so the frame after the key rebuilds the view like a real
        // keystroke does; calling on_key directly would leave stale elements behind.
        rt.key(ev);
        rt.frame(0.02);
    }

    fn set_query(rt: &mut Runtime<AppState>, text: &str, find: bool) {
        let text = text.to_owned();
        rt.update(move |s, _| {
            s.command_palette.query = rune::TextEdit::new(text);
            if find {
                s.refresh_find_hits();
            }
        });
        rt.frame(0.02);
    }

    fn cmd_key(c: char, shift: bool) -> KeyEvent {
        KeyEvent {
            key: Key::Command(c),
            mods: Mods {
                cmd: true,
                shift,
                ..Default::default()
            },
        }
    }

    fn labelled() -> AppState {
        let mut s = state();
        s.store.document.elements = vec![rect_at("a", 100.0, 100.0), rect_at("b", 500.0, 100.0)];
        s.store.document.elements[0].label = Some("Alpha fox".into());
        s.store.document.elements[1].label = Some("Beta fox".into());
        s
    }

    #[test]
    fn ctrl_shift_p_opens_a_searchable_palette_at_920_and_1400() {
        for (w, h) in [(920.0, 700.0), (1400.0, 900.0)] {
            let mut rt = rt_sized(labelled(), w, h);
            send_key(&mut rt, cmd_key('p', true));
            assert!(
                rt.state.palette_open(),
                "Ctrl+Shift+P opens the palette at {w}x{h}"
            );
            assert!(has(&rt, "palette-dialog"));
            assert!(has(&rt, "palette-query"));
            assert!(
                has(&rt, "palette-action-file.new"),
                "registry rows are drawn"
            );
            assert!(
                rect_of(&rt, "palette-list")[3] > 100.0,
                "commands list has height: {:?}",
                rect_of(&rt, "palette-list")
            );
            assert!(has(&rt, "palette-tab-find"));
            let [x, y, dw, dh] = rect_of(&rt, "palette-dialog");
            assert!(
                x >= 0.0 && y >= 0.0 && x + dw <= w && y + dh <= h,
                "dialog inside the {w}x{h} window: {x},{y} {dw}x{dh}"
            );
            // Running a disabled action explains itself and keeps the palette open.
            set_query(&mut rt, "undo", false);
            assert!(has(&rt, "palette-action-edit.undo"));
            send_key(
                &mut rt,
                KeyEvent {
                    key: Key::Enter,
                    mods: Mods::default(),
                },
            );
            assert!(
                rt.state.palette_open(),
                "disabled Undo does not close the palette"
            );
            assert!(
                rt.state
                    .command_palette
                    .status
                    .as_deref()
                    .unwrap_or("")
                    .contains("Nothing to undo"),
                "disabled reason shown: {:?}",
                rt.state.command_palette.status
            );
            // Searching Fit and running it closes the palette.
            set_query(&mut rt, "fit drawing", false);
            assert!(has(&rt, "palette-action-view.fit"));
            send_key(
                &mut rt,
                KeyEvent {
                    key: Key::Enter,
                    mods: Mods::default(),
                },
            );
            assert!(!rt.state.palette_open(), "running Fit closes the palette");
            assert_eq!(rt.state.modal, Modal::None);
        }
    }

    #[test]
    fn palette_rows_stay_inside_the_dialog_at_920x640() {
        let mut rt = rt_sized(labelled(), 920.0, 640.0);
        send_key(&mut rt, cmd_key('p', true));
        assert!(rt.state.palette_open());
        let dialog = rect_of(&rt, "palette-dialog");
        let inside = |r: [f32; 4]| {
            r[0] >= dialog[0]
                && r[1] >= dialog[1]
                && r[0] + r[2] <= dialog[0] + dialog[2]
                && r[1] + r[3] <= dialog[1] + dialog[3]
        };
        let mut rows = 0;
        for e in rt.elements() {
            if e.key
                .as_deref()
                .is_some_and(|k| k.starts_with("palette-action-"))
            {
                rows += 1;
                assert!(
                    inside(e.rect),
                    "row {:?} {:?} escapes the dialog {dialog:?}",
                    e.key,
                    e.rect
                );
            }
        }
        assert!(rows >= 3, "some rows are drawn, got {rows}");
        // Find and Templates modes fit the same height: every hit/template row stays
        // inside the dialog too.
        rt.update(|s, _| s.open_find_mode());
        rt.frame(0.02);
        assert_eq!(rt.state.command_palette.mode, PaletteMode::Find);
        let dialog = rect_of(&rt, "palette-dialog");
        for e in rt.elements() {
            if e.key
                .as_deref()
                .is_some_and(|k| k.starts_with("palette-hit-"))
            {
                assert!(
                    inside(e.rect),
                    "hit row {:?} {:?} escapes {dialog:?}",
                    e.key,
                    e.rect
                );
            }
        }
        rt.update(|s, _| s.open_templates_mode());
        rt.frame(0.02);
        assert_eq!(rt.state.command_palette.mode, PaletteMode::Templates);
        let dialog = rect_of(&rt, "palette-dialog");
        let mut templates = 0;
        for e in rt.elements() {
            if e.key.as_deref().is_some_and(|k| {
                k.starts_with("palette-template-")
                    && k != "palette-template-query"
                    && k != "palette-template-name"
                    && k != "palette-template-save"
            }) {
                templates += 1;
                assert!(
                    inside(e.rect),
                    "template row {:?} {:?} escapes {dialog:?}",
                    e.key,
                    e.rect
                );
            }
        }
        assert!(templates >= 1, "template rows drawn, got {templates}");
    }

    #[test]
    fn ctrl_f_find_jumps_between_hits_from_the_keyboard() {
        let mut rt = rt_sized(labelled(), 1400.0, 900.0);
        send_key(&mut rt, cmd_key('f', false));
        assert!(rt.state.palette_open());
        assert_eq!(rt.state.command_palette.mode, PaletteMode::Find);
        set_query(&mut rt, "fox", true);
        assert!(has(&rt, "palette-find-replace"));
        assert!(has(&rt, "palette-replace-all"));
        assert!(has(&rt, "palette-hit-0-a"), "hit rows are drawn");
        send_key(
            &mut rt,
            KeyEvent {
                key: Key::Enter,
                mods: Mods::default(),
            },
        );
        assert_eq!(
            rt.state.selected,
            vec!["a".to_string()],
            "Enter jumps to the first hit"
        );
        send_key(
            &mut rt,
            KeyEvent {
                key: Key::Enter,
                mods: Mods::default(),
            },
        );
        assert_eq!(
            rt.state.selected,
            vec!["b".to_string()],
            "Enter again jumps to the next"
        );
        // Escape closes.
        send_key(
            &mut rt,
            KeyEvent {
                key: Key::Escape,
                mods: Mods::default(),
            },
        );
        assert!(!rt.state.palette_open());
    }

    #[test]
    fn quick_starts_show_on_blank_canvas_and_every_button_works() {
        // Draw picks up the pen and hides the card while drawing; back on
        // Select it returns, and Dismiss hides it for good.
        let mut rt = rt_sized(state(), 920.0, 700.0);
        assert!(
            has(&rt, "quick-start"),
            "blank canvas shows the quick starts at 920 wide"
        );
        assert!(has(&rt, "quick-start-draw"));
        assert!(has(&rt, "quick-start-open"));
        assert!(has(&rt, "quick-start-image"));
        assert!(!has(&rt, "quick-start-diagram"));
        assert!(!has(&rt, "quick-start-annotate"));
        assert!(!has(&rt, "quick-start-present"));
        assert!(!has(&rt, "quick-start-paste"));
        assert!(has(&rt, "quick-start-ai"));
        assert!(has(&rt, "quick-start-commands"));
        assert!(
            !has(&rt, "quick-start-templates"),
            "Templates… is no longer on the quick-start card"
        );
        assert!(has(&rt, "quick-start-dismiss"));
        click(&mut rt, "quick-start-draw");
        assert_eq!(rt.state.tool, crate::app::Tool::Pen);
        assert!(
            !has(&rt, "quick-start"),
            "the card hides while the pen is out"
        );
        rt.update(|s, _| s.set_tool(crate::app::Tool::Select));
        rt.frame(0.02);
        assert!(
            has(&rt, "quick-start-dismiss"),
            "back on Select the card returns until dismissed"
        );
        click(&mut rt, "quick-start-dismiss");
        assert!(rt.state.quick_start_dismissed);
        assert!(!has(&rt, "quick-start-draw"), "dismissed card is gone");
        assert!(has(&rt, "empty-hint"), "the classic one-line hint remains");

        // Templates still opens the library from the palette; the storyboard starter
        // still inserts seven selected elements (via the template itself, not a card button).
        let mut rt = rt_sized(state(), 1400.0, 900.0);
        rt.update(|s, _| s.open_templates_mode());
        rt.frame(0.02);
        assert!(rt.state.palette_open());
        assert_eq!(rt.state.command_palette.mode, PaletteMode::Templates);
        assert!(has(&rt, "palette-templates"));
        assert!(has(&rt, "palette-template-0"));

        let mut rt = rt_sized(state(), 1400.0, 900.0);
        rt.update(|s, _| s.insert_builtin_template("storyboard"));
        rt.frame(0.02);
        assert_eq!(
            rt.state.store.document.elements.len(),
            7,
            "storyboard starter inserted"
        );
        assert!(!rt.state.selected.is_empty(), "the starter lands selected");
    }

    #[test]
    fn quick_start_lists_existing_recents() {
        let dir = std::env::temp_dir().join(format!("crtalo-qs-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("demo.rune-canvas.json");
        std::fs::write(&file, "{}").unwrap();
        let mut s = state();
        s.recents.files.push(crate::app::files::RecentItem {
            path: file.clone(),
            at: 1,
            title: Some("Demo drawing".into()),
        });
        let rt = rt_sized(s, 1400.0, 900.0);
        assert!(
            has(&rt, "quick-start-recent-0"),
            "existing recents are offered"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn templates_show_the_project_library_and_the_destination_toggle() {
        let root = std::env::temp_dir().join(format!(
            "crtalo-palette-view-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let project = root.join("proj");
        std::fs::create_dir_all(project.join(".crtalo").join("drawings")).unwrap();
        crate::app::templates::shared::save_shared(
            &project,
            "Team starter",
            vec![rect_at("a", 0.0, 0.0)],
            &crate::assets::Assets::untitled(),
            false,
        )
        .expect("shared template seeded");
        let mut s = state();
        let mine = root.join("mine");
        std::fs::create_dir_all(&mine).unwrap();
        s.template_dir = Some(mine);
        s.file = Some(
            project
                .join(".crtalo")
                .join("drawings")
                .join("demo.rune-canvas.json"),
        );
        let mut rt = rt_sized(s, 920.0, 700.0);
        rt.update(|s, _| s.open_templates_mode());
        rt.frame(0.02);
        assert!(has(&rt, "palette-template-save-shared-open"));
        assert!(has(&rt, "palette-template-copy"));
        rt.update(|s, _| s.command_palette.selected = 8);
        rt.frame(0.02);
        assert!(
            has(&rt, "palette-template-8"),
            "the shared row follows the eight built-ins (no mine templates here)"
        );

        click(&mut rt, "palette-template-save-shared-open");
        assert!(rt.state.command_palette.template_dest_shared);
        assert!(has(&rt, "palette-template-destination"));
        assert!(has(&rt, "palette-template-save"));
        click(&mut rt, "palette-template-destination");
        assert!(
            !rt.state.command_palette.template_dest_shared,
            "the toggle button switches the destination back"
        );
        let _ = std::fs::remove_dir_all(&root);

        // The same library fits a narrow window: the card stays inside it.
        let root = std::env::temp_dir().join(format!(
            "crtalo-palette-view-small-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let project = root.join("proj");
        std::fs::create_dir_all(project.join(".crtalo").join("drawings")).unwrap();
        let mut s = state();
        s.template_dir = Some(root.join("mine"));
        s.file = Some(
            project
                .join(".crtalo")
                .join("drawings")
                .join("demo.rune-canvas.json"),
        );
        let mut rt = rt_sized(s, 900.0, 620.0);
        rt.update(|s, _| s.open_save_shared_template_mode());
        rt.frame(0.02);
        assert!(has(&rt, "palette-template-destination"));
        let [x, _, dw, _] = rect_of(&rt, "palette-dialog");
        assert!(
            x >= 0.0 && x + dw <= 900.0,
            "dialog inside the smallest window: {x} + {dw}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn quick_start_recent_templates_insert_and_drawing_tools_hide_the_card() {
        use crate::app::command_palette::RecentTemplate;
        // Draw removes the card from the canvas; Select brings it back.
        let mut rt = rt_sized(state(), 920.0, 700.0);
        assert!(has(&rt, "quick-start-draw"));
        click(&mut rt, "quick-start-draw");
        assert_eq!(rt.state.tool, crate::app::Tool::Pen);
        assert!(
            !has(&rt, "quick-start-draw"),
            "after Draw the card is gone so the canvas is drawable"
        );
        rt.update(|s, _| s.tool = crate::app::Tool::Select);
        rt.frame(0.02);
        assert!(
            has(&rt, "quick-start-draw"),
            "Select on blank brings it back"
        );

        // Recent templates are no longer offered on the card, and the stored
        // history is preserved untouched; inserting a template still works
        // through the palette's Templates mode.
        let mut s = state();
        s.command_palette.recent_templates = vec![
            RecentTemplate::builtin("flowchart", "Flowchart"),
            RecentTemplate::user("mine", "Mine"),
        ];
        let mut rt = rt_sized(s, 920.0, 700.0);
        assert!(!has(&rt, "quick-start-recent-template-0"));
        assert!(!has(&rt, "quick-start-recent-template-1"));
        assert_eq!(
            rt.state.command_palette.recent_templates.len(),
            2,
            "stored recent-template history is untouched"
        );
        rt.update(|s, _| s.insert_builtin_template("flowchart"));
        rt.frame(0.02);
        assert_eq!(
            rt.state.store.document.elements.len(),
            10,
            "the flowchart starter landed"
        );
        assert!(!rt.state.selected.is_empty());
        assert_eq!(
            rt.state.command_palette.recent_templates[0].key, "flowchart",
            "using it again keeps it first"
        );
    }
}
