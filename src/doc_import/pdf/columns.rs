//! Reading order and paragraphs (D21). Columns are split before paragraphs are merged.
//!
//! Column channels come from narrow lines only, so a full-width heading cannot hide a gutter.
//! Runs that cross a channel are full-width barriers: the buffered column content above them is
//! emitted column by column, then the barrier, then the next band. Paragraphs are merged only
//! within one column when alignment, size and baseline distance agree.

use super::display::RectPt;
use super::text::Run;
use super::font::Family;

/// Lines wider than this fraction of the page are not used to find column gutters.
const NARROW_FRACTION: f64 = 0.5;
/// Paragraph merge: horizontal alignment tolerance in em.
const ALIGN_EM: f64 = 0.75;
/// Paragraph merge: maximum baseline gap as a multiple of the median line pitch.
const PITCH_FACTOR: f64 = 1.6;

#[derive(Debug, Clone, PartialEq)]
pub struct TextBlock {
    /// Lines joined with `\n`, in reading order.
    pub text: String,
    pub lines: Vec<String>,
    pub bbox: RectPt,
    pub size_pt: f64,
    pub bold: bool,
    pub italic: bool,
    pub family: Family,
    pub fill: [u8; 3],
    /// Earliest paint order of the runs in this block.
    pub order: u32,
    /// Zero-based column index within the page, from left to right.
    pub column: u32,
    /// Baseline is rotated (not horizontal); such runs are never merged.
    pub rotated: bool,
    /// Baseline angle in degrees clockwise in display space (0 for horizontal text).
    pub angle_deg: f32,
    /// Extent of the unrotated text box along the baseline and across it, in points.
    pub unrotated: [f64; 2],
    pub rtl: bool,
    pub clip_partial: bool,
    pub glyphs: u32,
    /// Zero-based reading-order index across the whole page.
    pub reading_order: u32,
}

/// Turns runs into ordered text blocks. `obstacles` are image and thick-rule boxes.
pub fn order_blocks(runs: Vec<Run>, page_w: f64, obstacles: &[RectPt]) -> Vec<TextBlock> {
    let narrow_limit = NARROW_FRACTION * page_w;
    let mut spans: Vec<(f64, f64)> = Vec::new();
    for r in runs.iter().filter(|r| r.is_horizontal()) {
        if r.bbox[2] - r.bbox[0] <= narrow_limit {
            spans.push((r.bbox[0], r.bbox[2]));
        }
    }
    for o in obstacles.iter().filter(|o| o[2] - o[0] <= narrow_limit) {
        spans.push((o[0], o[2]));
    }
    let channels = find_channels(&spans, &runs, narrow_limit);

    let column_of = |r: &Run| -> u32 {
        let cx = (r.bbox[0] + r.bbox[2]) / 2.0;
        channels.iter().filter(|c| c.1 <= cx).count() as u32
    };
    let spanning = |r: &Run| -> bool {
        !r.is_horizontal() || channels.iter().any(|c| r.bbox[0] < c.0 - 0.5 && r.bbox[2] > c.1 + 0.5)
    };

    let mut sorted: Vec<&Run> = runs.iter().collect();
    sorted.sort_by(|a, b| a.bbox[1].total_cmp(&b.bbox[1]).then(a.bbox[0].total_cmp(&b.bbox[0])).then(a.order.cmp(&b.order)));

    let mut blocks: Vec<TextBlock> = Vec::new();
    let mut band: Vec<&Run> = Vec::new();
    for r in sorted {
        if spanning(r) {
            flush(&mut band, &column_of, &mut blocks);
            blocks.push(single(r, 0, true));
        } else {
            band.push(r);
        }
    }
    flush(&mut band, &column_of, &mut blocks);
    for (i, b) in blocks.iter_mut().enumerate() {
        b.reading_order = i as u32;
    }
    blocks
}

/// Column-major order inside one band, then paragraph merging per column.
fn flush(band: &mut Vec<&Run>, column_of: &dyn Fn(&Run) -> u32, out: &mut Vec<TextBlock>) {
    if band.is_empty() {
        return;
    }
    let mut items: Vec<(u32, &Run)> = band.iter().map(|r| (column_of(r), *r)).collect();
    items.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.bbox[1].total_cmp(&b.1.bbox[1])).then(a.1.bbox[0].total_cmp(&b.1.bbox[0])));
    band.clear();

    // Line pitch per column: median of positive baseline steps between consecutive runs.
    let mut steps: Vec<f64> = Vec::new();
    for w in items.windows(2) {
        if w[0].0 == w[1].0 {
            let d = w[1].1.baseline - w[0].1.baseline;
            if d > 0.0 && d < 4.0 * w[0].1.size.max(1.0) {
                steps.push(d);
            }
        }
    }
    steps.sort_by(|a, b| a.total_cmp(b));
    let median_step = steps.get(steps.len() / 2).copied();

    let mut current: Option<(u32, Vec<&Run>)> = None;
    for (col, r) in items {
        let merge = match current.as_ref() {
            Some((c, members)) if *c == col && r.is_horizontal() => {
                let prev = members.last().copied();
                prev.is_some_and(|p| can_merge(p, r, median_step))
            }
            _ => false,
        };
        if merge {
            if let Some((_, members)) = current.as_mut() {
                members.push(r);
            }
        } else {
            if let Some((c, members)) = current.take() {
                out.push(group_block(c, &members));
            }
            current = Some((col, vec![r]));
        }
    }
    if let Some((c, members)) = current.take() {
        out.push(group_block(c, &members));
    }
}

fn can_merge(a: &Run, b: &Run, median_step: Option<f64>) -> bool {
    let delta = b.baseline - a.baseline;
    if delta <= 0.0 {
        return false;
    }
    let pitch = median_step.unwrap_or(1.2 * a.size.max(1.0));
    let aligned = (a.bbox[0] - b.bbox[0]).abs() <= ALIGN_EM * a.size.max(1.0);
    let similar = (a.size / b.size.max(1e-6)).clamp(0.0, 1e6);
    aligned && similar > 0.85 && similar < 1.15 && delta <= PITCH_FACTOR * pitch && b.is_horizontal()
}

fn group_block(column: u32, members: &[&Run]) -> TextBlock {
    let mut b = single(members[0], column, false);
    for m in members.iter().skip(1) {
        b.lines.push(m.text.clone());
        b.bbox = [b.bbox[0].min(m.bbox[0]), b.bbox[1].min(m.bbox[1]), b.bbox[2].max(m.bbox[2]), b.bbox[3].max(m.bbox[3])];
        b.glyphs += m.glyphs;
        b.order = b.order.min(m.order);
        b.rtl |= m.rtl();
        b.clip_partial |= m.flags & super::text::FLAG_CLIP_PARTIAL != 0;
    }
    b.text = b.lines.join("\n");
    b.unrotated = [b.bbox[2] - b.bbox[0], b.bbox[3] - b.bbox[1]];
    b
}

fn single(r: &Run, column: u32, _full_width: bool) -> TextBlock {
    TextBlock {
        text: r.text.clone(),
        lines: vec![r.text.clone()],
        bbox: r.bbox,
        size_pt: r.size,
        bold: r.bold,
        italic: r.italic,
        family: r.family,
        fill: r.fill,
        order: r.order,
        column,
        rotated: !r.is_horizontal(),
        angle_deg: if r.is_horizontal() {
            0.0
        } else {
            r.dir[1].atan2(r.dir[0]).to_degrees() as f32
        },
        unrotated: [r.along, r.across],
        rtl: r.rtl(),
        clip_partial: r.flags & super::text::FLAG_CLIP_PARTIAL != 0,
        glyphs: r.glyphs,
        reading_order: 0,
    }
}

/// Gutters between narrow content. A gap counts only if both sides hold at least two lines.
///
/// `spans` holds the x-extents of narrow horizontal runs and narrow obstacles; `runs` supplies
/// the sizes for the minimum gutter width.
fn find_channels(spans: &[(f64, f64)], runs: &[Run], _narrow_limit: f64) -> Vec<(f64, f64)> {
    if spans.is_empty() {
        return Vec::new();
    }
    let mut sorted = spans.to_vec();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut union: Vec<(f64, f64)> = Vec::new();
    for (a, b) in sorted {
        match union.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => union.push((a, b)),
        }
    }
    let mut sizes: Vec<f64> = runs.iter().map(|r| r.size).collect();
    sizes.sort_by(|a, b| a.total_cmp(b));
    let median = sizes.get(sizes.len() / 2).copied().unwrap_or(10.0);
    let min_gap = (0.75 * median).max(6.0);
    // Only narrow horizontal lines count toward either side of a gutter.
    let lines: Vec<(f64, f64)> = runs.iter().filter(|r| r.is_horizontal()).map(|r| (r.bbox[0], r.bbox[2])).collect();

    let mut channels = Vec::new();
    for w in union.windows(2) {
        let (g0, g1) = (w[0].1, w[1].0);
        if g1 - g0 < min_gap {
            continue;
        }
        let left = lines.iter().filter(|l| l.1 <= g0 + 0.5 && l.1 - l.0 <= _narrow_limit).count();
        let right = lines.iter().filter(|l| l.0 >= g1 - 0.5 && l.1 - l.0 <= _narrow_limit).count();
        if left >= 2 && right >= 2 {
            channels.push((g0, g1));
        }
    }
    channels
}
