//! Select (U11): the file and its units with thumbnails and ticks, the range and hidden-unit rules, the
//! conversion mode cards and the options. Hidden units are listed only on request and never selected by
//! a range or by Select visible; each needs its own tick.
use rune::tok::type_;
use rune::{Color, Cursor, El, TextEdit, col, el, row, text, text_input};

use crate::app::AppState;
use crate::app::doc_import::bridge::{Mode, UnitInfo};
use crate::app::doc_import::controller::LIST_PAGE;
use crate::view::{Palette, scroll_body};

use super::{
    action, card_size, chip, count_words, footer, header, note, options, shell, size_text,
    thumbnails, unit_name,
};

/// The range field, for on_edit.
pub(super) fn range_edit(s: &mut AppState) -> &mut TextEdit {
    &mut s.doc_import.range
}

/// The Select card for the probed file.
pub(super) fn card(s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    let d = &s.doc_import;
    let (width, height) = card_size(w, h, 980.0, 680.0);
    let card = shell(p, "doc-import-select", width, height);
    let Some(probe) = d.probe.as_ref() else {
        return card.child(note(p, "Nothing to select yet", false));
    };
    let kind = d.units().first().map(|u| u.kind);
    let hidden = d.units().iter().filter(|u| u.hidden).count();
    let mut detail = format!(
        "{} · {} · {}",
        probe.format.label(),
        count_words(d.units().len(), kind),
        size_text(probe.bytes)
    );
    if hidden > 0 {
        detail.push_str(&format!(" · {hidden} hidden"));
    }
    let card = card
        .child(header(p, "IMPORT DOCUMENT", probe.name.clone()))
        .child(note(p, detail, false));

    let body = row()
        .w_full()
        .grow(1.0)
        .gap(16.0)
        .child(left_column(s, p))
        .child(
            col()
                .w(300.0)
                .gap(12.0)
                .child(modes(s, p))
                .child(options::options(s, p, true)),
        );
    let card = card.child(body);

    let message = d.range_error.clone().or_else(|| d.notice.clone());
    let card = match message {
        Some(message) => card.child(note(p, message, true)),
        None => card,
    };
    let selected = d.selected_count();
    card.child(footer(
        vec![action(
            p,
            "doc-import-cancel",
            "Cancel",
            true,
            false,
            |s: &mut AppState| s.cancel_doc_import(),
        )],
        vec![action(
            p,
            "doc-import-convert",
            format!("Convert {}", count_words(selected, kind)),
            selected > 0,
            true,
            |s: &mut AppState| s.doc_import_convert(),
        )],
    ))
}

/// The units column: bulk selection, the range field, the hidden toggle and the paged list.
fn left_column(s: &AppState, p: &Palette) -> El {
    let d = &s.doc_import;
    let toolbar = row()
        .w_full()
        .center_y()
        .gap(6.0)
        .child(action(
            p,
            "doc-import-select-visible",
            "Select visible",
            true,
            false,
            |s: &mut AppState| s.doc_import.select_visible(),
        ))
        .child(action(
            p,
            "doc-import-select-none",
            "Select none",
            true,
            false,
            |s: &mut AppState| s.doc_import.select_none(),
        ))
        .child(el().grow(1.0))
        .child(chip(
            p,
            "doc-import-show-hidden",
            "Show hidden",
            d.show_hidden,
            true,
            |s: &mut AppState| {
                let on = s.doc_import.show_hidden;
                s.doc_import.set_show_hidden(!on);
            },
        ));
    let range = row()
        .w_full()
        .center_y()
        .gap(6.0)
        .child(
            text_input(&d.range, type_::BODY)
                .key("doc-import-range")
                .label("Numbers to select, such as 2, 5-7")
                .single_line()
                .caret(p.accent, p.wash)
                .color(p.ink)
                .h(34.0)
                .padding(7.0)
                .radius(7.0)
                .fill(p.wash)
                .grow(1.0)
                .on_edit(range_edit),
        )
        .child(action(
            p,
            "doc-import-range-apply",
            "Select range",
            true,
            false,
            |s: &mut AppState| {
                let _ = s.doc_import.apply_range();
            },
        ));
    col()
        .grow(1.0)
        .gap(8.0)
        .child(toolbar)
        .child(range)
        .child(list(s, p))
}

/// One page of the unit list. Only the page on screen is built, so a long deck stays light.
fn list(s: &AppState, p: &Palette) -> El {
    let d = &s.doc_import;
    let units = d.units();
    let pages = units.len().div_ceil(LIST_PAGE).max(1);
    let page = d.list_page.min(pages - 1);
    let start = (page * LIST_PAGE).min(units.len());
    let end = (start + LIST_PAGE).min(units.len());
    let mut rows = col().w_full().gap(2.0);
    if units.is_empty() {
        rows = rows.child(note(p, "This file has no units to import.", true));
    }
    for (index, unit) in units.iter().enumerate().take(end).skip(start) {
        if unit.hidden && !d.show_hidden {
            continue;
        }
        let on = d.selected.get(index).copied().unwrap_or(false);
        rows = rows.child(unit_row(p, index, unit, on));
    }
    let mut column = col()
        .grow(1.0)
        .w_full()
        .gap(6.0)
        .child(scroll_body("doc-import-list", rows).grow(1.0));
    if pages > 1 {
        column = column.child(
            row()
                .w_full()
                .center_y()
                .gap(6.0)
                .child(action(
                    p,
                    "doc-import-page-prev",
                    "Previous",
                    page > 0,
                    false,
                    |s: &mut AppState| s.doc_import.page(-1),
                ))
                .child(note(p, format!("Page {} of {pages}", page + 1), false))
                .child(el().grow(1.0))
                .child(action(
                    p,
                    "doc-import-page-next",
                    "Next",
                    page + 1 < pages,
                    false,
                    |s: &mut AppState| s.doc_import.page(1),
                )),
        );
    }
    column
}

/// A unit's row: the whole row ticks the unit, and says so to assistive technology.
fn unit_row(p: &Palette, index: usize, unit: &UnitInfo, on: bool) -> El {
    let size = match unit.size_pt {
        Some([w, h]) => format!("{} × {} pt", w.round(), h.round()),
        None => "no fixed size".into(),
    };
    let detail = format!(
        "{}{} · {} objects",
        if unit.hidden { "hidden · " } else { "" },
        size,
        unit.objects
    );
    row()
        .key(format!("doc-import-unit-{}", unit.ordinal))
        .w_full()
        .center_y()
        .gap(10.0)
        .px(8.0)
        .py(6.0)
        .radius(6.0)
        .fill(if on { p.wash } else { p.panel })
        .hover_fill(p.wash)
        .cursor(Cursor::Pointer)
        .role("checkbox")
        .checked(on)
        .label(unit_name(unit))
        .focusable(true)
        .child(tick(p, on))
        .child(thumbnails::tile(p, unit, 84.0))
        .child(
            col()
                .grow(1.0)
                .gap(2.0)
                .child(text(unit_name(unit)).font(p.font_body()).color(p.ink))
                .child(note(p, detail, false)),
        )
        .on_press(move |s: &mut AppState| s.doc_import.toggle(index))
}

/// The tick glyph shown in a unit's row.
fn tick(p: &Palette, on: bool) -> El {
    col()
        .w(16.0)
        .h(16.0)
        .radius(4.0)
        .border(1.0, if on { p.accent } else { p.border })
        .fill(if on { p.accent } else { p.panel })
        .center()
        .child(
            text(if on { "✓" } else { " " })
                .font(p.font_label())
                .color(Color::WHITE),
        )
}

/// The two ways to convert. Automatic is always available; AI only when the backend can redraw.
fn modes(s: &AppState, p: &Palette) -> El {
    let d = &s.doc_import;
    let keys = d.selected_keys();
    let all_auto = keys.iter().all(|k| d.mode_of(k) == Mode::Automatic);
    let all_redraw = !keys.is_empty() && keys.iter().all(|k| d.mode_of(k) == Mode::Redraw);
    let ai = d.backend.redraw_available();
    col()
        .w_full()
        .gap(6.0)
        .child(note(p, "HOW TO CONVERT", false))
        .child(mode_card(
            p,
            "doc-import-mode-auto",
            "Automatic",
            "Local and deterministic. Nothing leaves this computer.",
            all_auto,
            true,
            |s: &mut AppState| s.doc_import.set_mode_for_selected(Mode::Automatic),
        ))
        .child(mode_card(
            p,
            "doc-import-mode-ai",
            "Redraw with AI",
            if ai {
                "Starts from the automatic conversion and changes the selected units in isolated drafts."
            } else {
                "Not available here: set up an agent in Settings first."
            },
            all_redraw,
            ai,
            |s: &mut AppState| s.doc_import.set_mode_for_selected(Mode::Redraw),
        ))
}

fn mode_card(
    p: &Palette,
    key: &str,
    heading: &'static str,
    body: &str,
    active: bool,
    enabled: bool,
    press: impl Fn(&mut AppState) + 'static,
) -> El {
    let card = col()
        .key(key.to_owned())
        .w_full()
        .gap(3.0)
        .px(10.0)
        .py(8.0)
        .radius(8.0)
        .border(1.0, if active { p.accent } else { p.border })
        .fill(if active {
            p.accent.alpha(0.10)
        } else {
            p.panel
        })
        .cursor(Cursor::Pointer)
        .role("radio")
        .checked(active)
        .label(heading)
        .focusable(enabled)
        .child(
            text(heading)
                .font(p.font_body())
                .color(if enabled { p.ink } else { p.muted }),
        )
        .child(note(p, body.to_owned(), false));
    if enabled {
        card.on_press(press)
    } else {
        card.disabled(true)
    }
}
