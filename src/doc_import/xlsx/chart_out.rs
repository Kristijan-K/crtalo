//! Writes Crtalo chart source (`chart::parse`) from a cached XLSX chart specification.
//!
//! Linked charts carry only `data_from <table id>`; the table's rows must already have been checked
//! against the cached series. Standalone charts carry the explicitly selected points as a CSV data
//! block with missing samples left as gaps, never zero.

use super::charts::ChartSpec;

/// Renders a chart source linked to a native table element.
pub(crate) fn linked(
    spec: &ChartSpec,
    word: &str,
    table_id: &str,
    fallback_title: Option<&str>,
) -> String {
    let mut out = header(spec, word, fallback_title);
    out.push_str("data_from ");
    out.push_str(table_id);
    out.push('\n');
    out
}

/// Renders a chart source with its own data block, containing point indices in `indices`.
pub(crate) fn standalone(
    spec: &ChartSpec,
    word: &str,
    indices: &[usize],
    fallback_title: Option<&str>,
) -> String {
    let mut out = header(spec, word, fallback_title);
    let series_count = spec.series.len();
    let mut names: Vec<String> = Vec::with_capacity(series_count);
    for (i, series) in spec.series.iter().enumerate() {
        let raw = series
            .name
            .as_deref()
            .map(clean_line)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("Series {}", i + 1));
        let mut name = raw.clone();
        let mut suffix = 2;
        while names.contains(&name) {
            name = format!("{raw} ({suffix})");
            suffix += 1;
        }
        names.push(name);
    }
    let mut rows: Vec<Vec<String>> = Vec::with_capacity(indices.len() + 1);
    let mut header_row = Vec::with_capacity(series_count + 1);
    header_row.push("Category".to_owned());
    header_row.extend(names);
    rows.push(header_row);
    for &idx in indices {
        let category = spec
            .series
            .iter()
            .find_map(|s| s.categories.get(idx).cloned().flatten())
            .map(|s| clean_cell(&s))
            .unwrap_or_default();
        let mut row = Vec::with_capacity(series_count + 1);
        row.push(category);
        for series in &spec.series {
            match series.values.get(idx).copied().flatten() {
                Some(v) if v.is_finite() => row.push(format_number(v)),
                _ => row.push(String::new()),
            }
        }
        rows.push(row);
    }
    out.push_str("data\n");
    out.push_str(&crate::chart::csv_rows(&rows));
    out.push('\n');
    out
}

fn header(spec: &ChartSpec, word: &str, fallback_title: Option<&str>) -> String {
    let mut out = format!("chart {word}\n");
    if let Some(title) = spec
        .title
        .as_deref()
        .or(fallback_title)
        .map(clean_line)
        .filter(|s| !s.is_empty())
    {
        out.push_str("title ");
        out.push_str(&title);
        out.push('\n');
    }
    if word == "bar" && spec.horizontal {
        out.push_str("horizontal\n");
    }
    out.push_str("look clean\n");
    out
}

fn format_number(v: f64) -> String {
    if v == 0.0 {
        "0".to_owned()
    } else {
        v.to_string()
    }
}

/// One header value on one line: control characters (including line breaks) become spaces.
fn clean_line(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        if ch.is_control() {
            out.push(' ');
        } else {
            out.push(ch);
        }
        if out.chars().count() >= 500 {
            break;
        }
    }
    out.trim().to_owned()
}

/// A CSV cell as chart data accepts it. Line breaks become spaces so the source stays one row per
/// category; `csv_rows` quotes commas and quotes.
fn clean_cell(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        if ch == '\r' || ch == '\n' {
            out.push(' ');
        } else if ch.is_control() && ch != '\t' {
            out.push(' ');
        } else {
            out.push(ch);
        }
        if out.chars().count() >= 2_000 {
            break;
        }
    }
    out.trim().to_owned()
}
