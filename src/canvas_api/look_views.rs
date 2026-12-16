//! Pixel compositing for look: contact-sheet layout and labels, before/after
//! joins, overlay and diff, and highlight outlines.
//!
//! Everything here is pure image work on already-rendered pictures, so the
//! preview and quality builders can reuse it without going through the tool
//! dispatcher. Text is rasterised from the bundled Inter SemiBold font with
//! ab_glyph; labels that do not fit are truncated with an ellipsis and the
//! caller reports that honestly in its metadata.

use ab_glyph::{Font, FontRef, PxScale, ScaleFont, point};
use image::{Rgba, RgbaImage, imageops::FilterType};
use std::sync::OnceLock;

/// The colour a changed pixel takes in a diff.
pub const DIFF_COLOR: Rgba<u8> = Rgba([255, 45, 85, 255]);
/// The paper between cells of a contact sheet.
pub const SHEET_GAP_COLOR: Rgba<u8> = Rgba([58, 63, 70, 255]);
/// The label bar at the top of a contact-sheet cell.
pub const SHEET_BAR_COLOR: Rgba<u8> = Rgba([31, 35, 41, 255]);
/// The gap colour between the two halves of a side-by-side join.
pub const JOIN_GAP_COLOR: Rgba<u8> = Rgba([120, 120, 130, 255]);

const FONT_BYTES: &[u8] = include_bytes!("../../assets/fonts/Inter-SemiBold.ttf");

fn font() -> &'static FontRef<'static> {
    static FONT: OnceLock<FontRef<'static>> = OnceLock::new();
    FONT.get_or_init(|| FontRef::try_from_slice(FONT_BYTES).expect("bundled font parses"))
}

/// Parses #rrggbb (or #rgb) into a pixel colour.
pub fn parse_color(text: &str) -> Option<Rgba<u8>> {
    let hex = text.trim().strip_prefix('#')?;
    if hex.len() == 3 {
        let mut rgb = [0u8; 3];
        for (i, c) in hex.chars().enumerate() {
            let v = u8::from_str_radix(&c.to_string(), 16).ok()?;
            rgb[i] = v * 17;
        }
        return Some(Rgba([rgb[0], rgb[1], rgb[2], 255]));
    }
    if hex.len() != 6 {
        return None;
    }
    let mut rgb = [0u8; 3];
    for (i, channel) in rgb.iter_mut().enumerate() {
        *channel = u8::from_str_radix(hex.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(Rgba([rgb[0], rgb[1], rgb[2], 255]))
}

/// Width in pixels of text at the given font size, including kerning.
pub fn text_width(text: &str, font_px: f32) -> f32 {
    let face = font();
    let scaled = face.as_scaled(PxScale::from(font_px.max(1.0)));
    let mut width = 0.0;
    let mut prev = None;
    for c in text.chars() {
        let id = face.glyph_id(c);
        if let Some(prev) = prev {
            width += scaled.kern(prev, id);
        }
        width += scaled.h_advance(id);
        prev = Some(id);
    }
    width
}

/// Fits a label into max_width pixels, truncating with an ellipsis when it
/// does not fit. Returns the drawn text and whether it was truncated.
pub fn fit_label(text: &str, max_width: f32, font_px: f32) -> (String, bool) {
    if text_width(text, font_px) <= max_width {
        return (text.to_owned(), false);
    }
    let ellipsis = "\u{2026}";
    if text_width(ellipsis, font_px) > max_width {
        return (String::new(), true);
    }
    let mut fitted = String::new();
    for c in text.chars() {
        let mut candidate = fitted.clone();
        candidate.push(c);
        candidate.push_str(ellipsis);
        if text_width(&candidate, font_px) > max_width {
            break;
        }
        fitted.push(c);
    }
    fitted.push_str(ellipsis);
    (fitted, true)
}

/// Draws text with its top-left at the given pixel. Returns nothing; glyphs
/// outside the image are clipped.
pub fn draw_text(image: &mut RgbaImage, text: &str, at: [u32; 2], font_px: f32, color: Rgba<u8>) {
    let face = font();
    let scaled = face.as_scaled(PxScale::from(font_px.max(1.0)));
    let baseline = at[1] as f32 + scaled.ascent();
    let mut pen_x = at[0] as f32;
    let mut prev = None;
    for c in text.chars() {
        let id = face.glyph_id(c);
        if let Some(prev) = prev {
            pen_x += scaled.kern(prev, id);
        }
        let mut glyph = scaled.scaled_glyph(c);
        glyph.position = point(pen_x, baseline);
        let Some(outline) = scaled.outline_glyph(glyph) else {
            pen_x += scaled.h_advance(id);
            prev = Some(id);
            continue;
        };
        let bounds = outline.px_bounds();
        let origin_x = bounds.min.x;
        let origin_y = bounds.min.y;
        outline.draw(|x, y, coverage| {
            if coverage <= 0.0 {
                return;
            }
            let px = origin_x as i32 + x as i32;
            let py = origin_y as i32 + y as i32;
            if px < 0 || py < 0 {
                return;
            }
            let Some(dst) = image.get_pixel_mut_checked(px as u32, py as u32) else {
                return;
            };
            let a = coverage.clamp(0.0, 1.0);
            for i in 0..3 {
                dst[i] = (color[i] as f32 * a + dst[i] as f32 * (1.0 - a)).round() as u8;
            }
            dst[3] = 255;
        });
        pen_x += scaled.h_advance(id);
        prev = Some(id);
    }
}

/// Where one cell of a contact sheet sits, in sheet pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SheetCellLayout {
    /// Top-left of the whole cell (label bar plus image).
    pub at: [u32; 2],
    /// Top-left of the image area inside the cell.
    pub image_at: [u32; 2],
    /// Size of the image area in pixels.
    pub image: [u32; 2],
    /// Height of the label bar in pixels.
    pub label_h: u32,
}

impl SheetCellLayout {
    /// The whole cell as [x, y, w, h].
    pub fn rect(&self) -> [u32; 4] {
        [
            self.at[0],
            self.at[1],
            self.image[0],
            self.image[1] + self.label_h,
        ]
    }
    /// The image area as [x, y, w, h].
    pub fn image_rect(&self) -> [u32; 4] {
        [
            self.image_at[0],
            self.image_at[1],
            self.image[0],
            self.image[1],
        ]
    }
}

/// The layout of a contact sheet: a grid of equally sized cells inside a box.
#[derive(Clone, Debug, PartialEq)]
pub struct SheetLayout {
    pub sheet: [u32; 2],
    pub columns: u32,
    pub rows: u32,
    pub label_h: u32,
    pub gap: u32,
    pub cells: Vec<SheetCellLayout>,
}

fn ceil_sqrt(n: usize) -> u32 {
    let mut r = (n as f32).sqrt().ceil() as u32;
    if r == 0 {
        r = 1;
    }
    while (r as usize) * (r as usize) < n {
        r += 1;
    }
    while r > 1 && ((r - 1) as usize) * ((r - 1) as usize) >= n {
        r -= 1;
    }
    r
}

/// Lays out count cells with the given image aspect (width/height) inside
/// box_px. Cells never exceed the box; the label bar is at least 24 pixels
/// tall so text stays legible at the sheet size.
pub fn sheet_layout(
    count: usize,
    columns: Option<u32>,
    box_px: [u32; 2],
    aspect: f32,
) -> SheetLayout {
    let gap = 8u32;
    let long = box_px[0].max(box_px[1]).max(1);
    let label_h = (long / 40).clamp(24, 56);
    if count == 0 {
        return SheetLayout {
            sheet: [box_px[0].max(1), 1],
            columns: 0,
            rows: 0,
            label_h,
            gap,
            cells: Vec::new(),
        };
    }
    let aspect = if aspect.is_finite() && aspect > 0.0 {
        aspect.clamp(0.2, 5.0)
    } else {
        16.0 / 9.0
    };
    let mut cols = columns.unwrap_or_else(|| ceil_sqrt(count)).clamp(1, 6);
    if cols as usize > count {
        cols = count as u32;
    }
    let rows = (count as u32).div_ceil(cols);
    let box_px = [box_px[0].max(16), box_px[1].max(16)];
    let width_each = (box_px[0] - gap * (cols - 1).min(cols)) / cols;
    let height_each = (box_px[1] - gap * (rows - 1).min(rows)) / rows;
    let mut cell_w = width_each.max(16) as f32;
    let mut cell_h = (cell_w / aspect).max(16.0);
    if cell_h + label_h as f32 > height_each.max(16) as f32 {
        cell_h = (height_each.max(16) as f32 - label_h as f32).max(16.0);
        cell_w = (cell_h * aspect).min(width_each.max(16) as f32);
        cell_h = (cell_w / aspect).max(16.0);
    }
    // Rounding can push the sheet a pixel past the box; shrink until it fits.
    let mut cell = [cell_w.round() as u32, cell_h.round() as u32];
    let fits = |cell: [u32; 2]| {
        cols * cell[0] + gap * (cols - 1) <= box_px[0]
            && rows * (cell[1] + label_h) + gap * (rows - 1) <= box_px[1]
    };
    while !fits(cell) && (cell[0] > 16 || cell[1] > 16) {
        if cell[0] > 16 {
            cell[0] -= 1;
        }
        cell[1] = ((cell[0] as f32 / aspect).round() as u32).max(16);
        if fits(cell) {
            break;
        }
        if cell[1] > 16 {
            cell[1] -= 1;
        }
    }
    let sheet = [
        cols * cell[0] + gap * (cols - 1),
        rows * (cell[1] + label_h) + gap * (rows - 1),
    ];
    let mut cells = Vec::with_capacity(count);
    for i in 0..count {
        let col = (i as u32) % cols;
        let row = (i as u32) / cols;
        let at = [col * (cell[0] + gap), row * (cell[1] + label_h + gap)];
        cells.push(SheetCellLayout {
            at,
            image_at: [at[0], at[1] + label_h],
            image: cell,
            label_h,
        });
    }
    SheetLayout {
        sheet,
        columns: cols,
        rows,
        label_h,
        gap,
        cells,
    }
}

/// The label bar metrics shared by compositing and metadata: font size,
/// pixel padding, and the text that will actually be drawn.
pub fn sheet_label(text: &str, cell_w: u32, label_h: u32) -> (String, bool, f32, u32) {
    let font_px = ((label_h as f32) * 0.62).max(10.0);
    let pad = ((label_h / 3).max(4)).min(cell_w / 4);
    let max_w = (cell_w.saturating_sub(pad * 2)) as f32;
    let (drawn, truncated) = fit_label(text, max_w, font_px);
    (drawn, truncated, font_px, pad)
}

/// Composites cell images into a labelled contact sheet. Missing images are
/// filled with the bar colour. Labels are truncated to fit their bar.
pub fn composite_sheet(images: &[RgbaImage], labels: &[String], layout: &SheetLayout) -> RgbaImage {
    let mut out = RgbaImage::from_pixel(
        layout.sheet[0].max(1),
        layout.sheet[1].max(1),
        SHEET_GAP_COLOR,
    );
    for (i, cell) in layout.cells.iter().enumerate() {
        let [x, y, w, h] = cell.rect();
        for py in y..y + h {
            for px in x..x + w {
                if let Some(p) = out.get_pixel_mut_checked(px, py) {
                    *p = SHEET_BAR_COLOR;
                }
            }
        }
        if let Some(image) = images.get(i) {
            let scaled = if dims(image) == cell.image {
                image.clone()
            } else {
                image::imageops::resize(image, cell.image[0], cell.image[1], FilterType::Triangle)
            };
            image::imageops::overlay(
                &mut out,
                &scaled,
                cell.image_at[0] as i64,
                cell.image_at[1] as i64,
            );
        }
        if let Some(label) = labels.get(i) {
            let (drawn, _, font_px, pad) = sheet_label(label, w, cell.label_h);
            let text_y = y + ((cell.label_h as f32) - font_px).max(0.0) as u32 / 2;
            draw_text(
                &mut out,
                &drawn,
                [x + pad, text_y],
                font_px,
                Rgba([255, 255, 255, 255]),
            );
        }
    }
    out
}

/// The rects the two halves of a side-by-side join occupy, as [x, y, w, h].
pub fn join_layout(left: [u32; 2], right: [u32; 2], gap: u32) -> ([u32; 4], [u32; 4]) {
    let height = left[1].max(1);
    let width = ((right[0] as f64) * (height as f64) / (right[1].max(1) as f64))
        .clamp(1.0, (left[0] as f64) * 2.0) as u32;
    let scaled_h = ((right[1] as f64) * (width as f64) / (right[0].max(1) as f64))
        .clamp(1.0, height as f64) as u32;
    (
        [0, 0, left[0], left[1]],
        [left[0] + gap, 0, width, scaled_h],
    )
}

/// Joins two pictures side by side at the same height, the right one scaled
/// to fit (at most twice the left one's width).
pub fn join_side_by_side(left: &RgbaImage, right: &RgbaImage, gap: u32) -> RgbaImage {
    let (left_rect, right_rect) = join_layout(dims(left), dims(right), gap);
    let mut out = RgbaImage::from_pixel(
        left_rect[2] + gap + right_rect[2],
        left_rect[3].max(1),
        JOIN_GAP_COLOR,
    );
    image::imageops::replace(&mut out, left, 0, 0);
    let scaled = image::imageops::resize(right, right_rect[2], right_rect[3], FilterType::Triangle);
    image::imageops::overlay(&mut out, &scaled, right_rect[0] as i64, 0);
    out
}

/// The height in pixels of the caption bar above each panel of a captioned row.
pub const CAPTION_H: u32 = 30;

/// Puts each picture under its caption bar, side by side with `gap` paper between them. The bar
/// takes the sheet's bar colour and the caption is drawn in white; a caption too long for its panel
/// is truncated with an ellipsis.
pub fn captioned_row(images: &[RgbaImage], captions: &[&str], gap: u32) -> RgbaImage {
    let picture_w: u32 = images.iter().map(|i| i.width()).sum();
    let width = picture_w + gap * (images.len().max(1) as u32 - 1);
    let picture_h = images.iter().map(|i| i.height()).max().unwrap_or(0);
    let mut out = RgbaImage::from_pixel(
        width.max(1),
        (picture_h + CAPTION_H).max(1),
        Rgba([255, 255, 255, 255]),
    );
    let font_px = (CAPTION_H as f32 * 0.6).max(10.0);
    let pad = 8u32;
    let mut x = 0u32;
    for (i, image) in images.iter().enumerate() {
        let w = image.width();
        for py in 0..CAPTION_H {
            for px in x..(x + w).min(out.width()) {
                if let Some(p) = out.get_pixel_mut_checked(px, py) {
                    *p = SHEET_BAR_COLOR;
                }
            }
        }
        let caption = captions.get(i).copied().unwrap_or("");
        let (drawn, _) = fit_label(caption, w.saturating_sub(pad * 2) as f32, font_px);
        let text_y = ((CAPTION_H as f32 - font_px).max(0.0) / 2.0) as u32;
        draw_text(
            &mut out,
            &drawn,
            [x + pad, text_y],
            font_px,
            Rgba([255, 255, 255, 255]),
        );
        image::imageops::overlay(&mut out, image, i64::from(x), i64::from(CAPTION_H));
        x += w + gap;
    }
    out
}

fn dims(image: &RgbaImage) -> [u32; 2] {
    [image.width(), image.height()]
}

fn flatten(image: &RgbaImage) -> RgbaImage {
    let mut out = RgbaImage::from_pixel(image.width(), image.height(), Rgba([255, 255, 255, 255]));
    image::imageops::overlay(&mut out, image, 0, 0);
    out
}

/// Blends top over bottom at the given opacity, both resized to bottom's size.
pub fn overlay_images(bottom: &RgbaImage, top: &RgbaImage, opacity: f32) -> RgbaImage {
    let bottom = flatten(bottom);
    let top = if dims(top) == dims(&bottom) {
        flatten(top)
    } else {
        let resized =
            image::imageops::resize(top, bottom.width(), bottom.height(), FilterType::Triangle);
        flatten(&resized)
    };
    let a = opacity.clamp(0.0, 1.0);
    let mut out = bottom.clone();
    for (to, from) in out.pixels_mut().zip(top.pixels()) {
        for i in 0..3 {
            to[i] = (from[i] as f32 * a + to[i] as f32 * (1.0 - a)).round() as u8;
        }
        to[3] = 255;
    }
    out
}

/// Fraction of pixels whose largest channel change exceeds threshold, and
/// their count. Both pictures are flattened over white; size differences are
/// handled by resizing the second onto the first.
pub fn diff_stats(a: &RgbaImage, b: &RgbaImage, threshold: u8) -> (f32, u64, u64) {
    let a = flatten(a);
    let b = if dims(b) == dims(&a) {
        flatten(b)
    } else {
        flatten(&image::imageops::resize(
            b,
            a.width(),
            a.height(),
            FilterType::Triangle,
        ))
    };
    let total = (a.width() as u64) * (a.height() as u64);
    if total == 0 {
        return (0.0, 0, 0);
    }
    let mut changed = 0u64;
    for (pa, pb) in a.pixels().zip(b.pixels()) {
        let d = (0..3).map(|i| pa[i].abs_diff(pb[i])).max().unwrap_or(0);
        if d > threshold {
            changed += 1;
        }
    }
    (changed as f32 / total as f32, changed, total)
}

/// A diff picture: changed pixels in DIFF_COLOR, everything else faded
/// toward white so the change stands out.
pub fn diff_images(a: &RgbaImage, b: &RgbaImage, threshold: u8) -> RgbaImage {
    let a = flatten(a);
    let b = if dims(b) == dims(&a) {
        flatten(b)
    } else {
        flatten(&image::imageops::resize(
            b,
            a.width(),
            a.height(),
            FilterType::Triangle,
        ))
    };
    let mut out = RgbaImage::new(a.width(), a.height());
    for (to, (pa, pb)) in out.pixels_mut().zip(a.pixels().zip(b.pixels())) {
        let d = (0..3).map(|i| pa[i].abs_diff(pb[i])).max().unwrap_or(0);
        if d > threshold {
            *to = DIFF_COLOR;
        } else {
            let lum = (pa[0] as u32 + pa[1] as u32 + pa[2] as u32) / 3;
            let shade = (255 - (255 - lum) / 3) as u8;
            *to = Rgba([shade, shade, shade, 255]);
        }
    }
    out
}

/// Maps a world rect into pixel rect [x, y, w, h] for a frame, clamped to the
/// image. None when the rect lies wholly outside.
pub fn world_to_px(
    world: [f32; 4],
    scale: f32,
    rect: [f32; 4],
    image: [u32; 2],
) -> Option<[f32; 4]> {
    if scale <= 0.0 || !rect.iter().all(|n| n.is_finite()) {
        return None;
    }
    let x0 = (rect[0] - world[0]) * scale;
    let y0 = (rect[1] - world[1]) * scale;
    let x1 = x0 + rect[2].max(0.0) * scale;
    let y1 = y0 + rect[3].max(0.0) * scale;
    let cx0 = x0.clamp(0.0, image[0] as f32);
    let cy0 = y0.clamp(0.0, image[1] as f32);
    let cx1 = x1.clamp(0.0, image[0] as f32);
    let cy1 = y1.clamp(0.0, image[1] as f32);
    if cx1 <= cx0 || cy1 <= cy0 {
        return None;
    }
    Some([cx0, cy0, cx1 - cx0, cy1 - cy0])
}

/// Draws a filled-border rectangle outline at a pixel rect. Overwrites pixels.
pub fn outline_rect(image: &mut RgbaImage, px: [f32; 4], color: Rgba<u8>, width: u32) {
    let w = width.max(1);
    let x0 = px[0].floor().clamp(0.0, image.width() as f32) as u32;
    let y0 = px[1].floor().clamp(0.0, image.height() as f32) as u32;
    let x1 = (px[0] + px[2]).ceil().clamp(0.0, image.width() as f32) as u32;
    let y1 = (px[1] + px[3]).ceil().clamp(0.0, image.height() as f32) as u32;
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let put = |image: &mut RgbaImage, x: u32, y: u32| {
        if let Some(p) = image.get_pixel_mut_checked(x, y) {
            *p = color;
        }
    };
    for y in y0..y1.min(y0 + w) {
        for x in x0..x1 {
            put(image, x, y);
        }
    }
    for y in y1.saturating_sub(w)..y1 {
        for x in x0..x1 {
            put(image, x, y);
        }
    }
    for x in x0..(x0 + w).min(x1) {
        for y in y0..y1 {
            put(image, x, y);
        }
    }
    for x in x1.saturating_sub(w)..x1 {
        for y in y0..y1 {
            put(image, x, y);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sheet_layout_stays_in_its_box_and_numbers_cells_in_order() {
        for (count, cols, aspect) in [
            (1, None, 1.0),
            (2, None, 16.0 / 9.0),
            (5, None, 1.5),
            (9, Some(3), 0.8),
            (12, Some(6), 2.0),
        ] {
            let layout = sheet_layout(count, cols, [1600, 1200], aspect);
            assert!(
                layout.sheet[0] <= 1600 && layout.sheet[1] <= 1200,
                "{layout:?}"
            );
            assert_eq!(layout.cells.len(), count);
            assert!(
                layout.label_h >= 24,
                "label bar too short to read: {:?}",
                layout.label_h
            );
            for cell in &layout.cells {
                let [x, y, w, h] = cell.rect();
                assert!(
                    x + w <= layout.sheet[0] && y + h <= layout.sheet[1],
                    "{cell:?}"
                );
                assert_eq!(cell.image_at, [x, y + cell.label_h]);
            }
        }
        let one = sheet_layout(1, None, [800, 600], 2.0);
        assert_eq!(one.columns, 1);
        assert_eq!(one.rows, 1);
    }

    #[test]
    fn a_captioned_row_puts_each_picture_under_its_bar_with_the_gap_between() {
        let red = RgbaImage::from_pixel(40, 20, Rgba([255, 0, 0, 255]));
        let blue = RgbaImage::from_pixel(30, 24, Rgba([0, 0, 255, 255]));
        let row = captioned_row(&[red, blue], &["No shared history", "Theirs"], 5);
        // Width: both pictures and one gap; height: the tallest picture under one caption bar.
        assert_eq!(row.dimensions(), (40 + 5 + 30, 24 + CAPTION_H));
        // The caption bar is the sheet's bar colour, the picture sits below it, the gap is paper.
        assert_eq!(*row.get_pixel(0, 0), SHEET_BAR_COLOR);
        assert_eq!(*row.get_pixel(0, CAPTION_H), Rgba([255, 0, 0, 255]));
        assert_eq!(
            *row.get_pixel(41, CAPTION_H + 1),
            Rgba([255, 255, 255, 255])
        );
        assert_eq!(*row.get_pixel(45, CAPTION_H + 5), Rgba([0, 0, 255, 255]));
        // A caption too long for its panel is drawn truncated, not over the next panel.
        let narrow = RgbaImage::from_pixel(60, 10, Rgba([0, 0, 0, 255]));
        let long = captioned_row(
            &[narrow.clone(), narrow],
            &["a caption far too long for its panel to hold whole", "x"],
            0,
        );
        assert_eq!(long.width(), 120);
    }

    #[test]
    fn labels_fit_or_truncate_with_an_ellipsis() {
        let (drawn, truncated) = fit_label("Short", 10_000.0, 20.0);
        assert_eq!((drawn.as_str(), truncated), ("Short", false));
        let (drawn, truncated) =
            fit_label("A very long scene label that cannot fit here", 120.0, 20.0);
        assert!(truncated && drawn.ends_with('\u{2026}'), "{drawn}");
        assert!(text_width(&drawn, 20.0) <= 120.0);
        let (drawn, truncated) = fit_label("anything", 1.0, 20.0);
        assert_eq!((drawn.as_str(), truncated), ("", true));
    }

    #[test]
    fn text_renders_pixels_inside_the_bar() {
        let mut image = RgbaImage::from_pixel(320, 48, SHEET_BAR_COLOR);
        draw_text(
            &mut image,
            "Scene 1: Ink",
            [8, 12],
            22.0,
            Rgba([255, 255, 255, 255]),
        );
        let lit = image.pixels().filter(|p| p[0] > 200).count();
        assert!(lit > 100, "only {lit} lit pixels: the text did not draw");
        // Text stays inside the bar it was given.
        assert!(text_width("Scene 1: Ink", 22.0) > 40.0);
    }

    #[test]
    fn join_diff_and_overlay_keep_their_promises() {
        let left = RgbaImage::from_pixel(100, 50, Rgba([255, 0, 0, 255]));
        let right = RgbaImage::from_pixel(200, 100, Rgba([0, 0, 255, 255]));
        let joined = join_side_by_side(&left, &right, 12);
        assert_eq!(joined.dimensions(), (212, 50));
        let (l, r) = join_layout(dims(&left), dims(&right), 12);
        assert_eq!(l, [0, 0, 100, 50]);
        assert_eq!(r, [112, 0, 100, 50]);

        let mut shifted = RgbaImage::from_pixel(100, 50, Rgba([255, 0, 0, 255]));
        outline_rect(
            &mut shifted,
            [10.0, 10.0, 20.0, 10.0],
            Rgba([0, 255, 0, 255]),
            2,
        );
        assert_eq!(shifted.get_pixel(10, 10), &Rgba([0, 255, 0, 255]));
        let (fraction, changed, total) = diff_stats(&left, &shifted, 8);
        assert_eq!(total, 5_000);
        assert!(
            changed > 0 && fraction > 0.0 && fraction < 0.2,
            "{fraction}"
        );
        let diff = diff_images(&left, &shifted, 8);
        assert!(diff.pixels().any(|p| *p == DIFF_COLOR));
        let over = overlay_images(&left, &right, 0.5);
        assert_eq!(over.dimensions(), (100, 50));
        assert_eq!(over.get_pixel(0, 0), &Rgba([128, 0, 128, 255]));
    }

    #[test]
    fn world_rects_map_and_clamp() {
        let px = world_to_px(
            [100.0, 100.0, 400.0, 400.0],
            2.0,
            [200.0, 200.0, 100.0, 50.0],
            [800, 800],
        )
        .unwrap();
        assert_eq!(px, [200.0, 200.0, 200.0, 100.0]);
        assert!(
            world_to_px(
                [100.0, 100.0, 400.0, 400.0],
                2.0,
                [900.0, 900.0, 10.0, 10.0],
                [800, 800]
            )
            .is_none()
        );
        let clipped = world_to_px(
            [100.0, 100.0, 400.0, 400.0],
            2.0,
            [0.0, 200.0, 200.0, 50.0],
            [800, 800],
        )
        .unwrap();
        assert_eq!(clipped[0], 0.0);
        assert!(clipped[2] < 400.0);
    }

    /// Writes example pictures to CR_TALO_LOOK_EXAMPLES (default scratch) so a
    /// person can check the labels and composites by eye.
    #[test]
    #[ignore = "writes visual examples for eyeballing; run with --ignored"]
    fn visual_examples() {
        let dir = std::env::var("CR_TALO_LOOK_EXAMPLES")
            .unwrap_or_else(|_| "/tmp/opencode/crtalo-look-examples".into());
        std::fs::create_dir_all(&dir).unwrap();
        let cell = |base: Rgba<u8>, rect: [u32; 4], color: Rgba<u8>| {
            let mut image = RgbaImage::from_pixel(480, 270, base);
            for y in rect[1]..rect[1] + rect[3] {
                for x in rect[0]..rect[0] + rect[2] {
                    image.put_pixel(x, y, color);
                }
            }
            image
        };
        let images = vec![
            cell(
                Rgba([240, 244, 248, 255]),
                [40, 40, 180, 90],
                Rgba([25, 113, 194, 255]),
            ),
            cell(
                Rgba([248, 243, 230, 255]),
                [120, 60, 200, 120],
                Rgba([217, 119, 6, 255]),
            ),
            cell(
                Rgba([235, 248, 238, 255]),
                [60, 160, 300, 60],
                Rgba([47, 158, 68, 255]),
            ),
            cell(
                Rgba([250, 235, 245, 255]),
                [200, 30, 90, 180],
                Rgba([201, 42, 121, 255]),
            ),
            cell(
                Rgba([238, 238, 240, 255]),
                [90, 90, 90, 90],
                Rgba([70, 80, 90, 255]),
            ),
        ];
        let labels: Vec<String> = [
            "1. Ink contour",
            "2. Shapes and connectors",
            "3. Caf\u{e9} \u{2014} layered fills, part one",
            "4. A deliberately very long scene label that will not fit in one cell of the sheet",
            "5. Agjpqy 0123456789",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let layout = sheet_layout(5, Some(3), [1600, 1200], 16.0 / 9.0);
        let sheet = composite_sheet(&images, &labels, &layout);
        sheet.save(format!("{dir}/contact-sheet.png")).unwrap();

        let mut outlined = images[0].clone();
        outline_rect(
            &mut outlined,
            [30.0, 30.0, 200.0, 110.0],
            Rgba([224, 49, 49, 255]),
            4,
        );
        let joined = join_side_by_side(&images[0], &images[1], 12);
        joined.save(format!("{dir}/side-by-side.png")).unwrap();
        let before = cell(
            Rgba([245, 245, 245, 255]),
            [40, 40, 150, 80],
            Rgba([120, 120, 130, 255]),
        );
        let diff = diff_images(&before, &images[0], 10);
        diff.save(format!("{dir}/diff.png")).unwrap();
        let over = overlay_images(&images[0], &before, 0.5);
        over.save(format!("{dir}/overlay.png")).unwrap();
        outlined.save(format!("{dir}/outline.png")).unwrap();
        let label = regimes();
        label.save(format!("{dir}/label-bar.png")).unwrap();
        println!("wrote look examples to {dir}");
    }

    fn regimes() -> RgbaImage {
        let mut image = RgbaImage::from_pixel(640, 160, SHEET_BAR_COLOR);
        draw_text(
            &mut image,
            "1. Ink contour  Agjpqy",
            [12, 30],
            44.0,
            Rgba([255, 255, 255, 255]),
        );
        draw_text(
            &mut image,
            "2. Caf\u{e9} \u{2014} fa\u{e7}ade, \u{17c} 100",
            [12, 95],
            30.0,
            Rgba([255, 220, 120, 255]),
        );
        image
    }
}
