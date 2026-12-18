//! Editable CSV, TSV, Markdown and HTML tables.
use super::{
    build::{self, Canvas},
    text,
};
use crate::scene::{Align, Hand, TableData};

const ROWS: usize = 200;
const COLS: usize = 40;
const CELL: usize = 2_000;

fn delimited(s: &str, delim: char) -> Result<Vec<Vec<String>>, String> {
    split(s, delim, ROWS, COLS * 4)
}

/// Splits delimited text into every row, with no limit on width or count. Charts use it: their
/// source is already capped in length, and a row or block over its limits is refused by the chart
/// reader, with its line, rather than cut here.
pub(crate) fn delimited_all(s: &str, delim: char) -> Result<Vec<Vec<String>>, String> {
    split(s, delim, usize::MAX, usize::MAX)
}

/// Splits delimited text into rows. Reading stops once there are more than `max_rows` rows or a row
/// has more than `max_cells` cells (one more row or cell is read to show it is over). Quoted cells may
/// hold delimiters and line breaks.
fn split(
    s: &str,
    delim: char,
    max_rows: usize,
    max_cells: usize,
) -> Result<Vec<Vec<String>>, String> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut chars = s.chars().peekable();
    let mut quoted = false;
    let mut beginning = true;
    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    cell.push('"');
                } else {
                    quoted = false;
                }
            } else {
                cell.push(c);
            }
        } else if c == '"' && beginning {
            quoted = true;
            beginning = false;
        } else if c == delim {
            row.push(std::mem::take(&mut cell));
            beginning = true;
        } else if c == '\n' || c == '\r' {
            if c == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            row.push(std::mem::take(&mut cell));
            rows.push(std::mem::take(&mut row));
            beginning = true;
        } else {
            cell.push(c);
            beginning = false;
        }
        if rows.len() > max_rows || row.len() > max_cells {
            break;
        }
    }
    if quoted {
        return Err("Unclosed quoted table cell".into());
    }
    if !row.is_empty() || !cell.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    Ok(rows)
}

fn markdown(s: &str) -> Vec<Vec<String>> {
    let mut result = Vec::new();
    for (i, line) in s.lines().filter(|line| !line.trim().is_empty()).enumerate() {
        if i == 1 {
            continue;
        }
        let line = line.trim().trim_start_matches('|').trim_end_matches('|');
        let mut row = Vec::new();
        let mut cell = String::new();
        let mut escape = false;
        for c in line.chars() {
            if escape {
                cell.push(c);
                escape = false;
            } else if c == '\\' {
                escape = true;
            } else if c == '|' {
                row.push(cell.trim().to_owned());
                cell.clear();
            } else {
                cell.push(c);
            }
        }
        if escape {
            cell.push('\\');
        }
        row.push(cell.trim().to_owned());
        result.push(row);
        if result.len() > ROWS {
            break;
        }
    }
    result
}
fn decode(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '&' {
            out.push(c);
            continue;
        }
        let mut entity = String::new();
        while let Some(&v) = chars.peek() {
            if v == ';' {
                chars.next();
                break;
            }
            if entity.len() >= 12 || v.is_whitespace() || v == '<' {
                break;
            }
            entity.push(v);
            chars.next();
        }
        let decoded = match entity.as_str() {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" | "#39" => Some('\''),
            "nbsp" => Some(' '),
            _ => entity
                .strip_prefix("#x")
                .and_then(|x| u32::from_str_radix(x, 16).ok())
                .or_else(|| entity.strip_prefix('#').and_then(|x| x.parse().ok()))
                .and_then(char::from_u32),
        };
        if let Some(c) = decoded {
            out.push(c);
        } else {
            out.push('&');
            out.push_str(&entity);
            out.push(';');
        }
    }
    out
}
fn html(s: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut inside = false;
    let mut in_table = false;
    let mut rest = s;
    while !rest.is_empty() && rows.len() <= ROWS {
        let Some(at) = rest.find('<') else {
            if inside {
                cell.push_str(&decode(rest));
            }
            break;
        };
        if inside {
            cell.push_str(&decode(&rest[..at]));
        }
        let Some(end) = rest[at..].find('>') else {
            break;
        };
        let tag = rest[at + 1..at + end].trim().to_ascii_lowercase();
        let word = tag
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_end_matches('/');
        match word {
            "table" if !in_table => in_table = true,
            "/table" if in_table => break,
            "tr" if in_table => {
                row.clear();
            }
            "/tr" if in_table => {
                if inside {
                    row.push(std::mem::take(&mut cell).trim().to_owned());
                    inside = false;
                }
                if !row.is_empty() {
                    rows.push(std::mem::take(&mut row));
                }
            }
            "td" | "th" if in_table => {
                if inside {
                    row.push(std::mem::take(&mut cell).trim().to_owned());
                }
                inside = true;
            }
            "/td" | "/th" if inside => {
                row.push(std::mem::take(&mut cell).trim().to_owned());
                inside = false;
            }
            "br" if inside => cell.push('\n'),
            _ => {}
        }
        rest = &rest[at + end + 1..];
    }
    rows
}
fn is_markdown(s: &str) -> bool {
    let lines: Vec<_> = s.lines().filter(|l| !l.trim().is_empty()).take(2).collect();
    lines.len() == 2
        && lines[0].contains('|')
        && lines[1].trim().trim_matches('|').split('|').all(|c| {
            let c = c.trim().trim_matches(':');
            !c.is_empty() && c.bytes().all(|b| b == b'-')
        })
}
fn json_object_array(s: &str) -> Result<Vec<Vec<String>>, String> {
    let arr: Vec<serde_json::Map<String, serde_json::Value>> =
        serde_json::from_str(s.trim()).map_err(|e| format!("Invalid JSON table: {e}"))?;
    let mut cols: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for obj in &arr {
        for k in obj.keys() {
            if seen.insert(k.clone()) {
                cols.push(k.clone());
            }
        }
    }
    if cols.is_empty() {
        return Err("No table columns found".into());
    }
    let mut rows = Vec::with_capacity(1 + arr.len().min(ROWS));
    rows.push(cols.clone());
    for obj in arr.iter().take(ROWS) {
        let mut row = Vec::with_capacity(cols.len());
        for col in &cols {
            let cell = match obj.get(col) {
                None | Some(serde_json::Value::Null) => String::new(),
                Some(serde_json::Value::Bool(b)) => b.to_string(),
                Some(serde_json::Value::Number(n)) => n.to_string(),
                Some(serde_json::Value::String(s)) => s.clone(),
                Some(other) => other.to_string(),
            };
            row.push(cell);
        }
        rows.push(row);
    }
    Ok(rows)
}

pub fn import(s: &str, hand: Hand) -> Result<Canvas, String> {
    let mut rows = if super::detect::is_json_object_array_table(s) {
        json_object_array(s)?
    } else if s.to_ascii_lowercase().contains("<table") {
        html(s)
    } else if is_markdown(s) {
        markdown(s)
    } else {
        delimited(
            s,
            if s.lines().next().unwrap_or("").contains('\t') {
                '\t'
            } else {
                ','
            },
        )?
    };
    if rows.is_empty() {
        return Err("No table rows found".into());
    }
    let mut truncated = rows.len() > ROWS;
    rows.truncate(ROWS);
    for row in &mut rows {
        if row.len() > COLS {
            truncated = true;
            row.truncate(COLS);
        }
        for cell in row {
            if cell.len() > CELL {
                *cell = text::clip(cell, CELL);
                truncated = true;
            }
        }
    }
    let cols = rows.iter().map(Vec::len).max().unwrap_or(1);
    for row in &mut rows {
        row.resize(cols, String::new());
    }
    let mut canvas = Canvas::new(hand);
    if truncated {
        canvas
            .warnings
            .push("Table was truncated to fit the canvas".into());
    }
    let [w, h] = build::table_size(&rows, canvas.scale());
    let e = canvas.add("table", [0.0, 0.0, w, h]);
    e.style.stroke = "auto".into();
    e.style.fill = "auto".into();
    e.style.text_color = None;
    e.style.corner_radius = 8.0;
    e.style.stroke_width = 1.0;
    e.table = Some(TableData {
        rows,
        header: true,
        row_ids: Vec::new(),
    });
    e.style.align = Some(Align::Left);
    e.style.font_size = Some(13.0);
    Ok(canvas)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn table_import_still_cuts_a_wide_row_and_charts_read_it_whole() {
        let wide = vec!["1"; 170].join(",");
        let text = format!("{wide}\nx\n");
        assert!(
            delimited(&text, ',').is_ok(),
            "the table reader does not refuse a wide row"
        );
        let all = delimited_all(&text, ',').unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].len(), 170);
    }

    fn quoted_and_multiline_csv_markdown_and_html() {
        let c = delimited(
            "name,note\r\nAlice,\"one, two\nthree \"\"yes\"\"\"\r\n",
            ',',
        )
        .unwrap();
        assert_eq!(c[1][1], "one, two\nthree \"yes\"");
        let m = import(
            "\n| Name | Value |\n| :--- | ---: |\n| A | x\\|y |",
            Hand::Clean,
        )
        .unwrap();
        assert_eq!(m.elements[0].table.as_ref().unwrap().rows[1][1], "x|y");
        let h = import("<table><tr><th>Name</th><th>X</th></tr><tr><td>A &amp; B</td><td>Hi<br>there</td></tr></table>", Hand::Clean).unwrap();
        assert_eq!(
            h.elements[0].table.as_ref().unwrap().rows[1],
            vec!["A & B", "Hi\nthere"]
        );
    }

    #[test]
    fn json_object_array_converts_to_table_data() {
        let json = r#"[
            {"id": 1, "name": "Alice", "active": true},
            {"id": 2, "name": "Bob", "role": "admin"}
        ]"#;
        let c = import(json, Hand::Clean).unwrap();
        let table = c.elements[0].table.as_ref().unwrap();
        assert!(table.header);
        assert_eq!(table.rows[0], vec!["active", "id", "name", "role"]);
        assert_eq!(table.rows[1], vec!["true", "1", "Alice", ""]);
        assert_eq!(table.rows[2], vec!["", "2", "Bob", "admin"]);
    }
}
