//! Editing the content of existing Markdown, code and ordinary table cards. The inline editors and
//! the `edit_content` MCP tool both go through here, so they refuse the same things. Every function
//! changes its element only when the whole edit is valid; a refused edit leaves it as it was.
use crate::scene::{CodeData, Element, MAX_MARKDOWN, TableData};

/// Most rows and columns an ordinary table may hold. Matches what the document validates.
pub const TABLE_ROWS: usize = 2_000;
pub const TABLE_COLUMNS: usize = 200;
const CODE_TEXT: usize = 500_000;
const SHORT: usize = 4_096;

/// A change to a code card. Absent fields keep their value; an empty `lang` or `title` clears it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CodeEdit {
    pub text: Option<String>,
    pub lang: Option<String>,
    pub title: Option<String>,
    pub highlight: Option<Vec<u32>>,
    pub start_line: Option<u32>,
}

/// One step of a table edit. Steps run in order, and each index counts the rows as they are at
/// that step.
#[derive(Clone, Debug, PartialEq)]
pub enum TableEdit {
    Cell {
        row: usize,
        column: usize,
        text: String,
    },
    InsertRow {
        at: usize,
        cells: Vec<String>,
    },
    DeleteRow {
        at: usize,
    },
    /// A new column of empty cells at this index. Rows shorter than the index take it at their end.
    InsertColumn {
        at: usize,
    },
    /// Removes the column at this index from every row.
    DeleteColumn {
        at: usize,
    },
    /// The whole table as Markdown source, with the same number of columns it has now.
    Source(String),
}

pub fn set_markdown(e: &mut Element, text: &str) -> Result<(), String> {
    if e.kind != "markdown" {
        return Err(format!("{} is not a Markdown card", e.id));
    }
    let markdown = e
        .markdown
        .as_mut()
        .ok_or("This Markdown card has no source")?;
    if text.chars().count() > MAX_MARKDOWN {
        return Err(format!(
            "Markdown source may hold at most {MAX_MARKDOWN} characters"
        ));
    }
    markdown.text = text.to_owned();
    Ok(())
}

pub fn set_code(e: &mut Element, edit: &CodeEdit) -> Result<(), String> {
    if e.kind != "code" {
        return Err(format!("{} is not a code card", e.id));
    }
    let code = e.code.as_ref().ok_or("This code card has no source")?;
    let mut next: CodeData = code.clone();
    if let Some(text) = &edit.text {
        next.text = text.clone();
    }
    if let Some(lang) = &edit.lang {
        next.lang = optional(lang);
    }
    if let Some(title) = &edit.title {
        next.title = optional(title);
    }
    if let Some(start) = edit.start_line {
        if start == 0 {
            return Err("start_line counts from 1".into());
        }
        next.start_line = start;
    }
    if let Some(highlight) = &edit.highlight {
        next.highlight = highlight.clone();
    }
    if next.text.len() > CODE_TEXT {
        return Err(format!("Code source may hold at most {CODE_TEXT} bytes"));
    }
    if [&next.lang, &next.title, &next.link]
        .into_iter()
        .flatten()
        .any(|s| s.len() > SHORT)
    {
        return Err(format!(
            "Language and title may each hold at most {SHORT} bytes"
        ));
    }
    next.highlight.sort_unstable();
    next.highlight.dedup();
    if next.highlight.len() > 10_000 {
        return Err("A code card may highlight at most 10,000 lines".into());
    }
    let lines = next.text.lines().count().max(1);
    if let Some(line) = next
        .highlight
        .iter()
        .find(|&&n| n == 0 || n as usize > lines)
    {
        return Err(format!(
            "Highlighted line {line} is outside the code, which has {lines} lines"
        ));
    }
    e.code = Some(next);
    Ok(())
}

fn optional(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

/// Applies table steps to an ordinary table. ERD tables are refused: their rows keep stable IDs
/// and are edited through their own editor.
pub fn edit_table(e: &mut Element, steps: &[TableEdit]) -> Result<(), String> {
    if e.kind != "table" {
        return Err(format!("{} is not a table", e.id));
    }
    let table = e.table.as_ref().ok_or("This table has no rows")?;
    if !table.row_ids.is_empty() {
        return Err(
            "This is an ERD table; edit its rows in its own editor, which keeps their IDs".into(),
        );
    }
    if steps.is_empty() {
        return Err("A table edit needs at least one step".into());
    }
    let before = table.rows.len().max(1);
    let before_cols = width_of(&table.rows).max(1);
    let mut rows = table.rows.clone();
    for step in steps {
        match step {
            TableEdit::Cell { row, column, text } => {
                let cell = rows
                    .get_mut(*row)
                    .and_then(|r| r.get_mut(*column))
                    .ok_or_else(|| {
                        format!("Cell row {row}, column {column} is outside the table")
                    })?;
                *cell = text.clone();
            }
            TableEdit::InsertRow { at, cells } => {
                let width = width_of(&rows);
                if *at > rows.len() {
                    return Err(format!(
                        "Row {at} is past the end of the table, which has {} rows",
                        rows.len()
                    ));
                }
                if cells.len() != width {
                    return Err(format!(
                        "A new row needs {width} cells, not {}",
                        cells.len()
                    ));
                }
                rows.insert(*at, cells.clone());
            }
            TableEdit::DeleteRow { at } => {
                if *at >= rows.len() {
                    return Err(format!("Row {at} is outside the table"));
                }
                if rows.len() == 1 {
                    return Err("A table keeps at least one row".into());
                }
                rows.remove(*at);
            }
            TableEdit::InsertColumn { at } => {
                let width = width_of(&rows);
                if *at > width {
                    return Err(format!(
                        "Column {at} is past the end of the table, which has {width} columns"
                    ));
                }
                for row in &mut rows {
                    let index = (*at).min(row.len());
                    row.insert(index, String::new());
                }
            }
            TableEdit::DeleteColumn { at } => {
                let width = width_of(&rows);
                if *at >= width {
                    return Err(format!("Column {at} is outside the table"));
                }
                if width == 1 {
                    return Err("A table keeps at least one column".into());
                }
                for row in &mut rows {
                    if *at < row.len() {
                        row.remove(*at);
                    }
                }
            }
            TableEdit::Source(source) => rows = parse_source(source, width_of(&rows))?,
        }
    }
    if rows.is_empty() {
        return Err("A table keeps at least one row".into());
    }
    if rows.len() > TABLE_ROWS {
        return Err(format!("A table may hold at most {TABLE_ROWS} rows"));
    }
    if rows.iter().any(|r| r.len() > TABLE_COLUMNS) {
        return Err(format!("A table may hold at most {TABLE_COLUMNS} columns"));
    }
    if rows.iter().flatten().map(String::len).sum::<usize>() > 500_000 {
        return Err("A table may hold at most 500,000 bytes of text".into());
    }
    // Rows keep their height and columns keep their width: the table grows or shrinks with them.
    let after = rows.len();
    let after_cols = width_of(&rows).max(1);
    let w = if after_cols != before_cols {
        e.w / before_cols as f32 * after_cols as f32
    } else {
        e.w
    };
    let h = e.h / before as f32 * after as f32;
    let table: &mut TableData = e.table.as_mut().ok_or("This table has no rows")?;
    table.rows = rows;
    e.w = w;
    e.h = h;
    Ok(())
}

/// The widest row of a table, in cells.
fn width_of(rows: &[Vec<String>]) -> usize {
    rows.iter().map(Vec::len).max().unwrap_or(0)
}

/// Replaces an ordinary table from its Markdown source, keeping its column count.
pub fn set_table_source(e: &mut Element, source: &str) -> Result<(), String> {
    edit_table(e, &[TableEdit::Source(source.to_owned())])
}

/// The table as Markdown source, one row per line. Every cell is written exactly, so
/// `parse_source` gives the same rows back.
pub fn table_source(table: &TableData) -> String {
    if table.rows.is_empty() {
        return String::new();
    }
    let width = table.rows.iter().map(Vec::len).max().unwrap_or(0).max(1);
    let mut lines = Vec::new();
    for (i, row) in table.rows.iter().enumerate() {
        lines.push(row_line(row, width));
        if i == 0 {
            lines.push(format!("|{}", " --- |".repeat(width)));
        }
    }
    lines.join("\n")
}

fn row_line(row: &[String], width: usize) -> String {
    let mut cells: Vec<String> = row.iter().map(|c| escape(c)).collect();
    cells.resize(width, String::new());
    format!("| {} |", cells.join(" | "))
}

/// Escapes a cell so its text reads back exactly: pipes, backslashes and line breaks are written
/// as \\, \| \n and \r, and spaces at either end as \s, since a cell's padding is trimmed.
fn escape(cell: &str) -> String {
    let chars: Vec<char> = cell.chars().collect();
    let leading = chars.iter().take_while(|c| **c == ' ').count();
    let trailing = chars.iter().rev().take_while(|c| **c == ' ').count();
    let mut out = String::new();
    for (i, c) in chars.iter().enumerate() {
        match c {
            '\\' => out.push_str("\\\\"),
            '|' => out.push_str("\\|"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            ' ' if i < leading || i >= chars.len() - trailing => out.push_str("\\s"),
            c => out.push(*c),
        }
    }
    out
}

fn unescape(cell: &str) -> String {
    let mut out = String::new();
    let mut chars = cell.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.clone().next() {
            Some('\\') => {
                chars.next();
                out.push('\\');
            }
            Some('|') => {
                chars.next();
                out.push('|');
            }
            Some('n') => {
                chars.next();
                out.push('\n');
            }
            Some('r') => {
                chars.next();
                out.push('\r');
            }
            Some('s') => {
                chars.next();
                out.push(' ');
            }
            _ => out.push('\\'),
        }
    }
    out
}

/// Splits one source line at its unescaped pipes. The line must start and end with a pipe.
fn cells(line: &str, number: usize) -> Result<Vec<String>, String> {
    let line = line.trim();
    if !line.starts_with('|') || !line.ends_with('|') || line.len() < 2 {
        return Err(format!("Line {number} must start and end with |"));
    }
    let inner = &line[1..line.len() - 1];
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut escaped = false;
    for c in inner.chars() {
        if escaped {
            current.push('\\');
            current.push(c);
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == '|' {
            parts.push(std::mem::take(&mut current));
        } else {
            current.push(c);
        }
    }
    if escaped {
        current.push('\\');
    }
    parts.push(current);
    Ok(parts
        .iter()
        .map(|p| unescape(p.trim_matches(' ')))
        .collect())
}

/// Reads table source written by `table_source`. Every row needs `width` cells, and line two must
/// be the --- separator. Blank lines are ignored.
pub fn parse_source(source: &str, width: usize) -> Result<Vec<Vec<String>>, String> {
    let lines: Vec<(usize, &str)> = source
        .lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty())
        .collect();
    if lines.len() < 2 {
        return Err("The table needs a header row and a --- separator below it".into());
    }
    let mut rows = Vec::new();
    for (index, (number, line)) in lines.iter().enumerate() {
        let number = number + 1;
        if index == 1 {
            let separator = cells(line, number)?;
            if separator
                .iter()
                .any(|c| c.is_empty() || !c.chars().all(|ch| matches!(ch, '-' | ':')))
            {
                return Err(format!(
                    "Line {number} must be the --- separator under the header"
                ));
            }
            if separator.len() != width {
                return Err(format!(
                    "Line {number} has {} cells; the table has {width} columns",
                    separator.len()
                ));
            }
            continue;
        }
        let row = cells(line, number)?;
        if row.len() != width {
            return Err(format!(
                "Line {number} has {} cells; the table has {width} columns. Columns cannot be added or removed here",
                row.len()
            ));
        }
        rows.push(row);
    }
    if rows.is_empty() {
        return Err("A table keeps at least one row".into());
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Bindings, CodeData, Element, MarkdownData, TableData};

    fn table(rows: Vec<Vec<&str>>) -> Element {
        let mut e = Element::new("table", 0.0, 0.0);
        (e.w, e.h) = (300.0, 120.0);
        e.table = Some(TableData {
            rows: rows
                .into_iter()
                .map(|r| r.into_iter().map(str::to_owned).collect())
                .collect(),
            header: true,
            row_ids: Vec::new(),
        });
        e
    }

    #[test]
    fn table_source_reads_back_every_awkward_cell_exactly() {
        let rows = vec![
            vec!["Name".to_owned(), "Notes".to_owned(), "Edges".to_owned()],
            vec![
                "a | b".into(),
                "back\\slash and \\| literal \\n".into(),
                "  padded  ".into(),
            ],
            vec!["two\nlines\r".into(), "".into(), "tab\there".into()],
            vec!["   ".into(), "\\".into(), "|".into()],
        ];
        let source = table_source(&TableData {
            rows: rows.clone(),
            header: true,
            row_ids: vec![],
        });
        let back = parse_source(&source, 3).expect("own output parses");
        assert_eq!(
            back, rows,
            "every cell survives, edges and escapes included"
        );
        assert_eq!(source.lines().nth(1), Some("| --- | --- | --- |"));
    }

    #[test]
    fn a_column_is_inserted_and_deleted_in_every_row() {
        let rows = |e: &Element| -> Vec<Vec<String>> { e.table.as_ref().unwrap().rows.clone() };
        let mut e = table(vec![vec!["H1", "H2"], vec!["x", "y"]]);
        edit_table(&mut e, &[TableEdit::InsertColumn { at: 1 }]).unwrap();
        assert_eq!(rows(&e)[0], ["H1", "", "H2"]);
        assert_eq!(rows(&e)[1], ["x", "", "y"]);
        edit_table(&mut e, &[TableEdit::DeleteColumn { at: 1 }]).unwrap();
        assert_eq!(rows(&e)[0], ["H1", "H2"]);
        assert_eq!(rows(&e)[1], ["x", "y"]);
        let before = rows(&e);
        assert!(edit_table(&mut e, &[TableEdit::InsertColumn { at: 3 }]).is_err());
        assert!(edit_table(&mut e, &[TableEdit::DeleteColumn { at: 2 }]).is_err());
        assert_eq!(rows(&e), before, "a refused column step changes nothing");
        let mut one = table(vec![vec!["Only"]]);
        assert!(edit_table(&mut one, &[TableEdit::DeleteColumn { at: 0 }]).is_err());
    }

    #[test]
    fn a_table_edit_keeps_the_element_and_refuses_bad_steps_without_change() {
        let mut e = table(vec![vec!["H1", "H2"], vec!["x", "y"]]);
        let before = e.clone();
        edit_table(
            &mut e,
            &[TableEdit::Cell {
                row: 1,
                column: 0,
                text: "z".into(),
            }],
        )
        .unwrap();
        assert_eq!(e.table.as_ref().unwrap().rows[1][0], "z");
        assert_eq!((e.x, e.y, e.w), (before.x, before.y, before.w));
        assert_eq!(e.h, before.h, "one row, one row: the height is unchanged");
        edit_table(
            &mut e,
            &[TableEdit::InsertRow {
                at: 2,
                cells: vec!["a".into(), "b".into()],
            }],
        )
        .unwrap();
        assert_eq!(e.h, 180.0, "a third row takes its share of the height");
        let snapshot = e.clone();
        for steps in [
            vec![],
            vec![TableEdit::Cell {
                row: 0,
                column: 2,
                text: "no".into(),
            }],
            vec![TableEdit::InsertRow {
                at: 1,
                cells: vec!["only one".into()],
            }],
            vec![TableEdit::DeleteRow { at: 9 }],
            vec![TableEdit::Source(
                "| a | b | c |\n| --- | --- | --- |\n| 1 | 2 | 3 |".into(),
            )],
        ] {
            assert!(edit_table(&mut e, &steps).is_err(), "{steps:?}");
            assert_eq!(e, snapshot, "a refused edit changes nothing");
        }
    }

    #[test]
    fn a_table_keeps_at_least_one_row_and_erd_tables_are_refused() {
        let mut one = table(vec![vec!["only"]]);
        assert!(edit_table(&mut one, &[TableEdit::DeleteRow { at: 0 }]).is_err());
        let mut erd = table(vec![vec!["Users"], vec!["id"]]);
        erd.table.as_mut().unwrap().row_ids = vec!["t".into(), "f1".into()];
        let err = edit_table(
            &mut erd,
            &[TableEdit::Cell {
                row: 1,
                column: 0,
                text: "x".into(),
            }],
        )
        .unwrap_err();
        assert!(err.contains("ERD"), "{err}");
    }

    #[test]
    fn a_source_with_bad_structure_says_which_line_is_wrong() {
        assert!(
            parse_source("| H |\n| x |", 1)
                .unwrap_err()
                .contains("separator")
        );
        assert!(parse_source("| H |", 1).unwrap_err().contains("separator"));
        assert!(
            parse_source("H | x\n| --- |", 1)
                .unwrap_err()
                .contains("must start and end")
        );
        assert!(
            parse_source("| H | I |\n| --- | --- |\n| 1 |", 2)
                .unwrap_err()
                .contains("Line 3")
        );
        assert!(parse_source("", 1).is_err());
    }

    #[test]
    fn an_empty_table_has_no_source_to_round_trip() {
        let empty = TableData::default();
        assert_eq!(table_source(&empty), "");
        assert!(parse_source(&table_source(&empty), 1).is_err());
    }

    #[test]
    fn code_edits_change_only_what_they_name_and_check_highlights() {
        let mut e = Element::new("code", 0.0, 0.0);
        e.code = Some(CodeData {
            text: "a\nb\nc".into(),
            lang: Some("text".into()),
            title: Some("old".into()),
            ..Default::default()
        });
        set_code(
            &mut e,
            &CodeEdit {
                lang: Some("rust".into()),
                highlight: Some(vec![3, 1, 3]),
                ..Default::default()
            },
        )
        .unwrap();
        let code = e.code.clone().unwrap();
        assert_eq!(
            (
                code.text.as_str(),
                code.lang.as_deref(),
                code.title.as_deref()
            ),
            ("a\nb\nc", Some("rust"), Some("old"))
        );
        assert_eq!(code.highlight, vec![1, 3], "sorted and without repeats");
        set_code(
            &mut e,
            &CodeEdit {
                title: Some("  ".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            e.code.as_ref().unwrap().title,
            None,
            "a blank title clears it"
        );
        let before = e.clone();
        // Shrinking the text to one line with a highlight that still points past it is refused.
        assert!(
            set_code(
                &mut e,
                &CodeEdit {
                    text: Some("only one line".into()),
                    ..Default::default()
                }
            )
            .is_err()
        );
        assert_eq!(e, before, "a refused edit changes nothing");
        set_code(
            &mut e,
            &CodeEdit {
                text: Some("only one line".into()),
                highlight: Some(vec![1]),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(e.code.as_ref().unwrap().text, "only one line");
        assert!(
            set_code(
                &mut e,
                &CodeEdit {
                    highlight: Some(vec![0]),
                    ..Default::default()
                }
            )
            .is_err()
        );
        assert!(
            set_code(
                &mut e,
                &CodeEdit {
                    start_line: Some(0),
                    ..Default::default()
                }
            )
            .is_err()
        );
        let mut not_code = Element::new("markdown", 0.0, 0.0);
        not_code.markdown = Some(MarkdownData::default());
        assert!(set_code(&mut not_code, &CodeEdit::default()).is_err());
    }

    #[test]
    fn markdown_keeps_its_length_limit_and_bindings_survive() {
        let mut note = Element::new("markdown", 0.0, 0.0);
        note.markdown = Some(MarkdownData {
            text: "old".into(),
            plain: true,
        });
        note.bindings = Some(Bindings {
            start_id: Some("x".into()),
            ..Default::default()
        });
        set_markdown(&mut note, "# new").unwrap();
        assert_eq!(note.markdown.as_ref().unwrap().text, "# new");
        assert!(
            note.markdown.as_ref().unwrap().plain,
            "the plain flag is kept"
        );
        assert!(note.bindings.is_some());
        let long = "x".repeat(MAX_MARKDOWN + 1);
        assert!(set_markdown(&mut note, &long).is_err());
        assert_eq!(note.markdown.as_ref().unwrap().text, "# new");
    }
}
