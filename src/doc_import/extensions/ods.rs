//! X45: OpenDocument Spreadsheet (`.ods`). Reads the bounded ODF content/styles, converts each
//! sheet into a named canvas section with tiled native tables, formats numbers/dates/percentages
//! through data styles, and handles sparse repeated rows/cells without expanding huge runs.

use super::build::{self, CELL_BYTES, Flow, Out};
use super::odf::{self, StyleTable};
use super::opc::{self, Package};
use super::{Options, ReadError, ReadUnit, UnitKind};
use std::collections::{BTreeMap, BTreeSet, HashMap};

const WIDTH: f32 = 1200.0;
const MAX_ROWS: usize = 5_000;
const MAX_COLS: usize = 500;
const MAX_CELLS: usize = 200_000;
const MAX_PLAIN_EMPTY_ROWS: usize = 8;

#[derive(Clone, Debug)]
enum NumStyle {
    Percentage {
        decimals: Option<usize>,
    },
    Currency {
        decimals: Option<usize>,
        grouping: bool,
        symbol: String,
    },
    Date,
    Time,
    Boolean,
    Number {
        decimals: Option<usize>,
        grouping: bool,
    },
}

pub fn read(package: &Package<'_>, options: &Options) -> Result<Vec<ReadUnit>, ReadError> {
    let _media = odf::check_package(package, odf::ODS_MIME)?;
    let content_xml = package.required_text("content.xml")?;
    let content = opc::parse_xml(&content_xml)?;
    let spreadsheet = if content.root_element().tag_name().name() == "spreadsheet" {
        content.root_element()
    } else {
        content
            .descendants()
            .find(|n| n.is_element() && n.tag_name().name() == "spreadsheet")
            .ok_or_else(|| ReadError::new("not_ods", "the content has no spreadsheet body"))?
    };
    let styles_xml = package.text("styles.xml")?;
    let styles_doc = styles_xml.as_deref().map(opc::parse_xml).transpose()?;

    let mut styles = StyleTable::new();
    styles.add_doc(&content);
    if let Some(doc) = &styles_doc {
        styles.add_doc(doc);
    }
    let mut num_styles: HashMap<String, NumStyle> = HashMap::new();
    collect_num_styles(&content, &mut num_styles);
    if let Some(doc) = &styles_doc {
        collect_num_styles(doc, &mut num_styles);
    }

    let tables: Vec<_> = spreadsheet
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == "table")
        .collect();
    if tables.len() > super::MAX_UNITS {
        return Err(ReadError::new(
            "too_many_units",
            "the spreadsheet has too many sheets",
        ));
    }
    let mut units = Vec::new();
    let mut hidden_sheets = 0u32;
    for (index, table) in tables.into_iter().enumerate() {
        let ordinal = index as u32 + 1;
        let hidden = matches!(opc::attr(table, "display"), Some("false" | "none"));
        if hidden && !options.include_hidden {
            hidden_sheets += 1;
            continue;
        }
        let name = opc::attr(table, "name")
            .map(str::to_owned)
            .unwrap_or_else(|| format!("Sheet {ordinal}"));
        let key = format!("sheet-{ordinal}");
        let mut out = Out::new("x45", &key);
        let mut flow = Flow::new(0.0, 0.0, WIDTH);
        flow.heading(&mut out, &name, 1)?;
        let rows = parse_sheet(table, &styles, &num_styles, &mut out)?;
        if !rows.is_empty() {
            flow.table(&mut out, &rows, false)?;
        }
        units.push(out.unit(&key, ordinal, &name, UnitKind::Section, None));
    }
    if hidden_sheets > 0
        && let Some(first) = units.first_mut()
    {
        build::add_warning(
            &mut first.warnings,
            "hidden_sheets",
            hidden_sheets,
            "hidden sheets are not included unless include_hidden is set",
        );
    }
    Ok(units)
}

fn collect_num_styles(doc: &roxmltree::Document<'_>, out: &mut HashMap<String, NumStyle>) {
    for node in doc.descendants().filter(|n| n.is_element()) {
        let tag = node.tag_name().name();
        let style = match tag {
            "percentage-style" => {
                let decimals = number_decimals(node);
                NumStyle::Percentage { decimals }
            }
            "currency-style" => {
                let decimals = number_decimals(node);
                let symbol = node
                    .descendants()
                    .find(|n| n.is_element() && n.tag_name().name() == "currency-symbol")
                    .map(opc::text_of)
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty() && s.len() <= 16)
                    .unwrap_or_default();
                let grouping = node
                    .descendants()
                    .find(|n| n.is_element() && n.tag_name().name() == "number")
                    .and_then(|n| opc::attr(n, "grouping"))
                    .is_some_and(|v| v == "true");
                NumStyle::Currency {
                    decimals,
                    grouping,
                    symbol,
                }
            }
            "date-style" => NumStyle::Date,
            "time-style" => NumStyle::Time,
            "boolean-style" => NumStyle::Boolean,
            "number-style" => {
                let decimals = number_decimals(node);
                let grouping = node
                    .descendants()
                    .find(|n| n.is_element() && n.tag_name().name() == "number")
                    .and_then(|n| opc::attr(n, "grouping"))
                    .is_some_and(|v| v == "true");
                NumStyle::Number { decimals, grouping }
            }
            _ => continue,
        };
        if let Some(name) = opc::attr(node, "name") {
            out.insert(name.to_owned(), style);
        }
    }
}

fn number_decimals(node: roxmltree::Node<'_, '_>) -> Option<usize> {
    node.descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "number")
        .and_then(|n| opc::attr(n, "decimal-places"))
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|d| *d <= 12)
}

fn parse_sheet(
    table: roxmltree::Node<'_, '_>,
    styles: &StyleTable,
    num_styles: &HashMap<String, NumStyle>,
    out: &mut Out,
) -> Result<Vec<Vec<String>>, ReadError> {
    let mut sparse_rows: Vec<BTreeMap<usize, String>> = Vec::new();
    let mut pending_empty_rows: usize = 0;
    let mut cells_total: usize = 0;

    for row in table
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == "table-row")
    {
        let repeat = repeat_count(row, "number-rows-repeated");
        let cells = parse_row(row, styles, num_styles, out, &mut cells_total)?;
        if cells.is_empty() {
            pending_empty_rows = pending_empty_rows.saturating_add(repeat);
            continue;
        }
        let pop = cells.len();
        if repeat > MAX_ROWS
            || sparse_rows
                .len()
                .saturating_add(repeat)
                .saturating_add(pending_empty_rows.min(MAX_PLAIN_EMPTY_ROWS))
                > MAX_ROWS
        {
            return Err(ReadError::new(
                "budget_exceeded",
                format!("a sheet exceeds the {MAX_ROWS}-row budget"),
            ));
        }
        if cells_total.saturating_add(pop.saturating_mul(repeat.saturating_sub(1))) > MAX_CELLS {
            return Err(ReadError::new(
                "budget_exceeded",
                format!("a sheet exceeds the {MAX_CELLS}-cell budget"),
            ));
        }
        cells_total = cells_total.saturating_add(pop.saturating_mul(repeat.saturating_sub(1)));
        if pending_empty_rows > 0 {
            if pending_empty_rows <= MAX_PLAIN_EMPTY_ROWS {
                for _ in 0..pending_empty_rows {
                    sparse_rows.push(BTreeMap::new());
                }
            } else {
                out.warn(
                    "empty_rows_skipped",
                    format!("{pending_empty_rows} consecutive empty rows were not expanded"),
                );
            }
            pending_empty_rows = 0;
        }
        for _ in 0..repeat {
            sparse_rows.push(cells.clone());
        }
    }
    if sparse_rows.is_empty() {
        return Ok(Vec::new());
    }
    let mut logical_cols: BTreeSet<usize> = BTreeSet::new();
    for row in &sparse_rows {
        for col in row.keys() {
            logical_cols.insert(*col);
        }
    }
    if logical_cols.len() > MAX_COLS {
        return Err(ReadError::new(
            "budget_exceeded",
            format!("a sheet exceeds the {MAX_COLS}-column budget"),
        ));
    }
    let cols: Vec<usize> = logical_cols.into_iter().collect();
    let mut compacted = false;
    let mut prev: Option<usize> = None;
    for col in &cols {
        if let Some(p) = prev
            && *col > p + 1
        {
            compacted = true;
        }
        prev = Some(*col);
    }
    if compacted {
        out.warn(
            "columns_compacted",
            "gaps of empty columns were compacted without changing populated cell order",
        );
    }
    let dense_index: HashMap<usize, usize> = cols
        .iter()
        .enumerate()
        .map(|(dense, logical)| (*logical, dense))
        .collect();
    let mut rows: Vec<Vec<String>> = Vec::with_capacity(sparse_rows.len());
    for sparse in sparse_rows {
        let mut row = vec![String::new(); cols.len()];
        for (logical, value) in sparse {
            if let Some(&dense) = dense_index.get(&logical) {
                row[dense] = value;
            }
        }
        rows.push(row);
    }
    Ok(rows)
}

fn repeat_count(node: roxmltree::Node<'_, '_>, attr: &str) -> usize {
    opc::attr(node, attr)
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|n| *n > 0)
        .unwrap_or(1)
}

fn parse_row(
    row: roxmltree::Node<'_, '_>,
    styles: &StyleTable,
    num_styles: &HashMap<String, NumStyle>,
    out: &mut Out,
    cells_total: &mut usize,
) -> Result<BTreeMap<usize, String>, ReadError> {
    let mut cells = BTreeMap::new();
    let mut col: usize = 0;
    for cell in row.children().filter(|n| {
        n.is_element() && matches!(n.tag_name().name(), "table-cell" | "covered-table-cell")
    }) {
        let repeat = repeat_count(cell, "number-columns-repeated");
        if cell.tag_name().name() == "table-cell"
            && let Some(value) = cell_value(cell, styles, num_styles, out)
        {
            if repeat > MAX_COLS || cells_total.saturating_add(repeat) > MAX_CELLS {
                return Err(ReadError::new(
                    "budget_exceeded",
                    "repeated populated cells exceed the sheet budget",
                ));
            }
            for offset in 0..repeat {
                cells.insert(col.saturating_add(offset), value.clone());
                *cells_total = cells_total.saturating_add(1);
            }
        }
        col = col.saturating_add(repeat);
    }
    Ok(cells)
}

fn cell_value(
    cell: roxmltree::Node<'_, '_>,
    styles: &StyleTable,
    num_styles: &HashMap<String, NumStyle>,
    out: &mut Out,
) -> Option<String> {
    let value_type = opc::attr(cell, "value-type");
    let raw_value = opc::attr(cell, "value");
    let string_value = opc::attr(cell, "string-value");
    let bool_value = opc::attr(cell, "boolean-value");
    let date_value = opc::attr(cell, "date-value");
    let time_value = opc::attr(cell, "time-value");
    let formula = opc::attr(cell, "formula");
    let text = odf::text_of(cell);
    let text_nonempty = !text.trim().is_empty();
    let has_cache = value_type.is_some()
        || raw_value.is_some()
        || string_value.is_some()
        || bool_value.is_some()
        || date_value.is_some()
        || time_value.is_some();
    if formula.is_some() && !has_cache && !text_nonempty {
        let _ = out;
        out.warn(
            "formula_missing_value",
            "a formula cell has no stored cached value and is shown as missing",
        );
        return Some("#N/A (uncached formula)".into());
    }
    let style = styles.resolve(opc::attr(cell, "style-name"));
    let num_style = style
        .data_style
        .as_deref()
        .and_then(|name| num_styles.get(name));
    if text_nonempty && text != "\u{a0}" {
        return Some(build::clean(&text, CELL_BYTES));
    }
    match value_type {
        Some("float" | "percentage" | "currency") => {
            if let Some(raw) = raw_value {
                let parsed = raw.parse::<f64>().ok().filter(|v| v.is_finite());
                return Some(match (parsed, num_style) {
                    (Some(n), Some(style)) => format_number(n, style),
                    _ => raw.to_owned(),
                });
            }
            None
        }
        Some("boolean") => Some(
            if bool_value == Some("true") || raw_value == Some("true") {
                "TRUE"
            } else if bool_value.is_some() || raw_value.is_some() {
                "FALSE"
            } else {
                "FALSE"
            }
            .into(),
        ),
        Some("date") => {
            if let Some(date) = date_value {
                let day = date.split('T').next().unwrap_or(date);
                Some(day.to_owned())
            } else {
                raw_value.map(str::to_owned)
            }
        }
        Some("time") => time_value
            .or(date_value)
            .or(raw_value)
            .map(|v| v.split('T').next_back().unwrap_or(v).to_owned()),
        Some("string") => string_value
            .or(raw_value)
            .map(|s| build::clean(s, CELL_BYTES)),
        _ => string_value
            .or(raw_value)
            .or(bool_value)
            .or(date_value)
            .or(time_value)
            .map(|s| build::clean(s, CELL_BYTES)),
    }
}

fn format_number(value: f64, style: &NumStyle) -> String {
    match style {
        NumStyle::Percentage { decimals } => {
            format!("{}%", format_with_decimals(value * 100.0, *decimals, false))
        }
        NumStyle::Currency {
            decimals,
            grouping,
            symbol,
        } => {
            let body = format_with_decimals(value, *decimals, *grouping);
            if symbol.is_empty() {
                body
            } else if value < 0.0 {
                format!("-{symbol}{}", body.trim_start_matches('-'))
            } else {
                format!("{symbol}{body}")
            }
        }
        NumStyle::Number { decimals, grouping } => {
            format_with_decimals(value, *decimals, *grouping)
        }
        NumStyle::Date | NumStyle::Time | NumStyle::Boolean => {
            let s = value.to_string();
            s
        }
    }
}

fn format_with_decimals(value: f64, decimals: Option<usize>, grouping: bool) -> String {
    let mut s = match decimals {
        Some(d) => format!("{value:.d$}"),
        None => {
            if value.fract() == 0.0 {
                format!("{value:.0}")
            } else {
                let mut t = format!("{value}");
                if t.contains('.') {
                    while t.ends_with('0') {
                        t.pop();
                    }
                    if t.ends_with('.') {
                        t.pop();
                    }
                }
                t
            }
        }
    };
    if grouping {
        let negative = s.starts_with('-');
        if negative {
            s.remove(0);
        }
        let (int, frac) = match s.split_once('.') {
            Some((i, f)) => (i.to_owned(), Some(f.to_owned())),
            None => (s.clone(), None),
        };
        let mut grouped = String::new();
        for (i, ch) in int.chars().rev().enumerate() {
            if i > 0 && i % 3 == 0 {
                grouped.push(',');
            }
            grouped.push(ch);
        }
        s = grouped.chars().rev().collect::<String>();
        if let Some(f) = frac {
            s.push('.');
            s.push_str(&f);
        }
        if negative {
            s.insert(0, '-');
        }
    }
    s
}
