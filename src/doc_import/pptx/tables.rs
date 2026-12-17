//! `a:tbl` graphic frames → typed grid (P12). Text and structure only; styles beyond fills are reported.

use roxmltree::Node;

use super::color::{self, Rgba, Scheme};
use super::error::PptxError;
use super::xml::{self, NS_A};

/// Upper bound on cells read from one table. Job-level budgets (spec §4.2) apply on top.
pub const MAX_TABLE_CELLS: usize = 1_000_000;

#[derive(Debug, Clone, PartialEq)]
pub struct Grid {
    /// Column widths in points, from `a:tblGrid`.
    pub col_widths_pt: Vec<f64>,
    pub rows: Vec<Row>,
    /// `a:tblPr/@firstRow="1"`.
    pub header_row: bool,
    /// Cells that are the continuation of a merge (`hMerge`/`vMerge`). Counted for reporting.
    pub merged_continuations: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub height_pt: f64,
    pub cells: Vec<Cell>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    /// Paragraph text joined with `\n`. Run formatting is not carried here.
    pub text: String,
    pub grid_span: u32,
    pub row_span: u32,
    /// True for a horizontal or vertical merge continuation.
    pub continuation: bool,
    pub fill: Option<Rgba>,
}

/// Parses a `graphicData` node that contains `a:tbl`.
pub fn parse(tbl: Node<'_, '_>, scheme: &Scheme) -> Result<Grid, PptxError> {
    let header_row = xml::child(tbl, NS_A, "tblPr")
        .is_some_and(|p| matches!(p.attribute("firstRow"), Some("1" | "true")));
    let col_widths_pt = match xml::child(tbl, NS_A, "tblGrid") {
        None => Vec::new(),
        Some(g) => xml::children(g, NS_A, "gridCol")
            .map(|c| emu_attr(c, "w"))
            .collect::<Result<Vec<_>, _>>()?,
    };
    let mut rows = Vec::new();
    let mut total_cells = 0usize;
    let mut merged_continuations = 0usize;
    for tr in xml::children(tbl, NS_A, "tr") {
        let height_pt = emu_attr(tr, "h")?;
        let mut cells = Vec::new();
        for tc in xml::children(tr, NS_A, "tc") {
            total_cells += 1;
            if total_cells > MAX_TABLE_CELLS {
                return Err(PptxError::new("budget_exceeded", "table cells"));
            }
            let continuation = matches!(tc.attribute("hMerge"), Some("1" | "true"))
                || matches!(tc.attribute("vMerge"), Some("1" | "true"));
            if continuation {
                merged_continuations += 1;
            }
            cells.push(Cell {
                text: cell_text(tc),
                grid_span: span(tc, "gridSpan")?,
                row_span: span(tc, "rowSpan")?,
                continuation,
                fill: cell_fill(tc, scheme),
            });
        }
        rows.push(Row { height_pt, cells });
    }
    Ok(Grid { col_widths_pt, rows, header_row, merged_continuations })
}

fn cell_text(tc: Node<'_, '_>) -> String {
    let Some(body) = xml::child(tc, NS_A, "txBody") else {
        return String::new();
    };
    let paras: Vec<String> = xml::children(body, NS_A, "p")
        .map(|p| {
            p.descendants()
                .filter(|n| xml::is(*n, NS_A, "t"))
                .filter_map(|t| t.text())
                .collect::<String>()
        })
        .collect();
    paras.join("\n")
}

fn cell_fill(tc: Node<'_, '_>, scheme: &Scheme) -> Option<Rgba> {
    let pr = xml::child(tc, NS_A, "tcPr")?;
    let fill = xml::child(pr, NS_A, "solidFill")?;
    color::resolve(fill.children().find(Node::is_element)?, scheme)
}

fn span(tc: Node<'_, '_>, attr: &str) -> Result<u32, PptxError> {
    match xml::int_attr(tc, attr)? {
        None => Ok(1),
        Some(v) if (1..=10_000).contains(&v) => Ok(u32::try_from(v).unwrap_or(1)),
        Some(v) => Err(PptxError::new("malformed_attribute", format!("{attr}={v}"))),
    }
}

/// Reads a DrawingML length attribute (EMU) and returns points.
#[allow(clippy::cast_precision_loss)]
fn emu_attr(node: Node<'_, '_>, attr: &str) -> Result<f64, PptxError> {
    let v = xml::int_attr(node, attr)?.unwrap_or(0);
    if v < 0 {
        return Err(PptxError::new("malformed_attribute", format!("negative {attr}")));
    }
    Ok(v as f64 / super::transform::EMU_PER_PT)
}
