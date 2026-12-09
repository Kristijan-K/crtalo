//! In-place table cell editing and row/column structure actions for ordinary tables (`row_ids.is_empty()`).
//! ERD tables keep their own editor (`architecture.rs`) to preserve stable field IDs.
use super::chart::parse_paste;
use super::{AppState, Modal};
use crate::chart_source;
use crate::content::{self, TableEdit};
use crate::geometry::{self, Point};
use crate::scene::{Element, TableData};
use rune::TextEdit;

/// State of the in-place table cell editor (`Modal::Table`). Window state only: never saved or undone.
#[derive(Default)]
pub struct TableEditor {
    /// Element id of the table being edited.
    pub id: String,
    /// Active cell `(row, column)`.
    pub cell: Option<(usize, usize)>,
    pub cell_text: TextEdit,
    /// Why the last cell or structure change was refused, shown over the table.
    pub error: Option<String>,
}

impl TableEditor {
    pub(super) fn blur(&mut self) {
        self.cell_text.focused = false;
    }
}

/// Next or previous cell in reading order, respecting each row's length (e.g. a spanning header).
fn next_cell(
    rows: &[Vec<String>],
    row: usize,
    col: usize,
    backward: bool,
) -> Option<(usize, usize)> {
    if rows.is_empty() {
        return None;
    }
    if backward {
        if col > 0 {
            Some((row, col - 1))
        } else if row > 0 {
            let prev_len = rows[row - 1].len().max(1);
            Some((row - 1, prev_len - 1))
        } else {
            None
        }
    } else {
        let row_len = rows.get(row).map_or(1, |r| r.len().max(1));
        if col + 1 < row_len {
            Some((row, col + 1))
        } else if row + 1 < rows.len() {
            Some((row + 1, 0))
        } else {
            None
        }
    }
}

/// Index of the interval `edges` (`len >= 2`) containing `coord`, clamped to `0..edges.len() - 2`.
fn interval_index(edges: &[f32], coord: f32) -> usize {
    if edges.len() < 2 {
        return 0;
    }
    for i in 0..edges.len() - 1 {
        if coord <= edges[i + 1] {
            return i;
        }
    }
    edges.len() - 2
}

impl AppState {
    /// The single selected ordinary table (`row_ids.is_empty()`), if exactly one is selected.
    pub fn selected_ordinary_table(&self) -> Option<&Element> {
        let id = self.selected.first().filter(|_| self.selected.len() == 1)?;
        self.store
            .document
            .elements
            .iter()
            .find(|e| &e.id == id && e.table.as_ref().is_some_and(|t| t.row_ids.is_empty()))
    }

    /// The ordinary table currently open in `Modal::Table`.
    pub fn editing_table(&self) -> Option<&Element> {
        if self.modal != Modal::Table || self.table_edit.id.is_empty() {
            return None;
        }
        self.store.document.elements.iter().find(|e| {
            e.id == self.table_edit.id && e.table.as_ref().is_some_and(|t| t.row_ids.is_empty())
        })
    }

    /// Cell `(row, column)` under `world` inside an ordinary table, accounting for rotation and
    /// spanning header rows.
    pub(super) fn table_cell_at(e: &Element, world: Point) -> (usize, usize) {
        let Some(table) = e.table.as_ref() else {
            return (0, 0);
        };
        let Some(layout) = geometry::table_layout(e) else {
            return (0, 0);
        };
        let local = geometry::rotate(world, geometry::centre(e), -e.rotation);
        let row = interval_index(&layout.rows, local[1]).min(table.rows.len().saturating_sub(1));
        let row_len = table.rows.get(row).map_or(1, Vec::len);
        if row == 0 && table.header && row_len == 1 && layout.columns.len() > 2 {
            return (0, 0);
        }
        let col = interval_index(&layout.columns, local[0]).min(row_len.saturating_sub(1));
        (row, col)
    }

    fn ordinary_table_by_id(&self, id: &str) -> Result<(String, TableData), String> {
        let e = self
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == id && e.kind == "table")
            .ok_or_else(|| "The table no longer exists.".to_owned())?;
        if e.locked {
            return Err("This table is locked; unlock it first.".to_owned());
        }
        let table = e
            .table
            .as_ref()
            .filter(|t| t.row_ids.is_empty())
            .ok_or_else(|| "This element is not an ordinary table.".to_owned())?;
        Ok((e.id.clone(), table.clone()))
    }

    fn active_table_target(&self) -> Result<(String, TableData), String> {
        if self.modal == Modal::Table && !self.table_edit.id.is_empty() {
            return self.ordinary_table_by_id(&self.table_edit.id);
        }
        let e = self
            .selected_ordinary_table()
            .ok_or_else(|| "Select one table to edit it.".to_owned())?;
        self.ordinary_table_by_id(&e.id)
    }

    fn record_table_error(&mut self, error: String) {
        if self.modal == Modal::Table {
            self.table_edit.error = Some(error);
        } else {
            self.error = Some(error);
        }
    }

    fn apply_table_steps(&mut self, id: &str, steps: &[TableEdit]) -> Result<(), String> {
        let (id, _) = self.ordinary_table_by_id(id)?;
        let reading = chart_source::reading_links(&self.store.document, &id);
        let mut next = self.store.document.clone();
        let e = next
            .elements
            .iter_mut()
            .find(|e| e.id == id)
            .ok_or_else(|| "The table no longer exists.".to_owned())?;
        content::edit_table(e, steps)?;
        next.validate()
            .map_err(|err| format!("Table could not be saved: {err}"))?;
        chart_source::check_links(&next, &id, &reading)?;
        if !self.commit(next) {
            return Err(self
                .error
                .clone()
                .unwrap_or_else(|| "The table could not be saved.".into()));
        }
        Ok(())
    }

    /// Opens the in-place cell editor on `(row, column)` of table `id`.
    pub fn open_table_cell(&mut self, id: &str, row: usize, column: usize) {
        let Ok((id, table)) = self.ordinary_table_by_id(id) else {
            return;
        };
        if table.rows.is_empty() {
            return;
        }
        let r = row.min(table.rows.len() - 1);
        let row_len = table.rows[r].len();
        if row_len == 0 {
            return;
        }
        let c = column.min(row_len - 1);
        let value = table.rows[r][c].clone();
        self.selected = vec![id.clone()];
        self.context_menu = None;
        self.popover = None;
        self.table_edit = TableEditor {
            id,
            cell: Some((r, c)),
            cell_text: TextEdit::new(value),
            error: None,
        };
        self.table_edit.cell_text.focused = true;
        self.modal = Modal::Table;
        self.error = None;
    }

    /// Commits the currently open cell if its text changed. Returns whether a commit happened.
    fn commit_table_cell(&mut self) -> Result<bool, String> {
        let Some((row, column)) = self.table_edit.cell else {
            return Ok(false);
        };
        let (id, table) = self.ordinary_table_by_id(&self.table_edit.id)?;
        let current = table
            .rows
            .get(row)
            .and_then(|r| r.get(column))
            .ok_or_else(|| "That cell no longer exists.".to_owned())?;
        let text = self.table_edit.cell_text.text.clone();
        if &text == current {
            self.table_edit.error = None;
            return Ok(false);
        }
        self.apply_table_steps(&id, &[TableEdit::Cell { row, column, text }])?;
        self.table_edit.error = None;
        Ok(true)
    }

    /// Commits the active cell and moves focus to `(row, column)`.
    pub fn table_select_cell(&mut self, row: usize, column: usize) {
        if self.modal != Modal::Table {
            return;
        }
        let id = self.table_edit.id.clone();
        if let Err(error) = self.commit_table_cell() {
            self.table_edit.error = Some(error);
            return;
        }
        self.open_table_cell(&id, row, column);
    }

    /// Commits the active cell and moves to the next (`Tab`) or previous (`Shift+Tab`) cell.
    /// Pressing `Tab` at the bottom-right cell appends a new row and focuses its first cell.
    pub fn table_cell_tab(&mut self, backward: bool) {
        if self.modal != Modal::Table {
            return;
        }
        let Some((row, column)) = self.table_edit.cell else {
            return;
        };
        if let Err(error) = self.commit_table_cell() {
            self.table_edit.error = Some(error);
            return;
        }
        let Ok((id, table)) = self.ordinary_table_by_id(&self.table_edit.id) else {
            self.finish_table_edit(true);
            return;
        };
        match next_cell(&table.rows, row, column, backward) {
            Some((r, c)) => self.open_table_cell(&id, r, c),
            None if !backward => {
                let width = table.rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
                let new_row = table.rows.len();
                match self.apply_table_steps(
                    &id,
                    &[TableEdit::InsertRow {
                        at: new_row,
                        cells: vec![String::new(); width],
                    }],
                ) {
                    Ok(()) => self.open_table_cell(&id, new_row, 0),
                    Err(error) => self.table_edit.error = Some(error),
                }
            }
            None => {}
        }
    }

    /// Commits the active cell and moves down to the next row (`Enter`), or closes on the last row.
    pub fn table_cell_enter(&mut self) {
        if self.modal != Modal::Table {
            return;
        }
        let Some((row, column)) = self.table_edit.cell else {
            return;
        };
        if let Err(error) = self.commit_table_cell() {
            self.table_edit.error = Some(error);
            return;
        }
        let Ok((id, table)) = self.ordinary_table_by_id(&self.table_edit.id) else {
            self.finish_table_edit(true);
            return;
        };
        if row + 1 < table.rows.len() {
            self.open_table_cell(&id, row + 1, column);
        } else {
            self.close_table_editor();
        }
    }

    /// Finishes in-place table editing, committing the active cell unless `cancel` is true.
    pub fn finish_table_edit(&mut self, cancel: bool) {
        if self.modal != Modal::Table {
            return;
        }
        if !cancel && let Err(error) = self.commit_table_cell() {
            self.table_edit.error = Some(error);
            return;
        }
        self.close_table_editor();
    }

    fn close_table_editor(&mut self) {
        self.table_edit.blur();
        self.table_edit = TableEditor::default();
        self.modal = Modal::None;
    }

    /// Pastes a TSV or CSV range starting at the active cell, growing rows/columns as needed in
    /// one undo step. Returns false for plain single-cell text so the input handles it normally.
    pub fn table_paste_range(&mut self, text: &str) -> bool {
        if self.modal != Modal::Table {
            return false;
        }
        let Some((row, column)) = self.table_edit.cell else {
            return false;
        };
        let Some(pasted) = parse_paste(text) else {
            return false;
        };
        let Ok((id, table)) = self.ordinary_table_by_id(&self.table_edit.id) else {
            return true;
        };
        let current_width = table.rows.iter().map(Vec::len).max().unwrap_or(0);
        let paste_width = pasted.iter().map(Vec::len).max().unwrap_or(0);
        let needed_width = current_width.max(column + paste_width);
        let needed_rows = table.rows.len().max(row + pasted.len());
        let mut steps = Vec::new();
        for at in current_width..needed_width {
            steps.push(TableEdit::InsertColumn { at });
        }
        for at in table.rows.len()..needed_rows {
            steps.push(TableEdit::InsertRow {
                at,
                cells: vec![String::new(); needed_width],
            });
        }
        for (i, line) in pasted.iter().enumerate() {
            for (j, value) in line.iter().enumerate() {
                steps.push(TableEdit::Cell {
                    row: row + i,
                    column: column + j,
                    text: value.clone(),
                });
            }
        }
        match self.apply_table_steps(&id, &steps) {
            Ok(()) => self.close_table_editor(),
            Err(error) => self.table_edit.error = Some(error),
        }
        true
    }

    /// Adds a row after the active row (or at the bottom when no cell is open).
    pub fn table_add_row(&mut self) {
        if self.modal == Modal::Table
            && let Err(error) = self.commit_table_cell()
        {
            self.table_edit.error = Some(error);
            return;
        }
        let (id, table) = match self.active_table_target() {
            Ok(target) => target,
            Err(error) => return self.record_table_error(error),
        };
        let width = table.rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
        let (at, col) = match self.table_edit.cell.filter(|_| self.modal == Modal::Table) {
            Some((r, c)) => ((r + 1).min(table.rows.len()), c),
            None => (table.rows.len(), 0),
        };
        match self.apply_table_steps(
            &id,
            &[TableEdit::InsertRow {
                at,
                cells: vec![String::new(); width],
            }],
        ) {
            Ok(()) if self.modal == Modal::Table => self.open_table_cell(&id, at, col),
            Ok(()) => self.error = None,
            Err(error) => self.record_table_error(error),
        }
    }

    /// Removes the active row (or the last row when no cell is open).
    pub fn table_remove_row(&mut self) {
        let (id, table) = match self.active_table_target() {
            Ok(target) => target,
            Err(error) => return self.record_table_error(error),
        };
        let (at, col) = match self.table_edit.cell.filter(|_| self.modal == Modal::Table) {
            Some((r, c)) => (r.min(table.rows.len().saturating_sub(1)), c),
            None => (table.rows.len().saturating_sub(1), 0),
        };
        match self.apply_table_steps(&id, &[TableEdit::DeleteRow { at }]) {
            Ok(()) if self.modal == Modal::Table => {
                let next_r = at.min(table.rows.len().saturating_sub(2));
                self.open_table_cell(&id, next_r, col);
            }
            Ok(()) => self.error = None,
            Err(error) => self.record_table_error(error),
        }
    }

    /// Adds a column after the active column (or at the right edge when no cell is open).
    pub fn table_add_column(&mut self) {
        if self.modal == Modal::Table
            && let Err(error) = self.commit_table_cell()
        {
            self.table_edit.error = Some(error);
            return;
        }
        let (id, table) = match self.active_table_target() {
            Ok(target) => target,
            Err(error) => return self.record_table_error(error),
        };
        let width = table.rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
        let (row, at) = match self.table_edit.cell.filter(|_| self.modal == Modal::Table) {
            Some((r, c)) => (r, (c + 1).min(width)),
            None => (0, width),
        };
        match self.apply_table_steps(&id, &[TableEdit::InsertColumn { at }]) {
            Ok(()) if self.modal == Modal::Table => self.open_table_cell(&id, row, at),
            Ok(()) => self.error = None,
            Err(error) => self.record_table_error(error),
        }
    }

    /// Removes the active column (or the last column when no cell is open).
    pub fn table_remove_column(&mut self) {
        let (id, table) = match self.active_table_target() {
            Ok(target) => target,
            Err(error) => return self.record_table_error(error),
        };
        let width = table.rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
        let (row, at) = match self.table_edit.cell.filter(|_| self.modal == Modal::Table) {
            Some((r, c)) => (r, c.min(width.saturating_sub(1))),
            None => (0, width.saturating_sub(1)),
        };
        match self.apply_table_steps(&id, &[TableEdit::DeleteColumn { at }]) {
            Ok(()) if self.modal == Modal::Table => {
                let next_c = at.min(width.saturating_sub(2));
                self.open_table_cell(&id, row, next_c);
            }
            Ok(()) => self.error = None,
            Err(error) => self.record_table_error(error),
        }
    }

    /// Toggles the table's header row styling (`table.header`) as one undo step.
    pub fn table_toggle_header(&mut self) {
        if self.modal == Modal::Table
            && let Err(error) = self.commit_table_cell()
        {
            self.table_edit.error = Some(error);
            return;
        }
        let (id, _) = match self.active_table_target() {
            Ok(target) => target,
            Err(error) => return self.record_table_error(error),
        };
        let reading = chart_source::reading_links(&self.store.document, &id);
        let mut next = self.store.document.clone();
        if let Some(table) = next
            .elements
            .iter_mut()
            .find(|e| e.id == id)
            .and_then(|e| e.table.as_mut())
        {
            table.header = !table.header;
        }
        if let Err(err) = next.validate() {
            return self.record_table_error(format!("Table could not be saved: {err}"));
        }
        if let Err(err) = chart_source::check_links(&next, &id, &reading) {
            return self.record_table_error(err);
        }
        self.commit(next);
        self.table_edit.error = None;
        self.error = None;
    }

    /// Leaves the cell editor (committing any open cell) and opens the Markdown source editor.
    pub fn table_edit_source(&mut self) {
        if self.modal == Modal::Table
            && let Err(error) = self.commit_table_cell()
        {
            self.table_edit.error = Some(error);
            return;
        }
        let (id, table) = match self.active_table_target() {
            Ok(target) => target,
            Err(error) => return self.record_table_error(error),
        };
        self.close_table_editor();
        self.begin_source_edit(id, content::table_source(&table));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::state;
    use crate::scene::{Document, Element, Store, TableData};

    fn table_state(rows: Vec<Vec<&str>>) -> (AppState, String) {
        let mut s = state();
        let mut e = Element::new("table", 100.0, 100.0);
        e.id = "tbl".into();
        (e.w, e.h) = (360.0, 120.0);
        e.table = Some(TableData {
            rows: rows
                .into_iter()
                .map(|r| r.into_iter().map(str::to_owned).collect())
                .collect(),
            header: true,
            row_ids: Vec::new(),
        });
        let mut doc = Document::default();
        doc.elements.push(e);
        s.store = Store::new(doc).unwrap();
        s.selected = vec!["tbl".into()];
        (s, "tbl".into())
    }

    fn rows_of(s: &AppState, id: &str) -> Vec<Vec<String>> {
        s.store
            .document
            .elements
            .iter()
            .find(|e| e.id == id)
            .and_then(|e| e.table.as_ref())
            .unwrap()
            .rows
            .clone()
    }

    #[test]
    fn cell_navigation_with_tab_appends_row_at_end_and_shift_tab_steps_back() {
        let (mut s, id) = table_state(vec![vec!["A", "B"], vec!["1", "2"]]);
        s.open_table_cell(&id, 0, 1);
        s.table_edit.cell_text = TextEdit::new("Beta");
        s.table_cell_tab(false);
        assert_eq!(rows_of(&s, &id)[0], ["A", "Beta"]);
        assert_eq!(s.table_edit.cell, Some((1, 0)));
        assert_eq!(s.table_edit.cell_text.text, "1");

        s.table_cell_tab(false);
        assert_eq!(s.table_edit.cell, Some((1, 1)));

        // Tab at the bottom-right cell appends a new row and focuses its first cell.
        s.table_edit.cell_text = TextEdit::new("Two");
        s.table_cell_tab(false);
        assert_eq!(rows_of(&s, &id).len(), 3);
        assert_eq!(rows_of(&s, &id)[2], ["", ""]);
        assert_eq!(s.table_edit.cell, Some((2, 0)));

        // Shift+Tab steps backward without losing the active cell at (0, 0).
        s.table_cell_tab(true);
        assert_eq!(s.table_edit.cell, Some((1, 1)));
        assert_eq!(s.table_edit.cell_text.text, "Two");
    }

    #[test]
    fn adding_and_removing_rows_and_columns_work_selected_and_while_editing() {
        let (mut s, id) = table_state(vec![vec!["A", "B"], vec!["1", "2"]]);
        // Selected, not yet editing a cell: appends at end and grows width/height.
        s.table_add_row();
        assert_eq!(rows_of(&s, &id).len(), 3);
        s.table_add_column();
        assert_eq!(rows_of(&s, &id)[0].len(), 3);
        assert_eq!(
            s.store.document.elements[0].w, 540.0,
            "adding a column scales table width proportionally"
        );
        s.table_remove_column();
        assert_eq!(rows_of(&s, &id)[0].len(), 2);
        assert_eq!(s.store.document.elements[0].w, 360.0);
        s.table_remove_row();
        assert_eq!(rows_of(&s, &id).len(), 2);

        // While editing cell (0, 0), + Row inserts below row 0 and + Col inserts after col 0.
        s.open_table_cell(&id, 0, 0);
        s.table_edit.cell_text = TextEdit::new("Name");
        s.table_add_row();
        assert_eq!(rows_of(&s, &id)[0], ["Name", "B"]);
        assert_eq!(rows_of(&s, &id).len(), 3);
        assert_eq!(s.table_edit.cell, Some((1, 0)));

        s.table_add_column();
        assert_eq!(rows_of(&s, &id)[0], ["Name", "", "B"]);
        assert_eq!(s.table_edit.cell, Some((1, 1)));
    }

    #[test]
    fn pasting_tsv_range_grows_table_in_one_undo_step() {
        let (mut s, id) = table_state(vec![vec!["A", "B"], vec!["1", "2"]]);
        let before_rev = s.store.revision;
        s.open_table_cell(&id, 1, 1);
        assert!(s.table_paste_range("x\ty\nz\tw"));
        assert_eq!(s.modal, Modal::None);
        assert_eq!(
            rows_of(&s, &id),
            vec![vec!["A", "B", ""], vec!["1", "x", "y"], vec!["", "z", "w"],]
        );
        assert_eq!(s.store.revision, before_rev + 1);
        s.undo(false);
        assert_eq!(rows_of(&s, &id).len(), 2);
        assert_eq!(rows_of(&s, &id)[0].len(), 2);
    }
}
