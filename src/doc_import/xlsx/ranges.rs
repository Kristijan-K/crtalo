//! A1 addressing, rectangle algebra and region inference.
//!
//! Inference works on populated cells only, so a sheet that is sparse at its extremes is never
//! densified. Hidden rows and columns are removed from the axis: they neither separate blocks nor
//! count as empty lines, and their cells are excluded by the caller unless the user opted in.

use super::error::{XlsxError, XlsxResult};

/// Rows in a worksheet (1-based, inclusive).
pub(crate) const MAX_ROW: u32 = 1_048_576;
/// Columns in a worksheet (1-based, inclusive): `XFD`.
pub(crate) const MAX_COL: u32 = 16_384;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct CellRef {
    pub(crate) row: u32,
    pub(crate) col: u32,
}

impl CellRef {
    pub(crate) fn a1(self) -> String {
        format!("{}{}", col_letters(self.col), self.row)
    }
}

/// An inclusive, 1-based rectangle with `r1 <= r2` and `c1 <= c2`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Rect {
    pub(crate) r1: u32,
    pub(crate) c1: u32,
    pub(crate) r2: u32,
    pub(crate) c2: u32,
}

impl Rect {
    pub(crate) fn new(r1: u32, c1: u32, r2: u32, c2: u32) -> XlsxResult<Rect> {
        if r1 == 0 || c1 == 0 || r1 > r2 || c1 > c2 || r2 > MAX_ROW || c2 > MAX_COL {
            return Err(XlsxError::new(
                "invalid_range",
                format!("{r1},{c1}:{r2},{c2}"),
            ));
        }
        Ok(Rect { r1, c1, r2, c2 })
    }

    /// The whole worksheet.
    pub(crate) fn sheet() -> Rect {
        Rect {
            r1: 1,
            c1: 1,
            r2: MAX_ROW,
            c2: MAX_COL,
        }
    }

    pub(crate) fn contains(&self, row: u32, col: u32) -> bool {
        self.r1 <= row && row <= self.r2 && self.c1 <= col && col <= self.c2
    }

    pub(crate) fn contains_rect(&self, other: &Rect) -> bool {
        self.r1 <= other.r1 && other.r2 <= self.r2 && self.c1 <= other.c1 && other.c2 <= self.c2
    }

    pub(crate) fn intersection(&self, other: &Rect) -> Option<Rect> {
        let r1 = self.r1.max(other.r1);
        let c1 = self.c1.max(other.c1);
        let r2 = self.r2.min(other.r2);
        let c2 = self.c2.min(other.c2);
        (r1 <= r2 && c1 <= c2).then_some(Rect { r1, c1, r2, c2 })
    }

    pub(crate) fn intersects(&self, other: &Rect) -> bool {
        self.intersection(other).is_some()
    }

    pub(crate) fn rows(&self) -> u32 {
        self.r2 - self.r1 + 1
    }

    pub(crate) fn cols(&self) -> u32 {
        self.c2 - self.c1 + 1
    }

    /// `self` minus `other` as disjoint rectangles: top and bottom bands full width, then the left
    /// and right pieces of the overlapping rows.
    pub(crate) fn subtract(&self, other: &Rect) -> Vec<Rect> {
        let Some(i) = self.intersection(other) else {
            return vec![*self];
        };
        let mut out = Vec::with_capacity(4);
        if self.r1 < i.r1 {
            out.push(Rect {
                r1: self.r1,
                c1: self.c1,
                r2: i.r1 - 1,
                c2: self.c2,
            });
        }
        if i.r2 < self.r2 {
            out.push(Rect {
                r1: i.r2 + 1,
                c1: self.c1,
                r2: self.r2,
                c2: self.c2,
            });
        }
        if self.c1 < i.c1 {
            out.push(Rect {
                r1: i.r1,
                c1: self.c1,
                r2: i.r2,
                c2: i.c1 - 1,
            });
        }
        if i.c2 < self.c2 {
            out.push(Rect {
                r1: i.r1,
                c1: i.c2 + 1,
                r2: i.r2,
                c2: self.c2,
            });
        }
        out
    }

    pub(crate) fn a1(&self) -> String {
        format!(
            "{}:{}",
            CellRef {
                row: self.r1,
                col: self.c1
            }
            .a1(),
            CellRef {
                row: self.r2,
                col: self.c2
            }
            .a1()
        )
    }
}

/// Disjoint rectangles covering the union of `list`, in sorted order. Overlaps are cut, so no cell
/// is listed twice.
pub(crate) fn disjoint(list: &[Rect]) -> Vec<Rect> {
    let mut out: Vec<Rect> = Vec::new();
    for rect in list {
        let mut pieces = vec![*rect];
        for existing in &out {
            pieces = pieces.iter().flat_map(|p| p.subtract(existing)).collect();
        }
        out.extend(pieces);
    }
    out.sort();
    out
}

/// Column letters to a 1-based index (`A` = 1, `XFD` = 16384).
pub(crate) fn col_from_letters(s: &str) -> Option<u32> {
    if s.is_empty() {
        return None;
    }
    let mut n: u32 = 0;
    for b in s.bytes() {
        let upper = b.to_ascii_uppercase();
        if !upper.is_ascii_uppercase() {
            return None;
        }
        n = n * 26 + u32::from(upper - b'A' + 1);
        if n > MAX_COL {
            return None;
        }
    }
    Some(n)
}

pub(crate) fn col_letters(mut col: u32) -> String {
    let mut out = Vec::new();
    while col > 0 {
        let rem = (col - 1) % 26;
        out.push(b'A' + rem as u8);
        col = (col - 1) / 26;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

/// Parses `B7` or `$B$7`.
pub(crate) fn parse_cell(s: &str) -> Option<CellRef> {
    let s: String = s.chars().filter(|&c| c != '$').collect();
    let split = s.find(|c: char| !c.is_ascii_alphabetic())?;
    let (letters, digits) = s.split_at(split);
    if letters.is_empty() || digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let row: u32 = digits.parse().ok()?;
    let col = col_from_letters(letters)?;
    (1..=MAX_ROW).contains(&row).then_some(CellRef { row, col })
}

/// Parses `B2` or `B2:D10` (with optional `$`). Reversed ranges are rejected, not swapped.
pub(crate) fn parse_range(s: &str) -> XlsxResult<Rect> {
    let bad = || XlsxError::new("invalid_range", format!("{s:?}"));
    let (a, b) = match s.split_once(':') {
        Some((a, b)) => (a, b),
        None => (s, s),
    };
    let a = parse_cell(a).ok_or_else(bad)?;
    let b = parse_cell(b).ok_or_else(bad)?;
    if b.row < a.row || b.col < a.col {
        return Err(XlsxError::new("invalid_range", format!("reversed {s:?}")));
    }
    Rect::new(a.row, a.col, b.row, b.col)
}

/// A populated cell in visible scope. `text` is true when the cell holds non-empty text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pt {
    pub(crate) row: u32,
    pub(crate) col: u32,
    pub(crate) text: bool,
}

/// Visibility of the sheet's lines. Hidden lines are skipped when deciding adjacency.
#[derive(Debug, Clone, Default)]
pub(crate) struct Axis {
    /// Sorted hidden row numbers.
    pub(crate) hidden_rows: Vec<u32>,
    /// Sorted, non-overlapping hidden column intervals.
    pub(crate) hidden_cols: Vec<(u32, u32)>,
}

impl Axis {
    pub(crate) fn row_visible(&self, row: u32) -> bool {
        self.hidden_rows.binary_search(&row).is_err()
    }

    pub(crate) fn col_visible(&self, col: u32) -> bool {
        let idx = self.hidden_cols.partition_point(|&(s, _)| s <= col);
        idx == 0 || self.hidden_cols[idx - 1].1 < col
    }

    /// Hidden rows strictly between `a` and `b`.
    pub(crate) fn hidden_rows_between(&self, a: u32, b: u32) -> u32 {
        if b <= a + 1 {
            return 0;
        }
        let lo = self.hidden_rows.partition_point(|&r| r <= a);
        let hi = self.hidden_rows.partition_point(|&r| r < b);
        (hi - lo) as u32
    }

    /// Hidden columns strictly between `a` and `b`.
    pub(crate) fn hidden_cols_between(&self, a: u32, b: u32) -> u32 {
        if b <= a + 1 {
            return 0;
        }
        let (lo, hi) = (a + 1, b - 1);
        self.hidden_cols
            .iter()
            .map(|&(s, e)| {
                let s = s.max(lo);
                let e = e.min(hi);
                if s <= e { e - s + 1 } else { 0 }
            })
            .sum()
    }

    /// Visible rows strictly between `a` and `b` (`a < b`). Zero means adjacent on screen.
    pub(crate) fn rows_between(&self, a: u32, b: u32) -> u32 {
        (b - a - 1) - self.hidden_rows_between(a, b)
    }

    /// Visible columns strictly between `a` and `b` (`a < b`).
    pub(crate) fn cols_between(&self, a: u32, b: u32) -> u32 {
        (b - a - 1).saturating_sub(self.hidden_cols_between(a, b))
    }

    /// The first visible row after `row`.
    pub(crate) fn next_visible_row(&self, row: u32) -> u32 {
        let mut v = row + 1;
        let mut idx = self.hidden_rows.partition_point(|&r| r <= row);
        while idx < self.hidden_rows.len() && self.hidden_rows[idx] == v {
            v += 1;
            idx += 1;
        }
        v
    }
}

/// Where a block came from. Priority is user range, then structured table, then inference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Origin {
    UserRange,
    Table(String),
    Inferred,
}

/// A rectangle of visible content. `label` is a heading cell outside `rect` that belongs to the block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Block {
    pub(crate) rect: Rect,
    pub(crate) origin: Origin,
    pub(crate) label: Option<CellRef>,
}

#[derive(Debug, Clone)]
struct Leaf {
    rect: Rect,
    pts: Vec<Pt>,
}

/// Splits populated visible cells into blocks: first at fully empty visible rows, then at fully
/// empty visible columns, recursively, until each piece is one band. A one-cell text row above a
/// wider block becomes that block's heading. A narrow column stays data.
///
/// `covered` holds rectangles already owned by user ranges or tables. Any inferred rectangle that
/// would overlap one is replaced by per-row runs that contain only the block's own cells.
pub(crate) fn infer(
    mut pts: Vec<Pt>,
    axis: &Axis,
    covered: &[Rect],
    work: &mut u64,
    max_work: u64,
) -> XlsxResult<Vec<Block>> {
    let mut leaves = Vec::new();
    split(&mut pts, axis, &mut leaves, work, max_work, 0)?;
    let mut repaired = Vec::with_capacity(leaves.len());
    for leaf in leaves {
        if covered.iter().any(|c| c.intersects(&leaf.rect)) {
            repaired.extend(row_runs(&leaf.pts, axis));
        } else {
            repaired.push(leaf);
        }
    }
    Ok(attach_headings(repaired, axis))
}

/// Recursion limit for region splitting. Past it, a set is cut into one-row runs instead, which
/// keeps the stack bounded on hostile layouts.
const MAX_SPLIT_DEPTH: usize = 256;

fn split(
    pts: &mut [Pt],
    axis: &Axis,
    out: &mut Vec<Leaf>,
    work: &mut u64,
    max_work: u64,
    depth: usize,
) -> XlsxResult<()> {
    *work = work.saturating_add(pts.len() as u64);
    if *work > max_work {
        return Err(XlsxError::new(
            "budget_exceeded",
            "region inference work limit reached",
        ));
    }
    if pts.is_empty() {
        return Ok(());
    }
    if depth > MAX_SPLIT_DEPTH {
        out.extend(row_runs(pts, axis));
        return Ok(());
    }
    pts.sort_unstable_by_key(|p| (p.row, p.col));
    let bands = segments(pts, |a, b| {
        a.row != b.row && axis.rows_between(a.row, b.row) > 0
    });
    if bands.len() > 1 {
        for range in bands {
            split(&mut pts[range], axis, out, work, max_work, depth + 1)?;
        }
        return Ok(());
    }
    pts.sort_unstable_by_key(|p| (p.col, p.row));
    let groups = segments(pts, |a, b| {
        a.col != b.col && axis.cols_between(a.col, b.col) > 0
    });
    if groups.len() > 1 {
        for range in groups {
            split(&mut pts[range], axis, out, work, max_work, depth + 1)?;
        }
        return Ok(());
    }
    pts.sort_unstable_by_key(|p| (p.row, p.col));
    let rect = Rect {
        r1: pts.iter().map(|p| p.row).min().unwrap_or(1),
        c1: pts.iter().map(|p| p.col).min().unwrap_or(1),
        r2: pts.iter().map(|p| p.row).max().unwrap_or(1),
        c2: pts.iter().map(|p| p.col).max().unwrap_or(1),
    };
    out.push(Leaf {
        rect,
        pts: pts.to_vec(),
    });
    Ok(())
}

/// Index ranges of consecutive points, broken where `brk` is true for a neighbouring pair.
fn segments(pts: &[Pt], brk: impl Fn(&Pt, &Pt) -> bool) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0;
    for i in 1..pts.len() {
        if brk(&pts[i - 1], &pts[i]) {
            out.push(start..i);
            start = i;
        }
    }
    if !pts.is_empty() {
        out.push(start..pts.len());
    }
    out
}

/// One-row pieces of a leaf. Each piece breaks at any gap, hidden columns included, so its rectangle
/// holds only the leaf's own cells.
fn row_runs(pts: &[Pt], axis: &Axis) -> Vec<Leaf> {
    let mut sorted = pts.to_vec();
    sorted.sort_unstable_by_key(|p| (p.row, p.col));
    let mut out = Vec::new();
    for range in segments(&sorted, |a, b| {
        a.row != b.row
            || axis.cols_between(a.col, b.col) > 0
            || axis.hidden_cols_between(a.col, b.col) > 0
    }) {
        let run = &sorted[range];
        let first = run[0];
        let last = run[run.len() - 1];
        out.push(Leaf {
            rect: Rect {
                r1: first.row,
                c1: first.col,
                r2: first.row,
                c2: last.col,
            },
            pts: run.to_vec(),
        });
    }
    out
}

/// Takes a heading from the top of a leaf, when that row holds exactly one text cell and the rest
/// is at least two columns wide. Returns the heading cell and shrinks the leaf to the remainder.
fn take_top_heading(leaf: &mut Leaf) -> Option<CellRef> {
    if leaf.rect.cols() < 2 {
        return None;
    }
    let top = leaf.pts.first()?.row;
    let first = leaf.pts[0];
    if !first.text || leaf.pts.iter().filter(|p| p.row == top).count() != 1 {
        return None;
    }
    let rest: Vec<Pt> = leaf.pts.iter().copied().filter(|p| p.row > top).collect();
    if rest.is_empty() {
        return None;
    }
    let c1 = rest.iter().map(|p| p.col).min()?;
    let c2 = rest.iter().map(|p| p.col).max()?;
    if c1 == c2 {
        return None;
    }
    leaf.rect = Rect {
        r1: rest[0].row,
        c1,
        r2: rest[rest.len() - 1].row,
        c2,
    };
    leaf.pts = rest;
    Some(CellRef {
        row: top,
        col: first.col,
    })
}

fn attach_headings(mut leaves: Vec<Leaf>, axis: &Axis) -> Vec<Block> {
    leaves.sort_by_key(|l| (l.rect.r1, l.rect.c1));
    let mut labels: Vec<Option<CellRef>> = leaves.iter_mut().map(take_top_heading).collect();
    let mut by_top: std::collections::BTreeMap<u32, Vec<usize>> = Default::default();
    for (i, leaf) in leaves.iter().enumerate() {
        by_top.entry(leaf.rect.r1).or_default().push(i);
    }
    let mut consumed = vec![false; leaves.len()];
    for i in 0..leaves.len() {
        let lone = &leaves[i];
        if lone.pts.len() != 1 || !lone.pts[0].text || lone.rect.rows() != 1 {
            continue;
        }
        let above = lone.rect;
        let next_row = axis.next_visible_row(above.r2);
        let Some(candidates) = by_top.get(&next_row) else {
            continue;
        };
        let target = candidates.iter().copied().find(|&j| {
            let below = leaves[j].rect;
            j != i
                && labels[j].is_none()
                && below.cols() >= 2
                && below.c1 <= above.c2
                && above.c1 <= below.c2
        });
        if let Some(j) = target {
            labels[j] = Some(CellRef {
                row: above.r1,
                col: leaves[i].pts[0].col,
            });
            consumed[i] = true;
        }
    }
    leaves
        .into_iter()
        .zip(labels)
        .zip(consumed)
        .filter(|(_, used)| !used)
        .map(|((leaf, label), _)| Block {
            rect: leaf.rect,
            origin: Origin::Inferred,
            label,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(row: u32, col: u32) -> Pt {
        Pt {
            row,
            col,
            text: false,
        }
    }

    fn txt(row: u32, col: u32) -> Pt {
        Pt {
            row,
            col,
            text: true,
        }
    }

    fn rect(r1: u32, c1: u32, r2: u32, c2: u32) -> Rect {
        Rect::new(r1, c1, r2, c2).unwrap()
    }

    #[test]
    fn a1_round_trip_and_bounds() {
        assert_eq!(col_letters(1), "A");
        assert_eq!(col_letters(26), "Z");
        assert_eq!(col_letters(27), "AA");
        assert_eq!(col_letters(MAX_COL), "XFD");
        assert_eq!(col_from_letters("XFD"), Some(MAX_COL));
        assert_eq!(col_from_letters("XFE"), None);
        assert_eq!(parse_cell("$B$7"), Some(CellRef { row: 7, col: 2 }));
        assert_eq!(parse_cell("A0"), None);
        assert_eq!(parse_cell("A1048577"), None);
        assert_eq!(parse_range("B2:D10").unwrap(), rect(2, 2, 10, 4));
        assert!(parse_range("D10:B2").is_err());
    }

    #[test]
    fn subtract_and_disjoint_union() {
        let a = rect(1, 1, 4, 4);
        let b = rect(2, 2, 3, 3);
        let pieces = a.subtract(&b);
        let area: u64 = pieces
            .iter()
            .map(|p| u64::from(p.rows()) * u64::from(p.cols()))
            .sum();
        assert_eq!(area, 16 - 4);
        let union = disjoint(&[rect(1, 1, 3, 3), rect(2, 2, 4, 4)]);
        let total: u64 = union
            .iter()
            .map(|p| u64::from(p.rows()) * u64::from(p.cols()))
            .sum();
        assert_eq!(total, 9 + 9 - 4);
        for (i, x) in union.iter().enumerate() {
            for y in &union[i + 1..] {
                assert!(!x.intersects(y), "{x:?} overlaps {y:?}");
            }
        }
    }

    #[test]
    fn splits_at_empty_rows_and_columns() {
        let axis = Axis::default();
        // Block A at rows 1-2 cols 1-2; block B at rows 4-4 cols 1-3 (separated by empty row 3).
        let pts = vec![
            pt(1, 1),
            pt(1, 2),
            pt(2, 1),
            pt(2, 2),
            pt(4, 1),
            pt(4, 2),
            pt(4, 3),
        ];
        let blocks = infer(pts, &axis, &[], &mut 0, 1_000).unwrap();
        let rects: Vec<Rect> = blocks.iter().map(|b| b.rect).collect();
        assert_eq!(rects, vec![rect(1, 1, 2, 2), rect(4, 1, 4, 3)]);
    }

    #[test]
    fn hidden_rows_do_not_split_a_table() {
        let axis = Axis {
            hidden_rows: vec![3],
            hidden_cols: vec![],
        };
        let pts = vec![pt(1, 1), pt(2, 1), pt(4, 1)];
        let blocks = infer(pts, &axis, &[], &mut 0, 1_000).unwrap();
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].rect, rect(1, 1, 4, 1));
    }

    #[test]
    fn heading_above_wide_block_is_a_label_but_narrow_column_is_data() {
        let axis = Axis::default();
        // Title in A1 alone; table at A2:C4 directly beneath.
        let mut pts = vec![txt(1, 1)];
        for r in 2..=4 {
            for c in 1..=3 {
                pts.push(pt(r, c));
            }
        }
        let blocks = infer(pts, &axis, &[], &mut 0, 1_000).unwrap();
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].rect, rect(2, 1, 4, 3));
        assert_eq!(blocks[0].label, Some(CellRef { row: 1, col: 1 }));

        // A narrow column keeps its text cell as data: one block, no heading.
        let pts = vec![txt(1, 1), pt(2, 1), pt(3, 1)];
        let blocks = infer(pts, &axis, &[], &mut 0, 1_000).unwrap();
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].rect, rect(1, 1, 3, 1));
        assert_eq!(blocks[0].label, None);
    }

    #[test]
    fn first_row_heading_inside_a_block() {
        let axis = Axis::default();
        let mut pts = vec![txt(1, 1)];
        for r in 2..=3 {
            for c in 1..=2 {
                pts.push(pt(r, c));
            }
        }
        // Row 1 has only one cell, so it reads as a heading for rows 2-3.
        let blocks = infer(pts, &axis, &[], &mut 0, 1_000).unwrap();
        assert_eq!(blocks[0].rect, rect(2, 1, 3, 2));
        assert_eq!(blocks[0].label, Some(CellRef { row: 1, col: 1 }));
    }

    #[test]
    fn overlap_with_covered_block_is_repaired_into_runs() {
        let axis = Axis::default();
        // Staircase: (1,1) and (2,2) would form a box containing (1,2) and (2,1). (1,2) is owned by a
        // user range, so the inferred pieces must avoid it.
        let covered = [rect(1, 2, 1, 2)];
        let pts = vec![pt(1, 1), pt(2, 1), pt(2, 2)];
        let blocks = infer(pts, &axis, &covered, &mut 0, 1_000).unwrap();
        for b in &blocks {
            assert!(!b.rect.intersects(&covered[0]), "{:?}", b.rect);
        }
        let cells: u32 = blocks.iter().map(|b| b.rect.rows() * b.rect.cols()).sum();
        assert_eq!(cells, 3);
    }

    #[test]
    fn work_budget_is_enforced() {
        let axis = Axis::default();
        let pts: Vec<Pt> = (1..=50).map(|r| pt(r * 2, 1)).collect();
        let err = infer(pts, &axis, &[], &mut 0, 10).unwrap_err();
        assert_eq!(err.code, "budget_exceeded");
    }
}
