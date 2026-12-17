//! The ordinary table's floating bar and in-place cell editor.
//!
//! Selecting a table shows a compact bar above it for adding/removing rows and columns, toggling the
//! header row, editing cells, or opening the Markdown source. Double-clicking any cell (or pressing
//! Enter / Ctrl+E) opens a cell-fitted input directly over that cell with Tab / Shift+Tab / Enter
//! navigation and spreadsheet range paste.
use super::inline_text::rune_align;
use super::{Palette, button, panel};
use crate::app::text::font_family;
use crate::app::{AppState, Modal};
use crate::geometry;
use crate::render::{Theme, text as typeset};
use crate::scene::Element;
use rune::tok::type_;
use rune::{Color, Cursor, El, Key, col, el, row, text, text_input};

const DANGER: &str = "#ae303c";
/// Room the bar takes above the table's top-left corner, in screen points.
const CLEARANCE: f32 = 52.0;
/// The top of the window the title bar and tools take up; the bar stays clear of it.
const ABOVE_CHROME: f32 = 120.0;
const BAR_WIDTH: f32 = 500.0;

fn danger() -> Color {
    rune::color::hex(DANGER).unwrap()
}

fn table_cell_key(s: &mut AppState, key: &rune::KeyEvent) -> bool {
    match key.key {
        Key::Tab => s.table_cell_tab(key.mods.shift),
        Key::Enter if s.table_edit.cell_text.preedit().is_some() => {}
        Key::Enter if key.mods.cmd || key.mods.ctrl => s.finish_table_edit(false),
        Key::Enter if key.mods.shift || key.mods.alt => s.table_edit.cell_text.insert("\n"),
        Key::Enter => s.table_cell_enter(),
        Key::Escape => s.finish_table_edit(true),
        _ => return false,
    }
    true
}

fn bar_button(
    p: &Palette,
    label: &str,
    key: &'static str,
    active: bool,
    enabled: bool,
    on_press: fn(&mut AppState),
) -> El {
    if enabled {
        button(p, label, active).key(key).on_press(on_press)
    } else {
        col()
            .key(key)
            .center()
            .px(10.0)
            .py(7.0)
            .radius(7.0)
            .fill(p.wash.alpha(0.45))
            .border(1.0, p.border.alpha(0.55))
            .role("button")
            .label(label.to_owned())
            .child(text(label.to_owned()).font(type_::BODY).color(p.muted))
    }
}

/// Floating bar shown above the selected (or actively edited) ordinary table.
pub(super) fn bar(s: &AppState, w: f32, p: &Palette) -> Option<El> {
    if s.versions.preview.is_some() {
        return None;
    }
    let table_el = if s.modal == Modal::Table {
        s.editing_table()?
    } else {
        s.selected_ordinary_table()?
    };
    if table_el.locked {
        return None;
    }
    let table = table_el.table.as_ref()?;
    let row_count = table.rows.len();
    let col_count = table.rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
    let editing = s.modal == Modal::Table && s.table_edit.id == table_el.id;

    let anchor = s.world_to_screen(table_el.x, table_el.y);
    let x = anchor[0].min(w - BAR_WIDTH - 8.0).max(8.0);
    let bottom = s.world_to_screen(table_el.x, table_el.y + table_el.h)[1];
    let y = if anchor[1] - CLEARANCE >= ABOVE_CHROME {
        anchor[1] - CLEARANCE
    } else {
        bottom + 10.0
    };

    let controls = row()
        .key("table-bar-list")
        .padding(6.0)
        .gap(4.0)
        .items_center()
        .child(bar_button(
            p,
            "+ Row",
            "table-row-add",
            false,
            true,
            |s: &mut AppState| s.table_add_row(),
        ))
        .child(bar_button(
            p,
            "- Row",
            "table-row-remove",
            false,
            row_count > 1,
            |s: &mut AppState| s.table_remove_row(),
        ))
        .child(bar_button(
            p,
            "+ Col",
            "table-col-add",
            false,
            true,
            |s: &mut AppState| s.table_add_column(),
        ))
        .child(bar_button(
            p,
            "- Col",
            "table-col-remove",
            false,
            col_count > 1,
            |s: &mut AppState| s.table_remove_column(),
        ))
        .child(bar_button(
            p,
            "Header",
            "table-header-toggle",
            table.header,
            true,
            |s: &mut AppState| s.table_toggle_header(),
        ))
        .child(if editing {
            button(p, "Done", true)
                .key("table-edit-done")
                .on_press(|s: &mut AppState| s.finish_table_edit(false))
        } else {
            button(p, "Edit cells", false)
                .key("table-edit-cells")
                .on_press(|s: &mut AppState| {
                    if let Some(id) = s.selected_ordinary_table().map(|e| e.id.clone()) {
                        s.open_table_cell(&id, 0, 0);
                    }
                })
        })
        .child(bar_button(
            p,
            "Source",
            "table-source",
            false,
            true,
            |s: &mut AppState| s.table_edit_source(),
        ));

    let mut body = col().gap(4.0).child(controls);
    if editing {
        body = body.child(
            super::muted_wrap(
                p,
                "Tab next cell · Enter row below · Shift+Enter newline · Esc cancel",
            )
            .px(6.0)
            .pb(4.0),
        );
    }
    if let Some(error) = s.table_edit.error.as_ref().filter(|_| editing) {
        body = body.child(
            text(error.clone())
                .font(type_::LABEL)
                .color(danger())
                .px(6.0)
                .pb(4.0)
                .w(BAR_WIDTH - 12.0)
                .wrap(),
        );
    }
    Some(panel(p).key("table-bar").absolute(x, y).child(body))
}

/// World-space rectangle `[left, top, width, height]` of cell `(r, c)`, with center rotated when
/// the table is rotated.
fn cell_screen_rect(
    s: &AppState,
    target: &Element,
    layout: &geometry::TableLayout,
    r: usize,
    c: usize,
    spanning: bool,
) -> ([f32; 4], f32) {
    let (left, right) = if spanning {
        (layout.columns[0], layout.columns[layout.columns.len() - 1])
    } else {
        (layout.columns[c], layout.columns[c + 1])
    };
    let (top, bottom) = (layout.rows[r], layout.rows[r + 1]);
    let zoom = s.store.document.viewport.zoom;
    let world_w = (right - left).max(12.0);
    let world_h = (bottom - top).max(12.0);
    let [sx, sy] = if target.rotation == 0.0 {
        s.world_to_screen(left, top)
    } else {
        let centre = geometry::rotate(
            [(left + right) * 0.5, (top + bottom) * 0.5],
            geometry::centre(target),
            target.rotation,
        );
        let [cx, cy] = s.world_to_screen(centre[0], centre[1]);
        [cx - world_w * zoom * 0.5, cy - world_h * zoom * 0.5]
    };
    let pad = 10.0_f32.min(world_w * 0.15) * zoom;
    ([sx, sy, world_w * zoom, world_h * zoom], pad)
}

/// In-place cell editor overlay rendered while `Modal::Table` is open.
pub(super) fn editor(mut root: El, s: &AppState, w: f32, h: f32, p: &Palette, theme: &Theme) -> El {
    let Some(target) = s.editing_table() else {
        return root;
    };
    let Some(table) = target.table.as_ref() else {
        return root;
    };
    let Some(layout) = geometry::table_layout(target) else {
        return root;
    };
    let Some((active_r, active_c)) = s.table_edit.cell else {
        return root;
    };

    let scrim = el()
        .key("table-editor-scrim")
        .absolute(0.0, 0.0)
        .size(w, h)
        .on_press(|s: &mut AppState| s.finish_table_edit(false));
    root = root.child(scrim);

    let header_rows = usize::from(table.header && !table.rows.is_empty());
    let zoom = s.store.document.viewport.zoom;
    let mut active_el: Option<El> = None;

    for (r, row_cells) in table.rows.iter().enumerate() {
        let spanning = r < header_rows && row_cells.len() == 1 && layout.columns.len() > 2;
        for c in 0..row_cells.len() {
            let ([x, y, cw, ch], pad) = cell_screen_rect(s, target, &layout, r, c, spanning);
            if (r, c) == (active_r, active_c) {
                let heading = r < header_rows;
                let header_fill = theme.color(&target.style.fill);
                let bg = if heading && header_fill.a > 0.0 {
                    header_fill
                } else {
                    theme.panel
                };
                let color = match (&target.style.text_color, heading && header_fill.a > 0.1) {
                    (Some(col_str), _) => theme.color(col_str),
                    (None, true) => theme.on(header_fill),
                    (None, false) => theme.on(theme.panel),
                };
                let size = (layout.font_size * zoom).max(11.0);
                let weight = if heading { 600.0 } else { 450.0 };
                let align = rune_align(geometry::align(target));
                let font = geometry::font(target);
                let field = text_input(
                    &s.table_edit.cell_text,
                    rune::tok::TextStyle::new(size, weight)
                        .family(font_family(font))
                        .lh(size * typeset::LINE),
                )
                .key("table-cell-input")
                .label(format!("Table cell row {} column {}", r + 1, c + 1))
                .align(align)
                .color(color)
                .caret(p.accent, p.accent.alpha(0.25))
                .w((cw - pad * 2.0).max(24.0))
                .min_h(size * typeset::LINE)
                .on_edit(|s: &mut AppState| &mut s.table_edit.cell_text)
                .on_submit(|s: &mut AppState, _| s.table_cell_enter())
                .on_input_paste(|s: &mut AppState, content, _tx| {
                    s.table_paste_range(content.text())
                })
                .on_input_key(|s: &mut AppState, key, _tx| table_cell_key(s, key));

                active_el = Some(
                    el().key("table-cell-active")
                        .absolute(x, y)
                        .min_w(cw)
                        .min_h(ch)
                        .fill(bg)
                        .border(2.0, p.accent)
                        .px(pad)
                        .py((2.0 * zoom).max(2.0))
                        .center()
                        .child(field),
                );
            } else {
                root = root.child(
                    el().key(format!("table-cell-{r}-{c}"))
                        .absolute(x, y)
                        .size(cw, ch)
                        .cursor(Cursor::Text)
                        .on_press(move |s: &mut AppState| s.table_select_cell(r, c)),
                );
            }
        }
    }

    if let Some(active) = active_el {
        root = root.child(active);
    }
    if let Some(bar_el) = bar(s, w, p) {
        root = root.child(bar_el);
    }
    root
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{rt_for, state};
    use crate::scene::{Document, Store, TableData};
    use rune::{KeyEvent, Mods, Runtime};

    fn table_doc() -> AppState {
        let mut s = state();
        let mut e = Element::new("table", 200.0, 220.0);
        e.id = "t".into();
        (e.w, e.h) = (360.0, 120.0);
        e.table = Some(TableData {
            rows: vec![
                vec!["City".into(), "Nights".into()],
                vec!["Lisbon".into(), "3".into()],
            ],
            header: true,
            row_ids: Vec::new(),
        });
        let mut doc = Document::default();
        doc.elements.push(e);
        s.store = Store::new(doc).unwrap();
        s.selected = vec!["t".into()];
        s
    }

    fn has(rt: &Runtime<AppState>, key: &str) -> bool {
        rt.elements()
            .into_iter()
            .any(|e| e.key.as_deref() == Some(key))
    }

    fn click(rt: &mut Runtime<AppState>, key: &str) {
        let info = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} is not on screen"));
        let cx = info.rect[0] + info.rect[2] * 0.5;
        let cy = info.rect[1] + info.rect[3] * 0.5;
        rt.pointer_down(cx, cy);
        rt.pointer_up(cx, cy);
        rt.frame(0.03);
    }

    fn press(rt: &mut Runtime<AppState>, key: Key, mods: Mods) {
        rt.key(KeyEvent { key, mods });
        rt.frame(0.03);
    }

    fn rows(rt: &Runtime<AppState>) -> Vec<Vec<String>> {
        rt.state.store.document.elements[0]
            .table
            .as_ref()
            .unwrap()
            .rows
            .clone()
    }

    #[test]
    fn bar_adds_and_removes_rows_and_columns_and_edits_cells_in_place() {
        let mut rt = rt_for(table_doc());
        rt.on_key = Some(crate::app::on_key);
        rt.frame(0.03);

        assert!(has(&rt, "table-bar"));
        click(&mut rt, "table-row-add");
        assert_eq!(rows(&rt).len(), 3);
        click(&mut rt, "table-col-add");
        assert_eq!(rows(&rt)[0].len(), 3);

        click(&mut rt, "table-edit-cells");
        assert_eq!(rt.state.modal, Modal::Table);
        assert!(has(&rt, "table-cell-input"));

        // Click another cell directly to edit it.
        click(&mut rt, "table-cell-1-1");
        assert_eq!(rt.state.table_edit.cell, Some((1, 1)));
        press(&mut rt, Key::Text("5".into()), Mods::default());
        press(&mut rt, Key::Tab, Mods::default());
        assert_eq!(rows(&rt)[1][1], "35");
        assert_eq!(rt.state.table_edit.cell, Some((1, 2)));

        // Shift+Enter inserts a newline inside the cell instead of closing.
        press(&mut rt, Key::Text("a".into()), Mods::default());
        press(
            &mut rt,
            Key::Enter,
            Mods {
                shift: true,
                ..Mods::default()
            },
        );
        press(&mut rt, Key::Text("b".into()), Mods::default());
        assert_eq!(rt.state.modal, Modal::Table);
        click(&mut rt, "table-edit-done");
        assert_eq!(rt.state.modal, Modal::None);
        assert_eq!(rows(&rt)[1][2], "a\nb");
    }

    #[test]
    fn source_button_opens_markdown_source_fallback() {
        let mut rt = rt_for(table_doc());
        rt.frame(0.03);
        click(&mut rt, "table-source");
        assert_eq!(rt.state.modal, Modal::Text);
        assert!(rt.state.edit.text.contains("| City | Nights |"));
    }

    #[test]
    fn double_click_opens_clicked_cell_enter_moves_down_and_escape_cancels() {
        let mut rt = rt_for(table_doc());
        rt.on_key = Some(crate::app::on_key);
        rt.frame(0.03);

        // Double-click cell (1, 1) ("3") on the canvas.
        let layout = geometry::table_layout(&rt.state.store.document.elements[0]).unwrap();
        let target_pt = rt.state.world_to_screen(
            (layout.columns[1] + layout.columns[2]) * 0.5,
            (layout.rows[1] + layout.rows[2]) * 0.5,
        );
        rt.pointer_down(target_pt[0], target_pt[1]);
        rt.pointer_up(target_pt[0], target_pt[1]);
        rt.frame(0.04);
        rt.pointer_down(target_pt[0], target_pt[1]);
        rt.pointer_up(target_pt[0], target_pt[1]);
        rt.frame(0.04);
        assert_eq!(rt.state.modal, Modal::Table);
        assert_eq!(rt.state.table_edit.cell, Some((1, 1)));
        assert_eq!(rt.state.table_edit.cell_text.text, "3");

        // Escape cancels unsaved typing without modifying the table.
        press(&mut rt, Key::Text("9".into()), Mods::default());
        assert_eq!(rt.state.table_edit.cell_text.text, "39");
        press(&mut rt, Key::Escape, Mods::default());
        assert_eq!(rt.state.modal, Modal::None);
        assert_eq!(rows(&rt)[1][1], "3");

        // Open (0, 1) and press Enter: commits and moves down to (1, 1); Enter again saves and closes.
        rt.update(|s, _| s.open_table_cell("t", 0, 1));
        rt.frame(0.03);
        press(&mut rt, Key::Text("!".into()), Mods::default());
        press(&mut rt, Key::Enter, Mods::default());
        assert_eq!(rows(&rt)[0][1], "Nights!");
        assert_eq!(rt.state.modal, Modal::Table);
        assert_eq!(rt.state.table_edit.cell, Some((1, 1)));
        press(&mut rt, Key::Enter, Mods::default());
        assert_eq!(rt.state.modal, Modal::None);

        // Header toggle updates `table.header` in one undo step.
        click(&mut rt, "table-header-toggle");
        assert!(
            !rt.state.store.document.elements[0]
                .table
                .as_ref()
                .unwrap()
                .header
        );
    }
}
