//! The command palette modal: a searchable list of every action, Find & replace for the
//! drawing's text, templates and styles, in one card. Ctrl+Shift+P opens it, Ctrl+F opens it
//! in Find mode; Tab / Shift+Tab move between modes, except in Find, where Tab switches
//! between the Find and Replace fields. The view only draws state; all decisions live in
//! app/command_palette.rs and app/action_registry.rs.
use super::{Palette, button, panel, small, title};
use crate::app::AppState;
use crate::app::command_palette::PaletteMode;
use crate::app::style_ui::StyleRowKind;
use crate::shortcut_text::shortcut_label;
use rune::{Color, Cursor, El, TextEdit, Tx, col, el, row, text};

const DANGER: &str = "#d1443c";

pub(super) fn palette(s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    let width = 640.0_f32.min((w - 24.0).max(280.0));
    let mut card = panel(p)
        .key("palette-dialog")
        .w(width)
        .max_h((h - 24.0).max(200.0))
        .padding(p.sp(16.0).max(10.0))
        .gap(p.sp(10.0).max(6.0))
        .role("dialog")
        .label("Command palette")
        // Absorb clicks on non-interactive parts of the card so they don't fall through to
        // palette-shade and dismiss the modal (e.g. clicking between Edit and Delete).
        .on_press(|_: &mut AppState| {})
        .preserve_focus_on_press(true)
        .cursor(Cursor::Default)
        // Rune's focus traversal would otherwise take Tab and Shift+Tab while the search field
        // has focus, before on_key sees them: route palette keys in the preview phase so Find's
        // Tab field switch and the palette's mode switching always work.
        .on_key_preview(|s: &mut AppState, ev: &rune::KeyEvent, tx: &mut rune::Tx| {
            s.palette_key(ev, tx)
        });
    card = card
        .child(
            row()
                .w_full()
                .items_center()
                .gap(8.0)
                .child(small(p, s.command_palette.mode.label().to_uppercase()))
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
                .font(p.font_label())
                .color(p.accent)
                .w_full()
                .min_w(0.0)
                .wrap_anywhere(),
        );
    }
    let hint = match s.command_palette.mode {
        PaletteMode::Find => {
            "Tab switches Find / Replace fields · ↑↓ hits · Enter next · Esc close · click a tab for another mode"
        }
        PaletteMode::Commands => {
            "↑↓ navigate · Enter run · Shift+Tab opens Styles, again Templates · Tab opens Find · Esc close"
        }
        PaletteMode::Templates => {
            "↑↓ navigate · Enter paste · Ctrl+Enter new drawing · Tab / Shift+Tab switch mode · Esc close"
        }
        PaletteMode::Styles => {
            "↑↓ navigate · Enter run · Tab / Shift+Tab switch mode · Esc close"
        }
    };
    card = card.child(super::muted_wrap(p, &*shortcut_label(hint)));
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
    autofocus: bool,
    on_edit: fn(&mut AppState) -> &mut TextEdit,
    on_change: Option<fn(&mut AppState, &mut Tx)>,
) -> El {
    let mut input = super::single_line_input(p, edit, key, label)
        .on_edit(on_edit)
        .placeholder(placeholder, p.muted)
        .grow(1.0)
        .h(38.0)
        .padding(8.0)
        .radius(8.0)
        .fill(p.wash);
    if autofocus {
        input = input.autofocus();
    }
    if let Some(change) = on_change {
        input = input.on_input_change(change);
    }
    input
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
                    .truncate(),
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
        line = line.on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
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
            true,
            palette_query_edit,
            Some(on_palette_query_change),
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
                    .truncate(),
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
                !s.command_palette.replace_focused,
                palette_query_edit,
                Some(on_palette_find_query_change),
            ),
        )
        .child(
            field(
                p,
                &s.command_palette.replace,
                "palette-find-replace",
                "Replace with",
                "Replace with…",
                s.command_palette.replace_focused,
                palette_replace_edit,
                None,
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
        .child(super::muted_wrap(p, counts))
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
        .child(super::muted_wrap(
            p,
            &*shortcut_label("Tab switches Find / Replace. Replace all is one undo; locked text and AI-owned text are skipped."),
        ))
}

fn danger(p: &Palette) -> Color {
    rune::color::hex(DANGER).unwrap_or(p.accent)
}

fn template_row_button(
    p: &Palette,
    label: &str,
    danger_hover: bool,
    armed_danger: bool,
) -> El {
    let d = danger(p);
    let (fill, edge, hover_fill, hover_edge, ink) = if armed_danger {
        (
            d.alpha(if p.dark { 0.28 } else { 0.14 }),
            d.alpha(0.80),
            d.alpha(if p.dark { 0.38 } else { 0.22 }),
            d,
            d,
        )
    } else if danger_hover {
        (
            p.wash.alpha(0.70),
            p.border,
            d.alpha(if p.dark { 0.22 } else { 0.10 }),
            d.alpha(0.65),
            p.ink,
        )
    } else {
        (
            p.wash.alpha(0.70),
            p.border,
            p.wash,
            p.accent.alpha(0.55),
            p.ink,
        )
    };
    col()
        .center()
        .px(p.sp(8.0).max(6.0))
        .py(p.sp(4.0).max(3.0))
        .radius(p.sp(6.0).max(4.0))
        .fill(fill)
        .border(1.0, edge)
        .hover_fill(hover_fill)
        .hover_border(hover_edge)
        .cursor(Cursor::Pointer)
        .role("button")
        .label(label.to_owned())
        .focusable(true)
        .preserve_focus_on_press(true)
        .child(text(label.to_owned()).font(p.font_label()).color(ink))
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
            TemplateRowKind::Template(slug) => armed_delete.as_deref() == Some(slug.as_str()),
            TemplateRowKind::New => false,
        };
        let sub = if deleting {
            shortcut_label(&format!(
                "Click Delete again or press Alt+Delete again to delete {}",
                entry.title
            ))
            .into_owned()
        } else {
            entry.sub.clone()
        };
        let name_line = row().w_full().min_w(0.0).items_center().gap(6.0).child(
            text(entry.title.clone())
                .font(p.font_body())
                .color(if disabled { p.muted } else { p.ink })
                .truncate(),
        );
        let pick_kind = entry.kind.clone();
        let pick = col()
            .key(format!("palette-template-pick-{}", index))
            .gap(1.0)
            .grow(1.0)
            .min_w(0.0)
            .pl(p.sp(10.0).max(7.0))
            .pr(4.0)
            .py(p.sp(8.0).max(5.0))
            .cursor(Cursor::Pointer)
            .role("menuitem")
            .label(entry.title.clone())
            .focusable(true)
            .control_click_presses()
            .child(name_line)
            .child(small(p, sub).truncate())
            .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                s.command_palette.selected = index;
                match &pick_kind {
                    TemplateRowKind::New => s.arm_new_template_board(),
                    TemplateRowKind::Template(slug) => {
                        let mods = tx.mods();
                        if mods.ctrl || mods.cmd {
                            s.new_drawing_from_template_in_palette(slug);
                        } else {
                            s.paste_template_from_palette(slug);
                        }
                    }
                }
            });
        let mut line = row()
            .key(format!("palette-template-{}", index))
            .w_full()
            .items_center()
            .gap(8.0)
            .pr(p.sp(8.0).max(6.0))
            .radius(7.0)
            .fill(if index == selected {
                p.wash
            } else {
                Color::TRANSPARENT
            })
            .hover_fill(if index == selected {
                p.wash
            } else {
                p.wash.alpha(0.45)
            })
            .child(pick);
        if let Some(reason) = &entry.reason {
            line = line.child(small(p, reason.clone()).truncate());
        } else if let TemplateRowKind::Template(slug) = &entry.kind {
            let edit_slug = slug.clone();
            let delete_slug = slug.clone();
            let delete_title = entry.title.clone();
            let actions = row()
                .items_center()
                .gap(6.0)
                .child(
                    template_row_button(p, "Edit", false, false)
                        .key(format!("palette-template-edit-{slug}"))
                        .help(&*shortcut_label("Edit template board (Alt+E)"))
                        .on_press(move |s: &mut AppState| {
                            s.command_palette.selected = index;
                            s.edit_template(&edit_slug);
                        }),
                )
                .child(
                    template_row_button(
                        p,
                        if deleting { "Delete?" } else { "Delete" },
                        true,
                        deleting,
                    )
                    .key(format!("palette-template-delete-{slug}"))
                    .help(&*shortcut_label(if deleting {
                        "Click again to permanently delete this template"
                    } else {
                        "Delete template (click twice or Alt+Delete twice)"
                    }))
                    .on_press(move |s: &mut AppState| {
                        s.command_palette.selected = index;
                        s.delete_template(&delete_slug, &delete_title);
                    }),
                );
            line = line.child(actions);
        }
        body = body.child(line);
    }
    let mut out = col()
        .w_full()
        .gap(8.0)
        .child(title(p, "Templates"))
        .child(super::muted_wrap(
            p,
            &*shortcut_label(
                "Templates are reusable canvases. Click or press Enter to paste here; Ctrl+click or Ctrl+Enter starts a new drawing.",
            ),
        ))
        .child(field(
            p,
            &s.command_palette.query,
            "palette-template-query",
            "Search templates",
            "Search templates…",
            !s.command_palette.template_naming,
            palette_query_edit,
            Some(on_palette_query_change),
        ));
    if s.command_palette.template_naming {
        out = out
            .child(super::muted_wrap(
                p,
                "Name the new template. Its blank board opens next:",
            ))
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
                        true,
                        palette_template_name_edit,
                        None,
                    ))
                    .child(
                        button(p, "Create template", true)
                            .key("palette-template-create")
                            .on_press(|s: &mut AppState| s.confirm_new_template_board()),
                    ),
            );
    }
    out = out.child(super::muted_wrap(
        p,
        &*shortcut_label(
            "Click / Enter paste · Ctrl+click / Ctrl+Enter new drawing · Alt+E edit · Alt+D duplicate · Alt+Delete twice to delete",
        ),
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
        let mut name_line = row().w_full().min_w(0.0).items_center().gap(6.0).child(
            text(entry.title.clone())
                .font(p.font_body())
                .color(p.ink)
                .truncate(),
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
                    .min_w(0.0)
                    .child(name_line)
                    .child(small(p, sub).truncate()),
            )
            .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                s.command_palette.selected = index;
                s.execute_selected(tx);
            });
        body = body.child(line);
    }
    let mut out = col()
        .w_full()
        .gap(8.0)
        .child(title(p, "Styles"))
        .child(super::muted_wrap(
            p,
            "A style is a guide the AI reads before it draws. Enter asks AI with that style chosen.",
        ))
        .child(field(
            p,
            &s.command_palette.query,
            "palette-style-query",
            "Search styles",
            "Search styles…",
            !s.command_palette.style_naming,
            palette_query_edit,
            Some(on_palette_query_change),
        ));
    if s.command_palette.style_naming {
        out = out
            .child(super::muted_wrap(
                p,
                "Name the new style. Its board opens next.",
            ))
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
                        true,
                        palette_style_name_edit,
                        None,
                    ))
                    .child(
                        button(p, "Create style", true)
                            .key("palette-style-create")
                            .on_press(|s: &mut AppState| s.confirm_new_style()),
                    ),
            );
    }
    out = out.child(super::muted_wrap(
        p,
        "Alt+S set default · Alt+E edit board · Alt+D duplicate · Alt+Delete twice to delete",
    ));
    out.child(list_box(h, p, to - from, 52.0, body).key("palette-styles-list"))
}

fn palette_style_name_edit(s: &mut AppState) -> &mut TextEdit {
    &mut s.command_palette.style_name
}

fn palette_query_edit(s: &mut AppState) -> &mut TextEdit {
    &mut s.command_palette.query
}

fn on_palette_query_change(s: &mut AppState, _tx: &mut Tx) {
    s.command_palette.selected = 0;
}

fn on_palette_find_query_change(s: &mut AppState, _tx: &mut Tx) {
    s.command_palette.current_hit = 0;
    s.refresh_find_hits();
}

fn palette_replace_edit(s: &mut AppState) -> &mut TextEdit {
    &mut s.command_palette.replace
}

fn palette_template_name_edit(s: &mut AppState) -> &mut TextEdit {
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
    fn palette_modes_and_find_fields_route_while_the_search_field_is_focused() {
        let mut rt = rt_sized(labelled(), 1400.0, 900.0);
        send_key(&mut rt, cmd_key('p', true));
        assert_eq!(rt.state.command_palette.mode, PaletteMode::Commands);
        assert!(rt.state.command_palette.query.focused);
        let shift_tab = KeyEvent {
            key: Key::Tab,
            mods: Mods {
                shift: true,
                ..Mods::default()
            },
        };
        let tab = KeyEvent {
            key: Key::Tab,
            mods: Mods::default(),
        };
        // Shift+Tab from Commands reaches Styles and twice Templates despite the focused field.
        send_key(&mut rt, shift_tab.clone());
        assert_eq!(rt.state.command_palette.mode, PaletteMode::Styles);
        send_key(&mut rt, shift_tab);
        assert_eq!(rt.state.command_palette.mode, PaletteMode::Templates);
        // Tab goes forward Templates -> Styles -> Commands -> Find.
        send_key(&mut rt, tab.clone());
        assert_eq!(rt.state.command_palette.mode, PaletteMode::Styles);
        send_key(&mut rt, tab.clone());
        assert_eq!(rt.state.command_palette.mode, PaletteMode::Commands);
        send_key(&mut rt, tab.clone());
        assert_eq!(rt.state.command_palette.mode, PaletteMode::Find);
        // Typing still goes to the focused Find field.
        send_key(
            &mut rt,
            KeyEvent {
                key: Key::Text("fox".into()),
                mods: Mods::default(),
            },
        );
        assert_eq!(rt.state.command_palette.query.text, "fox");
        assert_eq!(rt.state.command_palette.hits.len(), 2);
        // In Find, Tab and Shift+Tab move between the Find and Replace fields and stay in Find.
        assert!(!rt.state.command_palette.replace_focused);
        send_key(&mut rt, tab.clone());
        assert_eq!(rt.state.command_palette.mode, PaletteMode::Find);
        assert!(rt.state.command_palette.replace_focused);
        assert!(rt.state.command_palette.replace.focused);
        assert!(!rt.state.command_palette.query.focused);
        send_key(&mut rt, tab);
        assert_eq!(rt.state.command_palette.mode, PaletteMode::Find);
        assert!(!rt.state.command_palette.replace_focused);
        assert!(rt.state.command_palette.query.focused);
        send_key(
            &mut rt,
            KeyEvent {
                key: Key::Tab,
                mods: Mods {
                    shift: true,
                    ..Mods::default()
                },
            },
        );
        assert_eq!(rt.state.command_palette.mode, PaletteMode::Find);
        assert!(rt.state.command_palette.query.focused);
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

        // Templates opens the library from the palette; a saved template can be
        // pasted with Alt+I or opened as a new drawing with Enter.
        let dir =
            std::env::temp_dir().join(format!("crtalo-pal-tpl-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut tdoc = crate::scene::Document::default();
        tdoc.elements
            .push(crate::scene::Element::new("rect", 0.0, 0.0));
        crate::templates::create_from_document_in(&dir, "Starter", tdoc, None).unwrap();

        let mut s = state();
        s.template_dir = Some(dir.clone());
        let mut rt = rt_sized(s, 1400.0, 900.0);
        rt.update(|s, _| s.open_templates_mode());
        rt.frame(0.02);
        assert!(rt.state.palette_open());
        assert_eq!(rt.state.command_palette.mode, PaletteMode::Templates);
        assert!(has(&rt, "palette-templates"));
        assert!(has(&rt, "palette-template-0"));

        rt.update(|s, _| s.paste_template("starter"));
        rt.frame(0.02);
        assert_eq!(
            rt.state.store.document.elements.len(),
            1,
            "user template pasted"
        );
        assert!(!rt.state.selected.is_empty(), "the template lands selected");
        let _ = std::fs::remove_dir_all(&dir);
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
        // history is preserved untouched; pasting a template still works
        // through the palette's Templates mode.
        let dir =
            std::env::temp_dir().join(format!("crtalo-qs-tpl-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut tdoc = crate::scene::Document::default();
        tdoc.elements
            .push(crate::scene::Element::new("rect", 0.0, 0.0));
        crate::templates::create_from_document_in(&dir, "Mine", tdoc, None).unwrap();

        let mut s = state();
        s.template_dir = Some(dir.clone());
        s.command_palette.recent_templates = vec![
            RecentTemplate::user("other", "Other"),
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
        rt.update(|s, _| s.paste_template("mine"));
        rt.frame(0.02);
        assert_eq!(
            rt.state.store.document.elements.len(),
            1,
            "the user template landed"
        );
        assert!(!rt.state.selected.is_empty());
        assert_eq!(
            rt.state.command_palette.recent_templates[0].key, "mine",
            "using it again moves it first"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn make_template_dir(tag: &str, names: &[(&str, usize)]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "crtalo-pal-tpl-{tag}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, count) in names {
            let mut doc = crate::scene::Document::default();
            for i in 0..*count {
                let mut r = rect_at(&format!("r-{i}"), i as f32 * 40.0, 0.0);
                r.label = Some(format!("{name}-{i}"));
                doc.elements.push(r);
            }
            crate::templates::create_from_document_in(&dir, name, doc, None).unwrap();
        }
        dir
    }

    #[test]
    fn templates_arrow_navigation_advances_past_second_and_typing_resets_selection() {
        let dir = make_template_dir(
            "arrows",
            &[("Alpha", 1), ("Beta", 2), ("Gamma", 3), ("Delta", 4)],
        );
        let mut s = state();
        s.template_dir = Some(dir.clone());
        let mut rt = rt_sized(s, 1400.0, 900.0);
        rt.update(|s, _| s.open_templates_mode());
        rt.frame(0.02);

        // Five rows total: 4 templates (alphabetical: Alpha, Beta, Delta, Gamma) + New template….
        assert_eq!(rt.state.template_rows().len(), 5);
        assert_eq!(rt.state.command_palette.selected, 0);

        let down = KeyEvent {
            key: Key::Down,
            mods: Mods::default(),
        };
        let up = KeyEvent {
            key: Key::Up,
            mods: Mods::default(),
        };
        for expected in 1..=4 {
            send_key(&mut rt, down.clone());
            assert_eq!(
                rt.state.command_palette.selected, expected,
                "Down reaches row {expected} while search field has focus"
            );
        }
        // Moving back up lands on row 3 (Gamma), then row 2 (Delta).
        send_key(&mut rt, up.clone());
        assert_eq!(rt.state.command_palette.selected, 3);
        send_key(&mut rt, up);
        assert_eq!(rt.state.command_palette.selected, 2);

        // Pressing Enter acts on the highlighted row (Delta, 4 elements), not row 0.
        send_key(
            &mut rt,
            KeyEvent {
                key: Key::Enter,
                mods: Mods::default(),
            },
        );
        assert!(!rt.state.palette_open());
        assert_eq!(
            rt.state.store.document.elements.len(),
            4,
            "Enter pasted Delta (4 elements), not Alpha (1 element)"
        );

        // Reopen, move down to index 2, then type a letter: typing resets selected to 0.
        rt.update(|s, _| s.open_templates_mode());
        rt.frame(0.02);
        send_key(&mut rt, down.clone());
        send_key(&mut rt, down.clone());
        assert_eq!(rt.state.command_palette.selected, 2);
        send_key(
            &mut rt,
            KeyEvent {
                key: Key::Text("g".into()),
                mods: Mods::default(),
            },
        );
        assert_eq!(
            rt.state.command_palette.selected, 0,
            "editing the query resets selection to the first match"
        );

        // Commands mode also advances past the second row while its search field is focused.
        rt.update(|s, _| s.open_command_palette());
        rt.frame(0.02);
        for expected in 1..=3 {
            send_key(&mut rt, down.clone());
            assert_eq!(
                rt.state.command_palette.selected, expected,
                "Commands mode Down reaches row {expected}"
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn templates_click_pastes_ctrl_click_opens_new_drawing_and_buttons_edit_or_delete() {
        let dir = make_template_dir("mouse", &[("Alpha", 1), ("Beta", 2), ("Gamma", 3)]);
        let mut s = state();
        s.template_dir = Some(dir.clone());
        s.canvas_size = [1200.0, 800.0];
        let mut existing = s.store.document.clone();
        existing.elements.push(rect_at("seed", 0.0, 0.0));
        s.commit(existing);

        let mut rt = rt_sized(s, 1400.0, 900.0);
        rt.update(|s, _| s.open_templates_mode());
        rt.frame(0.02);

        // Saved templates show Edit and Delete buttons; New template… does not.
        assert!(has(&rt, "palette-template-edit-alpha"));
        assert!(has(&rt, "palette-template-delete-alpha"));
        assert!(has(&rt, "palette-template-edit-beta"));
        assert!(has(&rt, "palette-template-delete-beta"));
        assert!(has(&rt, "palette-template-pick-3"));
        assert!(!has(&rt, "palette-template-edit-new"));

        // Clicking the gap between Edit and Delete does not paste or close the palette.
        let edit_r = rect_of(&rt, "palette-template-edit-alpha");
        let del_r = rect_of(&rt, "palette-template-delete-alpha");
        let gap_x = (edit_r[0] + edit_r[2] + del_r[0]) * 0.5;
        let gap_y = edit_r[1] + edit_r[3] * 0.5;
        rt.pointer_down(gap_x, gap_y);
        rt.pointer_up(gap_x, gap_y);
        rt.frame(0.02);
        assert!(
            rt.state.palette_open(),
            "clicking gap between Edit and Delete leaves palette open"
        );
        assert_eq!(rt.state.store.document.elements.len(), 1);

        // Plain mouse click on Beta pastes Beta's 2 elements into the current drawing.
        click(&mut rt, "palette-template-pick-1");
        assert!(!rt.state.palette_open());
        assert_eq!(rt.state.image_count(), 1);
        assert_eq!(
            rt.state.store.document.elements.len(),
            3,
            "seed (1) + pasted Beta (2)"
        );

        // Ctrl+click on Gamma opens a fresh untitled drawing with Gamma's 3 elements.
        rt.update(|s, _| s.open_templates_mode());
        rt.frame(0.02);
        let ctrl = Mods {
            ctrl: true,
            ..Mods::default()
        };
        rt.physical_input(rune::PhysicalInput::Modifiers(ctrl));
        click(&mut rt, "palette-template-pick-2");
        rt.physical_input(rune::PhysicalInput::Modifiers(Mods::default()));
        rt.frame(0.02);
        assert!(!rt.state.palette_open());
        assert_eq!(rt.state.image_count(), 2, "opened a new drawing tab");
        assert!(rt.state.file.is_none(), "new drawing is untitled");
        assert_eq!(rt.state.store.document.elements.len(), 3);

        // Clicking Edit on Beta (while row 0 is selected) opens Beta's template board directly.
        rt.update(|s, _| s.open_templates_mode());
        rt.frame(0.02);
        assert_eq!(rt.state.command_palette.selected, 0);
        click(&mut rt, "palette-template-edit-beta");
        assert!(!rt.state.palette_open());
        rt.update(|s, _| {
            s.poll_template_board();
        });
        assert_eq!(
            rt.state.template_bar.board,
            Some(("beta".into(), "Beta".into())),
            "Edit opened Beta's board"
        );

        // Clicking Delete twice on Gamma (not open in any tab) arms then deletes it.
        rt.update(|s, _| s.open_templates_mode());
        rt.frame(0.02);
        click(&mut rt, "palette-template-delete-gamma");
        assert!(rt.state.palette_open());
        assert_eq!(
            rt.state.command_palette.template_delete_armed.as_deref(),
            Some("gamma")
        );
        assert_eq!(rt.state.user_templates.len(), 3);
        click(&mut rt, "palette-template-delete-gamma");
        assert!(rt.state.palette_open());
        assert_eq!(rt.state.user_templates.len(), 2);
        assert!(!has(&rt, "palette-template-delete-gamma"));

        // Clicking Delete twice on Beta (currently open in a tab) refuses safely.
        click(&mut rt, "palette-template-delete-beta");
        click(&mut rt, "palette-template-delete-beta");
        assert_eq!(rt.state.user_templates.len(), 2);
        assert!(
            rt.state
                .command_palette
                .status
                .as_deref()
                .unwrap_or("")
                .contains("open in this window")
        );

        // Arrow navigation still works right after clicking Delete.
        let down = KeyEvent {
            key: Key::Down,
            mods: Mods::default(),
        };
        rt.update(|s, _| s.command_palette.selected = 0);
        rt.frame(0.02);
        send_key(&mut rt, down.clone());
        send_key(&mut rt, down);
        assert_eq!(rt.state.command_palette.selected, 2);

        // Clicking outside the dialog card on the shade still closes the palette.
        rt.pointer_down(4.0, 4.0);
        rt.pointer_up(4.0, 4.0);
        rt.frame(0.02);
        assert!(!rt.state.palette_open());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
