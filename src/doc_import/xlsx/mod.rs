//! Native XLSX reader for Smart Import (E30–E33).
//!
//! Reads OPC parts through `PartSource` and real `.xlsx` ZIP bytes through a bounded ZIP reader.
//! Produces typed sparse sheets, sections (one per worksheet, with range priority applied), drawing
//! objects in points, and a chart decision for each chart. Native lowering turns selected sheets into
//! named Crtalo sections with editable `TableData` tiles, headings, `ChartData` charts and image
//! elements with staged assets; unsupported drawings are reported as issues.
//!
//! Every reader path is bounded: package size and members, part size, XML nodes and depth, populated
//! cells, sheets, inference work, table grid and byte budgets and element counts. DTDs and external
//! relationships are refused or ignored, no macro is read or executed, and no formula is evaluated.

#![allow(dead_code, unused_imports)]

mod book;
mod cells;
mod chart_out;
mod charts;
mod drawings;
mod error;
mod parts;
mod ranges;
mod sections;
mod styles;
mod tile;
mod zip;

pub mod native;

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};

pub use book::{DateSystem, DefinedName, SheetKind, SheetState};
pub use error::{Issue, Issues, Severity, XlsxError, XlsxResult};
pub(crate) use parts::{MemoryParts, PartSource};

pub(crate) use book::{Book, SheetEntry};
pub(crate) use cells::{Cache, Cell, Sheet, Value};
pub(crate) use charts::{
    ChartKind, ChartSpec, Decision as ChartDecision, Reason as ChartReason, RefSpec, Series,
};
pub(crate) use drawings::{DrawingObject, Geometry, ObjKind};
pub use native::{
    ChartMode, ChartRecord, JobBudget, NativeAsset, NativeSection, TileRecord, VisualRecord,
    remap_ids,
};
pub(crate) use ranges::{CellRef, Origin};
pub use ranges::{Rect, parse_range};
pub use sections::Stats;
pub(crate) use sections::{Label, Section, SectionBlock, SheetSelection, Table};
pub(crate) use styles::FormatKind;
pub(crate) use zip::ZipParts;

/// Budgets for one reading and conversion job. Callers may lower them; raising them needs a design
/// change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub max_sheets: usize,
    pub max_populated_cells: usize,
    pub max_work: u64,
    /// Grid cells materialised into native table tiles across one job.
    pub max_grid_cells: usize,
    /// UTF-8 bytes in one tile, including a repeated header row. Matches the document table limit.
    pub max_table_bytes: usize,
    /// Native elements across one converted job. Matches the document element limit.
    pub max_elements: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_sheets: book::DEFAULT_MAX_SHEETS,
            max_populated_cells: cells::DEFAULT_MAX_CELLS,
            max_work: 50_000_000,
            max_grid_cells: 1_000_000,
            max_table_bytes: 500_000,
            max_elements: 10_000,
        }
    }
}

/// What the user selected. Empty `sheets` means every visible worksheet, in tab order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selection {
    pub sheets: Vec<u32>,
    /// User A1 rectangles per sheet ordinal. Already validated by `parse_range`.
    pub ranges: BTreeMap<u32, Vec<Rect>>,
    /// Hidden sheets, rows, columns and objects are read only when this is set.
    pub include_hidden: bool,
}

/// Options for converting selected sheets into native output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportOptions {
    pub selection: Selection,
    pub limits: Limits,
}

impl Default for ImportOptions {
    fn default() -> Self {
        ImportOptions {
            selection: Selection::default(),
            limits: Limits::default(),
        }
    }
}

/// One worksheet as listed by `probe`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetProbe {
    pub ordinal: u32,
    pub name: String,
    /// True when the workbook state is visible (hidden and veryHidden are false).
    pub visible: bool,
    /// True for hidden and veryHidden sheets.
    pub hidden: bool,
    pub state: SheetState,
    pub kind: SheetKind,
    pub sheet_id: String,
    /// The workbook relationship Id, together with `sheet_id` the stable sheet identifier.
    pub rid: String,
    /// Stable local key made from sheetId and relationship Id.
    pub key: String,
}

/// Workbook listing from `probe`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkbookProbe {
    pub sheets: Vec<SheetProbe>,
    pub date_system: DateSystem,
    pub defined_names: Vec<DefinedName>,
    /// Ordinals a default selection converts: visible worksheets in tab order.
    pub default_ordinals: Vec<u32>,
    pub issues: Issues,
}

/// One sheet omitted by conversion, with a stable reason code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExcludedSheet {
    pub ordinal: u32,
    pub name: String,
    pub reason: &'static str,
}

/// Result of converting selected sheets from one workbook.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkbookOutput {
    pub sheets: Vec<NativeSection>,
    pub selected: Vec<u32>,
    pub skipped: Vec<ExcludedSheet>,
    /// Content-addressed assets referenced by image elements, deduplicated by asset name.
    pub assets: Vec<NativeAsset>,
    /// Workbook-level and per-sheet findings, aggregated.
    pub issues: Issues,
    pub budget: JobBudget,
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
    /// Embedded media referenced by visible drawings, keyed by package part name.
    pub(crate) media: BTreeMap<String, Vec<u8>>,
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
                Some((s.ordinal, "hidden_sheet_excluded"))
            }
            _ => None,
        })
        .collect()
}

/// Checks the OPC content types and refuses macro-enabled/active workbook packages.
fn validate_xlsx_package(src: &dyn PartSource) -> XlsxResult<()> {
    let bytes = parts::require(src, "[Content_Types].xml")?;
    parts::with_xml(&bytes, "[Content_Types].xml", |doc| {
        let root = doc.root_element();
        if root.tag_name().name() != "Types" {
            return Err(XlsxError::new(
                "not_xlsx_package",
                "content types root is not Types",
            ));
        }
        let mut declares_workbook = false;
        for node in root.children().filter(|n| n.is_element()) {
            let name = node.tag_name().name();
            let part_name = node.attribute("PartName").unwrap_or_default();
            let content_type = node.attribute("ContentType").unwrap_or_default();
            let lower_type = content_type.to_ascii_lowercase();
            let lower_part = part_name.to_ascii_lowercase();
            if lower_type.contains("macroenabled")
                || lower_type.contains("vbaproject")
                || lower_part.contains("vbaproject")
                || lower_part.ends_with("vbadata.xml")
            {
                return Err(XlsxError::new(
                    "unsupported_active_content",
                    "macro-enabled or active workbook packages are not supported",
                ));
            }
            if name == "Override"
                && lower_part == "/xl/workbook.xml"
                && lower_type.contains("spreadsheetml")
            {
                declares_workbook = true;
            }
        }
        if !declares_workbook {
            return Err(XlsxError::new(
                "not_xlsx_package",
                "package does not declare an Office Open XML workbook",
            ));
        }
        Ok(())
    })?;
    for candidate in ["xl/vbaProject.bin", "xl/vbaData.xml"] {
        if src.part(candidate)?.is_some() {
            return Err(XlsxError::new(
                "unsupported_active_content",
                "macro-enabled or active workbook packages are not supported",
            ));
        }
    }
    Ok(())
}

/// Probes a real `.xlsx` package held in memory: worksheets in tab order, visibility, ordinal,
/// name, date system, defined names and default selection.
pub fn probe(bytes: &[u8]) -> XlsxResult<WorkbookProbe> {
    probe_with(bytes, &Limits::default())
}

/// Probes a real `.xlsx` package with explicit reading limits.
pub fn probe_with(bytes: &[u8], limits: &Limits) -> XlsxResult<WorkbookProbe> {
    let parts = ZipParts::open(bytes)?;
    validate_xlsx_package(&parts)?;
    let book = open(&parts, limits)?;
    Ok(probe_book(&book))
}

fn probe_book(book: &Book) -> WorkbookProbe {
    WorkbookProbe {
        sheets: book
            .sheets
            .iter()
            .map(|s| {
                let visible = s.state == SheetState::Visible;
                SheetProbe {
                    ordinal: s.ordinal,
                    name: s.name.clone(),
                    visible,
                    hidden: !visible,
                    state: s.state,
                    kind: s.kind,
                    sheet_id: s.sheet_id.clone(),
                    rid: s.rid.clone(),
                    key: format!("sheet:{}:{}", s.sheet_id, s.rid),
                }
            })
            .collect(),
        date_system: book.date_system,
        defined_names: book.defined_names.clone(),
        default_ordinals: default_sheets(book),
        issues: book.issues.clone(),
    }
}

/// Converts selected visible worksheets from `.xlsx` bytes with default limits.
pub fn convert(bytes: &[u8], selection: &Selection) -> XlsxResult<WorkbookOutput> {
    convert_with(bytes, selection, &Limits::default())
}

/// Converts selected worksheets from `.xlsx` bytes with explicit limits.
pub fn convert_with(
    bytes: &[u8],
    selection: &Selection,
    limits: &Limits,
) -> XlsxResult<WorkbookOutput> {
    let parts = ZipParts::open(bytes)?;
    validate_xlsx_package(&parts)?;
    let book = open(&parts, limits)?;
    convert_from_book(&parts, &book, selection, limits)
}

/// Converts selected sheets from an already opened package (also usable with `MemoryParts`).
pub(crate) fn convert_from_book(
    src: &dyn PartSource,
    book: &Book,
    selection: &Selection,
    limits: &Limits,
) -> XlsxResult<WorkbookOutput> {
    let selected = resolve_selection(book, selection)?;
    let opts = ImportOptions {
        selection: selection.clone(),
        limits: *limits,
    };
    let selected_set: BTreeSet<u32> = selected.iter().copied().collect();
    let mut skipped: Vec<ExcludedSheet> = Vec::new();
    let mut issues = book.issues.clone();
    let mut mark_skip = |entry: &SheetEntry, reason: &'static str, issues: &mut Issues| {
        skipped.push(ExcludedSheet {
            ordinal: entry.ordinal,
            name: entry.name.clone(),
            reason,
        });
        issues.add(reason, Severity::Info, Some(&entry.name), 1, reason);
    };

    for entry in &book.sheets {
        let is_selected = selected_set.contains(&entry.ordinal);
        match entry.kind {
            SheetKind::Chartsheet if !is_selected => {
                mark_skip(entry, "chartsheet_excluded", &mut issues);
            }
            SheetKind::Other if !is_selected => {
                mark_skip(entry, "unsupported_sheet", &mut issues);
            }
            SheetKind::Worksheet if !is_selected && entry.state != SheetState::Visible => {
                mark_skip(entry, "hidden_sheet_excluded", &mut issues);
            }
            _ => {}
        }
    }

    let mut budget = JobBudget::default();
    let mut sheets = Vec::new();
    let mut assets: Vec<NativeAsset> = Vec::new();
    let mut asset_names: BTreeSet<String> = BTreeSet::new();
    for ordinal in &selected {
        let Some(entry) = book.sheet(*ordinal) else {
            continue;
        };
        match entry.kind {
            SheetKind::Chartsheet => {
                mark_skip(entry, "chartsheet_excluded", &mut issues);
                continue;
            }
            SheetKind::Other => {
                mark_skip(entry, "unsupported_sheet", &mut issues);
                continue;
            }
            SheetKind::Worksheet => {}
        }
        if entry.state != SheetState::Visible && !selection.include_hidden {
            mark_skip(entry, "hidden_sheet_excluded", &mut issues);
            continue;
        }
        let read = read_sheet(src, book, *ordinal, selection, limits)?;
        let section = native::build(&read, &opts, &mut budget)?;
        for asset in &section.assets {
            if asset_names.insert(asset.name.clone()) {
                assets.push(asset.clone());
            }
        }
        issues.extend(section.issues.clone());
        sheets.push(section);
    }
    // Sort findings deterministically by sheet name and code already guaranteed by insertion order.
    let kept: Vec<u32> = selected
        .iter()
        .copied()
        .filter(|o| sheets.iter().any(|s| s.ordinal == *o))
        .collect();
    Ok(WorkbookOutput {
        sheets,
        selected: kept,
        skipped,
        assets,
        issues,
        budget,
    })
}

fn resolve_selection(book: &Book, selection: &Selection) -> XlsxResult<Vec<u32>> {
    if selection.sheets.is_empty() {
        return Ok(default_sheets(book));
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for &ordinal in &selection.sheets {
        if book.sheet(ordinal).is_none() {
            return Err(XlsxError::new("unknown_sheet", ordinal.to_string()));
        }
        if seen.insert(ordinal) {
            out.push(ordinal);
        }
    }
    out.sort_unstable();
    Ok(out)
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

    let mut media = BTreeMap::new();
    for obj in &drawing_objects {
        if obj.kind != ObjKind::Picture || (obj.hidden && !sel.include_hidden) {
            continue;
        }
        let Some(target) = &obj.target else {
            continue;
        };
        if media.contains_key(target) {
            continue;
        }
        if let Ok(Some(bytes)) = parts::fetch(src, target) {
            media.insert(target.clone(), bytes.into_owned());
        }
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
        "hidden_object_excluded",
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
        // Hidden points are counted when the chart's data is laid out, so the filter reason is not
        // reported twice here.
        let reason = match &decision {
            ChartDecision::Standalone { reason, .. } | ChartDecision::Visual { reason } => {
                Some(*reason)
            }
            ChartDecision::Linked { .. } => None,
        };
        if let Some(reason) = reason.filter(|r| *r != ChartReason::Filtered) {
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
        media,
        issues,
    })
}
