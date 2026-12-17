//! Native output for one worksheet: a named section of table tiles, labels and charts.
//!
//! Coordinates are section-local world units (96 per inch, as the design requires), with the section's
//! background at the origin. Blocks keep their worksheet order: items whose horizontal extents overlap
//! form a band, bands run left to right, and items stack top to bottom within a band. Sheet gaps are
//! not reproduced, so a sheet with a million empty rows lays out like a short one.
//!
//! Every grid is preflighted against the job's grid budget before it is read. A block that is too
//! large, or has a cell too large for a table, is reported with its range and omitted. It is never
//! sampled.

use std::collections::BTreeMap;

use crate::scene::{Align, Author, ChartData, Element, ImageData, Style, TableData};

use super::cells::{Sheet, Value, parse_number};
use super::charts::{ChartKind, ChartSpec, Decision, RefSpec};
use super::drawings::{Geometry, ObjKind};
use super::error::{Issues, Severity, XlsxError, XlsxResult};
use super::ranges::{Axis, CellRef, Origin, Rect};
use super::sections::{SectionBlock, Stats};
use super::tile::{self, Blocked, Tile};
use super::{ChartRead, ImportOptions, SheetRead, chart_out};

/// World units per point (96 per inch, against 72 points per inch).
const WORLD_PER_PT: f32 = 4.0 / 3.0;
const PAD: f32 = 24.0;
const HEADING_PT: f32 = 20.0;
const HEADING_H: f32 = 34.0;
const GAP: f32 = 28.0;
const BAND_GAP: f32 = 48.0;
const TILE_GAP: f32 = 24.0;
const TILE_ROW_GAP: f32 = 8.0;
const LABEL_PT: f32 = 12.0;
const LABEL_H: f32 = 22.0;
const BLOCK_LABEL_PT: f32 = 14.0;
const BLOCK_LABEL_H: f32 = 24.0;
/// Table row height. The same as the text importer's table rows.
const ROW_H: f32 = 28.0;
const CELL_PT: f32 = 13.0;
const CELL_PAD: f32 = 12.0;
const CELL_MAX: f32 = 280.0;
const MIN_COL: f32 = 44.0;
const MIN_TABLE: f32 = 120.0;
const INK: &str = "#212529";
const RULE: &str = "#adb5bd";
const PAPER: &str = "#ffffff";
/// Labels are capped at the document's 50,000-byte limit.
const LABEL_BYTES: usize = 50_000;

/// Job-wide counts, accumulated across sheets and checked against the limits.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct JobBudget {
    pub cells: usize,
    pub grid_cells: usize,
    pub objects: usize,
    pub elements: usize,
}

/// One table tile as emitted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TileRecord {
    pub element_id: String,
    /// Index into the section's blocks.
    pub block: usize,
    pub rect: Rect,
    pub slice: usize,
    pub cols: Vec<u32>,
    pub header_row: Option<u32>,
    pub header_primary: bool,
    pub data_rows: Vec<u32>,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChartMode {
    /// Bound to a native table element, which holds its data.
    Linked { table: String },
    /// Carries its own copy of the values, with hidden points left out.
    Standalone,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChartRecord {
    pub element_id: String,
    pub name: String,
    pub mode: ChartMode,
    /// Points left out because their rows or columns are hidden.
    pub hidden_points: u64,
}

/// One embedded image asset referenced by an emitted image element.
#[derive(Debug, Clone, PartialEq)]
pub struct NativeAsset {
    pub name: String,
    pub bytes: Vec<u8>,
    pub natural: [f32; 2],
}

/// A chart that needs an isolated render. It has no native element yet.
#[derive(Debug, Clone, PartialEq)]
pub struct VisualRecord {
    pub name: String,
    pub rect_pt: [f64; 4],
    pub reason: &'static str,
}

/// One worksheet as native output.
#[derive(Debug, Clone, PartialEq)]
pub struct NativeSection {
    pub ordinal: u32,
    /// The heading, which is the sheet name.
    pub heading: String,
    pub empty: bool,
    /// Background first, then the heading, then each block's elements in flow order.
    pub elements: Vec<Element>,
    /// Ids of every element in the section, for Select section.
    pub members: Vec<String>,
    /// Section extent in world units, from its origin.
    pub size: [f32; 2],
    pub tiles: Vec<TileRecord>,
    pub charts: Vec<ChartRecord>,
    pub visuals: Vec<VisualRecord>,
    /// Embedded images referenced by image elements in this section.
    pub assets: Vec<NativeAsset>,
    pub stats: Stats,
    pub issues: Issues,
}

/// Element ids are local to the section, `xl{ordinal}-{n}`. The shared backend renumbers them.
struct Ids {
    prefix: String,
    count: u32,
}

impl Ids {
    fn new(ordinal: u32) -> Self {
        Ids {
            prefix: format!("xl{ordinal}-"),
            count: 0,
        }
    }

    fn next_id(&mut self) -> String {
        self.count += 1;
        format!("{}{}", self.prefix, self.count)
    }
}

/// Rewrites a converted section's local ids (`xl{ordinal}-{n}`) to final document ids, including
/// membership, tile/chart records and linked chart `data_from` references. Old ids are read before
/// any new id is written, so a map may safely reuse or swap other ids.
pub fn remap_ids(section: &mut NativeSection, map: &BTreeMap<String, String>) {
    let rewrite_source = |text: &str| -> String {
        let trailing = text.ends_with('\n');
        let mut out = text
            .lines()
            .map(|line| {
                let trimmed = line.trim_start();
                if let Some(rest) = trimmed.strip_prefix("data_from ") {
                    let old = rest.trim();
                    if let Some(new) = map.get(old) {
                        let indent = &line[..line.len() - trimmed.len()];
                        return format!("{indent}data_from {new}");
                    }
                }
                line.to_owned()
            })
            .collect::<Vec<_>>()
            .join("\n");
        if trailing {
            out.push('\n');
        }
        out
    };
    for element in &mut section.elements {
        let old = element.id.clone();
        if let Some(new) = map.get(&old) {
            element.id = new.clone();
        }
        if let Some(chart) = &mut element.chart {
            chart.text = rewrite_source(&chart.text);
        }
    }
    for id in &mut section.members {
        if let Some(new) = map.get(id.as_str()) {
            *id = new.clone();
        }
    }
    for tile in &mut section.tiles {
        if let Some(new) = map.get(tile.element_id.as_str()) {
            tile.element_id = new.clone();
        }
    }
    for chart in &mut section.charts {
        if let Some(new) = map.get(chart.element_id.as_str()) {
            chart.element_id = new.clone();
        }
        if let ChartMode::Linked { table } = &mut chart.mode {
            if let Some(new) = map.get(table.as_str()) {
                *table = new.clone();
            }
        }
    }
}

/// A block whose table a chart may bind to.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Link {
    table_id: String,
    rect: Rect,
}

/// One laid-out piece of the section, with its elements relative to its top-left corner.
struct Item {
    x0: f64,
    x1: f64,
    y0: f64,
    w: f32,
    h: f32,
    elements: Vec<Element>,
}

struct Builder<'a> {
    read: &'a SheetRead,
    opts: &'a ImportOptions,
    axis: Axis,
    geometry: Geometry,
    ids: Ids,
    issues: Issues,
    items: Vec<Item>,
    tiles: Vec<TileRecord>,
    charts: Vec<ChartRecord>,
    visuals: Vec<VisualRecord>,
    assets: Vec<NativeAsset>,
    /// Per block: the table a chart may bind to, when the block qualifies.
    links: Vec<Option<Link>>,
    job: &'a mut JobBudget,
}

/// Builds the native section for one read worksheet, updating the job budget.
pub(crate) fn build(
    read: &SheetRead,
    opts: &ImportOptions,
    job: &mut JobBudget,
) -> XlsxResult<NativeSection> {
    let mut b = Builder {
        read,
        opts,
        axis: read.sheet.axis(),
        geometry: Geometry::from_sheet(&read.sheet),
        ids: Ids::new(read.entry.ordinal),
        issues: read.issues.clone(),
        items: Vec::new(),
        tiles: Vec::new(),
        charts: Vec::new(),
        visuals: Vec::new(),
        assets: Vec::new(),
        links: Vec::new(),
        job,
    };
    if b.job
        .cells
        .saturating_add(read.section.stats.visible_cells as usize)
        > b.opts.limits.max_populated_cells
    {
        return Err(XlsxError::new(
            "budget_exceeded",
            "more populated cells than the job budget allows; choose a smaller range",
        ));
    }
    b.job.cells += read.section.stats.visible_cells as usize;
    for (index, block) in read.section.blocks.iter().enumerate() {
        let link = b.block(index, block)?;
        b.links.push(link);
    }
    for chart in &read.charts {
        b.chart(chart)?;
    }
    b.drawings()?;
    b.assemble()
}

impl Builder<'_> {
    fn include_hidden(&self) -> bool {
        self.opts.selection.include_hidden
    }

    fn shown_row(&self, row: u32) -> bool {
        self.include_hidden() || self.axis.row_visible(row)
    }

    fn shown_col(&self, col: u32) -> bool {
        self.include_hidden() || self.axis.col_visible(col)
    }

    /// Shown rows in a rectangle, counted without enumerating it.
    fn shown_rows_in(&self, rect: &Rect) -> usize {
        let all = rect.rows() as usize;
        if self.include_hidden() {
            return all;
        }
        let lo = self.axis.hidden_rows.partition_point(|&r| r < rect.r1);
        let hi = self.axis.hidden_rows.partition_point(|&r| r <= rect.r2);
        all - (hi - lo)
    }

    /// Shown columns in a rectangle, counted without enumerating it.
    fn shown_cols_in(&self, rect: &Rect) -> usize {
        let all = rect.cols() as usize;
        if self.include_hidden() {
            return all;
        }
        let hidden: u32 = self
            .axis
            .hidden_cols
            .iter()
            .map(|&(s, e)| {
                let s = s.max(rect.c1);
                let e = e.min(rect.c2);
                if s <= e { e - s + 1 } else { 0 }
            })
            .sum();
        all - hidden as usize
    }

    fn block_label(&self, block: &SectionBlock) -> Option<String> {
        block
            .label
            .as_ref()
            .map(|l| clip(&l.text, LABEL_BYTES))
            .filter(|t| !t.is_empty())
    }

    /// Lays out one block as table tiles. Returns the link a chart may use for this block, if any.
    fn block(&mut self, index: usize, block: &SectionBlock) -> XlsxResult<Option<Link>> {
        let read = self.read;
        let sheet = &read.sheet;
        let name = read.entry.name.as_str();
        let rect = block.rect;
        if block.populated == 0 {
            if block.origin == Origin::UserRange {
                self.issues.add(
                    "empty_range",
                    Severity::Info,
                    Some(name),
                    1,
                    "range has no populated cells",
                );
            }
            return Ok(None);
        }
        let grid = self.shown_rows_in(&rect) * self.shown_cols_in(&rect);
        let remaining = self
            .opts
            .limits
            .max_grid_cells
            .saturating_sub(self.job.grid_cells);
        if grid == 0 {
            return Ok(None);
        }
        if grid > remaining {
            self.issues.add(
                "range_too_large",
                Severity::Block,
                Some(name),
                grid as u64,
                format!(
                    "range {} has {grid} cells; choose a smaller range",
                    rect.a1()
                ),
            );
            return Ok(None);
        }
        self.job.grid_cells += grid;

        let rows: Vec<u32> = (rect.r1..=rect.r2).filter(|&r| self.shown_row(r)).collect();
        let cols: Vec<u32> = (rect.c1..=rect.c2).filter(|&c| self.shown_col(c)).collect();
        let header =
            matches!(&block.origin, Origin::Table(_)) || inferred_header(sheet, &rows, &cols);
        let texts: Vec<String> = rows
            .iter()
            .flat_map(|&r| cols.iter().map(move |&c| cell_text(sheet, r, c)))
            .collect();
        let text_at = |r: u32, c: u32| -> &str {
            let ri = rows.binary_search(&r).unwrap_or(0);
            let ci = cols.binary_search(&c).unwrap_or(0);
            &texts[ri * cols.len() + ci]
        };
        let max_bytes = self.opts.limits.max_table_bytes;
        let tiles = match tile::plan(&rows, &cols, header, max_bytes, &|r, c| text_at(r, c).len()) {
            Ok(tiles) => tiles,
            Err(Blocked { row, col }) => {
                self.issues.add(
                    "cell_too_large",
                    Severity::Block,
                    Some(name),
                    1,
                    format!(
                        "cell {} exceeds the {max_bytes}-byte table budget; offer a text block or exclude it",
                        CellRef { row, col }.a1()
                    ),
                );
                return Ok(None);
            }
        };
        tile::verify(&tiles, &rows, &cols, header)
            .map_err(|msg| XlsxError::new("tiling_coverage", msg))?;

        let mut elements = Vec::new();
        let mut y_top = 0.0;
        if let Some(label) = self.block_label(block) {
            let w = est_width(&label, BLOCK_LABEL_PT) + 6.0;
            let id = self.ids.next_id();
            elements.push(text_element(
                id,
                0.0,
                0.0,
                &label,
                BLOCK_LABEL_PT,
                w,
                BLOCK_LABEL_H,
            ));
            y_top = BLOCK_LABEL_H + TILE_ROW_GAP;
        }

        // Column slices side by side, each one's tiles stacked.
        let mut tile_records = Vec::new();
        let mut x = 0.0f32;
        let mut block_h = 0.0f32;
        let mut slice_start = 0;
        while slice_start < tiles.len() {
            let slice = tiles[slice_start].slice;
            let mut slice_end = slice_start;
            while slice_end < tiles.len() && tiles[slice_end].slice == slice {
                slice_end += 1;
            }
            let mut y = y_top;
            let mut slice_w = 0.0f32;
            for t in &tiles[slice_start..slice_end] {
                let table_rows = tile_rows(t, &text_at);
                let (tw, th) = (table_width(&table_rows), ROW_H * table_rows.len() as f32);
                let label = range_label(t);
                let label_id = self.ids.next_id();
                elements.push(text_element(label_id, x, y, &label, LABEL_PT, tw, LABEL_H));
                let table_id = self.ids.next_id();
                elements.push(table_element(
                    table_id.clone(),
                    x,
                    y + LABEL_H,
                    tw,
                    th,
                    table_rows,
                    header,
                ));
                tile_records.push((table_id, t.clone(), label));
                y += LABEL_H + th + TILE_ROW_GAP;
                slice_w = slice_w.max(tw);
            }
            block_h = block_h.max(y - TILE_ROW_GAP - y_top);
            x += slice_w + TILE_GAP;
            slice_start = slice_end;
        }
        let width = (x - TILE_GAP).max(0.0);
        let label_w = self
            .block_label(block)
            .map_or(0.0, |l| est_width(&l, BLOCK_LABEL_PT) + 6.0);
        let item_h = y_top + block_h;
        let link_table = tile_records.first().map(|(id, _, _)| id.clone());
        let tile_count = tile_records.len();
        for (table_id, t, label) in tile_records {
            self.tiles.push(TileRecord {
                element_id: table_id,
                block: index,
                rect,
                slice: t.slice,
                cols: t.cols.clone(),
                header_row: t.header,
                header_primary: t.header_primary,
                data_rows: t.data_rows.clone(),
                label,
            });
        }
        self.items.push(Item {
            x0: self.geometry.col_left_pt(rect.c1 - 1) as f64,
            x1: self.geometry.col_left_pt(rect.c2) as f64,
            y0: self.geometry.row_top_pt(rect.r1 - 1) as f64,
            w: width.max(label_w),
            h: item_h,
            elements,
        });
        // A chart may bind to this block only when its table is the whole block, in one tile, with
        // a header, and every value is a plain number as the grid shows it.
        let numeric = header
            && tile_count == 1
            && rows.len() > 1
            && cols.len() > 1
            && rows.len() == rect.rows() as usize
            && cols.len() == rect.cols() as usize
            && rows[1..].iter().all(|&r| {
                cols[1..].iter().all(|&c| {
                    let t = text_at(r, c);
                    t.is_empty() || parse_number(t).is_some()
                })
            });
        Ok(numeric.then(|| Link {
            table_id: link_table.unwrap_or_default(),
            rect,
        }))
    }

    /// Lays out one chart from its anchor. Hidden points are left out unless the chart is linked.
    fn chart(&mut self, chart: &ChartRead) -> XlsxResult<()> {
        let read = self.read;
        let name = read.entry.name.as_str();
        if let Decision::Visual { reason } = &chart.decision {
            self.visuals.push(VisualRecord {
                name: chart.name.clone(),
                rect_pt: chart.anchor_pt,
                reason: reason.code(),
            });
            return Ok(());
        }
        let spec: &ChartSpec = &chart.spec;
        let Some(word) = spec.kinds.first().and_then(kind_word) else {
            self.visuals.push(VisualRecord {
                name: chart.name.clone(),
                rect_pt: chart.anchor_pt,
                reason: "chart_unsupported_type",
            });
            return Ok(());
        };
        let n = point_count(spec);
        let (keep, hidden) = plot_mask(spec, n, &self.axis, self.include_hidden());

        let link = match &chart.decision {
            Decision::Linked { rect } => self
                .links
                .iter()
                .flatten()
                .find(|l| {
                    l.rect == *rect
                        || Rect {
                            r1: l.rect.r1 + 1,
                            ..l.rect
                        } == *rect
                })
                .filter(|l| hidden == 0 && link_matches(spec, l.rect, name, &self.read.sheet))
                .cloned(),
            _ => None,
        };
        let (text, mode) = match link {
            Some(link) => (
                chart_out::linked(spec, word, &link.table_id, Some(chart.name.as_str())),
                ChartMode::Linked {
                    table: link.table_id.clone(),
                },
            ),
            _ => {
                if matches!(chart.decision, Decision::Linked { .. }) {
                    self.issues.add(
                        "chart_link_unavailable",
                        Severity::Info,
                        Some(name),
                        1,
                        "chart data copied; the range is not one whole numeric table",
                    );
                }
                let indices: Vec<usize> = (0..n).filter(|&i| keep[i]).collect();
                (
                    chart_out::standalone(spec, word, &indices, Some(chart.name.as_str())),
                    ChartMode::Standalone,
                )
            }
        };
        if hidden > 0 {
            self.issues.add(
                "chart_hidden_row_not_plotted",
                Severity::Warn,
                Some(name),
                hidden,
                "hidden rows are omitted from the plot",
            );
        }
        if crate::chart::check(&text).is_err() {
            self.issues.add(
                "chart_rejected",
                Severity::Warn,
                Some(name),
                1,
                "the chart source did not validate; the chart is not placed",
            );
            return Ok(());
        }
        let [x, y, w, h] = chart.anchor_pt;
        let (w, h) = (
            (w as f32 * WORLD_PER_PT).max(120.0),
            (h as f32 * WORLD_PER_PT).max(80.0),
        );
        let id = self.ids.next_id();
        let mut element = Element {
            id: id.clone(),
            kind: "chart".into(),
            w,
            h,
            author: Some(Author::Import),
            chart: Some(ChartData { text, reveal: None }),
            ..Element::default()
        };
        element.style = Style {
            stroke: RULE.into(),
            fill: PAPER.into(),
            ..Style::default()
        };
        self.items.push(Item {
            x0: x,
            x1: x + w as f64 / WORLD_PER_PT as f64,
            y0: y,
            w,
            h,
            elements: vec![element],
        });
        self.charts.push(ChartRecord {
            element_id: id,
            name: chart.name.clone(),
            mode,
            hidden_points: hidden,
        });
        Ok(())
    }

    /// Lays out visible drawing pictures as native image elements and reports unsupported drawing
    /// objects once per sheet instead of dropping them silently.
    fn drawings(&mut self) -> XlsxResult<()> {
        let read = self.read;
        let name = read.entry.name.as_str();
        let mut unsupported = 0u64;
        let mut missing_image = 0u64;
        let mut unreadable = 0u64;
        for obj in &read.drawings {
            if obj.hidden && !self.include_hidden() {
                continue;
            }
            match obj.kind {
                ObjKind::Chart => {}
                ObjKind::Picture => {
                    let Some(target) = &obj.target else {
                        missing_image += 1;
                        continue;
                    };
                    let Some(bytes) = read.media.get(target) else {
                        unreadable += 1;
                        continue;
                    };
                    let Ok((extension, natural)) = crate::assets::sniff(bytes) else {
                        unreadable += 1;
                        continue;
                    };
                    let asset_name = crate::assets::name_for(bytes, extension);
                    if !self.assets.iter().any(|a| a.name == asset_name) {
                        self.assets.push(NativeAsset {
                            name: asset_name.clone(),
                            bytes: bytes.clone(),
                            natural,
                        });
                    }
                    let [px, py, pw, ph] = obj.rect_pt;
                    if ![px, py, pw, ph].iter().all(|v| v.is_finite())
                        || px.abs() > 500_000.0
                        || py.abs() > 500_000.0
                        || !(0.0..=500_000.0).contains(&pw)
                        || !(0.0..=500_000.0).contains(&ph)
                    {
                        unreadable += 1;
                        continue;
                    }
                    let mut w = (pw as f32 * WORLD_PER_PT).max(0.0);
                    let mut h = (ph as f32 * WORLD_PER_PT).max(0.0);
                    if w <= 0.0 || h <= 0.0 {
                        w = natural[0].clamp(1.0, 100_000.0);
                        h = natural[1].clamp(1.0, 100_000.0);
                    }
                    let id = self.ids.next_id();
                    let mut element = Element {
                        id,
                        kind: "image".into(),
                        w,
                        h,
                        author: Some(Author::Import),
                        image: Some(ImageData {
                            asset: asset_name,
                            natural,
                            crop: obj.crop,
                            alt: (!obj.name.is_empty()).then(|| clip(&obj.name, 10_000)),
                            ..ImageData::default()
                        }),
                        ..Element::default()
                    };
                    element.style = Style {
                        stroke: "transparent".into(),
                        fill: "transparent".into(),
                        stroke_width: 0.0,
                        corner_radius: 0.0,
                        ..Style::default()
                    };
                    self.items.push(Item {
                        x0: px,
                        x1: px + pw,
                        y0: py,
                        w,
                        h,
                        elements: vec![element],
                    });
                }
                ObjKind::Shape | ObjKind::Group | ObjKind::Connector | ObjKind::Other => {
                    unsupported += 1;
                }
            }
        }
        if missing_image > 0 {
            self.issues.add(
                "image_missing",
                Severity::Warn,
                Some(name),
                missing_image,
                "a drawing image has no embedded image target",
            );
        }
        if unreadable > 0 {
            self.issues.add(
                "image_unreadable",
                Severity::Warn,
                Some(name),
                unreadable,
                "an embedded drawing image could not be read or is not a supported image",
            );
        }
        if unsupported > 0 {
            self.issues.add(
                "drawing_object_unsupported",
                Severity::Warn,
                Some(name),
                unsupported,
                "drawing shapes and connectors are not imported as native elements",
            );
        }
        Ok(())
    }

    /// Flows the items into bands and places them, under a heading and a background.
    fn assemble(mut self) -> XlsxResult<NativeSection> {
        let read = self.read;
        let name = read.entry.name.clone();
        let mut items = std::mem::take(&mut self.items);
        items.sort_by(|a, b| a.x0.total_cmp(&b.x0).then(a.y0.total_cmp(&b.y0)));
        let mut bands: Vec<Vec<usize>> = Vec::new();
        let mut right = f64::NEG_INFINITY;
        for (i, item) in items.iter().enumerate() {
            if bands.is_empty() || item.x0 >= right {
                bands.push(Vec::new());
                right = item.x1;
            } else {
                right = right.max(item.x1);
            }
            if let Some(band) = bands.last_mut() {
                band.push(i);
            }
        }
        let top = PAD + HEADING_H + GAP;
        let mut cursor = PAD;
        let mut bottom = top;
        let mut placed: Vec<(usize, f32, f32)> = Vec::new();
        for band in &bands {
            let mut members = band.clone();
            members.sort_by(|&a, &b| items[a].y0.total_cmp(&items[b].y0));
            let mut y = top;
            let mut band_w = 0.0f32;
            for &i in &members {
                placed.push((i, cursor, y));
                y += items[i].h + GAP;
                band_w = band_w.max(items[i].w);
            }
            bottom = bottom.max(y - GAP);
            cursor += band_w + BAND_GAP;
        }
        let content_right = if bands.is_empty() {
            PAD
        } else {
            cursor - BAND_GAP
        };
        let heading_w = est_width(&name, HEADING_PT) + 12.0;
        let width = (content_right + PAD).max(heading_w + 2.0 * PAD);
        let height = bottom + PAD;

        let mut elements = Vec::new();
        let bg_id = self.ids.next_id();
        elements.push(Element {
            id: bg_id,
            kind: "rect".into(),
            w: width,
            h: height,
            locked: true,
            author: Some(Author::Import),
            style: Style {
                fill: PAPER.into(),
                stroke: "#ced4da".into(),
                stroke_width: 1.0,
                corner_radius: 0.0,
                ..Style::default()
            },
            ..Element::default()
        });
        let heading_id = self.ids.next_id();
        elements.push(text_element(
            heading_id, PAD, PAD, &name, HEADING_PT, heading_w, HEADING_H,
        ));

        // Each item's records move with it: tiles and charts get their final positions below.
        // Elements are emitted in flow order (bands left to right, items top to bottom within a band).
        let mut offsets: Vec<Option<(f32, f32)>> = vec![None; items.len()];
        for &(i, x, y) in &placed {
            offsets[i] = Some((x, y));
        }
        for (i, x, y) in placed {
            let Some(item) = items.get_mut(i) else {
                continue;
            };
            let _ = offsets[i];
            for mut e in std::mem::take(&mut item.elements) {
                e.x += x;
                e.y += y;
                elements.push(e);
            }
        }
        let mut members: Vec<String> = elements.iter().map(|e| e.id.clone()).collect();
        members.shrink_to_fit();
        let empty = read.section.empty;
        let total_elements = elements.len();
        if self.job.elements.saturating_add(total_elements) > self.opts.limits.max_elements {
            return Err(XlsxError::new(
                "budget_exceeded",
                format!(
                    "converted workbook needs more than {} elements",
                    self.opts.limits.max_elements
                ),
            ));
        }
        self.job.elements += total_elements;

        Ok(NativeSection {
            ordinal: read.entry.ordinal,
            heading: name,
            empty,
            elements,
            members,
            size: [width, height],
            tiles: self.tiles,
            charts: self.charts,
            visuals: self.visuals,
            assets: self.assets,
            stats: read.section.stats.clone(),
            issues: self.issues,
        })
    }
}

/// Whether an inferred block's first visible row reads as a header: every column holds non-empty
/// text. Structured tables always have a header, confirmed by their table part.
fn inferred_header(sheet: &Sheet, rows: &[u32], cols: &[u32]) -> bool {
    if rows.len() < 2 || cols.is_empty() {
        return false;
    }
    let first = rows[0];
    cols.iter().all(|&col| {
        matches!(
            sheet.cells.get(&(first, col)).map(|c| &c.value),
            Some(Value::Text(text)) if !text.is_empty()
        )
    })
}

fn same_rect_area(reference: &RefSpec, sheet: &str, rect: Rect) -> bool {
    matches!(
        reference,
        RefSpec::Area { sheet: other, rect: area }
            if other.eq_ignore_ascii_case(sheet) && *area == rect
    )
}

/// A linked chart must faithfully express the one table it points at: same value columns, headers,
/// categories and cached numeric samples, with no hidden or extra data folded in by the link.
fn link_matches(spec: &ChartSpec, rect: Rect, sheet_name: &str, sheet: &Sheet) -> bool {
    if spec.series.is_empty() || rect.rows() < 2 || rect.cols() < 2 {
        return false;
    }
    if spec.series.len() != (rect.c2 - rect.c1) as usize {
        return false;
    }
    let row_count = (rect.r2 - rect.r1) as usize;
    let cat_rect = Rect {
        r1: rect.r1 + 1,
        c1: rect.c1,
        r2: rect.r2,
        c2: rect.c1,
    };
    for (j, series) in spec.series.iter().enumerate() {
        let col = rect.c1 + 1 + j as u32;
        let val_rect = Rect {
            r1: rect.r1 + 1,
            c1: col,
            r2: rect.r2,
            c2: col,
        };
        if !series
            .val_ref
            .as_ref()
            .is_some_and(|r| same_rect_area(r, sheet_name, val_rect))
        {
            return false;
        }
        if !series
            .cat_ref
            .as_ref()
            .is_some_and(|r| same_rect_area(r, sheet_name, cat_rect))
        {
            return false;
        }
        if let Some(name_ref) = &series.name_ref {
            let name_rect = Rect {
                r1: rect.r1,
                c1: col,
                r2: rect.r1,
                c2: col,
            };
            if !same_rect_area(name_ref, sheet_name, name_rect) {
                return false;
            }
        }
        if series.values.len() != row_count || series.categories.len() != row_count {
            return false;
        }
        let header = cell_text(sheet, rect.r1, col);
        if series.name.as_deref().unwrap_or("") != header {
            return false;
        }
        for (i, row) in (rect.r1 + 1..=rect.r2).enumerate() {
            let raw = cell_text(sheet, row, col);
            let expected = if raw.is_empty() {
                None
            } else {
                parse_number(&raw)
            };
            if series.values[i] != expected {
                return false;
            }
            let category = cell_text(sheet, row, rect.c1);
            if series.categories[i].as_deref().unwrap_or("") != category {
                return false;
            }
        }
    }
    true
}

/// The text a grid cell shows. A formula with no cached result is a marker that names its address.
fn cell_text(sheet: &Sheet, row: u32, col: u32) -> String {
    match sheet.cells.get(&(row, col)) {
        Some(cell) => match cell.value {
            Value::Missing => format!("[no cached value {}]", CellRef { row, col }.a1()),
            _ => cell.display.clone(),
        },
        None => String::new(),
    }
}

/// The rows of one tile as text, header copy first when the tile has one.
fn tile_rows<'a>(t: &Tile, text_at: &dyn Fn(u32, u32) -> &'a str) -> Vec<Vec<String>> {
    let mut out = Vec::with_capacity(t.data_rows.len() + 1);
    if let Some(h) = t.header {
        out.push(t.cols.iter().map(|&c| text_at(h, c).to_owned()).collect());
    }
    for &r in &t.data_rows {
        out.push(t.cols.iter().map(|&c| text_at(r, c).to_owned()).collect());
    }
    out
}

/// The tile's source range as a label, such as `A2:C100`.
fn range_label(t: &Tile) -> String {
    let first_row = t
        .header
        .or_else(|| t.data_rows.first().copied())
        .unwrap_or(1);
    let last_row = t
        .data_rows
        .last()
        .copied()
        .or(t.header)
        .unwrap_or(first_row);
    let first_col = t.cols.first().copied().unwrap_or(1);
    let last_col = t.cols.last().copied().unwrap_or(first_col);
    format!(
        "{}:{}",
        CellRef {
            row: first_row,
            col: first_col
        }
        .a1(),
        CellRef {
            row: last_row,
            col: last_col
        }
        .a1()
    )
}

/// Width estimate for text. Labels are sized from it, and table columns use it too.
fn est_width(text: &str, size: f32) -> f32 {
    text.chars().count() as f32 * size * 0.55
}

/// Table width from its contents, as the text importer sizes columns.
fn table_width(rows: &[Vec<String>]) -> f32 {
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    let total: f32 = (0..cols)
        .map(|c| {
            let widest = rows
                .iter()
                .filter_map(|r| r.get(c))
                .map(|t| est_width(t, CELL_PT))
                .fold(0.0f32, f32::max);
            (widest.min(CELL_MAX) + 2.0 * CELL_PAD).max(MIN_COL)
        })
        .sum();
    total.max(MIN_TABLE)
}

fn text_element(id: String, x: f32, y: f32, text: &str, size: f32, w: f32, h: f32) -> Element {
    let mut e = Element {
        id,
        kind: "text".into(),
        x,
        y,
        w,
        h,
        author: Some(Author::Import),
        label: Some(clip(text, LABEL_BYTES)),
        ..Element::default()
    };
    e.style = Style {
        stroke: INK.into(),
        fill: "transparent".into(),
        stroke_width: 0.0,
        font_size: Some(size),
        align: Some(Align::Left),
        text_color: Some(INK.into()),
        ..Style::default()
    };
    e
}

fn table_element(
    id: String,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    rows: Vec<Vec<String>>,
    header: bool,
) -> Element {
    let mut e = Element {
        id,
        kind: "table".into(),
        x,
        y,
        w,
        h,
        author: Some(Author::Import),
        ..Element::default()
    };
    e.table = Some(TableData {
        rows,
        header,
        row_ids: Vec::new(),
    });
    e.style = Style {
        stroke: RULE.into(),
        fill: PAPER.into(),
        font_size: Some(CELL_PT),
        align: Some(Align::Left),
        text_color: Some(INK.into()),
        ..Style::default()
    };
    e
}

/// The chart keyword for a kind, or `None` for types with no native chart.
fn kind_word(kind: &ChartKind) -> Option<&'static str> {
    Some(match kind {
        ChartKind::Bar => "bar",
        ChartKind::Line => "line",
        ChartKind::Area => "area",
        ChartKind::Pie => "pie",
        ChartKind::Doughnut => "donut",
        ChartKind::Scatter => "scatter",
        ChartKind::Other(_) => return None,
    })
}

/// Points in a chart: the longest category or value run.
fn point_count(spec: &ChartSpec) -> usize {
    spec.series
        .iter()
        .map(|s| s.values.len().max(s.categories.len()))
        .max()
        .unwrap_or(0)
}

/// Which points are plotted, and how many are hidden. Index `i` maps to the row (or column) `i` steps
/// into the first series's value range.
fn plot_mask(spec: &ChartSpec, n: usize, axis: &Axis, include_hidden: bool) -> (Vec<bool>, u64) {
    let mut keep = vec![true; n];
    if !spec.plot_visible_only || include_hidden {
        return (keep, 0);
    }
    let range = spec.series.iter().find_map(|s| match &s.val_ref {
        Some(RefSpec::Area { rect, .. }) => Some(*rect),
        _ => None,
    });
    let Some(rect) = range else {
        return (keep, 0);
    };
    let vertical = rect.cols() == 1;
    let mut hidden = 0u64;
    for (i, k) in keep.iter_mut().enumerate() {
        let idx = i as u32;
        let is_hidden = if vertical {
            let r = rect.r1 + idx;
            r <= rect.r2 && !axis.row_visible(r)
        } else if rect.rows() == 1 {
            let c = rect.c1 + idx;
            c <= rect.c2 && !axis.col_visible(c)
        } else {
            false
        };
        if is_hidden {
            *k = false;
            hidden += 1;
        }
    }
    (keep, hidden)
}

/// Truncates to at most `max` bytes on a character boundary.
fn clip(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_respects_character_boundaries() {
        assert_eq!(clip("abc", 2), "ab");
        assert_eq!(clip("é€", 3), "é");
    }

    #[test]
    fn range_labels_name_the_tile() {
        let t = Tile {
            slice: 0,
            cols: vec![1, 3],
            header: Some(2),
            header_primary: true,
            data_rows: vec![3, 4, 5],
        };
        assert_eq!(range_label(&t), "A2:C5");
    }
}
