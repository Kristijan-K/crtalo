//! Temporary labelled grid for renderers which do not yet implement --grid-overlay.
use super::{look, look::Frame};
use image::{Rgba, RgbaImage};

fn mark(image: &mut RgbaImage, x: u32, y: u32, ink: [u8; 3], alpha: u16) {
    if let Some(pixel) = image.get_pixel_mut_checked(x, y) {
        let old = pixel.0;
        let mix = |i: usize| {
            ((u16::from(old[i]) * (255 - alpha) + u16::from(ink[i]) * alpha) / 255) as u8
        };
        *pixel = Rgba([mix(0), mix(1), mix(2), old[3].max(alpha as u8)]);
    }
}

fn glyph(c: char) -> [u8; 7] {
    match c {
        '0' => [14, 17, 19, 21, 25, 17, 14],
        '1' => [4, 12, 4, 4, 4, 4, 14],
        '2' => [14, 17, 1, 2, 4, 8, 31],
        '3' => [30, 1, 1, 14, 1, 1, 30],
        '4' => [2, 6, 10, 18, 31, 2, 2],
        '5' => [31, 16, 16, 30, 1, 1, 30],
        '6' => [14, 16, 16, 30, 17, 17, 14],
        '7' => [31, 1, 2, 4, 8, 8, 8],
        '8' => [14, 17, 17, 14, 17, 17, 14],
        '9' => [14, 17, 17, 15, 1, 1, 14],
        '-' => [0, 0, 0, 31, 0, 0, 0],
        '.' => [0, 0, 0, 0, 0, 12, 12],
        _ => [0; 7],
    }
}
fn label(image: &mut RgbaImage, x: u32, y: u32, text: &str, ink: [u8; 3]) {
    for (i, c) in text.chars().take(12).enumerate() {
        for (row, bits) in glyph(c).into_iter().enumerate() {
            for col in 0..5 {
                if bits & (1 << (4 - col)) != 0 {
                    mark(
                        image,
                        x.saturating_add(i as u32 * 6 + col),
                        y.saturating_add(row as u32),
                        ink,
                        235,
                    );
                }
            }
        }
    }
}

/// Adds lines and world-coordinate labels without changing the world rectangle or image size.
pub fn overlay(png: &[u8], frame: Frame, dark: bool) -> Result<Vec<u8>, String> {
    let (mut image, _) = look::decode(png)?;
    let ink = if dark { [245, 245, 245] } else { [20, 20, 20] };
    let wanted = 100.0 / frame.scale.max(0.001);
    let magnitude = 10_f32.powf(wanted.log10().floor());
    let step = [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|n| n * magnitude)
        .find(|n| *n >= wanted)
        .unwrap_or(magnitude * 10.0);
    let [x, y, w, h] = frame.world;
    for axis in 0..2 {
        let (start, length) = if axis == 0 { (x, w) } else { (y, h) };
        let first = (start / step).ceil() * step;
        for i in 0..100 {
            let coord = first + i as f32 * step;
            if coord > start + length {
                break;
            }
            let pos = ((coord - start) * frame.scale).round();
            if pos < 0.0 {
                continue;
            }
            let pos = pos as u32;
            if axis == 0 && pos < image.width() {
                for py in 0..image.height() {
                    mark(&mut image, pos, py, ink, 45);
                }
                label(
                    &mut image,
                    pos.saturating_add(3),
                    3,
                    &format!("{coord:.0}"),
                    ink,
                );
            } else if axis == 1 && pos < image.height() {
                for px in 0..image.width() {
                    mark(&mut image, px, pos, ink, 45);
                }
                label(
                    &mut image,
                    3,
                    pos.saturating_add(3),
                    &format!("{coord:.0}"),
                    ink,
                );
            }
        }
    }
    look::encode(&image)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grid_preserves_picture_size_and_adds_marks() {
        let plain =
            look::encode(&RgbaImage::from_pixel(100, 80, Rgba([255, 255, 255, 255]))).unwrap();
        let frame = look::frame([0.0, 0.0, 100.0, 80.0], Some(1.0), 100);
        let result = overlay(&plain, frame, false).unwrap();
        let (image, _) = look::decode(&result).unwrap();
        assert_eq!((image.width(), image.height()), (100, 80));
        assert!(image.pixels().any(|p| p[0] < 250));
    }
}
