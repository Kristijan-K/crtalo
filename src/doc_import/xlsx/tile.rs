//! Tiling a visible grid into native table tiles, with exact coverage (design §7.4).
//!
//! A tile holds at most 40 columns, at most `min(200, floor(2000 / width))` rows including a repeated
//! header, and at most 500,000 UTF-8 bytes. Columns are sliced first, then rows are packed into tiles.
//! A row that cannot fit alone splits its column slice in half. A single cell that cannot fit blocks
//! the grid, and the caller reports its address; nothing is sampled.
//!
//! Coverage is exact by construction and verified structurally: every column belongs to exactly one
//! slice, and every slice holds every data row exactly once, across its tiles. The header row is
//! primary exactly once per slice, in that slice's first tile. Later tiles repeat it for display.

use std::collections::BTreeMap;

/// Columns per tile.
pub(crate) const MAX_TILE_COLS: usize = 40;
/// Rows per tile, including a repeated header.
pub(crate) const MAX_TILE_ROWS: usize = 200;
/// Cells per tile.
pub(crate) const MAX_TILE_CELLS: usize = 2_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Tile {
    /// Index of the column slice this tile belongs to.
    pub(crate) slice: usize,
    /// Source columns, in order. Every tile of a slice has the same columns.
    pub(crate) cols: Vec<u32>,
    /// The header row of the block, repeated in every tile of the slice.
    pub(crate) header: Option<u32>,
    /// True for the first tile of a slice: its header row is the primary copy.
    pub(crate) header_primary: bool,
    /// Source rows this tile holds as primary data.
    pub(crate) data_rows: Vec<u32>,
}

/// A cell that cannot fit in a tile on its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Blocked {
    pub(crate) row: u32,
    pub(crate) col: u32,
}

/// Plans the tiles for a grid. `rows` are the visible source rows in order (the first is the header
/// when `header` is set), and `cols` the visible source columns. `bytes(row, col)` is the UTF-8 length
/// of the text shown at that cell.
pub(crate) fn plan(
    rows: &[u32],
    cols: &[u32],
    header: bool,
    max_bytes: usize,
    bytes: &dyn Fn(u32, u32) -> usize,
) -> Result<Vec<Tile>, Blocked> {
    if rows.is_empty() || cols.is_empty() {
        return Ok(Vec::new());
    }
    let (head, data) = if header {
        (Some(rows[0]), &rows[1..])
    } else {
        (None, rows)
    };
    let mut slices: Vec<(Vec<u32>, Vec<Vec<u32>>)> = Vec::new();
    for chunk in cols.chunks(MAX_TILE_COLS) {
        split_slice(chunk, head, data, max_bytes, bytes, &mut slices)?;
    }
    let mut tiles = Vec::new();
    for (slice, (slice_cols, groups)) in slices.into_iter().enumerate() {
        for (g, group) in groups.into_iter().enumerate() {
            tiles.push(Tile {
                slice,
                cols: slice_cols.clone(),
                header: head,
                header_primary: g == 0,
                data_rows: group,
            });
        }
    }
    Ok(tiles)
}

fn row_bytes(row: u32, cols: &[u32], bytes: &dyn Fn(u32, u32) -> usize) -> usize {
    cols.iter().map(|&c| bytes(row, c)).sum()
}

/// The widest cell of a row within `cols`, which is the one to name when a row cannot fit.
fn widest(row: u32, cols: &[u32], bytes: &dyn Fn(u32, u32) -> usize) -> Blocked {
    let col = cols
        .iter()
        .copied()
        .max_by_key(|&c| bytes(row, c))
        .unwrap_or(cols[0]);
    Blocked { row, col }
}

/// Packs data rows into tiles of one column slice. Fails with the row that cannot fit alone.
fn pack(
    cols: &[u32],
    head: Option<u32>,
    data: &[u32],
    max_bytes: usize,
    bytes: &dyn Fn(u32, u32) -> usize,
) -> Result<Vec<Vec<u32>>, Blocked> {
    let width = cols.len();
    // Width is at most 40, so the cell budget allows at least 50 rows and the subtraction below is safe.
    let total = (MAX_TILE_CELLS / width).min(MAX_TILE_ROWS);
    let head_bytes = match head {
        Some(h) => row_bytes(h, cols, bytes),
        None => 0,
    };
    if let Some(h) = head {
        if head_bytes > max_bytes {
            return Err(widest(h, cols, bytes));
        }
    }
    let cap = total - usize::from(head.is_some());
    let mut groups = Vec::new();
    let mut current = Vec::new();
    let mut used = head_bytes;
    for &row in data {
        let rb = row_bytes(row, cols, bytes);
        if head_bytes + rb > max_bytes {
            return Err(widest(row, cols, bytes));
        }
        if current.len() == cap || used + rb > max_bytes {
            groups.push(std::mem::take(&mut current));
            used = head_bytes;
        }
        current.push(row);
        used += rb;
    }
    groups.push(current);
    Ok(groups)
}

/// Packs one column slice, halving it while a row cannot fit alongside the others.
fn split_slice(
    cols: &[u32],
    head: Option<u32>,
    data: &[u32],
    max_bytes: usize,
    bytes: &dyn Fn(u32, u32) -> usize,
    out: &mut Vec<(Vec<u32>, Vec<Vec<u32>>)>,
) -> Result<(), Blocked> {
    match pack(cols, head, data, max_bytes, bytes) {
        Ok(groups) => {
            out.push((cols.to_vec(), groups));
            Ok(())
        }
        Err(blocked) if cols.len() == 1 => Err(blocked),
        Err(_) => {
            let mid = cols.len() / 2;
            split_slice(&cols[..mid], head, data, max_bytes, bytes, out)?;
            split_slice(&cols[mid..], head, data, max_bytes, bytes, out)
        }
    }
}

/// Checks that `tiles` cover exactly the grid `rows` × `cols` with each data cell primary once.
pub(crate) fn verify(
    tiles: &[Tile],
    rows: &[u32],
    cols: &[u32],
    header: bool,
) -> Result<(), String> {
    if rows.is_empty() || cols.is_empty() {
        return if tiles.is_empty() {
            Ok(())
        } else {
            Err("tiles for an empty grid".into())
        };
    }
    let data: &[u32] = if header { &rows[1..] } else { rows };
    let mut by_slice: BTreeMap<usize, (Vec<u32>, Vec<u32>, usize)> = BTreeMap::new();
    for tile in tiles {
        let entry = by_slice.entry(tile.slice).or_default();
        if entry.0.is_empty() {
            entry.0 = tile.cols.clone();
        } else if entry.0 != tile.cols {
            return Err(format!(
                "slice {} has tiles with different columns",
                tile.slice
            ));
        }
        entry.1.extend_from_slice(&tile.data_rows);
        if tile.header_primary && header {
            entry.2 += 1;
        }
        if tile.header != if header { Some(rows[0]) } else { None } {
            return Err("a tile carries the wrong header row".into());
        }
    }
    let mut all_cols = Vec::new();
    for (_, (slice_cols, slice_rows, headers)) in &by_slice {
        if slice_rows.as_slice() != data {
            return Err("a column slice does not hold every data row exactly once".into());
        }
        if *headers != usize::from(header) {
            return Err("a column slice does not have its header primary exactly once".into());
        }
        all_cols.extend_from_slice(slice_cols);
    }
    if all_cols != cols {
        return Err("column slices do not partition the columns".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_example_250_rows_by_20_columns_gives_99_99_52() {
        // Header plus 250 data rows, width 20: 100 rows per tile including the header copy.
        let rows: Vec<u32> = (1..=251).collect();
        let cols: Vec<u32> = (1..=20).collect();
        let tiles = plan(&rows, &cols, true, 500_000, &|_, _| 4).unwrap();
        let sizes: Vec<usize> = tiles.iter().map(|t| t.data_rows.len()).collect();
        assert_eq!(sizes, vec![99, 99, 52]);
        verify(&tiles, &rows, &cols, true).unwrap();
    }

    #[test]
    fn boundary_widths_and_rows() {
        // 40 columns: one slice. 41 columns: two slices, the second holding one column.
        let rows: Vec<u32> = (1..=50).collect();
        let cols40: Vec<u32> = (1..=40).collect();
        let t = plan(&rows, &cols40, true, 500_000, &|_, _| 1).unwrap();
        assert_eq!(t.iter().map(|t| t.slice).max(), Some(0));
        verify(&t, &rows, &cols40, true).unwrap();

        let cols41: Vec<u32> = (1..=41).collect();
        let rows49: Vec<u32> = (1..=49).collect();
        let t = plan(&rows49, &cols41, true, 500_000, &|_, _| 1).unwrap();
        assert_eq!(t.iter().map(|t| t.slice).max(), Some(1));
        assert_eq!(t.iter().filter(|t| t.slice == 1).count(), 1);
        verify(&t, &rows49, &cols41, true).unwrap();

        // 200 rows of one column fit one tile, including the header; 201 need two.
        let one: Vec<u32> = (1..=1).collect();
        let r200: Vec<u32> = (1..=200).collect();
        let r201: Vec<u32> = (1..=201).collect();
        assert_eq!(
            plan(&r200, &one, true, 500_000, &|_, _| 1).unwrap().len(),
            1
        );
        let t201 = plan(&r201, &one, true, 500_000, &|_, _| 1).unwrap();
        assert_eq!(t201.len(), 2);
        assert_eq!(t201[1].data_rows.len(), 1);
        verify(&t201, &r201, &one, true).unwrap();
    }

    #[test]
    fn byte_ceiling_is_exact_and_reduces_tiles() {
        // Header plus 250 data rows of 20 cells of 100 bytes: exactly 500,000 bytes of data, held
        // across three tiles, each within the table budget with its header copy.
        let rows: Vec<u32> = (1..=251).collect();
        let cols: Vec<u32> = (1..=20).collect();
        let tiles = plan(&rows, &cols, true, 500_000, &|_, _| 100).unwrap();
        let data_bytes: usize = tiles
            .iter()
            .map(|t| t.data_rows.len() * t.cols.len() * 100)
            .sum();
        assert_eq!(data_bytes, 500_000);
        for t in &tiles {
            let copies = t.cols.len() * 100 * (1 + t.data_rows.len());
            assert!(copies <= 500_000);
        }

        // Wide cells force the byte budget to reduce tile rows.
        let rows: Vec<u32> = (1..=6).collect();
        let cols: Vec<u32> = (1..=2).collect();
        let tiles = plan(&rows, &cols, false, 250, &|_, _| 100).unwrap();
        // A row is 200 bytes and the budget is 250, so each tile holds one row.
        assert!(tiles.iter().all(|t| t.data_rows.len() <= 1));
        verify(&tiles, &rows, &cols, false).unwrap();
    }

    #[test]
    fn row_that_cannot_fit_splits_columns_then_blocks_the_cell() {
        // Each cell is 300 bytes and the budget is 500: one column per tile fits.
        let rows: Vec<u32> = (1..=2).collect();
        let cols: Vec<u32> = (1..=3).collect();
        let tiles = plan(&rows, &cols, false, 500, &|_, _| 300).unwrap();
        verify(&tiles, &rows, &cols, false).unwrap();
        assert_eq!(
            tiles.iter().map(|t| t.slice).max(),
            Some(2),
            "one slice per column"
        );

        // A single 600-byte cell cannot fit anywhere: the planner names it.
        let blocked = plan(&rows, &cols, false, 500, &|r, c| {
            if (r, c) == (2, 2) { 600 } else { 1 }
        });
        assert_eq!(blocked.unwrap_err(), Blocked { row: 2, col: 2 });
    }

    #[test]
    fn exact_once_coverage_matches_a_cell_count() {
        use std::collections::BTreeMap;
        let rows: Vec<u32> = (5..=60).collect();
        let cols: Vec<u32> = (2..=50).collect();
        let tiles = plan(&rows, &cols, true, 500_000, &|_, _| 3).unwrap();
        let mut primary: BTreeMap<(u32, u32), u32> = BTreeMap::new();
        for t in &tiles {
            for &c in &t.cols {
                if t.header_primary {
                    *primary.entry((rows[0], c)).or_default() += 1;
                }
                for &r in &t.data_rows {
                    *primary.entry((r, c)).or_default() += 1;
                }
            }
        }
        assert_eq!(primary.len(), rows.len() * cols.len());
        assert!(primary.values().all(|&n| n == 1));
    }

    #[test]
    fn verify_rejects_a_missing_row() {
        let rows: Vec<u32> = (1..=5).collect();
        let cols: Vec<u32> = vec![1];
        let mut tiles = plan(&rows, &cols, false, 500_000, &|_, _| 1).unwrap();
        tiles[0].data_rows.pop();
        assert!(verify(&tiles, &rows, &cols, false).is_err());
    }
}
