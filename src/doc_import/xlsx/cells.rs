//! Shared strings and sparse worksheet cells.
//!
//! Cells live in a `BTreeMap` keyed by (row, column), so a sheet whose last populated cell is `XFD1048576`
//! costs what its populated cells cost. Styled-but-empty cells are not stored. Formula cells keep only
//! their stored cached result. A formula with no cache is `Missing`, never zero, and is never evaluated.

use std::collections::BTreeMap;

use super::error::{Issues, Severity, XlsxError, XlsxResult};
use super::parts::{XmlNode, child, malformed, named, num_attr, text_of, with_xml};
use super::ranges::{Axis, CellRef, MAX_COL, MAX_ROW, Rect, parse_cell, parse_range};
use super::styles::{FormatKind, Styles, days_from_civil};

/// Shared string table entries per workbook.
pub(crate) const MAX_SHARED_STRINGS: usize = 2_000_000;
/// Excel's own limit on characters in one cell.
pub(crate) const MAX_TEXT_CHARS: usize = 32_767;
/// Populated cells per job, unless the caller lowers it.
pub(crate) const DEFAULT_MAX_CELLS: usize = 1_000_000;
const MAX_COL_SPANS: usize = 16_384;
const MAX_MERGES: usize = 100_000;

/// What a populated cell holds. Error tokens keep their text, such as `#DIV/0!`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    Text(String),
    Number(f64),
    Bool(bool),
    Error(String),
    /// A formula without a stored result.
    Missing,
}

/// Where a cell's value came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cache {
    Literal,
    /// A formula's stored result. It may be stale because nothing was recalculated.
    Cached,
    Missing,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Cell {
    pub(crate) value: Value,
    pub(crate) cache: Cache,
    /// The text the cell shows, after its number format.
    pub(crate) display: String,
    pub(crate) format: FormatKind,
    pub(crate) style: u32,
}

/// A `<col>` span. Widths are in characters, as stored in the file.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ColSpan {
    pub(crate) min: u32,
    pub(crate) max: u32,
    pub(crate) width: f64,
    pub(crate) hidden: bool,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Sheet {
    pub(crate) cells: BTreeMap<(u32, u32), Cell>,
    /// Sorted, distinct hidden row numbers.
    pub(crate) hidden_rows: Vec<u32>,
    /// Explicit row heights in points, sorted by row. Hidden rows are listed in `hidden_rows`.
    pub(crate) row_heights: Vec<(u32, f64)>,
    /// Sorted, non-overlapping column spans.
    pub(crate) cols: Vec<ColSpan>,
    pub(crate) default_row_height: Option<f64>,
    pub(crate) default_col_width: Option<f64>,
    pub(crate) base_col_width: Option<u32>,
    pub(crate) merges: Vec<Rect>,
    /// The file's `<dimension>`. It is recorded but never used to size content.
    pub(crate) dimension: Option<String>,
    pub(crate) issues: Issues,
}

impl Sheet {
    /// Hidden column intervals (1-based, inclusive), sorted.
    pub(crate) fn hidden_col_intervals(&self) -> Vec<(u32, u32)> {
        self.cols
            .iter()
            .filter(|c| c.hidden)
            .map(|c| (c.min, c.max))
            .collect()
    }

    pub(crate) fn axis(&self) -> Axis {
        Axis {
            hidden_rows: self.hidden_rows.clone(),
            hidden_cols: self.hidden_col_intervals(),
        }
    }
}

/// Workbook-level inputs that cell decoding needs.
pub(crate) struct SheetCtx<'a> {
    pub(crate) strings: &'a [String],
    pub(crate) styles: &'a Styles,
    pub(crate) date1904: bool,
}

/// Reads `xl/sharedStrings.xml`. Each `si` joins its runs and drops phonetic guides (`rPh`), which
/// are not cell text. `_xHHHH_` escapes are decoded.
pub(crate) fn parse_shared_strings(bytes: &[u8]) -> XlsxResult<Vec<String>> {
    with_xml(bytes, "xl/sharedStrings.xml", |doc| {
        let mut out = Vec::new();
        for si in named(doc.root_element(), "si") {
            if out.len() >= MAX_SHARED_STRINGS {
                return Err(XlsxError::new(
                    "budget_exceeded",
                    "shared string table is too large",
                ));
            }
            out.push(rich_text(si));
        }
        Ok(out)
    })
}

/// Text of an `si` or `is` element: direct `t` children and the `t` inside each `r` run.
fn rich_text(node: XmlNode<'_, '_>) -> String {
    let mut out = String::new();
    for c in node.children().filter(|c| c.is_element()) {
        match c.tag_name().name() {
            "t" => out.push_str(&decode_escapes(&text_of(c))),
            "r" => {
                for t in named(c, "t") {
                    out.push_str(&decode_escapes(&text_of(t)));
                }
            }
            _ => {}
        }
    }
    out
}

/// Decodes `_xHHHH_` escapes once. The result is not decoded again.
pub(crate) fn decode_escapes(s: &str) -> String {
    if !s.contains("_x") {
        return s.to_owned();
    }
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < bytes.len() {
        if i + 7 <= bytes.len()
            && bytes[i] == b'_'
            && bytes[i + 1] == b'x'
            && bytes[i + 6] == b'_'
            && bytes[i + 2..i + 6].iter().all(u8::is_ascii_hexdigit)
        {
            let code = u32::from_str_radix(&s[i + 2..i + 6], 16).ok();
            if let Some(ch) = code.and_then(char::from_u32) {
                out.push(ch);
                i += 7;
                continue;
            }
        }
        let ch = s[i..].chars().next().unwrap_or('\u{FFFD}');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Strict numeric text as stored in `<v>`: digits, sign, point and exponent only, and finite.
pub(crate) fn parse_number(s: &str) -> Option<f64> {
    let first = *s.as_bytes().first()?;
    let shaped = s
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+' | b'e' | b'E'));
    if !shaped || !(first.is_ascii_digit() || matches!(first, b'-' | b'+' | b'.')) {
        return None;
    }
    s.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Serial for an ISO-8601 cell value (`t="d"`). Dates before 1900-03-01 are refused because the 1900
/// system cannot represent them unambiguously.
fn iso_to_serial(s: &str, date1904: bool) -> Option<f64> {
    let (date, time) = s.split_once('T').unwrap_or((s, ""));
    let mut parts = date.splitn(3, '-');
    let y: i64 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    let d: u32 = parts.next()?.parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let days = days_from_civil(y, m, d);
    let whole = if date1904 {
        days + 24_107
    } else {
        days + 25_569
    };
    if !date1904 && whole < 61 {
        return None;
    }
    let mut seconds = 0.0;
    if !time.is_empty() {
        let clock = time.trim_end_matches('Z');
        let mut hms = clock.split(':');
        let h: f64 = hms.next()?.parse().ok()?;
        let mi: f64 = hms.next()?.parse().ok()?;
        let se: f64 = hms.next().unwrap_or("0").parse().ok()?;
        if !(0.0..24.0).contains(&h) || !(0.0..60.0).contains(&mi) || !(0.0..60.0).contains(&se) {
            return None;
        }
        seconds = h * 3600.0 + mi * 60.0 + se;
    }
    Some(whole as f64 + seconds / 86_400.0)
}

/// Parses a worksheet part into a sparse `Sheet`.
pub(crate) fn parse_sheet(
    bytes: &[u8],
    part: &str,
    ctx: &SheetCtx<'_>,
    max_cells: usize,
) -> XlsxResult<Sheet> {
    let mut sheet = Sheet::default();
    with_xml(bytes, part, |doc| {
        let root = doc.root_element();
        sheet.dimension = child(root, "dimension")
            .and_then(|d| d.attribute("ref"))
            .map(str::to_owned);
        if let Some(f) = child(root, "sheetFormatPr") {
            sheet.default_row_height =
                num_attr::<f64>(f, "defaultRowHeight").filter(|h| h.is_finite() && *h >= 0.0);
            sheet.default_col_width =
                num_attr::<f64>(f, "defaultColWidth").filter(|w| w.is_finite() && *w >= 0.0);
            sheet.base_col_width = num_attr::<u32>(f, "baseColWidth");
        }
        if let Some(cols) = child(root, "cols") {
            read_cols(cols, &mut sheet, part)?;
        }
        if let Some(merges) = child(root, "mergeCells") {
            for m in named(merges, "mergeCell") {
                if sheet.merges.len() >= MAX_MERGES {
                    return Err(XlsxError::new("budget_exceeded", "too many merged ranges"));
                }
                let r = m
                    .attribute("ref")
                    .ok_or_else(|| malformed(part, "mergeCell without ref"))?;
                sheet.merges.push(parse_range(r)?);
            }
        }
        if let Some(data) = child(root, "sheetData") {
            let mut last_row = 0;
            for row in named(data, "row") {
                last_row = read_row(row, last_row, &mut sheet, ctx, max_cells, part)?;
            }
        }
        Ok(())
    })?;
    sheet.hidden_rows.sort_unstable();
    sheet.hidden_rows.dedup();
    sheet.row_heights.sort_by_key(|&(r, _)| r);
    sheet.row_heights.dedup_by_key(|&mut (r, _)| r);
    sheet.merges.sort();
    Ok(sheet)
}

fn read_cols(cols: XmlNode<'_, '_>, sheet: &mut Sheet, part: &str) -> XlsxResult<()> {
    for c in named(cols, "col") {
        if sheet.cols.len() >= MAX_COL_SPANS {
            return Err(XlsxError::new("budget_exceeded", "too many column spans"));
        }
        let min: u32 = num_attr(c, "min").ok_or_else(|| malformed(part, "col without min"))?;
        let max: u32 = num_attr(c, "max").ok_or_else(|| malformed(part, "col without max"))?;
        if min == 0 || max < min || max > MAX_COL {
            return Err(malformed(part, "column span out of range"));
        }
        let width = num_attr::<f64>(c, "width")
            .filter(|w| w.is_finite() && *w >= 0.0)
            .unwrap_or(0.0);
        let hidden = matches!(c.attribute("hidden"), Some("1" | "true"));
        sheet.cols.push(ColSpan {
            min,
            max,
            width,
            hidden,
        });
    }
    sheet.cols.sort_by_key(|c| c.min);
    if sheet.cols.windows(2).any(|w| w[1].min <= w[0].max) {
        return Err(malformed(part, "overlapping column spans"));
    }
    Ok(())
}

fn read_row(
    row: XmlNode<'_, '_>,
    last_row: u32,
    sheet: &mut Sheet,
    ctx: &SheetCtx<'_>,
    max_cells: usize,
    part: &str,
) -> XlsxResult<u32> {
    let row_no: u32 = match row.attribute("r") {
        Some(r) => r
            .parse()
            .map_err(|_| malformed(part, "row number is not numeric"))?,
        None => last_row + 1,
    };
    if row_no == 0 || row_no > MAX_ROW {
        return Err(malformed(part, "row number out of range"));
    }
    if let Some(ht) = num_attr::<f64>(row, "ht").filter(|h| h.is_finite() && *h >= 0.0) {
        sheet.row_heights.push((row_no, ht));
    }
    if matches!(row.attribute("hidden"), Some("1" | "true")) {
        sheet.hidden_rows.push(row_no);
    }
    let mut next_col = 1;
    for c in named(row, "c") {
        let col = match c.attribute("r") {
            Some(r) => {
                let cell = parse_cell(r).ok_or_else(|| malformed(part, "bad cell reference"))?;
                if cell.row != row_no {
                    return Err(malformed(part, "cell reference outside its row"));
                }
                cell.col
            }
            None => next_col,
        };
        if col == 0 || col > MAX_COL {
            return Err(malformed(part, "column out of range"));
        }
        next_col = col + 1;
        read_cell(c, row_no, col, sheet, ctx, max_cells, part)?;
    }
    Ok(row_no)
}

enum Raw {
    Blank,
    Value(Value),
    Invalid(&'static str),
}

fn text_or_blank(s: String) -> Raw {
    if s.is_empty() {
        Raw::Blank
    } else if s.chars().count() > MAX_TEXT_CHARS {
        Raw::Invalid("text_too_long")
    } else {
        Raw::Value(Value::Text(s))
    }
}

fn decode(ty: &str, c: XmlNode<'_, '_>, v: Option<String>, ctx: &SheetCtx<'_>) -> Raw {
    match ty {
        "s" => match v {
            None => Raw::Blank,
            Some(t) => match t
                .trim()
                .parse::<usize>()
                .ok()
                .and_then(|i| ctx.strings.get(i))
            {
                Some(s) => text_or_blank(s.clone()),
                None => Raw::Invalid("invalid_cell_value"),
            },
        },
        "inlineStr" => text_or_blank(child(c, "is").map(rich_text).unwrap_or_default()),
        "str" => match v {
            Some(t) => Raw::Value(Value::Text(decode_escapes(&t))),
            None => Raw::Blank,
        },
        "b" => match v.as_deref() {
            Some("1") => Raw::Value(Value::Bool(true)),
            Some("0") => Raw::Value(Value::Bool(false)),
            None => Raw::Blank,
            Some(_) => Raw::Invalid("invalid_cell_value"),
        },
        "e" => match v {
            Some(t) => Raw::Value(Value::Error(t)),
            None => Raw::Blank,
        },
        "d" => match v {
            None => Raw::Blank,
            Some(t) => match iso_to_serial(t.trim(), ctx.date1904) {
                Some(n) => Raw::Value(Value::Number(n)),
                None => Raw::Invalid("invalid_cell_value"),
            },
        },
        _ => match v {
            None => Raw::Blank,
            Some(t) if t.trim().is_empty() => Raw::Blank,
            Some(t) => match parse_number(&t) {
                Some(n) => Raw::Value(Value::Number(n)),
                None => Raw::Invalid("invalid_cell_value"),
            },
        },
    }
}

fn display_of(
    value: &Value,
    format: &super::styles::Format,
    date1904: bool,
) -> (String, Option<&'static str>) {
    match value {
        Value::Number(n) => {
            let r = format.render_number(*n, date1904);
            (r.text, r.warning)
        }
        Value::Text(s) => (format.render_text(s), None),
        Value::Bool(b) => {
            let s = if *b { "TRUE" } else { "FALSE" };
            (s.to_owned(), None)
        }
        Value::Error(e) => (e.clone(), None),
        Value::Missing => (String::new(), None),
    }
}

fn read_cell(
    c: XmlNode<'_, '_>,
    row: u32,
    col: u32,
    sheet: &mut Sheet,
    ctx: &SheetCtx<'_>,
    max_cells: usize,
    part: &str,
) -> XlsxResult<()> {
    if sheet.cells.contains_key(&(row, col)) {
        let at = CellRef { row, col }.a1();
        return Err(XlsxError::new("duplicate_cell", format!("{part} {at}")));
    }
    let style: u32 = num_attr(c, "s").unwrap_or(0);
    let ty = c.attribute("t").unwrap_or("n");
    let formula = child(c, "f").is_some();
    let v_text = child(c, "v").map(text_of);
    let (value, cache) = match decode(ty, c, v_text, ctx) {
        Raw::Blank if formula => (Value::Missing, Cache::Missing),
        Raw::Blank => return Ok(()),
        Raw::Invalid(code) => {
            sheet.issues.add(
                code,
                Severity::Warn,
                None,
                1,
                format!("{part} {}", CellRef { row, col }.a1()),
            );
            if formula {
                (Value::Missing, Cache::Missing)
            } else {
                return Ok(());
            }
        }
        Raw::Value(Value::Text(s)) if !formula && s.is_empty() => return Ok(()),
        Raw::Value(value) => {
            let cache = if formula {
                Cache::Cached
            } else {
                Cache::Literal
            };
            (value, cache)
        }
    };
    if sheet.cells.len() >= max_cells {
        return Err(XlsxError::new(
            "budget_exceeded",
            format!("more than {max_cells} populated cells; choose a range"),
        ));
    }
    let format = ctx.styles.format_of(style);
    let (display, warning) = display_of(&value, format, ctx.date1904);
    if let Some(w) = warning {
        sheet.issues.add(
            w,
            Severity::Warn,
            None,
            1,
            format!("{part} {}", CellRef { row, col }.a1()),
        );
    }
    match cache {
        Cache::Cached => sheet.issues.add(
            "formula_cached",
            Severity::Info,
            None,
            1,
            "stored result used",
        ),
        Cache::Missing => sheet.issues.add(
            "formula_cache_missing",
            Severity::Warn,
            None,
            1,
            format!("{part} {}", CellRef { row, col }.a1()),
        ),
        Cache::Literal => {}
    }
    sheet.cells.insert(
        (row, col),
        Cell {
            value,
            cache,
            display,
            format: format.kind(),
            style,
        },
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_and_numbers() {
        assert_eq!(decode_escapes("a_x000D_b"), "a\rb");
        assert_eq!(decode_escapes("_x005F_x"), "_x");
        assert_eq!(decode_escapes("plain"), "plain");
        assert_eq!(parse_number("1.5E-3"), Some(0.0015));
        assert_eq!(parse_number("-0"), Some(0.0));
        assert_eq!(parse_number("inf"), None);
        assert_eq!(parse_number("NaN"), None);
        assert_eq!(parse_number("1e400"), None);
        assert_eq!(parse_number(""), None);
    }

    #[test]
    fn iso_dates_map_to_serials() {
        assert_eq!(iso_to_serial("1900-03-01", false), Some(61.0));
        assert_eq!(iso_to_serial("2024-01-01T12:00:00", false), Some(45_292.5));
        assert_eq!(iso_to_serial("2024-01-01", true), Some(43_830.0));
        assert_eq!(iso_to_serial("1800-01-01", false), None);
        assert_eq!(iso_to_serial("2024-13-01", false), None);
    }
}
