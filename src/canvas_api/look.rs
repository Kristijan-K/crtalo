//! Pictures for the model: which part of the world, at what size, and how it is delivered.
use super::args::{self, Object, Problems};
use super::geometry::{self, Rect};
use super::{Draft, Host, ImageSource, LookRequest, Outcome, Picture, Profile, ToolResult};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use image::{ImageEncoder as _, ImageFormat, RgbaImage, imageops::FilterType};
use serde_json::{Value, json};
use std::io::Cursor;
use std::path::PathBuf;

/// Largest image sent to a model, before base64.
pub const MAX_IMAGE_BYTES: usize = 1_200_000;
/// Largest image read from a person or a model.
pub const MAX_SOURCE_BYTES: usize = 15_000_000;
const MAX_SOURCE_SIDE: u32 = 12_000;
/// The zoom range a document viewport can express.
const SCALE: std::ops::RangeInclusive<f32> = 0.05..=10.0;

/// A world rectangle and the picture size that shows exactly it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub world: Rect,
    pub px: [u32; 2],
    /// Pixels per world unit.
    pub scale: f32,
}

impl Frame {
    pub fn describe(&self) -> Value {
        json!({"world":self.world.map(geometry::round),"pixels":self.px,"scale":self.scale})
    }
}

/// The widest (or tallest) a picture gets before its short side is padded.
pub const MAX_ASPECT: f32 = 8.0;

/// The long side of a still picture without a size: `base`, or more for a wide target so its
/// short side gets about `short` pixels, never past 4096.
pub fn still_max(target: Rect, base: u32, short: u32) -> u32 {
    let (w, h) = (target[2].max(1.0), target[3].max(1.0));
    let ratio = (w.max(h) / w.min(h)).min(MAX_ASPECT);
    base.max((short as f32 * ratio).ceil() as u32).min(4_096)
}

/// Fits a target rectangle into a picture whose long side is at most max pixels. The rectangle only
/// ever grows, so nothing the caller asked to see is cut off.
pub fn frame(target: Rect, scale: Option<f32>, max: u32) -> Frame {
    let max = max as f32;
    let [x, y, w, h] = target;
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    let (mut w, mut h) = (w.max(24.0), h.max(24.0));
    // Very thin strips are hard to read; give them room on the short side. Up to 8:1 a target is
    // kept as it is, so a row of slides or a long timeline is not mostly empty paper.
    w = w.max(h / MAX_ASPECT);
    h = h.max(w / MAX_ASPECT);
    let fit = max / w.max(h);
    let mut s = scale.unwrap_or_else(|| fit.min(4.0)).min(fit);
    // The editor's minimum zoom is not a limit on headless --view. Enforcing it here
    // silently clips drawings wider than 4096 / 0.05 world units.
    s = s.min(*SCALE.end());
    // Keep at least a thumbnail.
    s = s.max((160.0 / w.max(h)).min(fit).min(*SCALE.end()));
    let px = [w, h].map(|n| ((n * s).ceil().clamp(16.0, 4_096.0)) as u32);
    let (w, h) = (px[0] as f32 / s, px[1] as f32 / s);
    Frame {
        world: [cx - w / 2.0, cy - h / 2.0, w, h],
        px,
        scale: s,
    }
}

/// Fits a target rectangle into a picture of exactly `px` pixels, centred, without distortion.
/// The world rectangle grows to the picture's aspect ratio rather than cropping the target, and
/// stays within the zoom range a document viewport can express.
pub fn frame_at(target: Rect, px: [u32; 2]) -> Frame {
    let px = px.map(|n| n.clamp(1, 8_192));
    let [x, y, w, h] = target;
    let (w, h) = (w.max(1.0), h.max(1.0));
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    let fit = (px[0] as f32 / w).min(px[1] as f32 / h);
    let scale = fit.clamp(*SCALE.start(), *SCALE.end());
    let world = [px[0] as f32 / scale, px[1] as f32 / scale];
    Frame {
        world: [cx - world[0] / 2.0, cy - world[1] / 2.0, world[0], world[1]],
        px,
        scale,
    }
}

/// A little air around content, so lines at the edge are not cut.
pub fn padded(r: Rect) -> Rect {
    let side = r[2].max(r[3]);
    // At very small zooms texture and antialiasing still occupy pixels. The old
    // 80-world-unit cap became a fraction of a pixel on very large drawings.
    geometry::grow(r, (side * 0.05).clamp(12.0, 80.0).max(side * 0.003))
}

/// Painted bounds of a selection; builds the connector index only once.
pub fn ink_selection(
    document: &crate::scene::Document,
    keep: impl Fn(&crate::scene::Element) -> bool,
) -> Option<geometry::Rect> {
    crate::geometry::content_bounds(document, keep)
        .map(|[x, y, right, bottom]| [x, y, right - x, bottom - y])
}

/// Everything visible on the page, as its ink reaches it.
pub fn ink_bounds(document: &crate::scene::Document) -> Option<geometry::Rect> {
    ink_selection(document, |_| true)
}

/// The pictures that go with a request from the editor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Snapshot {
    pub main: Frame,
    /// The whole canvas, when it extends beyond the main picture.
    pub overview: Option<Frame>,
}

/// Frames what the person sees, plus their selection and pointer, at the real window size.
pub fn snapshot(
    view: Rect,
    window: [f32; 2],
    selection: Option<Rect>,
    pointer: [f32; 2],
    content: Option<Rect>,
) -> Snapshot {
    let near = |r: Rect| {
        [
            pointer[0] - r[2] * 0.02,
            pointer[1] - r[3] * 0.02,
            r[2] * 0.04,
            r[3] * 0.04,
        ]
    };
    let mut target = view;
    if !geometry::contains(view, pointer) {
        target = geometry::union(target, near(view));
    }
    if let Some(selection) = selection {
        let with = geometry::union(target, padded(selection));
        // A selection far away would shrink everything else to nothing; the overview has it.
        if geometry::area(with) <= geometry::area(view) * 8.0 {
            target = with;
        }
    }
    let zoom = if view[2] > 0.0 {
        window[0] / view[2]
    } else {
        1.0
    };
    let main = frame(target, Some(zoom), 1_600);
    let everything = geometry::union_all(content.into_iter().chain(selection));
    let overview = everything
        .filter(|r| !geometry::inside(*r, main.world, 1.0))
        .map(|r| frame(padded(geometry::union(r, view)), None, 900));
    Snapshot { main, overview }
}

/// Decodes an untrusted image within size limits.
pub fn decode(bytes: &[u8]) -> Result<(RgbaImage, ImageFormat), String> {
    if bytes.len() > MAX_SOURCE_BYTES {
        return Err(format!(
            "The image is larger than {} MB",
            MAX_SOURCE_BYTES / 1_000_000
        ));
    }
    let format = image::guess_format(bytes).map_err(|_| "Not a PNG, JPEG or WebP image")?;
    if !matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP
    ) {
        return Err("Not a PNG, JPEG or WebP image; only those formats are supported".into());
    }
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SOURCE_SIDE);
    limits.max_image_height = Some(MAX_SOURCE_SIDE);
    limits.max_alloc = Some(400_000_000);
    reader.limits(limits);
    let image = reader
        .decode()
        .map_err(|e| format!("Cannot read the image: {e}"))?;
    Ok((image.to_rgba8(), format))
}

pub fn extension(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Jpeg => "jpg",
        ImageFormat::WebP => "webp",
        _ => "png",
    }
}

pub fn encode(image: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut out = Cursor::new(Vec::new());
    image
        .write_to(&mut out, ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

/// Keeps a picture under the byte limit, first as PNG, then as JPEG, then smaller.
pub fn bounded(png: Vec<u8>, max: usize) -> Result<Picture, String> {
    if png.len() <= max {
        return Ok(Picture {
            mime: "image/png",
            bytes: png,
        });
    }
    let (mut image, _) = decode(&png)?;
    for _ in 0..6 {
        let mut flat = image::RgbImage::new(image.width(), image.height());
        for (to, from) in flat.pixels_mut().zip(image.pixels()) {
            let a = u16::from(from[3]);
            *to = image::Rgb(
                [0, 1, 2].map(|i| ((u16::from(from[i]) * a + 255 * (255 - a)) / 255) as u8),
            );
        }
        let mut bytes = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 82)
            .write_image(
                flat.as_raw(),
                flat.width(),
                flat.height(),
                image::ExtendedColorType::Rgb8,
            )
            .map_err(|e| e.to_string())?;
        if bytes.len() <= max {
            return Ok(Picture {
                mime: "image/jpeg",
                bytes,
            });
        }
        image = image::imageops::resize(
            &image,
            (image.width() * 2 / 3).max(1),
            (image.height() * 2 / 3).max(1),
            FilterType::Triangle,
        );
    }
    Err("The picture is too large to send".into())
}

/// Keeps an encoded image (PNG, JPEG or WebP) under the byte limit.
pub fn bounded_image(bytes: Vec<u8>, max: usize) -> Result<Picture, String> {
    if bytes.len() <= max {
        let (_, format) = decode(&bytes)?;
        return Ok(Picture {
            mime: match format {
                ImageFormat::Jpeg => "image/jpeg",
                ImageFormat::WebP => "image/webp",
                _ => "image/png",
            },
            bytes,
        });
    }
    let (image, _) = decode(&bytes)?;
    bounded(encode(&image)?, max)
}

/// The drawing on the left and a reference on the right, at the same height.
pub fn side_by_side(drawing: &[u8], reference: &[u8]) -> Result<Vec<u8>, String> {
    let (left, _) = decode(drawing)?;
    let (right, _) = decode(reference)?;
    let height = left.height().max(1);
    let width = (f64::from(right.width()) * f64::from(height) / f64::from(right.height().max(1)))
        .clamp(1.0, f64::from(left.width()) * 2.0) as u32;
    let scaled = (f64::from(right.height()) * f64::from(width) / f64::from(right.width().max(1)))
        .clamp(1.0, f64::from(height)) as u32;
    let right = image::imageops::resize(&right, width, scaled, FilterType::Triangle);
    let mut out = RgbaImage::from_pixel(
        left.width() + 12 + width,
        height,
        image::Rgba([120, 120, 130, 255]),
    );
    image::imageops::replace(&mut out, &left, 0, 0);
    image::imageops::overlay(&mut out, &right, i64::from(left.width()) + 12, 0);
    encode(&out)
}

/// An image a model pointed at: base64, a path where allowed, or an image already in the drawing.
pub fn source(
    draft: &Draft,
    object: &Object,
    name: &str,
    problems: &mut Problems,
) -> Option<ImageSource> {
    let path = object.path(name);
    let value = object.get(name)?;
    source_value(draft, value, &path, problems)
}

/// Parses one image source value (for a single field or an item in a list).
pub fn source_value(
    draft: &Draft,
    value: &Value,
    path: &str,
    problems: &mut Problems,
) -> Option<ImageSource> {
    let nested;
    let (object, value) = if value.is_object() {
        nested = Object::read(
            value,
            path,
            &[
                ("data", &["base64", "bytes"]),
                ("path", &["file"]),
                ("id", &["element"]),
                ("asset", &[]),
                ("mime", &["type", "mimeType"]),
            ],
            problems,
        );
        let found = ["data", "path", "id", "asset"]
            .into_iter()
            .find(|f| nested.has(f));
        let Some(found) = found else {
            problems.add(path, "needs data (base64), path, id or asset");
            return None;
        };
        (Some(found), nested.get(found)?)
    } else {
        (None, value)
    };
    let Value::String(text) = value else {
        problems.add(path, "expected text");
        return None;
    };
    let text = text.trim();
    let file = object == Some("path") || (object.is_none() && text.starts_with('/'));
    if file && text.len() < 4_096 && (object.is_some() || !looks_like_base64(text)) {
        if draft.profile != Profile::Headless {
            problems.add(
                path,
                "files cannot be read here; use an image already on the canvas, or base64 data",
            );
            return None;
        }
        return Some(ImageSource::Path(PathBuf::from(text)));
    }
    if object == Some("id") || (object.is_none() && draft.element(text).is_some()) {
        let asset = draft
            .element(text)
            .and_then(|e| e.image.as_ref())
            .map(|i| i.asset.clone());
        if asset.is_none() {
            problems.add(path, format!("{text:?} is not an image in this drawing"));
        }
        return asset.map(ImageSource::Asset);
    }
    if object == Some("asset") || (object.is_none() && crate::scene::valid_asset(text)) {
        if !crate::scene::valid_asset(text) {
            problems.add(path, format!("{text:?} is not a valid image asset"));
            return None;
        }
        return Some(ImageSource::Asset(text.to_owned()));
    }
    let encoded = text.split_once("base64,").map_or(text, |(_, data)| data);
    if encoded.len() > MAX_SOURCE_BYTES * 4 / 3 + 8 {
        problems.add(path, "the image is too large");
        return None;
    }
    let encoded: String = encoded.chars().filter(|c| !c.is_whitespace()).collect();
    match STANDARD.decode(encoded) {
        Ok(bytes) if !bytes.is_empty() => Some(ImageSource::Bytes(bytes)),
        _ => {
            problems.add(path, "expected base64 image data, an absolute path, or the id of an image in the drawing");
            None
        }
    }
}

/// Base64 of a JPEG starts with a slash too.
fn looks_like_base64(text: &str) -> bool {
    text.starts_with("/9j/") && text.len() > 200
}

pub(super) fn look(draft: &mut Draft, arguments: &Value, host: &mut dyn Host) -> Outcome {
    let mut problems = Problems::default();
    let call = Object::read(
        arguments,
        "",
        &[
            ("crop", &["region", "area", "rect", "view"]),
            ("scale", &["zoom"]),
            ("grid", &["grid_overlay"]),
            ("ids", &["only", "elements"]),
            ("beside", &["beside_reference", "reference"]),
            ("theme", &[]),
        ],
        &mut problems,
    );
    let scale = call.number("scale", 0.05..=8.0, &mut problems);
    let grid = call.flag("grid", &mut problems).unwrap_or(false);
    let names = call.strings("ids", 500, &mut problems);
    let ids = draft.resolve(&names, "ids", &mut problems);
    let dark = call
        .one_of(
            "theme",
            &["light", "dark"],
            |t| matches!(t, "light" | "dark").then(|| t == "dark"),
            &[],
            &mut problems,
        )
        .unwrap_or(draft.dark);
    let reference = source(draft, &call, "beside", &mut problems);
    let target = target(draft, &call, &ids, &mut problems);
    problems.check()?;
    if !draft.vision {
        return Ok(ToolResult::error(
            "This model cannot see pictures. Use get_state and the measured bounds instead.",
        ));
    }
    let frame = frame(target, scale, 1_000);
    let request = LookRequest {
        document: &draft.document,
        assets: &draft.assets,
        frame,
        dark,
        paper: draft.paper.clone(),
        grid,
        only: ids.clone(),
    };
    let mut value = json!({
        "shows": frame.describe(),
        "note": format!("Picture pixel (px,py) is world ({:.2}+px/{:.5}, {:.2}+py/{:.5}).", frame.world[0], frame.scale, frame.world[1], frame.scale),
    });
    // A picture is at most 1000 pixels on its long side, so a large target cannot get the scale
    // asked for. Say so, rather than leave a smaller picture unexplained.
    if let Some(asked) = scale.filter(|s| frame.scale < s * 0.98) {
        value["scale_reduced"] = json!(format!(
            "Asked for scale {asked}, shown at {:.3}: a look is at most 1000 pixels on its long side. Crop a smaller part to see it larger.",
            frame.scale
        ));
    }
    let png = match host.look(&request) {
        Ok(png) => png,
        Err(e) => {
            // A look that has no picture is an error, never a bare note. The measured bounds go with
            // it so the model can still work.
            return Ok(ToolResult {
                value: json!({
                    "error": format!("The picture could not be rendered: {e}"),
                    "say": "No picture was made. Continue from the measured bounds, or call look again with a smaller crop.",
                    "drawing": geometry::content_bounds(&draft.document).map(geometry::report),
                }),
                pictures: Vec::new(),
                error: true,
            });
        }
    };
    let png = match reference {
        None => png,
        Some(source) => match host
            .read_image(&source)
            .and_then(|bytes| side_by_side(&png, &bytes))
        {
            Ok(both) => {
                value["layout"] = json!({"drawing_px":[0, 0, frame.px[0], frame.px[1]], "reference":"right of the drawing"});
                both
            }
            Err(e) => {
                value["reference_error"] = json!(e);
                png
            }
        },
    };
    let picture = match bounded(png, MAX_IMAGE_BYTES) {
        Ok(p) => p,
        Err(e) => return Ok(ToolResult::error(e)),
    };
    draft.looks += 1;
    draft.strokes_since_look = 0;
    host.looked(frame.world);
    Ok(ToolResult {
        value,
        pictures: vec![picture],
        error: false,
    })
}

/// The part of the world to show.
fn target(draft: &Draft, call: &Object, ids: &[String], problems: &mut Problems) -> Rect {
    let of = |ids: &[String]| ink_selection(&draft.document, |e| ids.contains(&e.id));
    let all = ink_bounds(&draft.document);
    let added: std::collections::HashSet<&str> = draft.added().map(|e| e.id.as_str()).collect();
    let drawn = ink_selection(&draft.document, |e| added.contains(e.id.as_str()));
    match call.get("crop") {
        None if !ids.is_empty() => padded(of(ids).unwrap_or(draft.canvas)),
        None => default_target(draft, drawn),
        Some(Value::String(word)) if !word.trim_start().starts_with(['[', '{']) => {
            match word.as_str() {
                "page" | "view" | "canvas" => draft.canvas,
                "all" | "everything" => padded(all.unwrap_or(draft.canvas)),
                "drawing" => padded(drawn.or(all).unwrap_or(draft.canvas)),
                name => {
                    if let Some(scene) = super::scenes::frame_of(&draft.document, name) {
                        return scene;
                    }
                    let mut missing = Problems::default();
                    let found = draft.resolve(&[name.to_owned()], "crop", &mut missing);
                    if found.is_empty() {
                        problems.add("crop", format!("{name:?} is not [x,y,w,h], \"drawing\", \"page\", \"all\", an element id or a group"));
                    }
                    padded(of(&found).unwrap_or(draft.canvas))
                }
            }
        }
        Some(Value::Array(list))
            if list.len() != 4 || list.iter().any(|v| args::number(v).is_none()) =>
        {
            problems.add("crop", "expected [x,y,w,h]");
            draft.canvas
        }
        Some(_) => call.rect("crop", problems).unwrap_or(draft.canvas),
    }
}

/// Headless drawings are judged on their page; on a shared canvas the new drawing matters most.
fn default_target(draft: &Draft, drawn: Option<Rect>) -> Rect {
    let Some(drawn) = drawn else {
        return draft.snapshot.map_or(draft.canvas, |s| s.main.world);
    };
    if draft.profile == Profile::Headless {
        return if geometry::inside(drawn, draft.canvas, 0.0) {
            draft.canvas
        } else {
            geometry::union(draft.canvas, padded(drawn))
        };
    }
    geometry::grow(drawn, (drawn[2].max(drawn[3]) * 0.15).clamp(24.0, 200.0))
}

#[cfg(test)]
mod tests {
    use super::super::testing::{Recorder, fails, png, run};
    use super::super::{Mode, call};
    use super::*;
    use crate::scene::{Document, Element};

    #[test]
    fn a_fixed_frame_keeps_its_exact_size_and_centres_the_target() {
        let target = [100.0, 50.0, 200.0, 100.0];
        let landscape = frame_at(target, [800, 400]);
        assert_eq!(landscape.px, [800, 400]);
        assert!((landscape.scale - 4.0).abs() < 1e-3);
        assert!((landscape.world[0] - 100.0).abs() < 1e-3);
        assert!((landscape.world[1] - 50.0).abs() < 1e-3);

        // A portrait output grows the world vertically, never crops the target or distorts it.
        let portrait = frame_at(target, [200, 400]);
        assert_eq!(portrait.px, [200, 400]);
        assert!(portrait.world[2] >= 200.0 && portrait.world[3] >= 200.0);
        assert!(portrait.world[0] <= 100.0 && portrait.world[1] <= 50.0);
        assert!(geometry::inside(target, portrait.world, 0.01));
    }

    #[test]
    fn crop_includes_rotated_boxes_and_frame_titles() {
        let mut document = Document::default();
        let mut e = Element::new("rect", 100.0, 100.0);
        (e.x, e.y, e.w, e.h, e.rotation) = (100.0, 100.0, 400.0, 40.0, 90.0);
        document.elements.push(e);
        let mut frame = Element::new("frame", 600.0, 100.0);
        (frame.x, frame.y) = (600.0, 100.0);
        frame.label = Some("A frame title".into());
        document.elements.push(frame);
        let b = ink_bounds(&document).unwrap();
        assert!(
            geometry::inside([280.0, -80.0, 40.0, 400.0], b, 0.01),
            "{b:?}"
        );
        let frame_only = ink_selection(&document, |e| e.kind == "frame").unwrap();
        assert!(frame_only[1] <= 78.0, "frame title missing: {frame_only:?}");
    }

    #[test]
    fn crop_includes_paths_not_just_nominal_element_boxes() {
        let mut document = Document::default();
        let mut e = Element::new("freehand", 100.0, 100.0);
        (e.x, e.y, e.w, e.h) = (100.0, 100.0, 10.0, 10.0);
        e.d = Some("M0 0 C0 -100 600 -100 600 0".into());
        e.brush = Some(crate::scene::Brush::Ink);
        e.style.stroke_width = 40.0;
        document.elements.push(e);
        let b = ink_bounds(&document).unwrap();
        assert!(b[0] + b[2] >= 700.0 && b[1] <= 25.0, "{b:?}");
    }

    #[test]
    fn crop_includes_connector_labels_on_short_lines() {
        let mut document = Document::default();
        let mut e = Element::new("arrow", 100.0, 100.0);
        (e.x, e.y) = (100.0, 100.0);
        e.w = 1.0;
        e.h = 30.0;
        e.label = Some("a long connector label".into());
        e.style.font_size = Some(30.0);
        document.elements.push(e);
        let b = ink_bounds(&document).unwrap();
        assert!(b[2] > 100.0, "label outside crop: {b:?}");
    }

    #[test]
    fn large_drawing_crops_leave_room_for_screen_space_texture() {
        let ink = [0.0, 0.0, 1_000_000.0, 100.0];
        let f = frame(padded(ink), None, 1000);
        let pixels_of_margin = (ink[0] - f.world[0]) * f.scale;
        assert!(
            pixels_of_margin >= 2.0,
            "{f:?}: only {pixels_of_margin} pixels of margin"
        );
    }

    #[test]
    fn frames_never_cut_their_target_and_map_exactly() {
        for (target, scale, max) in [
            ([0.0, 0.0, 1200.0, 800.0], None, 1000),
            ([-5000.0, 20.0, 9000.0, 10.0], None, 1000),
            ([3.0, 3.0, 0.0, 0.0], Some(8.0), 1000),
            ([0.0, 0.0, 90_000.0, 90_000.0], Some(1.0), 1000),
            ([10.0, 10.0, 50.0, 400.0], Some(0.05), 1000),
        ] {
            let f = frame(target, scale, max);
            assert!(geometry::inside(target, f.world, 0.5), "{target:?} {f:?}");
            assert!(f.px.iter().all(|n| (16..=4_096).contains(n)), "{f:?}");
            assert!(f.scale > 0.0 && f.scale <= *SCALE.end(), "{f:?}");
            for i in 0..2 {
                assert!(
                    (f.world[2 + i] * f.scale - f.px[i] as f32).abs() < 0.6,
                    "{f:?}"
                );
            }
        }
        let f = frame([0.0, 0.0, 1200.0, 800.0], None, 1000);
        assert_eq!(f.px, [1000, 667]);
    }

    #[test]
    fn a_look_says_when_it_cannot_give_the_scale_asked_for() {
        let mut d = super::super::Draft::new(
            crate::scene::Document::default(),
            0,
            super::super::Profile::Headless,
            super::super::Mode::Draw,
        );
        let wide =
            super::super::testing::run(&mut d, "look", json!({"crop":[0,0,7000,700],"scale":0.3}));
        assert!(wide["scale_reduced"].is_string(), "{wide}");
        let fits =
            super::super::testing::run(&mut d, "look", json!({"crop":[0,0,700,400],"scale":1}));
        assert!(fits.get("scale_reduced").is_none(), "{fits}");
    }

    #[test]
    fn a_row_of_slides_is_framed_without_empty_bands() {
        // Five 1280x720 slides with 160 gaps: about 9.8:1.
        let deck = [0.0, 0.0, 7040.0, 720.0];
        let f = frame(deck, None, 1000);
        let aspect = f.world[2] / f.world[3];
        assert!((aspect - MAX_ASPECT).abs() < 0.1, "{f:?}");
        assert!(geometry::inside(deck, f.world, 0.5));
        // A still export of it gets a long side big enough for a readable short side.
        assert_eq!(still_max(deck, 1600, 540), 4_096);
        assert_eq!(still_max([0.0, 0.0, 1200.0, 800.0], 1600, 540), 1600);
        assert_eq!(still_max([0.0, 0.0, 4000.0, 1000.0], 1600, 540), 2160);
    }

    #[test]
    fn snapshots_show_the_real_window_selection_and_pointer() {
        // The second fish regression: a wide window with the pointer past x = 1200.
        let view = [0.0, 0.0, 2400.0, 1300.0];
        let fish = [1500.0, 300.0, 400.0, 250.0];
        let s = snapshot(
            view,
            [2400.0, 1300.0],
            Some(fish),
            [1900.0, 900.0],
            Some([100.0, 100.0, 1900.0, 800.0]),
        );
        assert!(geometry::inside(view, s.main.world, 1.0), "{s:?}");
        assert!(
            geometry::inside(fish, s.main.world, 1.0)
                && geometry::contains(s.main.world, [1900.0, 900.0])
        );
        assert_eq!(s.main.px[0], 1600);
        assert!(s.overview.is_none(), "everything is already visible");
        // Panned and zoomed: content elsewhere gets its own picture.
        let view = [1000.0, 1000.0, 600.0, 400.0];
        let s = snapshot(
            view,
            [1200.0, 800.0],
            None,
            [1100.0, 1100.0],
            Some([0.0, 0.0, 5000.0, 3000.0]),
        );
        assert_eq!(s.main.px, [1200, 800]);
        assert!(geometry::inside(
            [0.0, 0.0, 5000.0, 3000.0],
            s.overview.unwrap().world,
            1.0
        ));
        // A selection far outside the view goes to the overview instead of shrinking the view.
        let far = [50_000.0, 0.0, 100.0, 100.0];
        let s = snapshot(view, [1200.0, 800.0], Some(far), [1100.0, 1100.0], None);
        assert!(s.main.world[2] < 1_000.0);
        assert!(geometry::inside(far, s.overview.unwrap().world, 1.0));
    }

    #[test]
    fn the_drawing_crop_holds_thick_ink_at_its_edge() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        run(
            &mut d,
            "draw",
            json!({"group":"dot","strokes":[{"points":[[100,100],[160,100]],"size":40}]}),
        );
        // The ink reaches 20 units beyond the stroke's centre line on each side.
        let ink = [80.0, 80.0, 100.0, 40.0];
        let mut host = Recorder::default();
        call(&mut d, "look", &json!({"crop":"drawing"}), &mut host);
        let shown = *host.looks.last().unwrap();
        assert!(
            geometry::inside(ink, shown, 0.0),
            "shows {shown:?}, ink is {ink:?}"
        );
    }

    #[test]
    fn the_drawing_crop_holds_every_stroke_with_a_margin() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        run(
            &mut d,
            "draw",
            json!({"group":"body","strokes":[
                {"points":[[0,0],[300,120],[700,300]]},
                {"points":[[200,500],[420,520]]},
            ]}),
        );
        let bounds = geometry::content_bounds(&d.document).unwrap();
        for crop in ["drawing", "all"] {
            let mut host = Recorder::default();
            call(&mut d, "look", &json!({"crop":crop}), &mut host);
            let shown = *host.looks.last().unwrap();
            assert!(
                geometry::inside(bounds, shown, 0.0),
                "{crop}: shows {shown:?}, drawing is {bounds:?}"
            );
        }
    }

    #[test]
    fn looking_reports_what_it_shows_and_counts_as_looking() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        run(
            &mut d,
            "draw",
            json!({"group":"tail","strokes":[{"points":[[800,600],[900,650]]},{"points":[[100,100],[120,120]]}]}),
        );
        let mut host = Recorder::default();
        let result = call(&mut d, "look", &json!({}), &mut host);
        let actual: Vec<f32> = result.value["shows"]["world"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n.as_f64().unwrap() as f32)
            .collect();
        assert!(geometry::inside(
            [0.0, 0.0, 1200.0, 800.0],
            [actual[0], actual[1], actual[2], actual[3]],
            0.1
        ));
        assert!(
            (result.value["shows"]["scale"].as_f64().unwrap() - 1000.0 / 1200.0).abs() < 0.0001
        );
        assert_eq!((d.looks, d.strokes_since_look, host.looks.len()), (1, 0, 1));
        let (image, _) = decode(&result.pictures[0].bytes).unwrap();
        assert_eq!(
            json!([image.width(), image.height()]),
            result.value["shows"]["pixels"]
        );
        let tail = run(&mut d, "look", json!({"crop":"tail","grid":"true"}));
        let world: Vec<f32> = tail["shows"]["world"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n.as_f64().unwrap() as f32)
            .collect();
        assert!(world[0] <= 100.0 && world[0] + world[2] >= 900.0, "{tail}");
        let crop = run(&mut d, "look", json!({"crop":[790,590,120,80],"scale":4}));
        assert_eq!(crop["shows"]["pixels"], json!([480, 320]));
        assert!(fails(&mut d, "look", json!({"crop":"tial"})).contains("crop"));
        assert!(fails(&mut d, "look", json!({"crop":[1,2,3]})).contains("[x,y,w,h]"));
        assert!(fails(&mut d, "look", json!({"gird":true})).contains("did you mean `grid`"));
    }

    #[test]
    fn every_crop_returns_a_picture_or_a_clear_error() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        run(
            &mut d,
            "draw",
            json!({"group":"fish","strokes":[{"points":[[100,300],[400,250],[900,350],[1100,600]]},{"points":[[1000,700],[1150,760]]}]}),
        );
        for crop in [
            json!("all"),
            json!("everything"),
            json!("drawing"),
            json!("page"),
            json!("fish"),
            json!([0, 0, 1200, 800]),
        ] {
            let mut host = Recorder::default();
            let result = call(&mut d, "look", &json!({"crop": crop}), &mut host);
            assert!(
                !result.pictures.is_empty() || result.error || result.value.get("error").is_some(),
                "{crop}: {}",
                result.value
            );
            assert!(
                !result.pictures.is_empty(),
                "{crop} gave no picture: {}",
                result.value
            );
        }
    }

    #[test]
    fn a_reference_is_shown_beside_the_drawing() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        run(
            &mut d,
            "draw",
            json!({"strokes":[{"points":[[800,600],[900,650]]}]}),
        );
        let mut host = Recorder::default();
        let result = call(
            &mut d,
            "look",
            &json!({"beside":STANDARD.encode(png(300, 100))}),
            &mut host,
        );
        let (image, _) = decode(&result.pictures[0].bytes).unwrap();
        assert!(
            image.width() > 2000 && image.height() == 667,
            "{:?}",
            image.dimensions()
        );
        assert_eq!(
            result.value["layout"]["drawing_px"],
            json!([0, 0, 1000, 667])
        );
        let mut d = Draft::new(Document::default(), 0, Profile::Editor, Mode::Draw);
        assert!(
            fails(&mut d, "look", json!({"beside":"/etc/passwd"})).contains("cannot be read here")
        );
        assert!(
            fails(&mut d, "look", json!({"beside":{"path":"/etc/passwd"}}))
                .contains("cannot be read here")
        );
        assert!(fails(&mut d, "look", json!({"beside":"!!!"})).contains("base64"));
    }

    #[test]
    fn a_failed_render_falls_back_to_positions() {
        let mut doc = Document::default();
        doc.elements.push(Element::new("rect", 100.0, 100.0));
        let mut d = Draft::new(doc, 0, Profile::Headless, Mode::Draw);
        let mut host = Recorder {
            fail_render: true,
            ..Recorder::default()
        };
        let result = call(&mut d, "look", &json!({}), &mut host);
        assert!(
            result.error && result.pictures.is_empty(),
            "{}",
            result.value
        );
        assert!(
            result.value["error"]
                .as_str()
                .is_some_and(|e| e.contains("could not be rendered"))
        );
        assert_eq!(result.value["drawing"], json!([20, 50, 160, 100]));
    }

    #[test]
    fn pictures_stay_within_the_byte_limit() {
        // Noise does not compress, so it has to be re-encoded.
        let mut seed = 7_u32;
        let noise = RgbaImage::from_fn(700, 500, |_, _| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            image::Rgba([
                (seed >> 8) as u8,
                (seed >> 16) as u8,
                (seed >> 24) as u8,
                255,
            ])
        });
        let png = encode(&noise).unwrap();
        assert!(png.len() > 1_000_000);
        let picture = bounded(png, 120_000).unwrap();
        assert!(picture.bytes.len() <= 120_000 && picture.mime == "image/jpeg");
        assert!(
            decode(b"<svg/>").is_err()
                && decode(&[]).is_err()
                && decode(b"\x89PNG\r\n\x1a\nnope").is_err()
        );
    }
}
