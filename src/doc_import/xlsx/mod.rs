//! Native XLSX reader for Smart Import (E30–E32 core; E33 assembly is partial, see the integration note).
//!
//! Reads OPC parts through `PartSource`, so the shared package reader (F06) can supply bytes later.
//! Produces typed sparse sheets, sections (one per worksheet, with range priority applied), drawing
//! objects in points, and a chart decision for each chart. It does not lower to elements, plan
//! placement, or touch the editor or the view. Those belong to the shared core (F08–F12) and the
//! workbook view (E33).
//!
//! Every reader path is bounded: part size, XML nodes and depth, populated cells, sheets, inference
//! work. DTDs and external relationships are refused or ignored, and no formula is evaluated.

// Remove once the shared core (F10) and the workbook view (E33) consume this module.
#![allow(dead_code, unused_imports)]

mod book;
mod cells;
mod charts;
mod drawings;
mod error;
mod parts;
mod ranges;
mod sections;
mod styles;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

pub(crate) use book::{Book, DateSystem, DefinedName, SheetEntry, SheetKind, SheetState};
pub(crate) use cells::{Cache, Cell, Sheet, Value};
pub(crate) use charts::{
    ChartKind, ChartSpec, Decision as ChartDecision, Reason as ChartReason, RefSpec, Series,
};
pub(crate) use drawings::{DrawingObject, Geometry, ObjKind};
pub(crate) use error::{Issue, Issues, Severity, XlsxError, XlsxResult};
pub(crate) use parts::{MemoryParts, PartSource};
pub(crate) use ranges::{CellRef, Origin, Rect, parse_range};
pub(crate) use sections::{Label, Section, SectionBlock, SheetSelection, Stats, Table};
pub(crate) use styles::FormatKind;

/// Budgets for one reading job. Callers may lower them; raising them needs a design change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Limits {
    pub(crate) max_sheets: usize,
    pub(crate) max_populated_cells: usize,
    pub(crate) max_work: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_sheets: book::DEFAULT_MAX_SHEETS,
            max_populated_cells: cells::DEFAULT_MAX_CELLS,
            max_work: 50_000_000,
        }
    }
}

/// What the user selected. Empty `sheets` means every visible worksheet, in tab order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Selection {
    pub(crate) sheets: Vec<u32>,
    /// User A1 rectangles per sheet ordinal. Already validated by `parse_range`.
    pub(crate) ranges: BTreeMap<u32, Vec<Rect>>,
    /// Hidden sheets, rows, columns and objects are read only when this is set.
    pub(crate) include_hidden: bool,
}

/// One chart on a worksheet, with its decision.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ChartRead {
    pub(crate) part: String,
    pub(crate) name: String,
    pub(crate) anchor_pt: [f64; 4],
    pub(crate) spec: ChartSpec,
    pub(crate) decision: ChartDecision,
}

/// One worksheet after reading.
#[derive(Debug, Clone)]
pub(crate) struct SheetRead {
    pub(crate) entry: SheetEntry,
    pub(crate) sheet: Sheet,
    pub(crate) section: Section,
    pub(crate) drawings: Vec<DrawingObject>,
    pub(crate) charts: Vec<ChartRead>,
    /// Every finding for this sheet, with the sheet name attached.
    pub(crate) issues: Issues,
}

/// Opens the workbook structure: sheets in tab order, states, date system, names, strings, styles.
pub(crate) fn open(src: &dyn PartSource, limits: &Limits) -> XlsxResult<Book> {
    Book::open(src, limits.max_sheets)
}

/// Ordinals a default selection reads: visible worksheets, in tab order.
pub(crate) fn default_sheets(book: &Book) -> Vec<u32> {
    book.sheets
        .iter()
        .filter(|s| s.kind == SheetKind::Worksheet && s.state == SheetState::Visible)
        .map(|s| s.ordinal)
        .collect()
}

/// Sheets that are never read as tables, with the reason. Hidden worksheets are listed too: they are
/// excluded unless the user selects them.
pub(crate) fn excluded_sheets(book: &Book) -> Vec<(u32, &'static str)> {
    book.sheets
        .iter()
        .filter_map(|s| match (s.kind, s.state) {
            (SheetKind::Chartsheet, _) => Some((s.ordinal, "chartsheet_excluded")),
            (SheetKind::Other, _) => Some((s.ordinal, "unsupported_sheet")),
            (SheetKind::Worksheet, SheetState::Hidden | SheetState::VeryHidden) => {
                Some((s.ordinal, "hidden_sheet"))
            }
            _ => None,
        })
        .collect()
}

/// Reads one worksheet with its tables, drawings and charts.
pub(crate) fn read_sheet(
    src: &dyn PartSource,
    book: &Book,
    ordinal: u32,
    sel: &Selection,
    limits: &Limits,
) -> XlsxResult<SheetRead> {
    let entry = book
        .sheet(ordinal)
        .cloned()
        .ok_or_else(|| XlsxError::new("unknown_sheet", ordinal.to_string()))?;
    if entry.kind != SheetKind::Worksheet {
        return Err(XlsxError::new("sheet_not_worksheet", entry.name.clone()));
    }
    let part = entry
        .part
        .clone()
        .ok_or_else(|| XlsxError::new("missing_part", entry.name.clone()))?;
    let bytes = parts::require(src, &part)?;
    let sheet = cells::parse_sheet(&bytes, &part, &book.sheet_ctx(), limits.max_populated_cells)?;

    let rels = parts::read_rels(src, &part)?;
    let mut tables = Vec::new();
    for rel in parts::rels_of_type(&rels, "/table") {
        if tables.len() >= sections::MAX_TABLES {
            break;
        }
        let table_part = parts::resolve_target(&part, &rel.target)?;
        if let Some(table) = sections::parse_table(src, &table_part)? {
            tables.push(table);
        }
    }

    let sheet_sel = SheetSelection {
        ranges: sel.ranges.get(&ordinal).cloned().unwrap_or_default(),
        include_hidden: sel.include_hidden,
    };
    let section = sections::build(
        &sheet,
        &entry.name,
        ordinal,
        &tables,
        &sheet_sel,
        limits.max_work,
    )?;

    let geometry = Geometry::from_sheet(&sheet);
    let mut drawing_objects = Vec::new();
    for rel in parts::rels_of_type(&rels, "/drawing") {
        let drawing_part = parts::resolve_target(&part, &rel.target)?;
        drawing_objects.extend(drawings::parse_drawing(src, &drawing_part, &geometry)?);
    }

    // A chart may bind only to a block of its own sheet. Other selected sheets become standalone
    // copies, and unselected ones become visuals.
    let selected: Vec<u32> = if sel.sheets.is_empty() {
        default_sheets(book)
    } else {
        sel.sheets.clone()
    };
    let is_selected = |name: &str| {
        book.sheets
            .iter()
            .any(|s| s.name.eq_ignore_ascii_case(name) && selected.contains(&s.ordinal))
    };
    let axis = sheet.axis();
    let block_rects: Vec<Rect> = section.blocks.iter().map(|b| b.rect).collect();

    let mut issues = Issues::default();
    for item in sheet.issues.items() {
        issues.add(
            item.code,
            item.severity,
            Some(&entry.name),
            item.count,
            item.detail.clone(),
        );
    }
    for item in section.issues.items() {
        issues.add(
            item.code,
            item.severity,
            Some(&entry.name),
            item.count,
            item.detail.clone(),
        );
    }
    let hidden_objects = drawing_objects.iter().filter(|o| o.hidden).count() as u64;
    issues.add(
        "hidden_excluded",
        Severity::Info,
        Some(&entry.name),
        if sel.include_hidden {
            0
        } else {
            hidden_objects
        },
        "hidden drawing objects excluded",
    );

    let mut charts = Vec::new();
    for obj in drawing_objects
        .iter()
        .filter(|o| o.kind == ObjKind::Chart && (sel.include_hidden || !o.hidden))
    {
        let Some(target) = &obj.target else {
            continue;
        };
        // A chart that cannot be read is skipped with a finding. It does not fail the sheet.
        let spec = match charts::parse_chart(src, target) {
            Ok(spec) => spec,
            Err(err) => {
                issues.add(
                    "chart_unreadable",
                    Severity::Warn,
                    Some(&entry.name),
                    1,
                    format!("{}: {}", err.code, target),
                );
                continue;
            }
        };
        let decision = charts::decide(&spec, &entry.name, &block_rects, &axis, &is_selected);
        if let ChartDecision::Standalone { reason, .. } | ChartDecision::Visual { reason } =
            &decision
        {
            issues.add(reason.code(), Severity::Warn, Some(&entry.name), 1, "chart");
        }
        charts.push(ChartRead {
            part: target.clone(),
            name: obj.name.clone(),
            anchor_pt: obj.rect_pt,
            spec,
            decision,
        });
    }

    Ok(SheetRead {
        entry,
        sheet,
        section,
        drawings: drawing_objects,
        charts,
        issues,
    })
}
