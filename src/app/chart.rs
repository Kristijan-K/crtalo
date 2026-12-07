//! The chart editor: the bar over a selected chart and its panels for data, series, and axes and
//! labels. Every change goes through `chart_source::apply`, so it is one undo step, and a refused change
//! leaves the source and the history alone. A chart linked to a table (`data_from`) edits that table
//! instead, so its data lives in one place.
use super::{AppState, Modal};
use crate::chart::{self, Chart, Kind, Look};
use crate::chart_source::{self, Op};
use crate::content::{self, TableEdit};
use crate::scene::{Author, Element, TableData};
use rune::TextEdit;

/// The panels of the chart editor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Data,
    Series,
    Axes,
}

/// A chart's data grid: its rows, header first. When the chart is linked, the rows are the table's and
/// `table` names it, so the grid edits the table.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Grid {
    pub rows: Vec<Vec<String>>,
    pub table: Option<String>,
}

/// One change to the shape of a grid: a row or a column added, or one removed (by its index).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GridEdit {
    AddRow,
    RemoveRow(usize),
    AddColumn,
    RemoveColumn(usize),
}

/// Rows a chart's grid builds at once; the rest are shown a page at a time, so a large grid stays quick.
pub const GRID_ROWS: usize = 200;

/// What an inline text box open on the canvas edits: the chart's own title, or one axis's
/// title, by its `chart_source` option key and the box its text draws in (world coordinates).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum InlineBox {
    Title,
    Axis { key: &'static str, rect: [f32; 4] },
}

/// The chart editor's form and the grid cell being typed in. Window state only: never saved or undone.
pub struct ChartEditor {
    pub tab: Tab,
    /// The grid cell being typed in, as (row, column). Row 0 is the header.
    pub cell: Option<(usize, usize)>,
    pub cell_text: TextEdit,
    /// The series the Series panel shows, by name.
    pub series: Option<String>,
    pub series_name: TextEdit,
    pub title: TextEdit,
    pub subtitle: TextEdit,
    pub x_title: TextEdit,
    pub y_title: TextEdit,
    pub y_min: TextEdit,
    pub y_max: TextEdit,
    pub y_format: TextEdit,
    /// The inline text box open on the canvas, if any (a double-click on the title or an axis
    /// title), instead of the Axes panel.
    pub inline: Option<InlineBox>,
    /// The inline box's text, while `inline` is set.
    pub inline_text: TextEdit,
    /// Why the last change was refused, shown in the editor.
    pub error: Option<String>,
    /// What the last change did, shown in the editor.
    pub message: Option<String>,
    /// How many grid rows are built; more are added by "Show more rows".
    pub rows_shown: usize,
}

impl Default for ChartEditor {
    fn default() -> Self {
        Self {
            tab: Tab::Data,
            cell: None,
            cell_text: TextEdit::new(""),
            series: None,
            series_name: TextEdit::new(""),
            title: TextEdit::new(""),
            subtitle: TextEdit::new(""),
            x_title: TextEdit::new(""),
            y_title: TextEdit::new(""),
            y_min: TextEdit::new(""),
            y_max: TextEdit::new(""),
            y_format: TextEdit::new(""),
            inline: None,
            inline_text: TextEdit::new(""),
            error: None,
            message: None,
            rows_shown: GRID_ROWS,
        }
    }
}

impl ChartEditor {
    fn blur(&mut self) {
        for field in [
            &mut self.cell_text,
            &mut self.series_name,
            &mut self.title,
            &mut self.subtitle,
            &mut self.x_title,
            &mut self.y_title,
            &mut self.y_min,
            &mut self.y_max,
            &mut self.y_format,
            &mut self.inline_text,
        ] {
            field.focused = false;
        }
    }

    fn refused(&mut self, error: String) {
        self.error = Some(error);
        self.message = None;
    }

    fn applied(&mut self, what: &str) {
        self.error = None;
        self.message = Some(what.to_owned());
    }
}

/// A value typed into a grid cell: empty is a gap, anything else must be a finite number.
pub fn parse_value(text: &str) -> Result<Option<f64>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    text.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .map(Some)
        .ok_or_else(|| format!("{text} is not a number"))
}

/// Splits pasted text into a grid of cells: rows on newlines, cells on tabs if any line holds
/// one, else on commas. A single cell with no delimiter at all is not a range: None lets the
/// field paste the text as typed.
fn parse_paste(text: &str) -> Option<Vec<Vec<String>>> {
    let mut lines: Vec<&str> = text.split('\n').map(|l| l.trim_end_matches('\r')).collect();
    if lines.len() > 1 && lines.last() == Some(&"") {
        lines.pop();
    }
    if lines.is_empty() {
        return None;
    }
    let tabbed = lines.iter().any(|l| l.contains('\t'));
    if lines.len() == 1 && !tabbed && !lines[0].contains(',') {
        return None;
    }
    Some(
        lines
            .iter()
            .map(|line| {
                if tabbed {
                    line.split('\t').map(str::to_owned).collect()
                } else {
                    line.split(',').map(str::to_owned).collect()
                }
            })
            .collect(),
    )
}

/// The cell after `(row, column)` in reading order (left to right, top to bottom), or the one
/// before it when `backward`. None past either edge of the grid.
fn next_cell(
    rows: &[Vec<String>],
    row: usize,
    column: usize,
    backward: bool,
) -> Option<(usize, usize)> {
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    if backward {
        if column > 0 {
            Some((row, column - 1))
        } else if row > 0 {
            Some((row - 1, width.saturating_sub(1)))
        } else {
            None
        }
    } else if column + 1 < width {
        Some((row, column + 1))
    } else if row + 1 < rows.len() {
        Some((row + 1, 0))
    } else {
        None
    }
}

/// A name no other item of \`taken\` has: the base word, then the first free number after it.
fn free_name<'a>(base: &str, taken: impl Iterator<Item = &'a String> + Clone) -> String {
    (1..)
        .map(|n| format!("{base} {n}"))
        .find(|name| !taken.clone().any(|t| t == name))
        .unwrap_or_else(|| base.to_owned())
}

/// A series step that changes nothing yet; each setting is filled in by the caller.
fn series_step(name: &str) -> Op {
    Op::SetSeries {
        name: name.to_owned(),
        colour: None,
        fill: None,
        trace: None,
        dash: None,
        axis_right: None,
        hidden: None,
    }
}

impl AppState {
    /// The single selected chart, if exactly one chart is selected.
    pub fn selected_chart(&self) -> Option<&Element> {
        let id = self.selected.first().filter(|_| self.selected.len() == 1)?;
        self.store
            .document
            .elements
            .iter()
            .find(|e| &e.id == id && e.kind == "chart")
    }

    /// The selected chart's id and source, for an edit. Refused when none is selected, or it is locked.
    fn chart_source_text(&self) -> Result<(String, String), String> {
        let e = self
            .selected_chart()
            .ok_or_else(|| "Select one chart to edit it.".to_owned())?;
        if e.locked {
            return Err("This chart is locked; unlock it first.".to_owned());
        }
        let text = e
            .chart
            .as_ref()
            .map(|c| c.text.clone())
            .ok_or_else(|| "This element has no chart source.".to_owned())?;
        Ok((e.id.clone(), text))
    }

    /// The chart as it reads now, with a linked table's rows written in as its data.
    pub fn chart_model(&self, e: &Element) -> Result<Chart, String> {
        let document = &self.store.document;
        let find = |id: &str| document.elements.iter().find(|x| x.id == id);
        let text = match chart::linked(e, &find)? {
            Some(resolved) => resolved.chart.map(|c| c.text).unwrap_or_default(),
            None => e.chart.as_ref().map(|c| c.text.clone()).unwrap_or_default(),
        };
        chart::parse(&text)
    }

    /// The data grid of a chart: a linked chart's table rows (which the grid edits), or the chart's own.
    pub fn chart_grid(&self, e: &Element) -> Result<Grid, String> {
        if let Some(id) = chart_source::linked_table(e) {
            let table = self
                .store
                .document
                .elements
                .iter()
                .find(|t| t.id == id && t.table.as_ref().is_some_and(|t| t.row_ids.is_empty()))
                .and_then(|t| t.table.as_ref())
                .ok_or_else(|| {
                    format!("The chart is linked to table {id}, which is not an ordinary table in this drawing.")
                })?;
            return Ok(Grid {
                rows: table.rows.clone(),
                table: Some(id),
            });
        }
        Ok(Grid {
            rows: self.chart_model(e)?.grid(),
            table: None,
        })
    }

    /// Applies chart steps to the selected chart as one undoable edit. A refused step changes nothing.
    fn apply_chart_ops(&mut self, ops: Vec<Op>) -> Result<(), String> {
        let (id, current) = self.chart_source_text()?;
        let next = chart_source::apply(&current, &ops)?;
        self.set_chart_text(&id, next)
    }

    /// Writes a chart's source as one committed step.
    fn set_chart_text(&mut self, id: &str, text: String) -> Result<(), String> {
        let mut next = self.store.document.clone();
        let element = next
            .elements
            .iter_mut()
            .find(|e| e.id == id)
            .ok_or_else(|| "The chart no longer exists.".to_owned())?;
        let data = element
            .chart
            .as_mut()
            .ok_or_else(|| "This element has no chart source.".to_owned())?;
        data.text = text;
        self.commit_chart(next)
    }

    /// Applies table steps to the table a chart is linked to, as one undoable edit.
    /// A chart linked to the table that would stop reading refuses the edit, unless it did not read
    /// before, so a repair still goes through.
    fn apply_table_edits(&mut self, table: &str, steps: &[TableEdit]) -> Result<(), String> {
        let reading = chart_source::reading_links(&self.store.document, table);
        let mut next = self.store.document.clone();
        let element = next
            .elements
            .iter_mut()
            .find(|e| e.id == table)
            .ok_or_else(|| format!("The linked table {table} is not in this drawing."))?;
        if element.locked {
            return Err(format!(
                "The linked table {table} is locked; unlock it to edit the chart's data."
            ));
        }
        let header = |e: &Element| {
            e.table
                .as_ref()
                .and_then(|t| t.rows.first().cloned())
                .unwrap_or_default()
        };
        let before = header(element);
        content::edit_table(element, steps)?;
        let after = header(element);
        // The charts' series lines follow a renamed or removed column, in the same step.
        if before != after {
            for e in &mut next.elements {
                if chart_source::linked_table(e).as_deref() != Some(table) {
                    continue;
                }
                if let Some(data) = e.chart.as_mut() {
                    data.text = chart_source::follow_header(&data.text, &before, &after);
                }
            }
        }
        chart_source::check_links(&next, table, &reading)?;
        self.commit_chart(next)
    }

    fn commit_chart(&mut self, next: crate::scene::Document) -> Result<(), String> {
        if self.commit(next) {
            return Ok(());
        }
        Err(self
            .error
            .clone()
            .unwrap_or_else(|| "The chart could not be saved.".to_owned()))
    }

    /// The selected chart's id and its grid, for a grid change.
    fn selected_grid(&self) -> Result<(String, Grid), String> {
        let e = self
            .selected_chart()
            .ok_or_else(|| "Select one chart to edit it.".to_owned())?;
        if e.locked {
            return Err("This chart is locked; unlock it first.".to_owned());
        }
        Ok((e.id.clone(), self.chart_grid(e)?))
    }

    /// Opens the chart editor on a panel for the selected chart.
    pub fn open_chart_edit(&mut self, tab: Tab) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        if let Err(error) = self.chart_source_text() {
            self.error = Some(error);
            return;
        }
        self.chart_edit = ChartEditor {
            tab,
            ..ChartEditor::default()
        };
        self.load_label_fields();
        self.modal = Modal::Chart;
        self.context_menu = None;
    }

    /// Fills the title, axis and format fields from the selected chart, so saving keeps what is there.
    fn load_label_fields(&mut self) {
        let Some(e) = self.selected_chart() else {
            return;
        };
        let Ok(chart) = self.chart_model(e) else {
            return;
        };
        let text = |value: &Option<String>| value.clone().unwrap_or_default();
        let number = |value: Option<f64>| value.map(|v| v.to_string()).unwrap_or_default();
        let fields = &mut self.chart_edit;
        fields.title = TextEdit::new(text(&chart.title));
        fields.subtitle = TextEdit::new(text(&chart.subtitle));
        fields.x_title = TextEdit::new(text(&chart.x.title));
        fields.y_title = TextEdit::new(text(&chart.y.title));
        fields.y_min = TextEdit::new(number(chart.y.min));
        fields.y_max = TextEdit::new(number(chart.y.max));
        fields.y_format = TextEdit::new(text(&chart.y.format));
    }

    /// Closes the chart editor. The source is untouched.
    pub fn close_chart_edit(&mut self) {
        self.chart_edit.blur();
        self.chart_edit = ChartEditor::default();
        if self.modal == Modal::Chart {
            self.modal = Modal::None;
        }
    }

    /// Opens the selected chart's source in the whole-source editor.
    pub fn edit_chart_source(&mut self) {
        let Ok((id, source)) = self.chart_source_text() else {
            self.chart_edit
                .refused("Select one unlocked chart to edit it.".into());
            return;
        };
        self.close_chart_edit();
        self.edit_id = Some(id.clone());
        self.draft_text = None;
        self.edit = rune::TextEdit::new(source);
        self.edit.focused = true;
        self.selected = vec![id];
        self.modal = Modal::Text;
    }

    /// Opens an inline text box over the chart's title, for a double-click there: like the
    /// inline text a shape's label opens. Enter saves through the source as one undo step;
    /// Escape (the chart editor's own, in `app::keys`) cancels and the source is untouched.
    pub fn edit_chart_title(&mut self, id: &str) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let Some(e) = self.store.document.elements.iter().find(|e| e.id == id) else {
            return;
        };
        if e.locked {
            return;
        }
        let title = self
            .chart_model(e)
            .ok()
            .and_then(|c| c.title)
            .unwrap_or_default();
        self.selected = vec![id.to_owned()];
        self.chart_edit = ChartEditor {
            inline: Some(InlineBox::Title),
            inline_text: TextEdit::new(title),
            ..ChartEditor::default()
        };
        self.chart_edit.inline_text.focused = true;
        self.modal = Modal::Chart;
    }

    /// Opens an inline text box over an axis title, for a double-click there: the same box as
    /// `edit_chart_title`, placed over `rect` (world coordinates) and saving to `key` instead
    /// (`"x_title"` or `"y_title"`).
    pub fn edit_axis_title(&mut self, id: &str, key: &'static str, rect: [f32; 4]) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let Some(e) = self.store.document.elements.iter().find(|e| e.id == id) else {
            return;
        };
        if e.locked {
            return;
        }
        let chart = self.chart_model(e).ok();
        let title = match key {
            "y_title" => chart.and_then(|c| c.y.title),
            _ => chart.and_then(|c| c.x.title),
        }
        .unwrap_or_default();
        self.selected = vec![id.to_owned()];
        self.chart_edit = ChartEditor {
            inline: Some(InlineBox::Axis { key, rect }),
            inline_text: TextEdit::new(title),
            ..ChartEditor::default()
        };
        self.chart_edit.inline_text.focused = true;
        self.modal = Modal::Chart;
    }

    /// Saves the open inline box (the title, or an axis title) through the chart's source, as
    /// one undo step. A blank value clears it, as the Axes panel's "Save labels" does.
    pub fn chart_inline_save(&mut self) {
        let Some(target) = self.chart_edit.inline else {
            return;
        };
        let Ok((id, text)) = self.chart_source_text() else {
            self.close_chart_edit();
            return;
        };
        let key = match target {
            InlineBox::Title => "title",
            InlineBox::Axis { key, .. } => key,
        };
        let value = self.chart_edit.inline_text.text.trim().to_owned();
        let result = chart_source::apply(
            &text,
            &[Op::SetOption {
                key: key.into(),
                value,
            }],
        )
        .and_then(|next| self.set_chart_text(&id, next));
        match result {
            Ok(()) => self.close_chart_edit(),
            Err(error) => self.error = Some(error),
        }
    }

    /// Switches the panel shown.
    pub fn chart_show(&mut self, tab: Tab) {
        self.chart_edit.tab = tab;
        self.chart_edit.cell = None;
        self.chart_edit.error = None;
        if tab == Tab::Axes {
            self.load_label_fields();
        }
    }

    /// Changes the chart type word. The data and the series styles stay as they are.
    pub fn chart_set_type(&mut self, word: &str) {
        let result = self.apply_chart_ops(vec![Op::SetType(word.to_owned())]);
        self.chart_result(result, &format!("Now a {word} chart."));
    }

    /// Sets the look: clean shapes, or the element's own hand.
    pub fn chart_set_look(&mut self, look: Look) {
        let value = match look {
            Look::Clean => "clean",
            Look::Hand => "hand",
        };
        let result = self.apply_chart_ops(vec![Op::SetOption {
            key: "look".into(),
            value: value.into(),
        }]);
        self.chart_result(result, &format!("Look is {value}."));
    }

    fn chart_result(&mut self, result: Result<(), String>, what: &str) {
        match result {
            Ok(()) => self.chart_edit.applied(what),
            Err(error) => self.chart_edit.refused(error),
        }
    }

    /// Starts typing in a grid cell. The first row is the header, and the first column the categories.
    pub fn chart_edit_cell(&mut self, row: usize, column: usize) {
        let grid = match self.selected_grid() {
            Ok((_, grid)) => grid,
            Err(error) => {
                self.chart_edit.refused(error);
                return;
            }
        };
        let Some(text) = grid.rows.get(row).and_then(|r| r.get(column)) else {
            self.chart_edit.refused("There is no such cell.".into());
            return;
        };
        self.chart_edit.cell_text = TextEdit::new(text.clone());
        self.chart_edit.cell_text.focused = true;
        self.chart_edit.cell = Some((row, column));
        self.chart_edit.error = None;
    }

    /// Saves the cell being typed in. A refused value keeps the cell open with the reason.
    pub fn chart_cell_save(&mut self) {
        let Some((row, column)) = self.chart_edit.cell else {
            return;
        };
        let text = self.chart_edit.cell_text.text.trim().to_owned();
        match self.write_cell(row, column, &text) {
            Ok(()) => {
                self.chart_edit.cell = None;
                self.chart_edit.cell_text.focused = false;
                self.chart_edit.applied("Saved the cell.");
            }
            Err(error) => self.chart_edit.refused(error),
        }
    }

    /// Cancels the cell being typed in (Escape): it closes without saving, and the grid keeps
    /// its old value.
    pub fn chart_cell_cancel(&mut self) {
        self.chart_edit.cell_text.focused = false;
        self.chart_edit.cell = None;
        self.chart_edit.error = None;
    }

    /// Saves the cell being typed in and opens the next one (Tab) or the previous one
    /// (Shift+Tab), in reading order. A refused value keeps the cell open with the reason, and
    /// the cursor does not move. Each save is still one undo step.
    pub fn chart_cell_tab(&mut self, backward: bool) {
        let Some((row, column)) = self.chart_edit.cell else {
            return;
        };
        let text = self.chart_edit.cell_text.text.trim().to_owned();
        if let Err(error) = self.write_cell(row, column, &text) {
            self.chart_edit.refused(error);
            return;
        }
        self.chart_edit.applied("Saved the cell.");
        let Ok((_, grid)) = self.selected_grid() else {
            self.chart_edit.cell = None;
            return;
        };
        match next_cell(&grid.rows, row, column, backward) {
            Some((r, c)) => self.chart_edit_cell(r, c),
            None => self.chart_edit.cell = None,
        }
    }

    /// Saves the cell being typed in and opens the cell below it (Enter). At the grid's last row
    /// it just closes. A refused value keeps the cell open with the reason.
    pub fn chart_cell_enter(&mut self) {
        let Some((row, column)) = self.chart_edit.cell else {
            return;
        };
        let text = self.chart_edit.cell_text.text.trim().to_owned();
        if let Err(error) = self.write_cell(row, column, &text) {
            self.chart_edit.refused(error);
            return;
        }
        self.chart_edit.applied("Saved the cell.");
        let Ok((_, grid)) = self.selected_grid() else {
            self.chart_edit.cell = None;
            return;
        };
        if row + 1 < grid.rows.len() {
            self.chart_edit_cell(row + 1, column);
        } else {
            self.chart_edit.cell = None;
        }
    }

    /// Fills cells with a pasted tab- or comma-separated range, from the open cell rightwards and
    /// downwards, adding rows and series (or the linked table's rows and columns) as needed, as
    /// one undo step. Returns false for a plain value with no delimiter, which the field pastes
    /// as typed; true for a range, whether it is refused or not.
    pub fn chart_paste_range(&mut self, text: &str) -> bool {
        let Some((row, column)) = self.chart_edit.cell else {
            return false;
        };
        let Some(pasted) = parse_paste(text) else {
            return false;
        };
        match self.run_paste_range(row, column, &pasted) {
            Ok(()) => {
                self.chart_edit.cell = None;
                self.chart_edit.cell_text.focused = false;
                self.chart_edit.applied("Pasted the range.");
            }
            Err(error) => self.chart_edit.refused(error),
        }
        true
    }

    /// Fills `pasted` into the grid from `(row, column)`. A value cell (outside the header row
    /// and the category column) that is not a number refuses the whole paste before anything is
    /// written.
    fn run_paste_range(
        &mut self,
        row: usize,
        column: usize,
        pasted: &[Vec<String>],
    ) -> Result<(), String> {
        let (_, grid) = self.selected_grid()?;
        let height = pasted.len();
        let width = pasted.iter().map(Vec::len).max().unwrap_or(0);
        for (i, line) in pasted.iter().enumerate() {
            for (j, text) in line.iter().enumerate() {
                if row + i >= 1 && column + j >= 1 {
                    parse_value(text)?;
                }
            }
        }
        match grid.table.clone() {
            Some(table) => {
                self.paste_into_table(&table, &grid.rows, row, column, pasted, height, width)
            }
            None => self.paste_into_chart(&grid.rows, row, column, pasted, height, width),
        }
    }

    /// `run_paste_range` for a chart linked to a table: grows and fills the table by its cells'
    /// plain row and column indices.
    fn paste_into_table(
        &mut self,
        table: &str,
        rows: &[Vec<String>],
        row: usize,
        column: usize,
        pasted: &[Vec<String>],
        height: usize,
        width: usize,
    ) -> Result<(), String> {
        let current_width = rows.iter().map(Vec::len).max().unwrap_or(0);
        let needed_width = current_width.max(column + width);
        let needed_rows = rows.len().max(row + height);
        let mut steps = Vec::new();
        for at in current_width..needed_width {
            steps.push(TableEdit::InsertColumn { at });
        }
        for at in rows.len()..needed_rows {
            steps.push(TableEdit::InsertRow {
                at,
                cells: vec![String::new(); needed_width],
            });
        }
        for (i, line) in pasted.iter().enumerate() {
            for (j, text) in line.iter().enumerate() {
                steps.push(TableEdit::Cell {
                    row: row + i,
                    column: column + j,
                    text: text.clone(),
                });
            }
        }
        self.apply_table_edits(table, &steps)
    }

    /// `run_paste_range` for a chart's own data: grows the series and categories needed by name,
    /// renames the header row and category column pasted into, and sets every value cell.
    fn paste_into_chart(
        &mut self,
        rows: &[Vec<String>],
        row: usize,
        column: usize,
        pasted: &[Vec<String>],
        height: usize,
        width: usize,
    ) -> Result<(), String> {
        let header = rows.first().cloned().unwrap_or_default();
        let mut series: Vec<String> = header.iter().skip(1).cloned().collect();
        let mut categories: Vec<String> = rows
            .iter()
            .skip(1)
            .map(|r| r.first().cloned().unwrap_or_default())
            .collect();
        let mut ops = Vec::new();
        let target_width = (series.len() + 1).max(column + width);
        while series.len() + 1 < target_width {
            let name = free_name("Series", series.iter());
            ops.push(Op::AddSeries {
                name: name.clone(),
                values: Vec::new(),
                colour: None,
            });
            series.push(name);
        }
        let target_rows = categories.len().max(row + height - 1);
        while categories.len() < target_rows {
            let name = free_name("Item", categories.iter());
            ops.push(Op::AddCategory {
                category: name.clone(),
                values: Vec::new(),
            });
            categories.push(name);
        }
        if row == 0 {
            if let Some(line) = pasted.first() {
                for (j, text) in line.iter().enumerate() {
                    let c = column + j;
                    if c == 0 {
                        continue;
                    }
                    let index = c - 1;
                    let to = text.trim().to_owned();
                    if !to.is_empty() && series.get(index).is_some_and(|s| s != &to) {
                        ops.push(Op::RenameSeries {
                            from: series[index].clone(),
                            to: to.clone(),
                        });
                        series[index] = to;
                    }
                }
            }
        }
        if column == 0 {
            for (i, line) in pasted.iter().enumerate() {
                let r = row + i;
                if r == 0 {
                    continue;
                }
                let Some(text) = line.first() else { continue };
                let index = r - 1;
                let to = text.trim().to_owned();
                if !to.is_empty() && categories.get(index).is_some_and(|c| c != &to) {
                    ops.push(Op::RenameCategory {
                        from: categories[index].clone(),
                        to: to.clone(),
                    });
                    categories[index] = to;
                }
            }
        }
        for (i, line) in pasted.iter().enumerate() {
            let r = row + i;
            if r == 0 {
                continue;
            }
            for (j, text) in line.iter().enumerate() {
                let c = column + j;
                if c == 0 {
                    continue;
                }
                let value = parse_value(text)?;
                ops.push(Op::SetValue {
                    series: series[c - 1].clone(),
                    category: categories[r - 1].clone(),
                    value,
                });
            }
        }
        self.apply_chart_ops(ops)
    }

    /// Writes one cell: a value, a series name in the header, a category name, or the corner's name.
    fn write_cell(&mut self, row: usize, column: usize, text: &str) -> Result<(), String> {
        let (_, grid) = self.selected_grid()?;
        let cell_at = |r: usize, c: usize| grid.rows.get(r).and_then(|v| v.get(c)).cloned();
        if let Some(table) = &grid.table {
            if row >= 1 && column >= 1 {
                parse_value(text)?;
            }
            return self.apply_table_edits(
                table,
                &[TableEdit::Cell {
                    row,
                    column,
                    text: text.to_owned(),
                }],
            );
        }
        let (Some(_), Some(category)) = (cell_at(row, column), cell_at(row, 0)) else {
            return Err("There is no such cell.".into());
        };
        let header = grid.rows.first().cloned().unwrap_or_default();
        match (row, column) {
            (0, 0) => {
                // The corner names the categories: the data block is written again with the new name.
                let mut rows = grid.rows.clone();
                rows[0][0] = text.to_owned();
                self.apply_chart_ops(vec![Op::SetData {
                    csv: chart::csv_rows(&rows),
                }])
            }
            (0, c) => self.apply_chart_ops(vec![Op::RenameSeries {
                from: header[c].clone(),
                to: text.to_owned(),
            }]),
            (_, 0) => self.apply_chart_ops(vec![Op::RenameCategory {
                from: category,
                to: text.to_owned(),
            }]),
            (_, c) => {
                let value = parse_value(text)?;
                self.apply_chart_ops(vec![Op::SetValue {
                    series: header[c].clone(),
                    category,
                    value,
                }])
            }
        }
    }

    /// Adds or removes a row or a column of the grid. On a linked chart the table changes.
    pub fn chart_grid_edit(&mut self, edit: GridEdit) {
        let result = self.run_grid_edit(edit);
        let what = match edit {
            GridEdit::AddRow => "Added a row.",
            GridEdit::RemoveRow(_) => "Removed the row.",
            GridEdit::AddColumn => "Added a series.",
            GridEdit::RemoveColumn(_) => "Removed the series.",
        };
        self.chart_result(result, what);
    }

    fn run_grid_edit(&mut self, edit: GridEdit) -> Result<(), String> {
        let (_, grid) = self.selected_grid()?;
        let rows = &grid.rows;
        let width = rows.iter().map(Vec::len).max().unwrap_or(0);
        if let Some(table) = &grid.table {
            let steps = match edit {
                GridEdit::AddRow => vec![TableEdit::InsertRow {
                    at: rows.len(),
                    cells: vec![String::new(); width],
                }],
                GridEdit::RemoveRow(r) if r >= 1 => vec![TableEdit::DeleteRow { at: r }],
                GridEdit::AddColumn => vec![TableEdit::InsertColumn { at: width }],
                GridEdit::RemoveColumn(c) if c >= 1 => vec![TableEdit::DeleteColumn { at: c }],
                _ => {
                    return Err(
                        "The first row and column name the data; they cannot be removed.".into(),
                    );
                }
            };
            return self.apply_table_edits(table, &steps);
        }
        let ops = match edit {
            GridEdit::AddRow => {
                let taken = rows.iter().skip(1).filter_map(|r| r.first());
                vec![Op::AddCategory {
                    category: free_name("Item", taken),
                    values: Vec::new(),
                }]
            }
            GridEdit::RemoveRow(r) if r >= 1 => vec![Op::RemoveCategory {
                category: rows
                    .get(r)
                    .and_then(|v| v.first())
                    .cloned()
                    .unwrap_or_default(),
            }],
            GridEdit::AddColumn => {
                let taken = rows.first().map(Vec::as_slice).unwrap_or_default().iter();
                vec![Op::AddSeries {
                    name: free_name("Series", taken),
                    values: Vec::new(),
                    colour: None,
                }]
            }
            GridEdit::RemoveColumn(c) if c >= 1 => vec![Op::RemoveSeries {
                name: rows
                    .first()
                    .and_then(|h| h.get(c))
                    .cloned()
                    .unwrap_or_default(),
            }],
            _ => {
                return Err(
                    "The first row and column name the data; they cannot be removed.".into(),
                );
            }
        };
        self.apply_chart_ops(ops)
    }

    /// Whether the pointer may show a data point's label: nothing is being dragged or previewed.
    pub fn chart_hover_allowed(&self) -> bool {
        self.gesture.is_none() && self.versions.preview.is_none()
    }

    /// Whether a chart's data-point tooltip would be drawn under the pointer. The tooltip is
    /// placed with `world_to_screen`, so a live-only pan or a cursor-only frame would leave it
    /// stale; callers commit instead. A superset of the tooltip's own hit test, so it is safe.
    pub fn chart_tooltip_shown(&self) -> bool {
        let Some(cursor) = self.cursor else {
            return false;
        };
        if !self.chart_hover_allowed() {
            return false;
        }
        let world = self.screen_to_world(cursor[0], cursor[1]);
        self.store.document.elements.iter().rev().any(|e| {
            e.kind == "chart"
                && !e.hidden
                && world[0] >= e.x
                && world[0] <= e.x + e.w
                && world[1] >= e.y
                && world[1] <= e.y + e.h
        })
    }

    /// Shows the next page of grid rows.
    pub fn chart_show_more_rows(&mut self) {
        self.chart_edit.rows_shown = self.chart_edit.rows_shown.saturating_add(GRID_ROWS);
    }

    /// Chooses the series the Series panel shows.
    pub fn chart_select_series(&mut self, name: &str) {
        self.chart_edit.series = Some(name.to_owned());
        self.chart_edit.series_name = TextEdit::new(name);
        self.chart_edit.error = None;
        self.chart_edit.message = None;
    }

    /// Renames the series the panel shows. On a linked chart the table's header cell is written.
    pub fn chart_rename_series(&mut self) {
        let Some(from) = self.chart_edit.series.clone() else {
            return;
        };
        let to = self.chart_edit.series_name.text.trim().to_owned();
        let result = self.rename_series(&from, &to);
        if result.is_ok() {
            self.chart_edit.series = Some(to);
        }
        self.chart_result(result, &format!("Renamed {from}."));
    }

    /// Renames one series: the chart's own name, or on a linked chart the table's header cell.
    fn rename_series(&mut self, from: &str, to: &str) -> Result<(), String> {
        let (_, grid) = self.selected_grid()?;
        let Some(table) = grid.table else {
            return self.apply_chart_ops(vec![Op::RenameSeries {
                from: from.to_owned(),
                to: to.to_owned(),
            }]);
        };
        let column =
            series_column(&grid.rows, from).ok_or_else(|| format!("no series named {from}"))?;
        self.apply_table_edits(
            &table,
            &[TableEdit::Cell {
                row: 0,
                column,
                text: to.to_owned(),
            }],
        )
    }

    /// Changes one setting of a series. The step names the series; the caller fills in the setting.
    fn chart_series_setting(&mut self, name: &str, change: impl FnOnce(&mut Op)) {
        let mut op = series_step(name);
        change(&mut op);
        let result = self.apply_chart_ops(vec![op]);
        self.chart_result(result, &format!("Saved the settings of {name}."));
    }

    pub fn chart_series_colour(&mut self, name: &str, colour: Option<String>) {
        self.chart_series_setting(name, |op| {
            if let Op::SetSeries { colour: c, .. } = op {
                *c = colour;
            }
        });
    }

    pub fn chart_series_fill(&mut self, name: &str, fill: &str) {
        self.chart_series_setting(name, |op| {
            if let Op::SetSeries { fill: f, .. } = op {
                *f = Some(fill.to_owned());
            }
        });
    }

    pub fn chart_series_trace(&mut self, name: &str, trace: &str) {
        self.chart_series_setting(name, |op| {
            if let Op::SetSeries { trace: t, .. } = op {
                *t = Some(trace.to_owned());
            }
        });
    }

    pub fn chart_series_dash(&mut self, name: &str, dash: &str) {
        self.chart_series_setting(name, |op| {
            if let Op::SetSeries { dash: d, .. } = op {
                *d = Some(dash.to_owned());
            }
        });
    }

    pub fn chart_series_right_axis(&mut self, name: &str, right: bool) {
        self.chart_series_setting(name, |op| {
            if let Op::SetSeries { axis_right: a, .. } = op {
                *a = Some(right);
            }
        });
    }

    pub fn chart_series_hidden(&mut self, name: &str, hidden: bool) {
        self.chart_series_setting(name, |op| {
            if let Op::SetSeries { hidden: h, .. } = op {
                *h = Some(hidden);
            }
        });
    }

    /// Removes a series, which on a linked chart removes its table column.
    pub fn chart_remove_series(&mut self, name: &str) {
        let column = self
            .selected_grid()
            .ok()
            .and_then(|(_, g)| series_column(&g.rows, name));
        let result = match column {
            Some(c) => self.run_grid_edit(GridEdit::RemoveColumn(c)),
            None => Err(format!("no series named {name}")),
        };
        self.chart_edit.series = None;
        self.chart_result(result, &format!("Removed {name}."));
    }

    /// Saves the title, subtitle, axis titles, axis limits and number format. All seven fields are written
    /// each time; a field left as it was writes its own value back, so nothing else changes.
    pub fn chart_save_labels(&mut self) {
        let fields = [
            ("title", &self.chart_edit.title),
            ("subtitle", &self.chart_edit.subtitle),
            ("x_title", &self.chart_edit.x_title),
            ("y_title", &self.chart_edit.y_title),
            ("y_min", &self.chart_edit.y_min),
            ("y_max", &self.chart_edit.y_max),
            ("y_format", &self.chart_edit.y_format),
        ];
        let ops: Vec<Op> = fields
            .iter()
            .map(|(key, field)| Op::SetOption {
                key: (*key).to_owned(),
                value: field.text.trim().to_owned(),
            })
            .collect();
        let result = self.apply_chart_ops(ops);
        self.chart_result(result, "Saved the labels and axes.");
    }

    /// Sets a donut's hole, as a share of its outer radius (0.1 to 0.9).
    pub fn chart_set_donut(&mut self, hole: f32) {
        let result = self.apply_chart_ops(vec![Op::SetOption {
            key: "donut".into(),
            value: hole.to_string(),
        }]);
        self.chart_result(result, &format!("Donut hole is {hole}."));
    }

    /// Opens the Series panel on the series a legend entry names, for a double-click on it.
    pub fn chart_open_series(&mut self, id: &str, name: &str) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        self.selected = vec![id.to_owned()];
        self.open_chart_edit(Tab::Series);
        if self.modal == Modal::Chart {
            self.chart_select_series(name);
        }
    }

    /// Sets one option from a control: legend, labels, stack, grid, and the other header switches.
    pub fn chart_set_option(&mut self, key: &str, value: &str) {
        let result = self.apply_chart_ops(vec![Op::SetOption {
            key: key.to_owned(),
            value: value.to_owned(),
        }]);
        self.chart_result(result, &format!("Saved {key}."));
    }

    /// Ends the link to a table: the chart keeps the table's rows as its own data.
    pub fn chart_unlink(&mut self) {
        let result = self.selected_grid().and_then(|(_, grid)| match grid.table {
            Some(_) => self.apply_chart_ops(vec![Op::Unlink {
                csv: chart::csv_rows(&grid.rows),
            }]),
            None => Err("The chart is not linked to a table.".into()),
        });
        self.chart_result(result, "Unlinked; the rows are the chart's own data now.");
    }

    /// The copies of elements that a copy or duplicate makes. A chart whose table is not among them is
    /// unlinked in its copy, so the copy keeps the table's rows; the table itself is untouched. A chart
    /// that cannot keep the rows refuses the copy.
    pub(crate) fn detach_copies(&self, mut elements: Vec<Element>) -> Result<Vec<Element>, String> {
        let copied: std::collections::HashSet<String> =
            elements.iter().map(|e| e.id.clone()).collect();
        for e in &mut elements {
            let Some(table) = chart_source::linked_table(e) else {
                continue;
            };
            if !copied.contains(&table) {
                let gone: std::collections::HashSet<&str> = [table.as_str()].into_iter().collect();
                chart_source::unlink_deleted(&self.store.document, e, &gone)?;
            }
        }
        Ok(elements)
    }

    /// Inserts a bar chart at the centre of the view, selects it and opens its editor on the data.
    pub fn insert_chart(&mut self) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let [x, y] = self.screen_to_world(self.canvas_size[0] * 0.5, self.canvas_size[1] * 0.5);
        let mut e = Element::new("chart", x, y);
        e.author = Some(Author::User);
        let id = e.id.clone();
        let mut next = self.store.document.clone();
        next.elements.push(e);
        if !self.commit(next) {
            return;
        }
        self.selected = vec![id];
        self.tool = super::Tool::Select;
        self.open_chart_edit(Tab::Data);
    }

    /// Whether "Chart this" applies: one unlocked ordinary table is selected.
    pub fn can_chart_this(&self) -> bool {
        self.selected_table().is_some()
    }

    fn selected_table(&self) -> Option<&Element> {
        let id = self.selected.first().filter(|_| self.selected.len() == 1)?;
        self.store.document.elements.iter().find(|e| {
            &e.id == id
                && !e.locked
                && e.kind == "table"
                && e.table.as_ref().is_some_and(|t| t.row_ids.is_empty())
        })
    }

    /// Makes a chart linked to the selected table, beside it. Its type is guessed from the rows.
    pub fn chart_this_table(&mut self) {
        let Some(table) = self.selected_table().cloned() else {
            self.error = Some("Select one ordinary table to chart it.".into());
            return;
        };
        let rows: Vec<Vec<String>> = table
            .table
            .as_ref()
            .map(|t: &TableData| t.rows.clone())
            .unwrap_or_default();
        let kind = crate::import::chart_guess(&rows);
        let mut e = Element::new("chart", 0.0, 0.0);
        (e.x, e.y) = (table.x + table.w + 40.0, table.y);
        e.author = Some(Author::User);
        e.chart = Some(crate::scene::ChartData {
            text: format!("chart {}\ndata_from {}\n", kind.name(), table.id),
            reveal: None,
        });
        let id = e.id.clone();
        let mut next = self.store.document.clone();
        next.elements.push(e);
        if self.commit(next) {
            self.selected = vec![id];
            self.tool = super::Tool::Select;
        }
    }
}

/// The grid column of a series named in the header row. The first column names the categories, so it is
/// never a series.
pub(crate) fn series_column(rows: &[Vec<String>], name: &str) -> Option<usize> {
    rows.first()?
        .iter()
        .skip(1)
        .position(|c| c == name)
        .map(|i| i + 1)
}

/// The chart kinds a switcher offers, with their words.
pub const SWITCH_KINDS: [Kind; 5] = [Kind::Bar, Kind::Line, Kind::Area, Kind::Pie, Kind::Scatter];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{rt_for, state};
    use crate::import::Format;
    use crate::scene::{ChartData, Element, TableData};

    const LINKED: &str = "chart bar\ndata_from t1\n";

    /// A drawing with one chart, c1, selected.
    fn with_chart(text: &str) -> AppState {
        let mut s = state();
        let mut e = Element::new("chart", 100.0, 50.0);
        e.id = "c1".into();
        e.chart = Some(ChartData {
            text: text.into(),
            reveal: None,
        });
        s.store.document.elements.push(e);
        s.selected = vec!["c1".into()];
        s
    }

    /// Adds an ordinary table, t1, to the right of the chart.
    fn add_table(s: &mut AppState) {
        let mut t = Element::new("table", 800.0, 50.0);
        t.id = "t1".into();
        t.table = Some(TableData {
            rows: vec![
                vec!["Month".into(), "Sales".into()],
                vec!["Jan".into(), "10".into()],
                vec!["Feb".into(), "14".into()],
            ],
            header: true,
            row_ids: Vec::new(),
        });
        s.store.document.elements.push(t);
    }

    fn chart_text(s: &AppState, id: &str) -> String {
        s.store
            .document
            .elements
            .iter()
            .find(|e| e.id == id)
            .and_then(|e| e.chart.as_ref())
            .map(|c| c.text.clone())
            .unwrap()
    }

    fn table_rows(s: &AppState, id: &str) -> Vec<Vec<String>> {
        s.store
            .document
            .elements
            .iter()
            .find(|e| e.id == id)
            .and_then(|e| e.table.as_ref())
            .map(|t| t.rows.clone())
            .unwrap()
    }

    #[test]
    fn a_grid_value_is_one_undo_step_and_a_refused_value_changes_nothing() {
        let mut s = with_chart(crate::chart::EXAMPLE);
        let revision = s.store.revision;
        s.chart_edit_cell(1, 2);
        s.chart_edit.cell_text = rune::TextEdit::new("175");
        s.chart_cell_save();
        assert!(s.chart_edit.error.is_none(), "{:?}", s.chart_edit.error);
        assert!(chart_text(&s, "c1").contains("Q1,120,175"));
        assert_eq!(s.store.revision, revision + 1);
        s.undo(false);
        assert!(chart_text(&s, "c1").contains("Q1,120,140"));
        s.selected = vec!["c1".into()];

        let revision = s.store.revision;
        s.chart_edit_cell(1, 2);
        s.chart_edit.cell_text = rune::TextEdit::new("lots");
        s.chart_cell_save();
        assert!(
            s.chart_edit
                .error
                .as_deref()
                .unwrap_or("")
                .contains("not a number")
        );
        assert_eq!(s.store.revision, revision);
        assert_eq!(s.chart_edit.cell, Some((1, 2)), "the cell stays open");
    }

    #[test]
    fn rows_and_series_are_added_and_removed_as_one_step_each() {
        let mut s = with_chart(crate::chart::EXAMPLE);
        s.chart_grid_edit(GridEdit::AddRow);
        assert!(chart_text(&s, "c1").contains("Item 1"));
        s.chart_grid_edit(GridEdit::RemoveRow(1));
        assert!(!chart_text(&s, "c1").contains("Q1,"));
        s.chart_grid_edit(GridEdit::AddColumn);
        assert!(chart_text(&s, "c1").contains("Series 1"));
        s.chart_grid_edit(GridEdit::RemoveColumn(3));
        assert!(!chart_text(&s, "c1").contains("Series 1"));
        assert!(s.chart_edit.error.is_none(), "{:?}", s.chart_edit.error);
        s.chart_grid_edit(GridEdit::RemoveColumn(0));
        assert!(
            s.chart_edit.error.is_some(),
            "the categories cannot be removed"
        );
    }

    #[test]
    fn renaming_a_series_keeps_its_style_and_a_type_switch_keeps_the_styles() {
        let mut s =
            with_chart("chart bar\nseries 2026 #e03131 hatch\ndata\nQuarter,2025,2026\nQ1,1,2\n");
        s.chart_edit_cell(0, 2);
        s.chart_edit.cell_text = rune::TextEdit::new("Now");
        s.chart_cell_save();
        let chart = crate::chart::parse(&chart_text(&s, "c1")).unwrap();
        assert_eq!(
            chart.style("Now").unwrap().fill,
            Some(crate::scene::FillStyle::Hatch)
        );
        s.chart_set_type("line");
        assert!(chart_text(&s, "c1").starts_with("chart line"));
        assert!(
            crate::chart::parse(&chart_text(&s, "c1"))
                .unwrap()
                .style("Now")
                .is_some()
        );
    }

    #[test]
    fn the_look_toggle_is_one_step_and_reads_back() {
        let mut s = with_chart(crate::chart::EXAMPLE);
        let revision = s.store.revision;
        s.chart_set_look(Look::Hand);
        let chart = crate::chart::parse(&chart_text(&s, "c1")).unwrap();
        assert_eq!(chart.look, Some(Look::Hand));
        s.chart_set_look(Look::Clean);
        assert_eq!(
            crate::chart::parse(&chart_text(&s, "c1")).unwrap().look,
            Some(Look::Clean)
        );
        assert_eq!(s.store.revision, revision + 2);
    }

    #[test]
    fn a_colour_change_is_one_undo_step() {
        let mut s = with_chart(crate::chart::EXAMPLE);
        let revision = s.store.revision;
        s.chart_series_colour("2026", Some("#2f9e44".into()));
        assert!(chart_text(&s, "c1").contains("series 2026 #2f9e44"));
        assert_eq!(s.store.revision, revision + 1);
    }

    #[test]
    fn a_linked_chart_grid_edits_the_table_and_the_chart_follows() {
        let mut s = with_chart(LINKED);
        add_table(&mut s);
        s.chart_edit_cell(1, 1);
        s.chart_edit.cell_text = rune::TextEdit::new("12");
        s.chart_cell_save();
        assert!(s.chart_edit.error.is_none(), "{:?}", s.chart_edit.error);
        assert_eq!(table_rows(&s, "t1")[1][1], "12");
        assert_eq!(chart_text(&s, "c1"), LINKED, "the chart keeps its link");
        let e = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "c1")
            .unwrap();
        let model = s.chart_model(e).unwrap();
        assert_eq!(
            model.series[0].values[0],
            Some(12.0),
            "the chart reads the new value"
        );
    }

    #[test]
    fn deleting_a_linked_table_unlinks_the_chart_in_the_same_undo_step() {
        let mut s = with_chart(LINKED);
        add_table(&mut s);
        s.selected = vec!["t1".into()];
        let revision = s.store.revision;
        s.delete_selected();
        assert_eq!(s.store.revision, revision + 1, "one step");
        let text = chart_text(&s, "c1");
        assert!(!text.contains("data_from"), "{text}");
        assert!(
            text.contains("Feb,14"),
            "the chart keeps the table's rows: {text}"
        );
        assert!(
            s.store.undo(),
            "one undo brings the table and the link back"
        );
        assert!(chart_text(&s, "c1").contains("data_from t1"));
    }

    #[test]
    fn a_copy_of_only_the_chart_unlinks_it_and_a_copy_with_its_table_keeps_the_link() {
        let mut s = with_chart(LINKED);
        add_table(&mut s);
        let chart = s.store.document.elements[0].clone();
        let table = s.store.document.elements[1].clone();
        let alone = s.detach_copies(vec![chart.clone()]).unwrap();
        assert!(!alone[0].chart.as_ref().unwrap().text.contains("data_from"));
        assert!(alone[0].chart.as_ref().unwrap().text.contains("Feb,14"));
        let together = s.detach_copies(vec![chart.clone(), table.clone()]).unwrap();
        assert!(
            together[0]
                .chart
                .as_ref()
                .unwrap()
                .text
                .contains("data_from t1")
        );
        let copies = AppState::remap_elements(&[chart, table], [0.0, 0.0]);
        let linked_to = crate::chart_source::linked_table(&copies[0]).unwrap();
        assert_eq!(
            linked_to, copies[1].id,
            "a copied pair links to its copied table"
        );
    }

    #[test]
    fn chart_this_makes_a_linked_chart_beside_the_table() {
        let mut s = state();
        add_table(&mut s);
        s.selected = vec!["t1".into()];
        assert!(s.can_chart_this());
        s.chart_this_table();
        let chart = s.store.document.elements.last().unwrap();
        assert_eq!(chart.kind, "chart");
        let table = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "t1")
            .unwrap();
        assert_eq!(chart.x, table.x + table.w + 40.0);
        assert_eq!(chart.y, table.y);
        assert!(chart_text(&s, &chart.id.clone()).contains("data_from t1"));
        assert!(
            chart_text(&s, &chart.id.clone()).starts_with("chart pie"),
            "two text and number columns guess a pie"
        );
        assert_eq!(s.selected, vec![chart.id.clone()]);
    }

    #[test]
    fn the_title_band_opens_an_inline_box_and_nothing_else_does() {
        let mut s = with_chart(crate::chart::EXAMPLE);
        let e = s.store.document.elements[0].clone();
        assert!(crate::chart::in_title_band(&e, [e.x + 10.0, e.y + 10.0]));
        assert!(!crate::chart::in_title_band(&e, [e.x + 10.0, e.y + 200.0]));
        s.edit_chart_title("c1");
        assert_eq!(s.modal, Modal::Chart);
        assert_eq!(s.chart_edit.inline, Some(InlineBox::Title));
        assert_eq!(s.chart_edit.inline_text.text, "Sales by quarter");
        assert!(s.chart_edit.inline_text.focused);
    }

    #[test]
    fn the_inline_title_saves_as_one_undo_step_and_closing_without_saving_cancels() {
        let mut s = with_chart(crate::chart::EXAMPLE);
        s.edit_chart_title("c1");
        let revision = s.store.revision;
        s.chart_edit.inline_text = rune::TextEdit::new("New title");
        s.chart_inline_save();
        assert_eq!(s.modal, Modal::None);
        assert_eq!(s.store.revision, revision + 1);
        let chart = crate::chart::parse(&chart_text(&s, "c1")).unwrap();
        assert_eq!(chart.title.as_deref(), Some("New title"));

        s.edit_chart_title("c1");
        let revision = s.store.revision;
        s.chart_edit.inline_text = rune::TextEdit::new("Never saved");
        s.close_chart_edit();
        assert_eq!(s.store.revision, revision, "cancelling makes no undo step");
        let chart = crate::chart::parse(&chart_text(&s, "c1")).unwrap();
        assert_eq!(chart.title.as_deref(), Some("New title"), "unchanged");
    }

    #[test]
    fn an_axis_title_opens_an_inline_box_over_its_rect_and_saves_to_its_own_key() {
        let mut s = with_chart(crate::chart::EXAMPLE);
        let e = s.store.document.elements[0].clone();
        let rect = [e.x + 10.0, e.y + 10.0, e.x + 100.0, e.y + 30.0];
        s.edit_axis_title("c1", "y_title", rect);
        assert_eq!(s.modal, Modal::Chart);
        assert_eq!(
            s.chart_edit.inline,
            Some(InlineBox::Axis {
                key: "y_title",
                rect
            })
        );
        assert_eq!(s.chart_edit.inline_text.text, "Sales");

        let revision = s.store.revision;
        s.chart_edit.inline_text = rune::TextEdit::new("Revenue");
        s.chart_inline_save();
        assert_eq!(s.modal, Modal::None);
        assert_eq!(s.store.revision, revision + 1);
        let chart = crate::chart::parse(&chart_text(&s, "c1")).unwrap();
        assert_eq!(chart.y.title.as_deref(), Some("Revenue"));
        assert_eq!(
            chart.title.as_deref(),
            Some("Sales by quarter"),
            "the chart's own title is untouched"
        );
    }

    #[test]
    fn tab_and_enter_move_the_open_cell_and_each_save_is_still_one_step() {
        let mut s = with_chart(crate::chart::EXAMPLE);
        let revision = s.store.revision;
        s.chart_edit_cell(1, 0);
        s.chart_edit.cell_text = rune::TextEdit::new("Jan");
        s.chart_cell_tab(false);
        assert!(s.chart_edit.error.is_none(), "{:?}", s.chart_edit.error);
        assert_eq!(s.chart_edit.cell, Some((1, 1)), "tab moves right");
        assert_eq!(s.store.revision, revision + 1);
        assert!(chart_text(&s, "c1").contains("Jan,120,140"));

        s.chart_edit.cell_text = rune::TextEdit::new("150");
        s.chart_cell_enter();
        assert!(s.chart_edit.error.is_none(), "{:?}", s.chart_edit.error);
        assert_eq!(s.chart_edit.cell, Some((2, 1)), "enter moves down");
        assert_eq!(s.store.revision, revision + 2);

        s.chart_cell_tab(true);
        assert_eq!(s.chart_edit.cell, Some((2, 0)), "shift+tab moves left");

        let before = chart_text(&s, "c1");
        s.chart_edit.cell_text = rune::TextEdit::new("Jan");
        s.chart_cell_tab(false);
        assert!(
            s.chart_edit.error.is_some(),
            "a category name that clashes refuses the move"
        );
        assert_eq!(s.chart_edit.cell, Some((2, 0)), "the cursor stays put");
        assert_eq!(
            chart_text(&s, "c1"),
            before,
            "the refused save changes nothing"
        );
    }

    #[test]
    fn escape_cancels_the_open_cell_without_saving() {
        let mut s = with_chart(crate::chart::EXAMPLE);
        let revision = s.store.revision;
        s.chart_edit_cell(1, 1);
        s.chart_edit.cell_text = rune::TextEdit::new("changed");
        s.chart_cell_cancel();
        assert_eq!(s.chart_edit.cell, None);
        assert_eq!(s.store.revision, revision);
        assert_eq!(chart_text(&s, "c1"), crate::chart::EXAMPLE);
    }

    #[test]
    fn pasting_a_range_fills_cells_rightwards_and_downwards_in_one_step() {
        let mut s = with_chart("chart bar\ndata\nQuarter,2025\nQ1,120\nQ2,135\n");
        let revision = s.store.revision;
        s.chart_edit_cell(1, 1);
        assert!(s.chart_paste_range("121,141\n136,161\n137,162"));
        assert!(s.chart_edit.error.is_none(), "{:?}", s.chart_edit.error);
        assert_eq!(s.store.revision, revision + 1, "one undo step");
        let chart = crate::chart::parse(&chart_text(&s, "c1")).unwrap();
        assert_eq!(
            chart
                .series
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>(),
            vec!["2025", "Series 1"],
            "a new series is added for the pasted width"
        );
        assert_eq!(
            chart.categories,
            vec!["Q1", "Q2", "Item 1"],
            "a new row is added for the pasted height"
        );
        assert_eq!(
            chart.series[0].values,
            vec![Some(121.0), Some(136.0), Some(137.0)]
        );
        assert_eq!(
            chart.series[1].values,
            vec![Some(141.0), Some(161.0), Some(162.0)]
        );
    }

    #[test]
    fn pasting_a_range_at_the_header_renames_and_adds_series() {
        let mut s = with_chart("chart bar\ndata\nQuarter,2025\nQ1,120\nQ2,135\n");
        s.chart_edit_cell(0, 1);
        assert!(s.chart_paste_range("2025,2026"));
        assert!(s.chart_edit.error.is_none(), "{:?}", s.chart_edit.error);
        let chart = crate::chart::parse(&chart_text(&s, "c1")).unwrap();
        assert_eq!(
            chart
                .series
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>(),
            vec!["2025", "2026"],
            "the growth default name is renamed to the pasted header"
        );
    }

    #[test]
    fn pasting_a_range_with_a_bad_value_refuses_the_whole_paste() {
        let mut s = with_chart(crate::chart::EXAMPLE);
        let before = chart_text(&s, "c1");
        let revision = s.store.revision;
        s.chart_edit_cell(1, 1);
        assert!(s.chart_paste_range("130,lots"));
        assert!(
            s.chart_edit.error.is_some(),
            "a non-number value refuses it"
        );
        assert_eq!(s.store.revision, revision);
        assert_eq!(chart_text(&s, "c1"), before);
    }

    #[test]
    fn a_plain_value_pasted_into_one_cell_is_not_a_range() {
        let mut s = with_chart(crate::chart::EXAMPLE);
        s.chart_edit_cell(1, 1);
        assert!(!s.chart_paste_range("175"), "a single cell is not a range");
        assert_eq!(
            s.chart_edit.cell,
            Some((1, 1)),
            "the cell stays open for the field to paste into"
        );
    }

    #[test]
    fn pasting_a_range_into_a_linked_chart_grows_and_fills_the_table() {
        let mut s = with_chart(LINKED);
        add_table(&mut s);
        let revision = s.store.revision;
        s.chart_edit_cell(1, 1);
        assert!(s.chart_paste_range("12,2026\n16,55"));
        assert!(s.chart_edit.error.is_none(), "{:?}", s.chart_edit.error);
        assert_eq!(s.store.revision, revision + 1, "one undo step");
        let rows = table_rows(&s, "t1");
        assert_eq!(rows[0], ["Month", "Sales", ""]);
        assert_eq!(rows[1], ["Jan", "12", "2026"]);
        assert_eq!(rows[2], ["Feb", "16", "55"]);
    }

    #[test]
    fn the_donut_hole_is_set_in_one_step() {
        let mut s = with_chart("chart donut\ndata\nSource,Visits\nSearch,4\nDirect,2\n");
        let revision = s.store.revision;
        s.chart_set_donut(0.65);
        assert!(s.chart_edit.error.is_none(), "{:?}", s.chart_edit.error);
        assert_eq!(s.store.revision, revision + 1);
        assert_eq!(
            crate::chart::parse(&chart_text(&s, "c1")).unwrap().hole,
            0.65
        );
    }

    #[test]
    fn double_clicking_a_legend_entry_opens_its_series_in_the_panel() {
        let mut s = with_chart(crate::chart::EXAMPLE);
        s.chart_open_series("c1", "2026");
        assert_eq!(s.modal, Modal::Chart);
        assert_eq!(s.chart_edit.tab, Tab::Series);
        assert_eq!(s.chart_edit.series.as_deref(), Some("2026"));
    }

    #[test]
    fn labels_save_only_what_changed_and_keep_the_rest() {
        let mut s = with_chart(crate::chart::EXAMPLE);
        s.chart_show(Tab::Axes);
        assert_eq!(
            s.chart_edit.y_min.text, "0",
            "the fields show the chart's values"
        );
        s.chart_edit.title = rune::TextEdit::new("Sales, all quarters");
        s.chart_save_labels();
        assert!(s.chart_edit.error.is_none(), "{:?}", s.chart_edit.error);
        let chart = crate::chart::parse(&chart_text(&s, "c1")).unwrap();
        assert_eq!(chart.title.as_deref(), Some("Sales, all quarters"));
        assert_eq!(chart.y.min, Some(0.0));
        assert_eq!(chart.categories.len(), 4);
    }

    #[test]
    fn a_chart_source_that_does_not_parse_keeps_its_editor_open() {
        let mut s = with_chart(crate::chart::EXAMPLE);
        s.edit_chart_source();
        assert_eq!(s.modal, Modal::Text);
        let revision = s.store.revision;
        s.edit = rune::TextEdit::new("chart ring\n");
        s.finish_text(false);
        assert_eq!(s.modal, Modal::Text, "the editor stays open");
        assert!(s.error.is_some());
        assert_eq!(s.store.revision, revision);
        s.edit = rune::TextEdit::new("chart pie\ndata\nSlice,Value\nA,3\n");
        s.finish_text(false);
        assert_eq!(s.modal, Modal::None);
        assert!(chart_text(&s, "c1").starts_with("chart pie"));
    }

    /// Whether the chart reads now, with its table's rows in place of a link.
    fn reads(s: &AppState, id: &str) -> bool {
        let find = |x: &str| s.store.document.elements.iter().find(|e| e.id == x);
        s.store
            .document
            .elements
            .iter()
            .find(|e| e.id == id)
            .is_some_and(|e| crate::chart::linked(e, &find).is_ok())
    }

    #[test]
    fn a_linked_grid_value_that_is_not_a_number_is_refused_and_the_table_is_unchanged() {
        let mut s = with_chart(LINKED);
        add_table(&mut s);
        let revision = s.store.revision;
        s.chart_edit_cell(1, 1);
        s.chart_edit.cell_text = rune::TextEdit::new("lots");
        s.chart_cell_save();
        let error = s.chart_edit.error.clone().unwrap_or_default();
        assert!(error.contains("lots"), "{error}");
        assert_eq!(table_rows(&s, "t1")[1][1], "10");
        assert_eq!(s.store.revision, revision);
        assert_eq!(s.chart_edit.cell, Some((1, 1)), "the cell stays open");
    }

    #[test]
    fn a_linked_grid_value_is_one_undo_step_and_undo_brings_the_table_back() {
        let mut s = with_chart(LINKED);
        add_table(&mut s);
        let revision = s.store.revision;
        s.chart_edit_cell(2, 1);
        s.chart_edit.cell_text = rune::TextEdit::new("18");
        s.chart_cell_save();
        assert_eq!(s.store.revision, revision + 1);
        assert!(s.store.undo());
        assert_eq!(table_rows(&s, "t1")[2][1], "14");
    }

    #[test]
    fn a_linked_table_edit_that_breaks_the_chart_is_refused_and_a_repair_goes_through() {
        let mut s = with_chart(LINKED);
        add_table(&mut s);
        s.chart_grid_edit(GridEdit::AddColumn);
        let revision = s.store.revision;
        s.chart_edit_cell(0, 2);
        s.chart_edit.cell_text = rune::TextEdit::new("Sales");
        s.chart_cell_save();
        let error = s.chart_edit.error.clone().unwrap_or_default();
        assert!(error.contains("appears twice"), "{error}");
        assert_eq!(table_rows(&s, "t1")[0][2], "");
        assert_eq!(
            s.store.revision, revision,
            "the refused header changes nothing"
        );

        // A table that already breaks its chart can be repaired by an edit that makes it read again.
        let table = s
            .store
            .document
            .elements
            .iter_mut()
            .find(|e| e.id == "t1")
            .and_then(|e| e.table.as_mut())
            .unwrap();
        table.rows[0][2] = "Sales".into();
        assert!(!reads(&s, "c1"), "the chart is broken before the repair");
        s.chart_edit_cell(0, 2);
        s.chart_edit.cell_text = rune::TextEdit::new("Returns");
        s.chart_cell_save();
        assert!(s.chart_edit.error.is_none(), "{:?}", s.chart_edit.error);
        assert_eq!(table_rows(&s, "t1")[0][2], "Returns");
        assert!(reads(&s, "c1"));
    }

    #[test]
    fn a_styled_series_on_a_linked_chart_reads_and_can_be_renamed_and_removed() {
        let mut s = with_chart("chart bar\nseries Sales #e03131 hatch\ndata_from t1\n");
        add_table(&mut s);
        assert!(crate::chart::parse(&chart_text(&s, "c1")).is_ok());
        assert!(
            reads(&s, "c1"),
            "a series line names a column of the linked table"
        );

        s.chart_select_series("Sales");
        s.chart_edit.series_name = rune::TextEdit::new("Revenue");
        s.chart_rename_series();
        assert!(s.chart_edit.error.is_none(), "{:?}", s.chart_edit.error);
        assert_eq!(table_rows(&s, "t1")[0], ["Month", "Revenue"]);
        assert!(reads(&s, "c1"));

        s.chart_grid_edit(GridEdit::AddColumn);
        s.chart_grid_edit(GridEdit::RemoveColumn(1));
        assert!(s.chart_edit.error.is_none(), "{:?}", s.chart_edit.error);
        assert!(reads(&s, "c1"));
    }

    #[test]
    fn a_grid_edit_refuses_a_locked_linked_table() {
        let mut s = with_chart(LINKED);
        add_table(&mut s);
        s.store.document.elements[1].locked = true;
        let revision = s.store.revision;
        s.chart_edit_cell(1, 1);
        s.chart_edit.cell_text = rune::TextEdit::new("99");
        s.chart_cell_save();
        let error = s.chart_edit.error.clone().unwrap_or_default();
        assert!(error.contains("locked"), "{error}");
        assert_eq!(s.store.revision, revision);
        assert_eq!(table_rows(&s, "t1")[1][1], "10");
    }

    #[test]
    fn an_alt_drag_duplicate_of_a_linked_chart_keeps_the_rows_and_drops_the_link() {
        let mut s = with_chart(LINKED);
        add_table(&mut s);
        // Clear of the chrome, so the press lands inside the chart and not on a handle.
        (
            s.store.document.elements[0].x,
            s.store.document.elements[0].y,
        ) = (200.0, 200.0);
        let revision = s.store.revision;
        let mut rt = rt_for(s);
        rt.physical_input(rune::PhysicalInput::Modifiers(rune::Mods {
            alt: true,
            ..rune::Mods::default()
        }));
        rt.pointer_down(520.0, 410.0);
        rt.pointer_move(600.0, 460.0);
        rt.pointer_up(600.0, 460.0);
        rt.frame(0.02);
        rt.physical_input(rune::PhysicalInput::Modifiers(rune::Mods::default()));
        let s = &rt.state;
        assert_eq!(s.store.revision, revision + 1, "one undo step");
        assert_eq!(chart_text(s, "c1"), LINKED, "the original stays linked");
        let copy = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.kind == "chart" && e.id != "c1")
            .expect("a copy");
        let text = &copy.chart.as_ref().unwrap().text;
        assert!(!text.contains("data_from"), "{text}");
        assert!(
            text.contains("Feb,14"),
            "the copy keeps the table's rows: {text}"
        );
    }

    #[test]
    fn a_text_edit_of_a_linked_table_that_breaks_the_chart_is_refused_and_a_repair_goes_through() {
        let mut s = with_chart(LINKED);
        add_table(&mut s);
        s.chart_grid_edit(GridEdit::AddColumn);
        assert!(reads(&s, "c1"), "the chart reads before the edit");
        let revision = s.store.revision;
        s.edit_id = Some("t1".into());
        s.edit =
            rune::TextEdit::new("| Month | Sales | Sales |\n| --- | --- | --- |\n| Jan | 10 | 4 |");
        s.modal = Modal::Text;
        s.finish_text(false);
        let error = s.error.clone().unwrap_or_default();
        assert!(error.contains("would not read"), "{error}");
        assert_eq!(
            s.store.revision, revision,
            "the refused text changes nothing"
        );
        assert_eq!(table_rows(&s, "t1")[0], ["Month", "Sales", ""]);
        assert!(reads(&s, "c1"));

        s.edit = rune::TextEdit::new(
            "| Month | Sales | Returns |\n| --- | --- | --- |\n| Jan | 10 | 4 |",
        );
        s.modal = Modal::Text;
        s.finish_text(false);
        assert!(s.error.is_none(), "{:?}", s.error);
        assert_eq!(table_rows(&s, "t1")[0][2], "Returns");
        assert!(reads(&s, "c1"));
    }

    #[test]
    fn renaming_a_series_on_a_linked_chart_writes_the_table_header() {
        let mut s = with_chart(LINKED);
        add_table(&mut s);
        s.chart_select_series("Sales");
        s.chart_edit.series_name = rune::TextEdit::new("Revenue");
        s.chart_rename_series();
        assert!(s.chart_edit.error.is_none(), "{:?}", s.chart_edit.error);
        assert_eq!(table_rows(&s, "t1")[0][1], "Revenue");
        assert_eq!(s.chart_edit.series.as_deref(), Some("Revenue"));
        assert_eq!(chart_text(&s, "c1"), LINKED, "the chart keeps its link");
    }

    #[test]
    fn a_linked_chart_adds_and_removes_series_and_rows_in_the_table() {
        let mut s = with_chart(LINKED);
        add_table(&mut s);
        s.chart_grid_edit(GridEdit::AddColumn);
        s.chart_grid_edit(GridEdit::AddRow);
        assert!(s.chart_edit.error.is_none(), "{:?}", s.chart_edit.error);
        assert_eq!(table_rows(&s, "t1")[0].len(), 3);
        assert_eq!(table_rows(&s, "t1").len(), 4);
        assert!(reads(&s, "c1"));
        s.chart_remove_series("Sales");
        assert!(s.chart_edit.error.is_none(), "{:?}", s.chart_edit.error);
        assert_eq!(table_rows(&s, "t1")[0].len(), 2);
        s.chart_grid_edit(GridEdit::RemoveRow(3));
        assert_eq!(table_rows(&s, "t1").len(), 3);
        assert!(reads(&s, "c1"));
    }

    #[test]
    fn a_delete_that_would_leave_a_chart_without_its_rows_is_refused() {
        let mut s = with_chart(LINKED);
        add_table(&mut s);
        s.store
            .document
            .elements
            .iter_mut()
            .find(|e| e.id == "t1")
            .and_then(|e| e.table.as_mut())
            .unwrap()
            .rows[1][1] = "lots".into();
        let revision = s.store.revision;
        s.selected = vec!["t1".into()];
        s.delete_selected();
        assert!(
            s.error.as_deref().unwrap_or_default().contains("lots"),
            "{:?}",
            s.error
        );
        assert!(
            s.store.document.elements.iter().any(|e| e.id == "t1"),
            "the table stays"
        );
        assert_eq!(s.store.revision, revision);
        assert_eq!(chart_text(&s, "c1"), LINKED);
    }

    #[test]
    fn a_large_grid_is_built_a_page_of_rows_at_a_time() {
        let mut text = String::from("chart bar\ndata\nQuarter,Sales\n");
        for i in 0..(GRID_ROWS + 50) {
            text.push_str(&format!("r{i},{i}\n"));
        }
        let mut s = with_chart(&text);
        s.open_chart_edit(Tab::Data);
        assert_eq!(s.chart_edit.rows_shown, GRID_ROWS);
        s.chart_show_more_rows();
        assert_eq!(s.chart_edit.rows_shown, 2 * GRID_ROWS);
    }

    #[test]
    fn a_hover_on_a_linked_chart_names_the_table_row_it_reads() {
        let mut s = with_chart(LINKED);
        add_table(&mut s);
        let find = |id: &str| s.store.document.elements.iter().find(|x| x.id == id);
        let e = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "c1")
            .unwrap();
        let resolved = crate::chart::linked(e, &find)
            .unwrap()
            .expect("the link resolves");
        let mark = crate::chart::marks(&resolved)
            .into_iter()
            .find(|m| m.id.contains("Feb"))
            .expect("a Feb bar");
        let hover = crate::chart::hit_linked(e, &find, mark.point).expect("the bar is hit");
        assert_eq!(hover.id, mark.id);
        assert_eq!(hover.value, "14");
        assert!(
            crate::chart::hit(e, mark.point).is_none(),
            "an unresolved link has no hover"
        );
    }

    #[test]
    fn a_hover_names_the_data_point_and_its_value() {
        let s = with_chart(crate::chart::EXAMPLE);
        let e = s.store.document.elements[0].clone();
        let mark = crate::chart::marks(&e)
            .into_iter()
            .find(|m| m.id == "2026/Q1")
            .expect("a 2026 Q1 bar");
        let hover = crate::chart::hit(&e, mark.point).expect("the bar is hit");
        assert_eq!(hover.id, "2026/Q1");
        assert_eq!(hover.value, "140");
    }

    #[test]
    fn insert_chart_selects_a_chart_and_opens_its_data() {
        let mut s = state();
        s.insert_chart();
        assert_eq!(s.modal, Modal::Chart);
        assert_eq!(s.chart_edit.tab, Tab::Data);
        assert_eq!(s.selected.len(), 1);
        assert_eq!(s.selected_chart().map(|e| e.kind.as_str()), Some("chart"));
    }

    #[test]
    fn a_pasted_csv_offers_table_and_chart_readings_and_a_chart_swaps_in_one_step() {
        let mut rt = rt_for(state());
        rt.pointer_move(400.0, 400.0);
        rt.frame(0.0);
        rt.paste("Month,Sales\nJan,10\nFeb,14\nMar,9");
        rt.frame(0.02);
        let choice = rt.state.paste_choice.clone().expect("the chooser opens");
        assert_eq!(choice.chosen, Format::Table);
        let rows: Vec<&str> = choice.alternatives().iter().map(|(l, _)| *l).collect();
        assert_eq!(
            rows,
            ["Table", "Bar", "Line", "Pie", "Scatter", "Code", "Text"]
        );
        rt.state
            .choose_paste(Format::Chart(Some(crate::chart::Kind::Line)));
        rt.frame(0.04);
        assert_eq!(rt.state.store.document.elements.len(), 1);
        assert_eq!(rt.state.store.document.elements[0].kind, "chart");
        assert!(rt.state.store.undo());
        assert!(
            rt.state.store.document.elements.is_empty(),
            "one undo goes back before the paste"
        );
    }
}
