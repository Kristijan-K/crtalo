//! X48: opt-in JSON data. Arrays of records become native tables, nested objects a bounded
//! indented tree. Recognized document schemas (Excalidraw, Jupyter) are handed to their own
//! readers instead of being treated as generic data. Generic JSON is never sniffed from a paste.

use super::build::{self, Flow, Out, clean};
use super::{
    Format, MAX_DEPTH, MAX_LABEL_BYTES, Options, ReadError, ReadUnit, UnitKind, excalidraw, ipynb,
};
use serde_json::Value;

/// Most keys turned into table columns or tree nodes before the rest is reported as truncated.
const MAX_COLUMNS: usize = 500;
const MAX_TREE_LINES: usize = 4_000;
const MAX_TREE_NODES: usize = 100_000;
const WIDTH: f32 = 960.0;

/// Refuses JSON whose structural nesting exceeds [`MAX_DEPTH`] before serde_json builds a tree.
pub fn check_depth(text: &str) -> Result<(), ReadError> {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for &b in bytes {
        if in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'{' | b'[' => {
                depth += 1;
                if depth > MAX_DEPTH {
                    return Err(ReadError::new(
                        "too_deep",
                        "JSON nests deeper than 128 levels",
                    ));
                }
            }
            b'}' | b']' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    Ok(())
}

/// Parses bounded JSON with a clear depth error.
pub fn parse(text: &str) -> Result<Value, ReadError> {
    check_depth(text)?;
    serde_json::from_str(text).map_err(|e| ReadError::new("bad_json", format!("invalid JSON: {e}")))
}

/// The document schema a parsed JSON value declares, if it is one of the recognized documents.
/// Generic objects and arrays return `None`, so source-code paste is not hijacked.
pub fn schema(value: &Value) -> Option<Format> {
    let obj = value.as_object()?;
    if matches!(
        obj.get("type").and_then(Value::as_str),
        Some("excalidraw" | "excalidraw/clipboard")
    ) && obj.get("elements").is_some_and(Value::is_array)
    {
        return Some(Format::Excalidraw);
    }
    if obj.get("nbformat").and_then(Value::as_i64).is_some()
        && (obj.get("cells").is_some_and(Value::is_array)
            || obj.get("worksheets").is_some_and(Value::is_array))
    {
        return Some(Format::Ipynb);
    }
    None
}

/// Whether a text looks like one of the recognized JSON document schemas.
pub fn is_schema_value(value: &Value) -> bool {
    schema(value).is_some()
}

pub fn read(text: &str, options: &Options) -> Result<Vec<ReadUnit>, ReadError> {
    let value = parse(text)?;
    if let Some(format) = schema(&value) {
        return match format {
            Format::Excalidraw => excalidraw::read(text, options),
            Format::Ipynb => ipynb::read(text, options),
            _ => Err(ReadError::new(
                "unsupported_json",
                "unhandled JSON document schema",
            )),
        };
    }
    let mut out = Out::new("x48", "json");
    match &value {
        Value::Array(items) => read_array(&mut out, items)?,
        Value::Object(_) => read_tree(&mut out, &value)?,
        _ => {
            let mut flow = Flow::new(0.0, 0.0, WIDTH);
            flow.paragraph(&mut out, &scalar_text(&value))?;
        }
    }
    Ok(vec![out.unit(
        "json-data",
        1,
        "JSON data",
        UnitKind::Section,
        None,
    )])
}

fn read_array(out: &mut Out, items: &[Value]) -> Result<(), ReadError> {
    if items.is_empty() {
        return Err(ReadError::new("empty_json", "the JSON array is empty"));
    }
    let mut flow = Flow::new(0.0, 0.0, WIDTH);
    if items.iter().all(Value::is_object) {
        let mut columns: Vec<String> = Vec::new();
        let mut dropped = 0usize;
        for item in items {
            if let Some(obj) = item.as_object() {
                for key in obj.keys() {
                    if columns.iter().any(|c| c == key) {
                        continue;
                    }
                    if columns.len() < MAX_COLUMNS {
                        columns.push(key.clone());
                    } else {
                        dropped += 1;
                    }
                }
            }
        }
        if dropped > 0 {
            out.warn(
                "columns_truncated",
                format!(
                    "{} object keys past column {MAX_COLUMNS} were left out",
                    dropped
                ),
            );
        }
        let mut rows = Vec::with_capacity(items.len() + 1);
        rows.push(columns.clone());
        for item in items {
            let obj = item.as_object().expect("checked");
            let mut row = Vec::with_capacity(columns.len());
            for col in &columns {
                row.push(obj.get(col).map(cell_value).unwrap_or_default());
            }
            rows.push(row);
        }
        flow.table(out, &rows, true)?;
    } else if items.iter().all(Value::is_array) {
        let mut rows = Vec::with_capacity(items.len());
        let mut width = 0usize;
        for item in items {
            let values = item.as_array().expect("checked");
            width = width.max(values.len().min(MAX_COLUMNS));
            rows.push(
                values
                    .iter()
                    .take(MAX_COLUMNS)
                    .map(cell_value)
                    .collect::<Vec<_>>(),
            );
        }
        if items
            .iter()
            .any(|v| v.as_array().is_some_and(|a| a.len() > MAX_COLUMNS))
        {
            out.warn(
                "columns_truncated",
                format!("array rows longer than {MAX_COLUMNS} columns were clipped"),
            );
        }
        for row in &mut rows {
            row.resize(width, String::new());
        }
        flow.table(out, &rows, false)?;
    } else {
        let rows: Vec<Vec<String>> = items.iter().map(|item| vec![cell_value(item)]).collect();
        flow.table(out, &rows, false)?;
    }
    Ok(())
}

fn read_tree(out: &mut Out, value: &Value) -> Result<(), ReadError> {
    let mut lines = Vec::new();
    let mut state = TreeState {
        lines: &mut lines,
        nodes: 0,
        truncated: false,
    };
    tree_lines(value, None, 0, &mut state);
    if state.truncated || lines.len() > MAX_TREE_LINES {
        lines.truncate(MAX_TREE_LINES);
        out.warn(
            "tree_truncated",
            "the JSON tree is larger than the bounded review tree; later entries were left out",
        );
    }
    let mut text = lines.join("\n");
    if text.len() > MAX_LABEL_BYTES {
        text = clean(&text, MAX_LABEL_BYTES);
        out.warn("tree_truncated", "the JSON tree text exceeded 50,000 bytes");
    }
    let mut flow = Flow::new(0.0, 0.0, WIDTH);
    flow.paragraph(out, &text)?;
    Ok(())
}

struct TreeState<'a> {
    lines: &'a mut Vec<String>,
    nodes: usize,
    truncated: bool,
}

fn tree_lines(value: &Value, label: Option<&str>, depth: usize, state: &mut TreeState<'_>) {
    if state.truncated {
        return;
    }
    if depth > MAX_DEPTH || state.nodes >= MAX_TREE_NODES || state.lines.len() >= MAX_TREE_LINES {
        state.truncated = true;
        return;
    }
    state.nodes += 1;
    let pad = "  ".repeat(depth.min(64));
    match value {
        Value::Object(obj) => {
            let prefix = label.map_or_else(|| "- ".to_owned(), |l| format!("- {l}: "));
            if obj.is_empty() {
                state.lines.push(format!("{pad}{prefix}{{}}"));
                return;
            }
            state.lines.push(format!("{pad}{prefix}"));
            for (key, child) in obj {
                tree_lines(child, Some(key), depth + 1, state);
                if state.truncated {
                    return;
                }
            }
        }
        Value::Array(items) => {
            let prefix = label.map_or_else(|| "- ".to_owned(), |l| format!("- {l}: "));
            if items.is_empty() {
                state.lines.push(format!("{pad}{prefix}[]"));
                return;
            }
            state.lines.push(format!("{pad}{prefix}"));
            for (index, child) in items.iter().enumerate() {
                tree_lines(child, Some(&format!("[{index}]")), depth + 1, state);
                if state.truncated {
                    return;
                }
            }
        }
        scalar => {
            let text = scalar_text(scalar).replace('\n', " ");
            let text = build::clip(&text, 500);
            match label {
                Some(l) => state.lines.push(format!("{pad}- {l}: {text}")),
                None => state.lines.push(format!("{pad}- {text}")),
            }
        }
    }
}

fn scalar_text(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        other => serde_json::to_string(other).unwrap_or_else(|_| "invalid".into()),
    }
}

fn cell_value(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::String(s) => s.clone(),
        other => scalar_text(other),
    }
}
