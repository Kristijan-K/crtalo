//! Per-sheet sections: range priority, structured tables, hidden-line accounting, merged cells and
//! empty-sheet headings.
//!
//! Priority: user A1 rectangles, then structured table references, then whatever populated cells are
//! left. The output is disjoint and never includes hidden lines unless the caller opted in.

use std::collections::BTreeSet;

use super::cells::{Sheet, Value};
use super::error::{Issues, Severity, XlsxError, XlsxResult};
use super::parts::{PartSource, child, fetch, malformed, named, with_xml};
use super::ranges::{Axis, Block, CellRef, Origin, Pt, Rect, disjoint, infer, parse_range};

/// Structured tables per sheet.
pub(crate) const MAX_TABLES: usize = 2_000;
const MAX_TABLE_COLUMNS: usize = 16_384;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Table {
    pub(crate) name: String,
    pub(crate) rect: Rect,
    pub(crate) columns: Vec<String>,
}

pub(crate) fn parse_table(src: &dyn PartSource, part: &str) -> XlsxResult<Option<Table>> {
    let Some(bytes) = fetch(src, part)? else {
        return Ok(None);
    };
    with_xml(&bytes, part, |doc| {
        let root = doc.root_element();
        let reference = root
            .attribute("ref")
            .ok_or_else(|| malformed(part, "table without ref"))?;
        let rect = parse_range(reference)?;
        let name = root
            .attribute("displayName")
            .or_else(|| root.attribute("name"))
            .unwrap_or_default()
            .to_owned();
        let mut columns = Vec::new();
        if let Some(list) = child(root, "tableColumns") {
            for c in named(list, "tableColumn").take(MAX_TABLE_COLUMNS) {
                columns.push(c.attribute("name").unwrap_or_default().to_owned());
            }
        }
        Ok(Some(Table {
            name,
            rect,
            columns,
        }))
    })
}

/// What the caller asked for on one sheet.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SheetSelection {
    /// User A1 rectangles, already validated. Empty means the whole sheet.
    pub(crate) ranges: Vec<Rect>,
    /// Hidden rows and columns are read only when this is set.
    pub(crate) include_hidden: bool,
}

/// Counts that explain what was left out and why. Hidden and merged counts are cells.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stats {
    pub hidden_rows: u64,
    pub hidden_cols: u64,
    pub hidden_cells: u64,
    /// Populated cells in hidden rows, and in visible rows of hidden columns.
    pub hidden_row_cells: u64,
    pub hidden_col_cells: u64,
    pub merged_values_dropped: u64,
    pub merges_crossing_blocks: u64,
    pub outside_selection: u64,
    pub visible_cells: u64,
}

/// A block's label, with its text read from the sheet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Label {
    pub(crate) at: CellRef,
    pub(crate) text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SectionBlock {
    pub(crate) rect: Rect,
    pub(crate) origin: Origin,
    pub(crate) label: Option<Label>,
    /// Populated visible cells inside `rect`.
    pub(crate) populated: u64,
    /// Hidden rows inside `rect`. Their cells are excluded unless the selection opted in.
    pub(crate) hidden_rows_inside: u64,
}

/// One worksheet as a labelled unit. An empty sheet is still a section, so its heading is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Section {
    pub(crate) sheet: String,
    pub(crate) ordinal: u32,
    pub(crate) heading: String,
    pub(crate) empty: bool,
    pub(crate) blocks: Vec<SectionBlock>,
    pub(crate) stats: Stats,
    pub(crate) issues: Issues,
}

/// Builds the section for one sheet.
pub(crate) fn build(
    sheet: &Sheet,
    name: &str,
    ordinal: u32,
    tables: &[Table],
    sel: &SheetSelection,
    max_work: u64,
) -> XlsxResult<Section> {
    // With hidden lines opted in they are ordinary lines, so they split blocks like any empty line.
    let axis = if sel.include_hidden {
        Axis::default()
    } else {
        sheet.axis()
    };
    let mut issues = Issues::default();
    let mut stats = Stats {
        hidden_rows: sheet.hidden_rows.len() as u64,
        hidden_cols: sheet
            .hidden_col_intervals()
            .iter()
            .map(|&(a, b)| u64::from(b - a + 1))
            .sum(),
        ..Stats::default()
    };
    let scope: Vec<Rect> = if sel.ranges.is_empty() {
        vec![Rect::sheet()]
    } else {
        disjoint(&sel.ranges)
    };

    // Merged ranges keep their value once, at the top-left. Other populated cells are dropped.
    let anchors: BTreeSet<(u32, u32)> = sheet.merges.iter().map(|m| (m.r1, m.c1)).collect();
    let mut dropped: BTreeSet<(u32, u32)> = BTreeSet::new();
    let mut work: u64 = 0;
    for &(row, col) in sheet.cells.keys() {
        work = work.saturating_add(sheet.merges.len() as u64 + 1);
        if work > max_work {
            return Err(XlsxError::new(
                "budget_exceeded",
                "merged-cell scan work limit reached",
            ));
        }
        if sheet
            .merges
            .iter()
            .any(|m| m.contains(row, col) && !anchors.contains(&(row, col)))
        {
            dropped.insert((row, col));
        }
    }

    let mut pts: Vec<Pt> = Vec::new();
    for (&(row, col), cell) in &sheet.cells {
        if !scope.iter().any(|r| r.contains(row, col)) {
            stats.outside_selection += 1;
            continue;
        }
        if !sel.include_hidden && (!axis.row_visible(row) || !axis.col_visible(col)) {
            stats.hidden_cells += 1;
            if axis.row_visible(row) {
                stats.hidden_col_cells += 1;
            } else {
                stats.hidden_row_cells += 1;
            }
            continue;
        }
        if dropped.contains(&(row, col)) {
            stats.merged_values_dropped += 1;
            continue;
        }
        pts.push(Pt {
            row,
            col,
            text: matches!(&cell.value, Value::Text(s) if !s.is_empty()),
        });
    }
    stats.visible_cells = pts.len() as u64;

    // 1. User ranges. Disjoint pieces, each one block.
    let mut blocks: Vec<Block> = disjoint(&sel.ranges)
        .into_iter()
        .map(|rect| Block {
            rect,
            origin: Origin::UserRange,
            label: None,
        })
        .collect();

    // 2. Structured tables inside the scope, minus what is already owned.
    for table in tables.iter().take(MAX_TABLES) {
        let mut pieces: Vec<Rect> = scope
            .iter()
            .filter_map(|s| table.rect.intersection(s))
            .collect();
        for owned in &blocks {
            pieces = pieces
                .iter()
                .flat_map(|p| p.subtract(&owned.rect))
                .collect();
        }
        if pieces.len() > 1 {
            issues.add(
                "table_split",
                Severity::Info,
                Some(name),
                (pieces.len() - 1) as u64,
                format!("table {} split by a range", table.name),
            );
        }
        for rect in pieces {
            blocks.push(Block {
                rect,
                origin: Origin::Table(table.name.clone()),
                label: None,
            });
        }
    }

    // 3. Whatever populated cells are not yet owned.
    let covered: Vec<Rect> = blocks.iter().map(|b| b.rect).collect();
    let remaining: Vec<Pt> = pts
        .iter()
        .copied()
        .filter(|p| !covered.iter().any(|r| r.contains(p.row, p.col)))
        .collect();
    work = work.saturating_add((pts.len() as u64).saturating_mul(covered.len() as u64));
    if work > max_work {
        return Err(XlsxError::new(
            "budget_exceeded",
            "block ownership work limit reached",
        ));
    }
    blocks.extend(infer(remaining, &axis, &covered, &mut work, max_work)?);
    attach_above_owned(&mut blocks, sheet, &axis);

    // Geometry checks that matter downstream. A merge that straddles a block edge is reported.
    for merge in &sheet.merges {
        let crossing = blocks
            .iter()
            .filter(|b| merge.intersects(&b.rect) && !b.rect.contains_rect(merge))
            .count() as u64;
        stats.merges_crossing_blocks += crossing;
    }
    issues.add(
        "merge_crosses_block",
        Severity::Warn,
        Some(name),
        stats.merges_crossing_blocks,
        "a merged range crosses a block edge",
    );
    issues.add(
        "merged_value_dropped",
        Severity::Warn,
        Some(name),
        stats.merged_values_dropped,
        "values hidden under a merged range were not kept",
    );
    issues.add(
        "hidden_rows_excluded",
        Severity::Info,
        Some(name),
        stats.hidden_row_cells,
        "populated cells in hidden rows were excluded",
    );
    issues.add(
        "hidden_columns_excluded",
        Severity::Info,
        Some(name),
        stats.hidden_col_cells,
        "populated cells in hidden columns were excluded",
    );

    blocks.sort_by_key(|b| (b.rect.r1, b.rect.c1));
    // `pts` came from the sheet's BTreeMap, so it is already in (row, col) order.
    let sorted_pts = &pts;
    let section_blocks = blocks
        .into_iter()
        .map(|b| {
            let label = b.label.map(|at| Label {
                at,
                text: match sheet.cells.get(&(at.row, at.col)).map(|c| &c.value) {
                    Some(Value::Text(s)) => s.clone(),
                    _ => String::new(),
                },
            });
            SectionBlock {
                populated: count_inside(&b.rect, sorted_pts),
                hidden_rows_inside: sheet
                    .hidden_rows
                    .iter()
                    .filter(|&&r| b.rect.r1 <= r && r <= b.rect.r2)
                    .count() as u64,
                rect: b.rect,
                origin: b.origin,
                label,
            }
        })
        .collect();

    let empty = pts.is_empty() && sel.ranges.is_empty();
    Ok(Section {
        sheet: name.to_owned(),
        ordinal,
        heading: name.to_owned(),
        empty,
        blocks: section_blocks,
        stats,
        issues,
    })
}

/// A lone text cell directly above a table or user range, overlapping its first column, becomes that
/// block's heading. This is how a title sits above a table.
fn attach_above_owned(blocks: &mut Vec<Block>, sheet: &Sheet, axis: &Axis) {
    let mut consumed = Vec::new();
    for i in 0..blocks.len() {
        let rect = blocks[i].rect;
        let lone_text = blocks[i].origin == Origin::Inferred
            && blocks[i].label.is_none()
            && rect.rows() == 1
            && rect.cols() == 1
            && matches!(
                sheet.cells.get(&(rect.r1, rect.c1)).map(|c| &c.value),
                Some(Value::Text(s)) if !s.is_empty()
            );
        if !lone_text {
            continue;
        }
        let next_row = axis.next_visible_row(rect.r2);
        let owner = blocks.iter().position(|o| {
            o.origin != Origin::Inferred
                && o.label.is_none()
                && o.rect.r1 == next_row
                && o.rect.cols() >= 2
                && o.rect.c1 <= rect.c1
                && rect.c1 <= o.rect.c2
        });
        if let Some(j) = owner {
            blocks[j].label = Some(CellRef {
                row: rect.r1,
                col: rect.c1,
            });
            consumed.push(i);
        }
    }
    for i in consumed.into_iter().rev() {
        blocks.remove(i);
    }
}

/// Populated points inside `rect`. `pts` must be sorted by (row, col).
fn count_inside(rect: &Rect, pts: &[Pt]) -> u64 {
    let start = pts.partition_point(|p| p.row < rect.r1);
    pts[start..]
        .iter()
        .take_while(|p| p.row <= rect.r2)
        .filter(|p| rect.c1 <= p.col && p.col <= rect.c2)
        .count() as u64
}

#[cfg(test)]
mod tests {
    use super::super::cells::{Cache, Cell, SheetCtx, Value as V, parse_sheet};
    use super::super::parts::MemoryParts;
    use super::super::ranges::{MAX_COL, MAX_ROW};
    use super::super::styles::{FormatKind, Styles};
    use super::*;

    pub(crate) fn text_cell(s: &str) -> Cell {
        Cell {
            value: V::Text(s.to_owned()),
            cache: Cache::Literal,
            display: s.to_owned(),
            format: FormatKind::General,
            style: 0,
        }
    }

    pub(crate) fn num_cell(n: f64) -> Cell {
        Cell {
            value: V::Number(n),
            cache: Cache::Literal,
            display: n.to_string(),
            format: FormatKind::General,
            style: 0,
        }
    }

    #[test]
    fn table_parse_reads_ref_and_columns() {
        let src = MemoryParts::default().with(
            "xl/tables/table1.xml",
            r#"<table xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" id="1" name="Sales" displayName="Sales" ref="B2:D5">
                 <tableColumns count="3"><tableColumn id="1" name="Region"/><tableColumn id="2" name="Q1"/><tableColumn id="3" name="Q2"/></tableColumns>
               </table>"#,
        );
        let t = parse_table(&src, "xl/tables/table1.xml").unwrap().unwrap();
        assert_eq!(t.name, "Sales");
        assert_eq!(t.rect, Rect::new(2, 2, 5, 4).unwrap());
        assert_eq!(t.columns, vec!["Region", "Q1", "Q2"]);
    }

    #[test]
    fn empty_sheet_keeps_a_heading() {
        let sheet = Sheet::default();
        let s = build(&sheet, "Notes", 2, &[], &SheetSelection::default(), 1_000).unwrap();
        assert!(s.empty);
        assert_eq!(s.heading, "Notes");
        assert!(s.blocks.is_empty());
    }

    #[test]
    fn ranges_tables_and_inference_are_disjoint_and_cover_every_visible_cell() {
        let mut sheet = Sheet::default();
        // Free text block at A1:B2.
        for (r, c) in [(1, 1), (1, 2), (2, 1), (2, 2)] {
            sheet.cells.insert((r, c), num_cell(f64::from(r * 10 + c)));
        }
        // Stray cell far away at XFD1048576 (sparse extreme).
        sheet.cells.insert((MAX_ROW, MAX_COL), num_cell(9.0));
        // Table at B6:C7 with a user range overlapping its top row.
        for (r, c) in [(6, 2), (6, 3), (7, 2), (7, 3)] {
            sheet.cells.insert((r, c), num_cell(1.0));
        }
        let table = Table {
            name: "T".into(),
            rect: Rect::new(6, 2, 7, 3).unwrap(),
            columns: vec![],
        };
        let sel = SheetSelection {
            ranges: vec![
                Rect::new(1, 1, 2, 2).unwrap(),
                Rect::new(6, 2, 6, 3).unwrap(),
            ],
            include_hidden: false,
        };
        let s = build(&sheet, "Data", 1, &[table], &sel, 10_000).unwrap();
        // The sparse stray cell and the two unselected cells in row 7 are outside the selection.
        assert_eq!(s.stats.outside_selection, 3);
        // The table is fully owned by the user range that overlaps its top row, so it adds nothing.
        let rects: Vec<Rect> = s.blocks.iter().map(|b| b.rect).collect();
        assert_eq!(rects.len(), 2, "{rects:?}");
        for (i, a) in rects.iter().enumerate() {
            for b in &rects[i + 1..] {
                assert!(!a.intersects(b));
            }
        }
        let owned: u64 = s.blocks.iter().map(|b| b.populated).sum();
        assert_eq!(
            owned,
            4 + 2,
            "every visible in-selection cell is owned once"
        );
    }

    #[test]
    fn hidden_rows_are_excluded_and_counted_unless_opted_in() {
        let mut sheet = Sheet::default();
        for r in [1, 2, 3, 4] {
            sheet.cells.insert((r, 1), num_cell(f64::from(r)));
        }
        sheet.hidden_rows = vec![2, 3];
        let s = build(&sheet, "H", 1, &[], &SheetSelection::default(), 1_000).unwrap();
        let owned: u64 = s.blocks.iter().map(|b| b.populated).sum();
        assert_eq!(owned, 2, "rows 1 and 4 only");
        assert_eq!(s.stats.hidden_cells, 2);
        assert_eq!(s.blocks.len(), 1, "hidden rows do not split the block");
        assert_eq!(s.blocks[0].rect, Rect::new(1, 1, 4, 1).unwrap());

        let all = build(
            &sheet,
            "H",
            1,
            &[],
            &SheetSelection {
                ranges: vec![],
                include_hidden: true,
            },
            1_000,
        )
        .unwrap();
        let owned: u64 = all.blocks.iter().map(|b| b.populated).sum();
        assert_eq!(owned, 4);
    }

    #[test]
    fn merged_values_keep_top_left_only_and_crossings_are_reported() {
        let mut sheet = Sheet::default();
        sheet.cells.insert((1, 1), text_cell("Title"));
        sheet.cells.insert((1, 2), text_cell("stale"));
        sheet.cells.insert((2, 1), num_cell(1.0));
        sheet.merges = vec![Rect::new(1, 1, 1, 2).unwrap()];
        let s = build(&sheet, "M", 1, &[], &SheetSelection::default(), 1_000).unwrap();
        assert_eq!(s.stats.merged_values_dropped, 1);
        assert_eq!(s.issues.count("merged_value_dropped"), 1);
        let owned: u64 = s.blocks.iter().map(|b| b.populated).sum();
        assert_eq!(owned, 2);
    }

    #[test]
    fn sheet_parse_feeds_sections_end_to_end() {
        let styles = Styles::default();
        let strings = vec!["Region".to_owned(), "North".to_owned()];
        let ctx = SheetCtx {
            strings: &strings,
            styles: &styles,
            date1904: false,
        };
        let xml = br#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
            <dimension ref="A1:XFD1048576"/>
            <cols><col min="3" max="3" width="10" hidden="1"/></cols>
            <sheetData>
              <row r="1"><c r="A1" t="s"><v>0</v></c><c r="C1"><v>5</v></c></row>
              <row r="2" hidden="1"><c r="A2" t="s"><v>1</v></c></row>
              <row r="3"><c r="A3" t="s"><v>1</v></c><c r="B3" s="0"/></row>
            </sheetData>
          </worksheet>"#;
        let sheet = parse_sheet(xml, "xl/worksheets/sheet1.xml", &ctx, 1_000).unwrap();
        assert_eq!(sheet.cells.len(), 4, "styled empty B3 is not stored");
        let s = build(&sheet, "Sheet1", 1, &[], &SheetSelection::default(), 1_000).unwrap();
        // C1 is in a hidden column, A2 is in a hidden row.
        assert_eq!(s.stats.hidden_cells, 2);
        let owned: u64 = s.blocks.iter().map(|b| b.populated).sum();
        assert_eq!(owned, 2);
    }
}
