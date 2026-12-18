//! Display-list records produced by the content interpreter, affine helpers, and bounded image
//! extraction. Everything here is in display space: points, top-left origin, y down.

use std::rc::Rc;

use super::document::Doc;
use super::error::{Fault, Res};
use super::filter::{Codec, Decoded};
use super::lexer::Obj;
use super::limits::Limits;
use super::font::Family;

/// Axis-aligned rectangle `[x0, y0, x1, y1]` in display points.
pub type RectPt = [f64; 4];

/// PDF-style affine `[a, b, c, d, e, f]`: x' = a·x + c·y + e, y' = b·x + d·y + f.
pub type Affine = [f64; 6];

pub const IDENTITY: Affine = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// `a` then `b` (row-vector convention, as in PDF's `cm`).
pub fn then(a: &Affine, b: &Affine) -> Affine {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    ]
}

pub fn apply(m: &Affine, x: f64, y: f64) -> [f64; 2] {
    [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]]
}

pub fn bbox_of(points: &[[f64; 2]]) -> Option<RectPt> {
    let mut it = points.iter();
    let first = it.next()?;
    let mut r = [first[0], first[1], first[0], first[1]];
    for p in it {
        r[0] = r[0].min(p[0]);
        r[1] = r[1].min(p[1]);
        r[2] = r[2].max(p[0]);
        r[3] = r[3].max(p[1]);
    }
    Some(r)
}

pub fn rect_area(r: &RectPt) -> f64 {
    ((r[2] - r[0]).max(0.0)) * ((r[3] - r[1]).max(0.0))
}

pub fn rect_intersect(a: &RectPt, b: &RectPt) -> RectPt {
    [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])]
}

pub fn rect_contains(outer: &RectPt, inner: &RectPt, tol: f64) -> bool {
    inner[0] >= outer[0] - tol && inner[1] >= outer[1] - tol && inner[2] <= outer[2] + tol && inner[3] <= outer[3] + tol
}

/// Glyph rendered by a text-showing operator, with its geometry in display space.
#[derive(Debug, Clone, PartialEq)]
pub struct Glyph {
    /// Unicode text for the code, or `None` when the mapping is not trustworthy.
    pub text: Option<String>,
    /// Baseline origin in display points.
    pub origin: [f64; 2],
    /// Unit direction of the baseline in display space.
    pub dir: [f64; 2],
    /// Advance along `dir` in points.
    pub advance: f64,
    /// Effective font size in points.
    pub size: f64,
    /// Ascent and descent in points relative to the baseline (descent negative).
    pub ascent: f64,
    pub descent: f64,
    pub bold: bool,
    pub italic: bool,
    pub family: Family,
    pub fill: [u8; 3],
    /// Paint order across all objects on the page.
    pub order: u32,
    pub vertical: bool,
    /// The character code is the single byte 0x20 (a space in the source encoding).
    pub space_code: bool,
    /// 0 = fully inside any clip, 1 = partly clipped, 2 = clip shape uncertain.
    pub clip: u8,
    /// The font cannot be read here (Type 3 or missing). Stays a region, never text.
    pub unreadable: bool,
}

impl Glyph {
    /// Axis-aligned bounds of the glyph box (advance × descent..ascent) in display space.
    pub fn bbox(&self) -> RectPt {
        // "Up" in glyph space is toward smaller y in display space (y grows downward).
        let d = [self.dir[1], -self.dir[0]];
        let corners = [
            [0.0, self.descent],
            [self.advance, self.descent],
            [self.advance, self.ascent],
            [0.0, self.ascent],
        ];
        let pts: Vec<[f64; 2]> = corners
            .iter()
            .map(|c| {
                [
                    self.origin[0] + self.dir[0] * c[0] + d[0] * c[1],
                    self.origin[1] + self.dir[1] * c[0] + d[1] * c[1],
                ]
            })
            .collect();
        bbox_of(&pts).unwrap_or([self.origin[0], self.origin[1], self.origin[0], self.origin[1]])
    }
}

/// A single path segment in display points (top-left origin, y down).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PathSeg {
    Move([f64; 2]),
    Line([f64; 2]),
    Cubic([f64; 2], [f64; 2], [f64; 2]),
    Close,
}

/// A painted path, kept for rules, tables and occlusion.
#[derive(Debug, Clone, PartialEq)]
pub struct PathObj {
    pub bbox: RectPt,
    /// Single axis-aligned rectangle (`re` or four axis-aligned edges).
    pub rect: bool,
    /// Only straight, axis-aligned segments (no curves, no diagonals).
    pub straight_axis: bool,
    pub fill: bool,
    pub stroke: bool,
    /// Non-stroking alpha (`0.0..=1.0`).
    pub fill_alpha: f64,
    /// Opaque fill with normal blending and no soft mask: it hides what it covers.
    pub opaque: bool,
    pub order: u32,
    /// Fill colour (non-stroking) in sRGB.
    pub fill_rgb: [u8; 3],
    /// Stroke colour in sRGB.
    pub stroke_rgb: [u8; 3],
    /// Line width in display points (scaled by the CTM at paint time).
    pub line_width: f64,
    /// Corner radius in display points when the path is a rounded rectangle.
    pub corner_radius: f64,
    /// True when the path is an axis-aligned ellipse or circle.
    pub ellipse: bool,
    /// Exact endpoints in display points when the path is a single 2-point line.
    pub line_pts: Option<[[f64; 2]; 2]>,
    /// Recorded segments for simple bounded vector paths (`<= 256` segments).
    pub segs: Vec<PathSeg>,
    /// Whether the path is closed (`h` / `s` / `b` / `re` or filled).
    pub closed: bool,
    /// The painted shape is not fully known here (complex clip, shading, transparency group).
    pub uncertain: bool,
}

/// An image placement. Pixel data is looked up lazily through `stream` at extraction time.
#[derive(Debug, Clone)]
pub struct ImageObj {
    pub bbox: RectPt,
    /// Unit square → display space. Image row 0 is the top of the unit square.
    pub dm: Affine,
    pub width: u32,
    pub height: u32,
    pub bpc: u32,
    pub components: u32,
    pub stencil: bool,
    pub has_mask: bool,
    /// Non-stroking colour when the image is painted (used by image masks).
    pub fill_rgb: [u8; 3],
    pub stream: Option<Rc<Obj>>,
    pub order: u32,
    pub opaque: bool,
    pub uncertain: bool,
    pub inline: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Encoded {
    Png(Vec<u8>),
    Jpeg(Vec<u8>),
}

/// An image that passed every extraction check. Pixels are raster, never a live object.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtractedImage {
    pub bbox: RectPt,
    pub dm: Affine,
    pub width: u32,
    pub height: u32,
    pub data: Encoded,
    /// Paint order across the page.
    pub order: u32,
}

/// Decodes an image XObject into a PNG (8-bit gray/RGB or 1-bit gray) or passes JPEG bytes through.
///
/// Masked, stencil, indexed, 16-bit and other image forms are refused with `Unsupported`, so
/// the caller keeps the region without exposing unmasked pixels.
pub fn extract_image(doc: &Doc<'_>, img: &ImageObj, lim: &Limits) -> Res<ExtractedImage> {
    if img.has_mask {
        return Err(Fault::Unsupported("image with soft or color-key mask"));
    }
    if img.inline {
        return Err(Fault::Unsupported("inline image pixels"));
    }
    let stream = img.stream.as_ref().ok_or(Fault::Unsupported("inline image pixels"))?;
    let (w, h) = (img.width as u64, img.height as u64);
    if w == 0 || h == 0 || w * h > lim.max_image_pixels {
        return Err(Fault::Budget("image pixel count"));
    }
    let s = stream.as_stream().ok_or(Fault::Malformed("image is not a stream"))?;
    let data = match doc.stream_bytes(s)? {
        Decoded::Image { codec: Codec::Jpeg, data } => {
            if data.len() < 2 || data[0] != 0xFF || data[1] != 0xD8 {
                return Err(Fault::Malformed("JPEG signature"));
            }
            if data.len() > lim.max_image_bytes {
                return Err(Fault::Budget("image bytes"));
            }
            Encoded::Jpeg(data)
        }
        Decoded::Image { .. } => return Err(Fault::Unsupported("image codec")),
        Decoded::Bytes(raw) => {
            if img.stencil {
                // A stencil mask is 1-bit coverage painted with the current non-stroking colour.
                // Encode it as an RGBA PNG so the mask becomes safe native pixels, never a live mask.
                if img.bpc != 1 {
                    return Err(Fault::Unsupported("image bit depth"));
                }
                let row_bytes = (w as usize).div_ceil(8);
                let need = row_bytes * h as usize;
                if raw.len() < need {
                    return Err(Fault::Malformed("image data shorter than its dimensions"));
                }
                let (r, g, b) = (img.fill_rgb[0], img.fill_rgb[1], img.fill_rgb[2]);
                let mut pixels = Vec::with_capacity((w * h) as usize * 4);
                for y in 0..h as usize {
                    let row = &raw[y * row_bytes..(y + 1) * row_bytes];
                    for x in 0..w as usize {
                        let bit = (row[x / 8] >> (7 - (x % 8))) & 1;
                        let alpha = if bit == 1 { 255 } else { 0 };
                        pixels.extend_from_slice(&[r, g, b, alpha]);
                    }
                }
                let mut png = Vec::new();
                image::ImageEncoder::write_image(
                    image::codecs::png::PngEncoder::new(&mut png),
                    &pixels,
                    w as u32,
                    h as u32,
                    image::ExtendedColorType::Rgba8,
                )
                .map_err(|_| Fault::Malformed("PNG encoding"))?;
                if png.len() > lim.max_image_bytes {
                    return Err(Fault::Budget("image bytes"));
                }
                return Ok(ExtractedImage {
                    bbox: img.bbox,
                    dm: img.dm,
                    width: img.width,
                    height: img.height,
                    data: Encoded::Png(png),
                    order: img.order,
                });
            }
            if img.bpc != 8 && img.bpc != 1 {
                return Err(Fault::Unsupported("image bit depth"));
            }
            let comps = img.components as u64;
            if !matches!(comps, 1 | 3) {
                return Err(Fault::Unsupported("image color space"));
            }
            let row_bits = w * comps * img.bpc as u64;
            let row_bytes = row_bits.div_ceil(8) as usize;
            let need = row_bytes * h as usize;
            if raw.len() < need {
                return Err(Fault::Malformed("image data shorter than its dimensions"));
            }
            let pixels: Vec<u8> = if img.bpc == 8 {
                raw[..need].to_vec()
            } else {
                // 1-bit gray: expand to 8-bit so the PNG encoder sees one byte per pixel.
                let mut out = Vec::with_capacity((w * h) as usize);
                for y in 0..h as usize {
                    let row = &raw[y * row_bytes..(y + 1) * row_bytes];
                    for x in 0..w as usize {
                        let bit = (row[x / 8] >> (7 - (x % 8))) & 1;
                        out.push(if bit == 1 { 255 } else { 0 });
                    }
                }
                out
            };
            let color = if comps == 1 {
                image::ExtendedColorType::L8
            } else {
                image::ExtendedColorType::Rgb8
            };
            let mut png = Vec::new();
            image::ImageEncoder::write_image(
                image::codecs::png::PngEncoder::new(&mut png),
                &pixels,
                w as u32,
                h as u32,
                color,
            )
            .map_err(|_| Fault::Malformed("PNG encoding"))?;
            if png.len() > lim.max_image_bytes {
                return Err(Fault::Budget("image bytes"));
            }
            Encoded::Png(png)
        }
    };
    Ok(ExtractedImage {
        bbox: img.bbox,
        dm: img.dm,
        width: img.width,
        height: img.height,
        data,
        order: img.order,
    })
}

/// Maps an image pixel (top-left origin) into display space through the placement.
pub fn image_pixel_to_display(img: &ExtractedImage, px: f64, py: f64) -> [f64; 2] {
    let u = px / img.width as f64;
    let v = 1.0 - py / img.height as f64;
    apply(&img.dm, u, v)
}
