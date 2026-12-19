//! CPU pixel effects for obscured picture regions (blur and pixelate). One pure module, no Rune, no
//! I/O: the window, PNG, MP4/GIF and SVG/PDF exports all draw the same processed pixels.
use crate::scene::{Obscure, ObscureKind};
use image::{Rgba, RgbaImage};

/// Applies every obscure region, in order, to a picture's own pixels (before redaction and crop).
pub fn apply(picture: &mut RgbaImage, natural: [f32; 2], regions: &[Obscure]) {
    if regions.is_empty() {
        return;
    }
    let (w, h) = picture.dimensions();
    if w == 0 || h == 0 {
        return;
    }
    let seed = regions_hash(regions);
    for (index, region) in regions.iter().enumerate() {
        let [x0, y0, x1, y1] = region_pixels(region.rect, w, h);
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        let px = strength_pixels(region.strength, natural, w, h);
        match region.kind {
            ObscureKind::Pixelate => pixelate(picture, [x0, y0, x1, y1], px),
            ObscureKind::Blur => blur(picture, [x0, y0, x1, y1], px, seed, index),
        }
    }
}

/// The pixels a region covers, as `[x0, y0, x1, y1)` on a picture of `width` by `height` pixels.
/// The start is floored and the end ceiled, so every pixel the region touches is covered, and the
/// rectangle stays inside the picture. The same span as redactions.
pub fn region_pixels(rect: [f32; 4], width: u32, height: u32) -> [u32; 4] {
    let [x, y, w, h] = rect;
    let (x0, x1) = pixel_span(x, w, width);
    let (y0, y1) = pixel_span(y, h, height);
    [x0, y0, x1, y1]
}

/// A span of `length` starting at `start`, both fractions of `side` pixels, as whole pixels
/// `from..to` inside `0..=side`. Written with `max` and `min` so that a NaN becomes an edge.
pub(crate) fn pixel_span(start: f32, length: f32, side: u32) -> (u32, u32) {
    let side = side as f32;
    let from = (start * side).floor().max(0.0).min(side);
    let to = ((start + length) * side).ceil().max(from).min(side);
    (from as u32, to as u32)
}

/// The pixel side (block side or blur radius) a strength gives on this raster. Strength is a
/// fraction of the picture's longer natural side, scaled to the raster's longer side, rounded and
/// at least 2 px.
fn strength_pixels(strength: f32, natural: [f32; 2], width: u32, height: u32) -> u32 {
    let natural_side = natural[0].max(natural[1]);
    let raster_side = width.max(height) as f32;
    if !(strength.is_finite() && natural_side.is_finite() && natural_side > 0.0) {
        return 2;
    }
    let px = strength * natural_side * (raster_side / natural_side);
    px.round().max(2.0) as u32
}

/// A stable hash of the regions for cache keys and the blur's fixed-seed dither.
pub fn regions_hash(regions: &[Obscure]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |value: u64| {
        hash ^= value;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    };
    feed(regions.len() as u64);
    for region in regions {
        feed(region.kind as u64);
        for value in region.rect {
            feed(value.to_bits() as u64);
        }
        feed(region.strength.to_bits() as u64);
    }
    hash
}

/// Replaces each block with the alpha-weighted mean of its pixels. The grid is anchored at the
/// region's top-left pixel and blocks are clipped to the region.
fn pixelate(picture: &mut RgbaImage, [x0, y0, x1, y1]: [u32; 4], block: u32) {
    let block = block.max(1);
    let mut y = y0;
    while y < y1 {
        let by = (y + block).min(y1);
        let mut x = x0;
        while x < x1 {
            let bx = (x + block).min(x1);
            let mut alpha_sum: u64 = 0;
            let mut sums = [0u64; 3];
            for py in y..by {
                for px in x..bx {
                    let pixel = picture.get_pixel(px, py).0;
                    let alpha = pixel[3] as u64;
                    alpha_sum += alpha;
                    for channel in 0..3 {
                        sums[channel] += pixel[channel] as u64 * alpha;
                    }
                }
            }
            let count = (bx - x) as u64 * (by - y) as u64;
            let alpha = ((alpha_sum + count / 2) / count) as u8;
            let mut out = [0u8; 4];
            for channel in 0..3 {
                out[channel] = (sums[channel] + alpha_sum / 2)
                    .checked_div(alpha_sum)
                    .unwrap_or(0) as u8;
            }
            out[3] = alpha;
            for py in y..by {
                for px in x..bx {
                    picture.put_pixel(px, py, Rgba(out));
                }
            }
            x = bx;
        }
        y = by;
    }
}

/// Three passes of a separable box blur with radius `radius`, sampling only inside the region
/// (clamped to its edge), then a fixed-seed dither of ±1 per channel.
fn blur(picture: &mut RgbaImage, [x0, y0, x1, y1]: [u32; 4], radius: u32, seed: u64, index: usize) {
    let rw = (x1 - x0) as usize;
    let rh = (y1 - y0) as usize;
    if rw == 0 || rh == 0 {
        return;
    }
    let r = radius as usize;
    let win = (2 * r + 1) as u64;
    let mut line = vec![[0u8; 4]; rw.max(rh)];
    for _pass in 0..3 {
        // Horizontal pass: each row is copied so the result can be written in place.
        for y in y0..y1 {
            let row = &mut line[..rw];
            for (i, cell) in row.iter_mut().enumerate() {
                *cell = picture.get_pixel(x0 + i as u32, y).0;
            }
            let mut sums = [0u64; 4];
            for k in -(r as isize)..=(r as isize) {
                let at = k.clamp(0, rw as isize - 1) as usize;
                for channel in 0..4 {
                    sums[channel] += row[at][channel] as u64;
                }
            }
            for i in 0..rw {
                let out = [
                    ((sums[0] + win / 2) / win) as u8,
                    ((sums[1] + win / 2) / win) as u8,
                    ((sums[2] + win / 2) / win) as u8,
                    ((sums[3] + win / 2) / win) as u8,
                ];
                picture.put_pixel(x0 + i as u32, y, Rgba(out));
                let remove = (i as isize - r as isize).clamp(0, rw as isize - 1) as usize;
                let add = (i as isize + r as isize + 1).clamp(0, rw as isize - 1) as usize;
                for channel in 0..4 {
                    sums[channel] =
                        sums[channel] - row[remove][channel] as u64 + row[add][channel] as u64;
                }
            }
        }
        // Vertical pass: each column is copied so the result can be written in place.
        for x in x0..x1 {
            let column = &mut line[..rh];
            for (i, cell) in column.iter_mut().enumerate() {
                *cell = picture.get_pixel(x, y0 + i as u32).0;
            }
            let mut sums = [0u64; 4];
            for k in -(r as isize)..=(r as isize) {
                let at = k.clamp(0, rh as isize - 1) as usize;
                for channel in 0..4 {
                    sums[channel] += column[at][channel] as u64;
                }
            }
            for i in 0..rh {
                let out = [
                    ((sums[0] + win / 2) / win) as u8,
                    ((sums[1] + win / 2) / win) as u8,
                    ((sums[2] + win / 2) / win) as u8,
                    ((sums[3] + win / 2) / win) as u8,
                ];
                picture.put_pixel(x, y0 + i as u32, Rgba(out));
                let remove = (i as isize - r as isize).clamp(0, rh as isize - 1) as usize;
                let add = (i as isize + r as isize + 1).clamp(0, rh as isize - 1) as usize;
                for channel in 0..4 {
                    sums[channel] = sums[channel] - column[remove][channel] as u64
                        + column[add][channel] as u64;
                }
            }
        }
    }
    // A fixed-seed dither of ±1 per channel defeats exact-match deconvolution. Deterministic from
    // the regions' hash, the region index and the pixel's index.
    let width = picture.width() as u64;
    for y in y0..y1 {
        for x in x0..x1 {
            let mut pixel = *picture.get_pixel(x, y);
            let pixel_index = y as u64 * width + x as u64;
            for (channel, value) in pixel.0.iter_mut().enumerate() {
                let bits = splitmix(
                    seed ^ (index as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
                        ^ pixel_index.rotate_left(17)
                        ^ (channel as u64).wrapping_mul(0xbf58_476d_1ce4_e5b9),
                );
                let delta = (bits % 3) as i32 - 1;
                *value = (*value as i32 + delta).clamp(0, 255) as u8;
            }
            picture.put_pixel(x, y, pixel);
        }
    }
}

fn splitmix(mut value: u64) -> u64 {
    value = value.wrapping_add(0x9e37_79b9_7f4a_7c15);
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^ (value >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Obscure;

    fn obscure(rect: [f32; 4], kind: ObscureKind, strength: f32) -> Obscure {
        Obscure {
            rect,
            kind,
            strength,
        }
    }

    #[test]
    fn pixelate_blocks_are_the_mean_of_their_pixels() {
        let mut picture = RgbaImage::from_pixel(100, 100, Rgba([0, 0, 0, 255]));
        // A 4 by 4 block of varying opaque colours, with a transparent pixel: the mean is
        // alpha-weighted so the transparent black does not darken the colour.
        for y in 0..4 {
            for x in 0..4 {
                let pixel = if (x, y) == (3, 3) {
                    Rgba([0, 0, 0, 0])
                } else {
                    Rgba([200, 100, 50, 255])
                };
                picture.put_pixel(10 + x, 20 + y, pixel);
            }
        }
        let original = picture.clone();
        let region = obscure([0.10, 0.20, 0.04, 0.04], ObscureKind::Pixelate, 0.04);
        // 0.04 of the 100 px natural side is a 4 px block.
        apply(&mut picture, [100.0, 100.0], &[region]);
        let expected_rgb = [200, 100, 50];
        let expected_alpha = ((255u64 * 15 + 8) / 16) as u8;
        for y in 20..24 {
            for x in 10..14 {
                let got = picture.get_pixel(x, y).0;
                assert_eq!(got[3], expected_alpha, "alpha at ({x}, {y})");
                for channel in 0..3 {
                    assert!(
                        got[channel].abs_diff(expected_rgb[channel]) <= 1,
                        "pixel ({x}, {y}) = {got:?}, expected mean {expected_rgb:?} with alpha {expected_alpha}"
                    );
                }
                // Mean does not go dark from the transparent pixel.
                assert!(got[0] >= 200, "alpha-weighted colour was darkened: {got:?}");
            }
        }
        // Pixels outside the region are untouched.
        for y in 0..100 {
            for x in 0..100 {
                if !(10..14).contains(&x) || !(20..24).contains(&y) {
                    assert_eq!(
                        picture.get_pixel(x, y),
                        original.get_pixel(x, y),
                        "outside ({x}, {y}) changed"
                    );
                }
            }
        }
    }

    #[test]
    fn pixelate_never_changes_pixels_outside_the_region() {
        let mut picture = RgbaImage::from_fn(64, 48, |x, y| {
            Rgba([(x * 4) as u8, (y * 5) as u8, ((x + y) * 3) as u8, 255])
        });
        let original = picture.clone();
        let region = obscure([0.25, 0.25, 0.5, 0.5], ObscureKind::Pixelate, 0.03);
        let [x0, y0, x1, y1] = region_pixels(region.rect, 64, 48);
        apply(&mut picture, [64.0, 48.0], std::slice::from_ref(&region));
        let mut changed = false;
        for y in 0..48 {
            for x in 0..64 {
                let inside = (x0..x1).contains(&x) && (y0..y1).contains(&y);
                if !inside {
                    assert_eq!(
                        picture.get_pixel(x, y),
                        original.get_pixel(x, y),
                        "outside ({x}, {y}) changed"
                    );
                } else if picture.get_pixel(x, y) != original.get_pixel(x, y) {
                    changed = true;
                }
            }
        }
        assert!(changed, "the region's own pixels were not processed");
    }

    #[test]
    fn blur_never_reads_outside_the_region() {
        let mut picture = RgbaImage::from_pixel(40, 40, Rgba([255, 255, 255, 255]));
        // A red stripe immediately outside the region (and on every side) must not bleed in.
        for x in 0..40 {
            picture.put_pixel(x, 9, Rgba([255, 0, 0, 255]));
            picture.put_pixel(x, 31, Rgba([255, 0, 0, 255]));
        }
        for y in 0..40 {
            picture.put_pixel(9, y, Rgba([255, 0, 0, 255]));
            picture.put_pixel(31, y, Rgba([255, 0, 0, 255]));
        }
        let region = obscure(
            [10.0 / 40.0, 10.0 / 40.0, 20.0 / 40.0, 20.0 / 40.0],
            ObscureKind::Blur,
            0.05,
        );
        let [x0, y0, x1, y1] = region_pixels(region.rect, 40, 40);
        apply(&mut picture, [40.0, 40.0], std::slice::from_ref(&region));
        for y in y0..y1 {
            for x in x0..x1 {
                let pixel = picture.get_pixel(x, y).0;
                assert!(
                    pixel[0].abs_diff(pixel[1]) <= 1 && pixel[1].abs_diff(pixel[2]) <= 1,
                    "red from outside the region reached ({x}, {y}): {pixel:?}"
                );
                assert!(pixel[1] >= 253, "outside dark/red drained it: {pixel:?}");
            }
        }
    }

    fn glyph(ch: char) -> [&'static str; 7] {
        match ch {
            'S' => [
                "01111", "10000", "10000", "01110", "00001", "00001", "11110",
            ],
            'E' => [
                "11111", "10000", "10000", "11110", "10000", "10000", "11111",
            ],
            'C' => [
                "01111", "10000", "10000", "10000", "10000", "10000", "01111",
            ],
            'R' => [
                "11110", "10001", "10001", "11110", "10100", "10010", "10001",
            ],
            'T' => [
                "11111", "00100", "00100", "00100", "00100", "00100", "00100",
            ],
            _ => ["00000"; 7],
        }
    }

    /// Sobel edge energy (sum of absolute gradients) over a box, both channels combined.
    fn edge_energy(picture: &RgbaImage, [x0, y0, x1, y1]: [u32; 4]) -> f64 {
        let gray = |x: u32, y: u32| -> f64 {
            let p = picture.get_pixel(x, y).0;
            0.299 * p[0] as f64 + 0.587 * p[1] as f64 + 0.114 * p[2] as f64
        };
        let mut energy = 0.0;
        for y in y0 + 1..y1 - 1 {
            for x in x0 + 1..x1 - 1 {
                let gx = gray(x + 1, y - 1) + 2.0 * gray(x + 1, y) + gray(x + 1, y + 1)
                    - gray(x - 1, y - 1)
                    - 2.0 * gray(x - 1, y)
                    - gray(x - 1, y + 1);
                let gy = gray(x - 1, y + 1) + 2.0 * gray(x, y + 1) + gray(x + 1, y + 1)
                    - gray(x - 1, y - 1)
                    - 2.0 * gray(x, y - 1)
                    - gray(x + 1, y - 1);
                energy += gx.abs() + gy.abs();
            }
        }
        energy
    }

    #[test]
    fn blur_of_high_contrast_text_reduces_edge_energy_below_threshold() {
        let mut picture = RgbaImage::from_pixel(200, 40, Rgba([255, 255, 255, 255]));
        let text = "SECRET";
        let (scale, left, top) = (4u32, 12u32, 4u32);
        for (index, ch) in text.chars().enumerate() {
            let rows = glyph(ch);
            for (gy, row) in rows.iter().enumerate() {
                for (gx, cell) in row.bytes().enumerate() {
                    if cell == b'1' {
                        for dy in 0..scale {
                            for dx in 0..scale {
                                let x = left + (index as u32 * 6 + gx as u32) * scale + dx;
                                let y = top + gy as u32 * scale + dy;
                                picture.put_pixel(x, y, Rgba([0, 0, 0, 255]));
                            }
                        }
                    }
                }
            }
        }
        let region = obscure([0.05, 0.08, 0.8, 0.78], ObscureKind::Blur, 0.03);
        let [x0, y0, x1, y1] = region_pixels(region.rect, 200, 40);
        let before = edge_energy(&picture, [x0, y0, x1, y1]);
        apply(&mut picture, [200.0, 40.0], &[region]);
        let after = edge_energy(&picture, [x0, y0, x1, y1]);
        assert!(before > 1000.0, "the fixture has edge energy: {before}");
        assert!(
            after <= before * 0.1,
            "edge energy dropped only from {before} to {after}"
        );
    }

    #[test]
    fn strength_is_relative_to_the_natural_size() {
        // The same fraction on a 1000 px and a 2000 px picture: 15 px and 30 px.
        let small = strength_pixels(0.015, [1000.0, 500.0], 1000, 500);
        let large = strength_pixels(0.015, [2000.0, 1000.0], 2000, 1000);
        assert_eq!(small, 15);
        assert_eq!(large, 30);
        assert_eq!(large, small * 2);
        // The raster scale is relative to the natural size, so an SVG rasterized at 2x keeps the
        // same look: strength 0.015 of 2000 px is 30 px on the raster as well.
        assert_eq!(strength_pixels(0.015, [1000.0, 500.0], 2000, 1000), 30);
        // At least 2 px, even for a tiny picture or tiny strength.
        assert_eq!(strength_pixels(0.006, [10.0, 10.0], 10, 10), 2);
    }

    #[test]
    fn regions_hash_is_stable() {
        let one = [obscure([0.1, 0.2, 0.3, 0.4], ObscureKind::Blur, 0.015)];
        let same = one.clone();
        assert_eq!(regions_hash(&one), regions_hash(&same));
        assert_eq!(regions_hash(&[]), regions_hash(&[]));
        let other_kind = [obscure([0.1, 0.2, 0.3, 0.4], ObscureKind::Pixelate, 0.015)];
        assert_ne!(regions_hash(&one), regions_hash(&other_kind));
        let other_strength = [obscure([0.1, 0.2, 0.3, 0.4], ObscureKind::Blur, 0.016)];
        assert_ne!(regions_hash(&one), regions_hash(&other_strength));
        let other_rect = [obscure([0.1, 0.2, 0.3, 0.5], ObscureKind::Blur, 0.015)];
        assert_ne!(regions_hash(&one), regions_hash(&other_rect));
    }
}
