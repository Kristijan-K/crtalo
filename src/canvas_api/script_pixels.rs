//! `canvas.pixels({crop})`: statistics of a picture the host renders, without the picture
//! (docs/next/script-workspaces.md section 5). The host renders the crop exactly as `look` would,
//! at a capped size, and this module measures it: ink coverage and bounds, the dominant colours,
//! the largest blank areas and the contrast of the ink against the paper. No image reaches the answer.
//!
//! The paper is the most common opaque colour of the picture; everything that differs from it by more
//! than a few steps in some channel is ink. Colours are bucketed to five bits a channel, so the
//! numbers do not move with antialiasing.

use super::look::{self, CropSpec, Frame};
use super::{Draft, Host, LookRequest};
use image::RgbaImage;
use serde_json::{Value, json};
use std::collections::HashMap;

/// The long side of the rendered crop when the call names none.
const DEFAULT_PX: u32 = 640;
/// The most the long side may be: the statistics do not need more, and the render must stay quick.
const MAX_PX: u32 = 1_200;
/// Cells along the long side of the grid the blank areas are found on.
const GRID: u32 = 64;
/// How far one channel may differ from the paper and still count as paper.
const INK_TOLERANCE: i32 = 24;
/// The most colours reported.
const TOP_COLOURS: usize = 6;
/// The most blank areas reported.
const TOP_BLANK: usize = 3;
/// A colour is reported for contrast only when at least this share of the picture has it.
const CONTRAST_SHARE: f64 = 0.01;
/// The smallest blank area reported, in grid cells.
const MIN_BLANK_CELLS: usize = 4;

/// `canvas.pixels({crop, max_px?})`: renders the crop through the host and measures it.
pub(super) fn pixels(draft: &Draft, host: &mut dyn Host, args: &Value) -> Result<Value, String> {
    let spec = match args.get("crop") {
        None | Some(Value::Null) => CropSpec::parse(&json!("drawing"))?,
        Some(value) => CropSpec::parse(value)?,
    };
    let target = look::crop_target(&draft.document, draft.canvas, &spec)?;
    let max = match args.get("max_px") {
        None | Some(Value::Null) => DEFAULT_PX,
        Some(value) => value
            .as_u64()
            .ok_or("pixels: max_px must be a whole number")? as u32,
    }
    .clamp(64, MAX_PX);
    let frame = look::frame(target, None, max);
    let png = host.look(&LookRequest {
        document: &draft.document,
        assets: &draft.assets,
        frame,
        dark: draft.dark,
        paper: draft.paper.clone(),
        grid: false,
        only: Vec::new(),
    })?;
    let (image, _) = look::decode(&png)?;
    Ok(analyse(&image, frame))
}

/// The count and channel sums of one colour bucket.
#[derive(Default, Clone, Copy)]
struct Bucket {
    count: usize,
    sum: [u64; 3],
}

impl Bucket {
    fn average(&self) -> [u8; 3] {
        let n = self.count.max(1) as u64;
        self.sum.map(|s| ((s + n / 2) / n).min(255) as u8)
    }
}

/// Five bits a channel: the bucket of an opaque pixel.
fn bucket_key(p: &[u8]) -> u32 {
    (u32::from(p[0] >> 3) << 10) | (u32::from(p[1] >> 3) << 5) | u32::from(p[2] >> 3)
}

fn hex(rgb: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])
}

fn differs(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter()
        .zip(b.iter())
        .any(|(x, y)| (i32::from(*x) - i32::from(*y)).abs() > INK_TOLERANCE)
}

/// The statistics of a rendered picture, measured against its own paper colour.
pub(super) fn analyse(image: &RgbaImage, frame: Frame) -> Value {
    let (w, h) = image.dimensions();
    let total = (w as usize) * (h as usize);
    let cell = w.max(h).div_ceil(GRID).max(1);
    let (cols, rows) = (w.div_ceil(cell) as usize, h.div_ceil(cell) as usize);

    // Pass one: the colours. The most common one is the paper.
    let mut buckets: HashMap<u32, Bucket> = HashMap::new();
    for p in image.pixels() {
        if p[3] < 128 {
            continue;
        }
        let bucket = buckets.entry(bucket_key(&p.0)).or_default();
        bucket.count += 1;
        for (channel, value) in bucket.sum.iter_mut().zip(p.0.iter()) {
            *channel += u64::from(*value);
        }
    }
    let mut ranked: Vec<(u32, Bucket)> = buckets.into_iter().collect();
    ranked.sort_by(|a, b| b.1.count.cmp(&a.1.count).then(a.0.cmp(&b.0)));
    let paper = ranked.first().map_or([255, 255, 255], |(_, b)| b.average());

    // Pass two: the ink pixels, their bounds and the grid of occupied cells.
    let mut occupied = vec![false; cols * rows];
    let mut ink = 0usize;
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (u32::MAX, u32::MAX, 0u32, 0u32);
    for (x, y, p) in image.enumerate_pixels() {
        if p[3] < 128 || !differs(p.0[..3].try_into().unwrap_or([0; 3]), paper) {
            continue;
        }
        ink += 1;
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
        occupied[(y / cell) as usize * cols + (x / cell) as usize] = true;
    }

    let share = |n: usize| {
        if total == 0 {
            0.0
        } else {
            n as f64 / total as f64
        }
    };
    let colours: Vec<Value> = ranked
        .iter()
        .take(TOP_COLOURS)
        .map(|(_, bucket)| {
            let rgb = bucket.average();
            let role = if differs(rgb, paper) { "ink" } else { "paper" };
            json!({"hex": hex(rgb), "share": round3(share(bucket.count)), "role": role})
        })
        .collect();

    let paper_luminance = luminance(paper);
    let mut contrast: Vec<(String, f64)> = ranked
        .iter()
        .map(|(_, b)| (b.average(), b.count))
        .filter(|(rgb, count)| differs(*rgb, paper) && share(*count) >= CONTRAST_SHARE)
        .take(3)
        .map(|(rgb, _)| (hex(rgb), contrast_ratio(paper_luminance, luminance(rgb))))
        .collect();
    contrast.sort_by(|a, b| a.1.total_cmp(&b.1));
    let min_contrast = contrast.first().map(|(_, ratio)| round2(*ratio));

    let blank_cells = occupied.iter().filter(|o| !**o).count();
    let blank = blank_areas(&mut occupied, cols, rows)
        .into_iter()
        .map(|(col, row, bw, bh)| {
            let (x0, y0) = (col * cell, row * cell);
            let (x1, y1) = (
                (x0 + bw as u32 * cell).min(w),
                (y0 + bh as u32 * cell).min(h),
            );
            world_rect(
                frame,
                [x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32],
            )
        })
        .collect::<Vec<_>>();

    let ink_bounds = (ink > 0).then(|| {
        world_rect(
            frame,
            [
                min_x as f32,
                min_y as f32,
                (max_x - min_x + 1) as f32,
                (max_y - min_y + 1) as f32,
            ],
        )
    });
    json!({
        "world": world_list(frame.world),
        "pixels": [w, h],
        "scale": round3(f64::from(frame.scale)),
        "empty": ink == 0,
        "coverage": round3(share(ink)),
        "ink_bounds": ink_bounds,
        "colours": colours,
        "blank": blank,
        "blank_share": round3(if cols * rows == 0 { 0.0 } else { blank_cells as f64 / (cols * rows) as f64 }),
        "contrast": contrast.iter().map(|(c, r)| json!({"hex": c, "ratio": round2(*r)})).collect::<Vec<_>>(),
        "min_contrast": min_contrast,
    })
}

/// Up to `TOP_BLANK` largest empty rectangles of the grid, found one after another; each one is
/// then taken, so the next is elsewhere. Returned as (column, row, columns, rows) in cells.
fn blank_areas(occupied: &mut [bool], cols: usize, rows: usize) -> Vec<(u32, u32, usize, usize)> {
    let mut found = Vec::new();
    for _ in 0..TOP_BLANK {
        let Some((col, row, bw, bh)) = largest_empty(occupied, cols, rows) else {
            break;
        };
        if bw * bh < MIN_BLANK_CELLS {
            break;
        }
        for r in row..row + bh {
            for c in col..col + bw {
                occupied[r * cols + c] = true;
            }
        }
        found.push((col as u32, row as u32, bw, bh));
    }
    found
}

/// The largest rectangle of unoccupied cells, by the histogram method: per row, the stack of bar
/// heights gives the widest rectangle ending on that row. Ties keep the first one found.
fn largest_empty(
    occupied: &[bool],
    cols: usize,
    rows: usize,
) -> Option<(usize, usize, usize, usize)> {
    let mut heights = vec![0usize; cols];
    let mut best: Option<(usize, usize, usize, usize)> = None;
    for row in 0..rows {
        for col in 0..cols {
            heights[col] = if occupied[row * cols + col] {
                0
            } else {
                heights[col] + 1
            };
        }
        // Stack of (start column, height) bars, lowest on the way out.
        let mut stack: Vec<(usize, usize)> = Vec::new();
        // One extra bar of height 0 at the end empties the stack.
        for (col, height) in heights
            .iter()
            .copied()
            .chain(std::iter::once(0))
            .enumerate()
        {
            let mut start = col;
            while let Some(&(from, bar)) = stack.last() {
                if bar < height {
                    break;
                }
                stack.pop();
                let width = col - from;
                let area = width * bar;
                if area > 0 && best.is_none_or(|(_, _, bw, bh)| area > bw * bh) {
                    // The rectangle spans `bar` rows up from this row.
                    best = Some((from, row + 1 - bar, width, bar));
                }
                start = from;
            }
            if height > 0 {
                stack.push((start, height));
            }
        }
    }
    best
}

fn world_rect(frame: Frame, px: [f32; 4]) -> [f64; 4] {
    let s = f64::from(frame.scale);
    [
        round2(f64::from(frame.world[0]) + f64::from(px[0]) / s),
        round2(f64::from(frame.world[1]) + f64::from(px[1]) / s),
        round2(f64::from(px[2]) / s),
        round2(f64::from(px[3]) / s),
    ]
}

fn world_list(world: [f32; 4]) -> [f64; 4] {
    world.map(|n| round2(f64::from(n)))
}

/// WCAG relative luminance of an sRGB colour.
fn luminance(rgb: [u8; 3]) -> f64 {
    let channel = |v: u8| {
        let c = f64::from(v) / 255.0;
        if c <= 0.03928 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(rgb[0]) + 0.7152 * channel(rgb[1]) + 0.0722 * channel(rgb[2])
}

/// WCAG contrast ratio between two relative luminances, from 1 to 21.
fn contrast_ratio(a: f64, b: f64) -> f64 {
    let (light, dark) = if a > b { (a, b) } else { (b, a) };
    (light + 0.05) / (dark + 0.05)
}

fn round2(n: f64) -> f64 {
    (n * 100.0).round() / 100.0
}

fn round3(n: f64) -> f64 {
    (n * 1000.0).round() / 1000.0
}

#[cfg(test)]
#[path = "script_pixels_tests.rs"]
mod tests;
