//! Pictures for the model: which part of the world, at what size, and how it is delivered.
//!
//! One call may return several crops, a labelled contact sheet of the scenes,
//! a before/after comparison, highlighted elements, or one crop per problem
//! area. The single-crop call keeps its original shape: top-level shows,
//! note and layout, one picture. Pixel compositing lives in
//! super::look_views; the planning helpers here (crop targets, changed
//! elements, contact-sheet plans) are the Rust interface for preview and
//! quality builders.
use super::args::{self, Object, Problems};
use super::geometry::{self, Rect};
use super::look_views;
use super::{Draft, Host, ImageSource, LookRequest, Outcome, Picture, Profile, ToolResult};
use crate::scene::Document;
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
/// Most crops one call may ask for (each is one render).
pub const MAX_CROPS: usize = 8;
/// Most scenes one contact sheet shows; the rest are reported as omitted.
pub const MAX_SHEET_SCENES: usize = 12;
/// The long-side pixel cap of a still look when none is asked for.
pub const DEFAULT_MAX_PX: u32 = 1_000;
/// The long-side pixel cap of a whole contact sheet when none is asked for.
pub const SHEET_DEFAULT_MAX_PX: u32 = 1_600;
/// Total picture bytes one call may send, shared fairly between its views.
pub const MAX_TOTAL_BYTES: usize = 3_000_000;
/// Most elements an explicit before-state document may hold.
pub const MAX_BEFORE_ELEMENTS: usize = 5_000;
const MAX_BEFORE_DOC_BYTES: usize = 4_000_000;
/// Most elements one call may outline.
const MAX_HIGHLIGHTS: usize = 256;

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
    encode(&look_views::join_side_by_side(&left, &right, 12))
}

/// A crop request that does not need a draft: a world rectangle, or a name
/// (drawing, page, all, a scene id, an element id or a stored group name).
// The planning helpers below are the Rust interface for the preview and
// quality builders; their callers land separately, so they are allowed to
// be unused here until then (as in crate::scenes).
#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq)]
pub enum CropSpec {
    Rect(Rect),
    Name(String),
}

impl CropSpec {
    /// Parses one crop value: [x,y,w,h], a keyword or id string, or an object
    /// with crop/at+box/x,y,w,h.
    #[allow(dead_code)]
    pub fn parse(value: &Value) -> Result<Self, String> {
        match value {
            Value::String(word) => Ok(Self::Name(word.trim().to_owned())),
            Value::Array(list)
                if list.len() == 4 && list.iter().all(|v| args::number(v).is_some()) =>
            {
                Ok(Self::Rect(
                    list.iter()
                        .map(|v| args::number(v).unwrap())
                        .collect::<Vec<_>>()
                        .try_into()
                        .unwrap(),
                ))
            }
            Value::Object(map) => {
                for key in ["crop", "region", "area", "rect", "view"] {
                    if let Some(inner) = map.get(key) {
                        return Self::parse(inner);
                    }
                }
                let num = |key: &str| map.get(key).and_then(args::number);
                if let (Some(x), Some(y), Some(w), Some(h)) =
                    (num("x"), num("y"), num("w"), num("h"))
                {
                    return Ok(Self::Rect([x, y, w, h]));
                }
                let pair = |key: &str| -> Option<[f32; 2]> {
                    let list = map.get(key)?.as_array()?;
                    if list.len() != 2 {
                        return None;
                    }
                    Some([args::number(&list[0])?, args::number(&list[1])?])
                };
                if let (Some(at), Some(size)) = (pair("at"), pair("box").or_else(|| pair("size"))) {
                    return Ok(Self::Rect([at[0], at[1], size[0], size[1]]));
                }
                Err("a crop object needs crop, [x,y,w,h], x/y/w/h, or at with box".into())
            }
            _ => Err("expected [x,y,w,h], a keyword, id, group or scene name".into()),
        }
    }
}

/// The world rectangle a crop spec shows in a document. Scene names frame the
/// scene rectangle exactly; ids and groups frame their painted ink, padded.
/// Unlike the tool, which prefers what this run drew for draft drawings, the
/// drawing keyword here means all ink in the document.
#[allow(dead_code)]
pub fn crop_target(document: &Document, canvas: Rect, spec: &CropSpec) -> Result<Rect, String> {
    match spec {
        CropSpec::Rect(rect) => {
            if rect[2] < 0.0 || rect[3] < 0.0 {
                return Err("crop width and height must not be negative".into());
            }
            Ok(*rect)
        }
        CropSpec::Name(name) => match name.as_str() {
            "page" | "view" | "canvas" => Ok(canvas),
            "all" | "everything" | "drawing" => Ok(padded(ink_bounds(document).unwrap_or(canvas))),
            _ => {
                if let Some(rect) = super::scenes::frame_of(document, name) {
                    return Ok(rect);
                }
                let found = document
                    .elements
                    .iter()
                    .any(|e| e.id == *name || e.group.as_deref() == Some(name.as_str()));
                if !found {
                    return Err(format!(
                        "{name:?} is not [x,y,w,h], \"drawing\", \"page\", \"all\", a scene id, an element id or a group"
                    ));
                }
                Ok(padded(
                    ink_selection(document, |e| {
                        e.id == *name || e.group.as_deref() == Some(name.as_str())
                    })
                    .unwrap_or(canvas),
                ))
            }
        },
    }
}

/// How an element differs between two documents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
}

impl ChangeKind {
    pub fn name(&self) -> &'static str {
        match self {
            ChangeKind::Added => "added",
            ChangeKind::Modified => "modified",
            ChangeKind::Deleted => "deleted",
        }
    }
}

/// One element that differs between a base document and the current one, with
/// the bounds to outline it by: its painted bounds in the document that
/// holds it (nominal element bounds on very large documents).
#[derive(Clone, Debug, PartialEq)]
pub struct ChangedElement {
    pub id: String,
    pub kind: ChangeKind,
    pub bounds: Rect,
}

fn ink_of(document: &Document, e: &crate::scene::Element) -> Rect {
    if document.elements.len() <= 512
        && let Some(rect) = ink_selection(document, |x| x.id == e.id)
    {
        return rect;
    }
    geometry::element_bounds(document, e)
}

/// Elements added, changed or deleted going from base to current, in drawing
/// order (deletions last, in base order). The preview and quality builders
/// use this to highlight what a run touched.
pub fn changed_elements(base: &Document, current: &Document) -> Vec<ChangedElement> {
    use std::collections::{HashMap, HashSet};
    let base_by_id: HashMap<&str, &crate::scene::Element> =
        base.elements.iter().map(|e| (e.id.as_str(), e)).collect();
    let mut out = Vec::new();
    let mut present: HashSet<&str> = HashSet::new();
    for e in &current.elements {
        present.insert(e.id.as_str());
        match base_by_id.get(e.id.as_str()) {
            None => out.push(ChangedElement {
                id: e.id.clone(),
                kind: ChangeKind::Added,
                bounds: ink_of(current, e),
            }),
            Some(old) if **old != *e => out.push(ChangedElement {
                id: e.id.clone(),
                kind: ChangeKind::Modified,
                bounds: ink_of(current, e),
            }),
            Some(_) => {}
        }
    }
    for e in &base.elements {
        if !present.contains(e.id.as_str()) {
            out.push(ChangedElement {
                id: e.id.clone(),
                kind: ChangeKind::Deleted,
                bounds: ink_of(base, e),
            });
        }
    }
    out
}

/// One scene of a contact sheet, ready to render: its number (1-based in
/// sheet order), label text without the number, world rectangle and frame.
#[derive(Clone, Debug, PartialEq)]
pub struct SheetScene {
    pub n: u32,
    pub id: String,
    pub label: String,
    pub rect: Rect,
    pub frame: Frame,
}

/// A contact sheet plan: the layout plus one frame per shown scene. total is
/// how many scenes matched before truncation to MAX_SHEET_SCENES.
#[derive(Clone, Debug, PartialEq)]
pub struct SheetPlan {
    pub layout: look_views::SheetLayout,
    pub scenes: Vec<SheetScene>,
    pub total: usize,
}

/// Plans a contact sheet for a document: its scenes in replay order (frames
/// when it has no scene elements), or the named subset in the given order.
pub fn plan_contact_sheet(
    document: &Document,
    only: Option<&[String]>,
    columns: Option<u32>,
    box_px: [u32; 2],
) -> Result<SheetPlan, String> {
    let all = crate::scenes::scenes(document);
    if all.is_empty() {
        return Err("this drawing has no scenes or frames to make a contact sheet from".into());
    }
    let chosen: Vec<crate::scenes::Scene> = match only {
        None => all.clone(),
        Some(ids) => {
            let mut picked = Vec::new();
            for id in ids {
                match all.iter().find(|s| &s.id == id) {
                    Some(scene) => {
                        if !picked
                            .iter()
                            .any(|s: &crate::scenes::Scene| s.id == scene.id)
                        {
                            picked.push(scene.clone());
                        }
                    }
                    None => return Err(format!("scene {id:?} is not in this drawing")),
                }
            }
            picked
        }
    };
    let total = chosen.len();
    let shown: Vec<crate::scenes::Scene> = chosen.into_iter().take(MAX_SHEET_SCENES).collect();
    let mut aspects: Vec<f32> = shown
        .iter()
        .map(|s| {
            let w = (s.rect[2] - s.rect[0]).max(1.0);
            let h = (s.rect[3] - s.rect[1]).max(1.0);
            w / h
        })
        .collect();
    aspects.sort_by(|a, b| a.total_cmp(b));
    let aspect = aspects
        .get(aspects.len() / 2)
        .copied()
        .unwrap_or(16.0 / 9.0)
        .clamp(0.4, 3.0);
    let layout = look_views::sheet_layout(shown.len(), columns, box_px, aspect);
    let scenes = shown
        .into_iter()
        .enumerate()
        .map(|(i, scene)| {
            let rect = [
                scene.rect[0],
                scene.rect[1],
                scene.rect[2] - scene.rect[0],
                scene.rect[3] - scene.rect[1],
            ];
            SheetScene {
                n: i as u32 + 1,
                id: scene.id.clone(),
                label: scene.label.clone().unwrap_or(scene.id),
                rect,
                frame: frame_at(rect, layout.cells[i].image),
            }
        })
        .collect();
    Ok(SheetPlan {
        layout,
        scenes,
        total,
    })
}

/// Renders one frame through a host. The small door preview and quality
/// builders go through instead of building a LookRequest by hand.
#[allow(dead_code)]
pub struct FrameRender<'a> {
    pub document: &'a Document,
    pub assets: &'a [PathBuf],
    pub frame: Frame,
    pub dark: bool,
    pub paper: Option<String>,
    pub grid: bool,
    pub only: &'a [String],
}

/// Renders one frame through a host. The small door preview and quality
/// builders go through instead of building a LookRequest by hand.
#[allow(dead_code)]
pub fn render_view(host: &mut dyn Host, render: &FrameRender) -> Result<Vec<u8>, String> {
    host.look(&LookRequest {
        document: render.document,
        assets: render.assets,
        frame: render.frame,
        dark: render.dark,
        paper: render.paper.clone(),
        grid: render.grid,
        only: render.only.to_vec(),
    })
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum CompareMode {
    SideBySide,
    Overlay,
    Diff,
}

enum BeforeKind {
    /// The frozen document this run started from.
    Base,
    /// An explicit prior document, held in a side slot by the caller.
    Document,
    /// A prior picture.
    Image(ImageSource),
}

#[derive(Clone)]
struct ProblemMeta {
    label: Option<String>,
    code: Option<String>,
    severity: Option<String>,
    source: String,
}

struct ViewDefaults<'a> {
    scale: Option<f32>,
    max_px: u32,
    size: Option<[u32; 2]>,
    only: &'a [String],
}

struct ViewPlan {
    label: Option<String>,
    target: Rect,
    scale: Option<f32>,
    max_px: u32,
    size: Option<[u32; 2]>,
    only: Vec<String>,
    problem: Option<ProblemMeta>,
}

struct HighlightMark {
    id: String,
    kind: String,
    bounds: Rect,
}

struct Rendered {
    png: Vec<u8>,
    extra: Value,
    highlighted: Vec<Value>,
}

struct RenderOpts<'a> {
    dark: bool,
    grid: bool,
    before: Option<&'a BeforeKind>,
    before_doc: Option<&'a Document>,
    beside: Option<&'a ImageSource>,
    compare: CompareMode,
    highlights: &'a [HighlightMark],
    highlights_truncated: usize,
    highlight_color: image::Rgba<u8>,
    highlight_width: u32,
    max_bytes: Option<usize>,
}

fn note_text(frame: &Frame) -> String {
    format!(
        "Picture pixel (px,py) is world ({:.2}+px/{:.5}, {:.2}+py/{:.5}).",
        frame.world[0], frame.scale, frame.world[1], frame.scale
    )
}

fn px_size_from(value: &Value, path: &str, problems: &mut Problems) -> Option<[u32; 2]> {
    let check = |n: u32, problems: &mut Problems| -> Option<u32> {
        if (16..=4096).contains(&n) {
            Some(n)
        } else {
            problems.add(path, "pixel sizes must be 16-4096");
            None
        }
    };
    match value {
        Value::Array(list) if list.len() == 2 => {
            let mut out = [0u32; 2];
            for i in 0..2 {
                let n = args::number(&list[i]).filter(|n| n.fract().abs() < 1e-6 && *n >= 0.0)?;
                out[i] = check(n as u32, problems)?;
            }
            Some(out)
        }
        Value::String(text) => {
            let (a, b) = text.split_once('x')?;
            let pair = [a.trim().parse::<u32>().ok()?, b.trim().parse::<u32>().ok()?];
            let mut out = [0u32; 2];
            for i in 0..2 {
                out[i] = check(pair[i], problems)?;
            }
            Some(out)
        }
        _ => {
            problems.add(path, "expected [width,height] in pixels, each 16-4096");
            None
        }
    }
}

fn parse_highlight(call: &Object, problems: &mut Problems) -> (Vec<String>, bool) {
    match call.get("highlight") {
        None => (Vec::new(), false),
        Some(Value::Bool(true)) => (Vec::new(), true),
        Some(Value::Bool(false)) => (Vec::new(), false),
        Some(Value::String(word)) if word.trim() == "changed" => (Vec::new(), true),
        Some(Value::String(word)) => (vec![word.clone()], false),
        Some(Value::Array(list)) => {
            let mut names = Vec::new();
            let mut changed = false;
            for (i, item) in list.iter().enumerate() {
                match item {
                    Value::String(s) if s.trim() == "changed" => changed = true,
                    Value::String(s) => names.push(s.clone()),
                    other => problems.add(
                        args::at("highlight", i),
                        format!("expected an id, got {}", other),
                    ),
                }
            }
            (names, changed)
        }
        Some(other) => {
            problems.add(
                "highlight",
                format!("expected ids, \"changed\" or true, got {other}"),
            );
            (Vec::new(), false)
        }
    }
}

fn parse_before(
    draft: &Draft,
    value: &Value,
    doc_slot: &mut Option<Document>,
    problems: &mut Problems,
) -> Option<BeforeKind> {
    match value {
        Value::Bool(true) => Some(BeforeKind::Base),
        Value::String(word) if word.trim().eq_ignore_ascii_case("base") => Some(BeforeKind::Base),
        Value::Object(map) if map.contains_key("document") => {
            let doc_value = map.get("document").unwrap();
            let encoded = serde_json::to_string(doc_value).map_or(usize::MAX, |s| s.len());
            if encoded > MAX_BEFORE_DOC_BYTES {
                problems.add(
                    "before.document",
                    format!("the prior document is too large; at most {MAX_BEFORE_DOC_BYTES} bytes as JSON"),
                );
                return None;
            }
            match serde_json::from_value::<Document>(doc_value.clone()) {
                Ok(doc) if doc.elements.len() <= MAX_BEFORE_ELEMENTS => {
                    *doc_slot = Some(doc);
                    Some(BeforeKind::Document)
                }
                Ok(_) => {
                    problems.add(
                        "before.document",
                        format!("the prior document has too many elements; at most {MAX_BEFORE_ELEMENTS}"),
                    );
                    None
                }
                Err(e) => {
                    problems.add("before.document", format!("not a drawing document: {e}"));
                    None
                }
            }
        }
        other => source_value(draft, other, "before", problems).map(BeforeKind::Image),
    }
}

fn classify_keyword(draft: &Draft, word: &str) -> String {
    if matches!(
        word,
        "drawing" | "page" | "view" | "canvas" | "all" | "everything"
    ) || super::scenes::frame_of(&draft.document, word).is_some()
    {
        "keyword".to_string()
    } else {
        "id".to_string()
    }
}

fn first_str(map: &serde_json::Map<String, Value>, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|k| map.get(*k).and_then(Value::as_str).map(str::to_owned))
}

/// The bounds an element is outlined by: its painted ink, nominal if huge.
fn highlight_bounds(draft: &Draft, id: &str) -> Option<Rect> {
    let element = draft.element(id)?;
    Some(ink_of(&draft.document, element))
}

fn build_highlights(
    draft: &Draft,
    names: &[String],
    want_changed: bool,
    before_doc: &Document,
    problems: &mut Problems,
) -> (Vec<HighlightMark>, usize) {
    use std::collections::HashSet;
    let mut marks: Vec<HighlightMark> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    if !names.is_empty() {
        let ids = draft.resolve(names, "highlight", problems);
        for id in ids {
            if seen.insert(id.clone())
                && let Some(bounds) = highlight_bounds(draft, &id)
            {
                marks.push(HighlightMark {
                    id,
                    kind: "specified".to_string(),
                    bounds,
                });
            }
        }
    }
    if want_changed {
        for changed in changed_elements(before_doc, &draft.document) {
            if seen.insert(changed.id.clone()) {
                marks.push(HighlightMark {
                    id: changed.id,
                    kind: changed.kind.name().to_string(),
                    bounds: changed.bounds,
                });
            }
        }
    }
    let truncated = marks.len().saturating_sub(MAX_HIGHLIGHTS);
    marks.truncate(MAX_HIGHLIGHTS);
    (marks, truncated)
}

fn apply_outlines(
    png: Vec<u8>,
    frame: &Frame,
    highlights: &[HighlightMark],
    color: image::Rgba<u8>,
    width: u32,
) -> Result<(Vec<u8>, Vec<Value>), String> {
    let (mut image, _) = decode(&png)?;
    let dims = [image.width(), image.height()];
    let mut metas = Vec::new();
    for mark in highlights {
        let px = look_views::world_to_px(frame.world, frame.scale, mark.bounds, dims);
        if let Some(rect) = px {
            look_views::outline_rect(&mut image, rect, color, width);
            metas.push(json!({
                "id": mark.id,
                "kind": mark.kind,
                "world": mark.bounds.map(geometry::round),
                "px": rect.map(|n| (n * 100.0).round() / 100.0),
            }));
        } else {
            metas.push(json!({
                "id": mark.id,
                "kind": mark.kind,
                "world": mark.bounds.map(geometry::round),
                "px": null,
                "outside": true,
            }));
        }
    }
    Ok((encode(&image)?, metas))
}

fn view_frame(view: &ViewPlan) -> Frame {
    match view.size {
        Some(px) => frame_at(view.target, px),
        None => frame(view.target, view.scale, view.max_px),
    }
}

struct MetaArgs<'a> {
    actual_px: [u32; 2],
    byte_limit: usize,
    extra: &'a Value,
    highlighted: &'a [Value],
}

fn view_meta(
    index: usize,
    view: &ViewPlan,
    frame: &Frame,
    picture: &Picture,
    args: &MetaArgs,
) -> Value {
    let actual_px = args.actual_px;
    let byte_limit = args.byte_limit;
    let extra = args.extra;
    let highlighted = args.highlighted;
    let mut meta = json!({
        "index": index,
        "shows": frame.describe(),
        "note": note_text(frame),
        "requested": {"scale": view.scale, "max_px": view.max_px, "size": view.size, "byte_limit": byte_limit},
        "actual": {"pixels": actual_px, "mime": picture.mime, "bytes": picture.bytes.len()},
        "resized": actual_px != frame.px,
    });
    if let Some(label) = &view.label {
        meta["label"] = json!(label);
    }
    if let Some(asked) = view.scale.filter(|s| frame.scale < s * 0.98) {
        meta["scale_reduced"] = json!(format!(
            "Asked for scale {asked}, shown at {:.3}: a look is at most {} pixels on its long side. Crop a smaller part to see it larger.",
            frame.scale, view.max_px
        ));
    }
    if actual_px != frame.px {
        meta["resize_note"] = json!(format!(
            "The picture was re-encoded to fit the byte limit at {}x{} instead of the framed {}x{}.",
            actual_px[0], actual_px[1], frame.px[0], frame.px[1]
        ));
    }
    if let Some(problem) = &view.problem {
        meta["problem"] = json!({
            "label": problem.label,
            "code": problem.code,
            "severity": problem.severity,
            "source": problem.source,
        });
    }
    if !highlighted.is_empty() {
        meta["highlighted"] = json!(highlighted);
    }
    if let Some(map) = extra.as_object() {
        for (key, value) in map {
            meta[key] = value.clone();
        }
    }
    meta
}

fn render_view_picture(
    host: &mut dyn Host,
    draft: &Draft,
    frame: &Frame,
    only: &[String],
    opts: &RenderOpts,
) -> Result<Rendered, String> {
    let request = LookRequest {
        document: &draft.document,
        assets: &draft.assets,
        frame: *frame,
        dark: opts.dark,
        paper: draft.paper.clone(),
        grid: opts.grid,
        only: only.to_vec(),
    };
    let after_png = host.look(&request)?;
    let post_compare =
        matches!(opts.compare, CompareMode::Overlay | CompareMode::Diff) && opts.before.is_some();
    let (after_png, highlighted) = if post_compare || opts.highlights.is_empty() {
        (after_png, Vec::new())
    } else {
        apply_outlines(
            after_png,
            frame,
            opts.highlights,
            opts.highlight_color,
            opts.highlight_width,
        )?
    };
    if opts.before.is_none() && opts.beside.is_none() {
        return Ok(Rendered {
            png: after_png,
            extra: json!({}),
            highlighted,
        });
    }
    if let Some(source) = opts.beside {
        return match host.read_image(source) {
            Ok(reference) => {
                let (img, _) = decode(&after_png)?;
                let (ref_img, _) = decode(&reference)?;
                let dims = |i: &RgbaImage| [i.width(), i.height()];
                let (left_rect, right_rect) =
                    look_views::join_layout(dims(&img), dims(&ref_img), 12);
                let png = side_by_side(&after_png, &reference)?;
                Ok(Rendered {
                    png,
                    extra: json!({"layout": {
                        "drawing_px": left_rect,
                        "reference_px": right_rect,
                        "reference": "right of the drawing",
                    }}),
                    highlighted,
                })
            }
            Err(e) => Ok(Rendered {
                png: after_png,
                extra: json!({"reference_error": e}),
                highlighted,
            }),
        };
    }
    let before_png = match opts.before {
        Some(BeforeKind::Base) => host.look(&LookRequest {
            document: &draft.base,
            assets: &draft.assets,
            frame: *frame,
            dark: opts.dark,
            paper: draft.paper.clone(),
            grid: opts.grid,
            only: only.to_vec(),
        })?,
        Some(BeforeKind::Document) => host.look(&LookRequest {
            document: opts.before_doc.ok_or("the before document is missing")?,
            assets: &draft.assets,
            frame: *frame,
            dark: opts.dark,
            paper: draft.paper.clone(),
            grid: opts.grid,
            only: only.to_vec(),
        })?,
        Some(BeforeKind::Image(source)) => host.read_image(source)?,
        None => unreachable!("checked above"),
    };
    let (before_img, _) = decode(&before_png)?;
    let (after_img, _) = decode(&after_png)?;
    match opts.compare {
        CompareMode::SideBySide => {
            let dims = |i: &RgbaImage| [i.width(), i.height()];
            let (before_rect, after_rect) =
                look_views::join_layout(dims(&before_img), dims(&after_img), 12);
            let joined = look_views::join_side_by_side(&before_img, &after_img, 12);
            Ok(Rendered {
                png: encode(&joined)?,
                extra: json!({"layout": {
                    "before_px": before_rect,
                    "after_px": after_rect,
                    "gap": 12,
                    "order": "before on the left, current on the right",
                }}),
                highlighted,
            })
        }
        CompareMode::Overlay => {
            let blended = look_views::overlay_images(&after_img, &before_img, 0.5);
            let png = encode(&blended)?;
            let (png, highlighted) = if opts.highlights.is_empty() {
                (png, highlighted)
            } else {
                apply_outlines(
                    png,
                    frame,
                    opts.highlights,
                    opts.highlight_color,
                    opts.highlight_width,
                )?
            };
            Ok(Rendered {
                png,
                extra: json!({"compare": {"mode": "overlay", "before_opacity": 0.5}}),
                highlighted,
            })
        }
        CompareMode::Diff => {
            let (fraction, changed, total) = look_views::diff_stats(&before_img, &after_img, 10);
            let diff = look_views::diff_images(&before_img, &after_img, 10);
            let png = encode(&diff)?;
            let (png, highlighted) = if opts.highlights.is_empty() {
                (png, highlighted)
            } else {
                apply_outlines(
                    png,
                    frame,
                    opts.highlights,
                    opts.highlight_color,
                    opts.highlight_width,
                )?
            };
            Ok(Rendered {
                png,
                extra: json!({"compare": {
                    "mode": "diff",
                    "threshold": 10,
                    "changed_fraction": (fraction * 10_000.0).round() / 10_000.0,
                    "changed_pixels": changed,
                    "total_pixels": total,
                }}),
                highlighted,
            })
        }
    }
}

fn render_contact_sheet(
    draft: &mut Draft,
    host: &mut dyn Host,
    plan: SheetPlan,
    only: &[String],
    opts: &RenderOpts,
) -> Outcome {
    let layout = plan.layout.clone();
    let mut images: Vec<RgbaImage> = Vec::new();
    let mut labels: Vec<String> = Vec::new();
    let mut view_values: Vec<Value> = Vec::new();
    let mut warnings: Vec<Value> = Vec::new();
    let mut successes = 0u32;
    for scene in &plan.scenes {
        let cell = layout.cells[(scene.n - 1) as usize];
        let rendered = (|| -> Result<(RgbaImage, Vec<Value>), String> {
            let request = LookRequest {
                document: &draft.document,
                assets: &draft.assets,
                frame: scene.frame,
                dark: opts.dark,
                paper: draft.paper.clone(),
                grid: opts.grid,
                only: only.to_vec(),
            };
            let png = host.look(&request)?;
            if opts.highlights.is_empty() {
                Ok((decode(&png)?.0, Vec::new()))
            } else {
                let (png, metas) = apply_outlines(
                    png,
                    &scene.frame,
                    opts.highlights,
                    opts.highlight_color,
                    opts.highlight_width,
                )?;
                Ok((decode(&png)?.0, metas))
            }
        })();
        let (image, metas, failed) = match rendered {
            Ok((image, metas)) => {
                successes += 1;
                host.looked(scene.frame.world);
                (image, metas, None)
            }
            Err(e) => {
                warnings.push(json!({"code": "scene_failed", "id": scene.id, "error": e}));
                (
                    RgbaImage::from_pixel(
                        cell.image[0],
                        cell.image[1],
                        look_views::SHEET_BAR_COLOR,
                    ),
                    Vec::new(),
                    Some(e),
                )
            }
        };
        let mut label_text = format!("{}. {}", scene.n, scene.label);
        if failed.is_some() {
            label_text = format!("{label_text} (no picture)");
        }
        let (drawn, truncated, _, _) =
            look_views::sheet_label(&label_text, cell.rect()[2], cell.label_h);
        let mut meta = json!({
            "n": scene.n,
            "id": scene.id,
            "label": scene.label,
            "label_drawn": drawn,
            "truncated": truncated,
            "shows": scene.frame.describe(),
            "cell": cell.rect(),
            "image": cell.image_rect(),
        });
        if !metas.is_empty() {
            meta["highlighted"] = json!(metas);
        }
        if let Some(e) = &failed {
            meta["error"] = json!(e);
        }
        view_values.push(meta);
        images.push(image);
        labels.push(label_text);
    }
    if successes == 0 {
        let first = warnings
            .first()
            .and_then(|w| w["error"].as_str())
            .unwrap_or("no scene could be rendered");
        return Ok(ToolResult {
            value: json!({
                "error": format!("The picture could not be rendered: {first}"),
                "say": "No picture was made. Continue from the measured bounds, or call look again with a smaller crop.",
                "drawing": geometry::content_bounds(&draft.document).map(geometry::report),
                "views": view_values,
            }),
            pictures: Vec::new(),
            error: true,
        });
    }
    let sheet = look_views::composite_sheet(&images, &labels, &layout);
    let png = match encode(&sheet) {
        Ok(png) => png,
        Err(e) => return Ok(ToolResult::error(e)),
    };
    let limit = opts
        .max_bytes
        .unwrap_or(MAX_IMAGE_BYTES)
        .min(MAX_TOTAL_BYTES);
    let picture = match bounded(png, limit) {
        Ok(picture) => picture,
        Err(e) => return Ok(ToolResult::error(e)),
    };
    let actual_px = decode(&picture.bytes)
        .map(|(image, _)| [image.width(), image.height()])
        .unwrap_or(layout.sheet);
    let mut value = json!({
        "contact_sheet": {
            "pixels": layout.sheet,
            "columns": layout.columns,
            "rows": layout.rows,
            "label_h": layout.label_h,
            "gap": layout.gap,
            "scenes": plan.total,
            "shown": plan.scenes.len(),
        },
        "views": view_values,
        "actual": {"pixels": actual_px, "mime": picture.mime, "bytes": picture.bytes.len()},
        "resized": actual_px != layout.sheet,
    });
    if !warnings.is_empty() {
        value["warnings"] = json!(warnings);
    }
    if opts.highlights_truncated > 0 {
        value["opts.highlights_truncated"] = json!(opts.highlights_truncated);
    }
    draft.looks += successes;
    draft.strokes_since_look = 0;
    Ok(ToolResult {
        value,
        pictures: vec![picture],
        error: false,
    })
}

pub(super) fn look(draft: &mut Draft, arguments: &Value, host: &mut dyn Host) -> Outcome {
    let mut problems = Problems::default();
    let call = Object::read(
        arguments,
        "",
        &[
            ("crop", &["region", "area", "rect", "view"]),
            ("crops", &[]),
            ("scale", &["zoom"]),
            ("max_px", &["max_pixels"]),
            ("size", &["px"]),
            ("max_bytes", &[]),
            ("grid", &["grid_overlay"]),
            ("ids", &["only", "elements"]),
            ("beside", &["beside_reference", "reference"]),
            ("before", &[]),
            ("compare", &["comparison"]),
            ("contact_sheet", &[]),
            ("columns", &[]),
            ("scenes", &["scene_ids"]),
            ("highlight", &["outline"]),
            ("highlight_changed", &[]),
            ("highlight_color", &[]),
            ("highlight_width", &[]),
            ("problems", &["issues"]),
            ("theme", &[]),
        ],
        &mut problems,
    );
    let scale = call.number("scale", 0.05..=8.0, &mut problems);
    let grid = call.flag("grid", &mut problems).unwrap_or(false);
    let dark = call
        .one_of(
            "theme",
            &["light", "dark"],
            |t| matches!(t, "light" | "dark").then(|| t == "dark"),
            &[],
            &mut problems,
        )
        .unwrap_or(draft.dark);
    let max_px = call
        .integer("max_px", 16..=4096, &mut problems)
        .map(|n| n as u32);
    let max_bytes = call
        .integer("max_bytes", 1024..=MAX_IMAGE_BYTES as u64, &mut problems)
        .map(|n| n as usize);
    let size = match call.get("size") {
        Some(value) => px_size_from(value, "size", &mut problems),
        None => None,
    };
    let columns = call
        .integer("columns", 1..=6, &mut problems)
        .map(|n| n as u32);
    let sheet = call.flag("contact_sheet", &mut problems).unwrap_or(false);
    let highlight_changed_flag = call
        .flag("highlight_changed", &mut problems)
        .unwrap_or(false);
    let highlight_width = call
        .integer("highlight_width", 1..=16, &mut problems)
        .map(|n| n as u32)
        .unwrap_or(3);
    let highlight_color = match call.colour("highlight_color", &mut problems) {
        Some(text) => match look_views::parse_color(&text) {
            Some(color) => color,
            None => {
                problems.add("highlight_color", "must be a #rrggbb colour");
                look_views::parse_color("#e03131").unwrap()
            }
        },
        None => look_views::parse_color("#e03131").unwrap(),
    };
    let id_names = call.strings("ids", 500, &mut problems);
    let only_ids = draft.resolve(&id_names, "ids", &mut problems);
    let (highlight_names, highlight_changed_word) = parse_highlight(&call, &mut problems);
    let reference = source(draft, &call, "beside", &mut problems);
    let mut before_doc_owned: Option<Document> = None;
    let mut before: Option<BeforeKind> = match call.get("before") {
        Some(value) if !matches!(value, Value::Bool(false)) => {
            parse_before(draft, value, &mut before_doc_owned, &mut problems)
        }
        _ => None,
    };
    let compare_mode = call.one_of(
        "compare",
        &["side_by_side", "overlay", "diff"],
        |t| match t {
            "side_by_side" => Some(CompareMode::SideBySide),
            "overlay" => Some(CompareMode::Overlay),
            "diff" => Some(CompareMode::Diff),
            _ => None,
        },
        &[],
        &mut problems,
    );
    if before.is_none() && compare_mode.is_some() && !call.has("beside") {
        before = Some(BeforeKind::Base);
    }
    let problems_value = call.get("problems");
    let problems_is_true = matches!(problems_value, Some(Value::Bool(true)));
    if size.is_some() && scale.is_some() {
        problems.add(
            "size",
            "give size or scale, not both: size already fixes the scale",
        );
    }
    if before.is_some() && call.has("beside") {
        problems.add("before", "give before or beside, not both");
    }
    if sheet {
        for field in ["crop", "crops"] {
            if call.has(field) {
                problems.add(
                    "contact_sheet",
                    format!("cannot be combined with {field}; a contact sheet shows the scenes"),
                );
            }
        }
        if problems_value.is_some() {
            problems.add("contact_sheet", "cannot be combined with problems");
        }
        if before.is_some() {
            problems.add("contact_sheet", "cannot be combined with before");
        }
        if call.has("beside") {
            problems.add("contact_sheet", "cannot be combined with beside");
        }
    } else {
        if call.has("columns") {
            problems.add("columns", "columns only applies with contact_sheet:true");
        }
        if call.has("scenes") {
            problems.add("scenes", "scenes only applies with contact_sheet:true");
        }
        if problems_value.is_some() && (call.has("crop") || call.has("crops")) {
            problems.add("problems", "give problem zones or a crop, not both");
        }
        if call.has("crop") && call.has("crops") {
            problems.add("crops", "give crops or crop, not both");
        }
    }
    let want_changed = highlight_changed_flag || highlight_changed_word;
    let before_for_changes: &Document = before_doc_owned.as_ref().unwrap_or(&draft.base);
    let (highlights, highlights_truncated) = build_highlights(
        draft,
        &highlight_names,
        want_changed,
        before_for_changes,
        &mut problems,
    );
    let default_max_px = max_px.unwrap_or(DEFAULT_MAX_PX);
    let view_defaults = ViewDefaults {
        scale,
        max_px: default_max_px,
        size,
        only: &only_ids,
    };
    // Plan the views. A contact sheet plans from its scenes; everything else
    // is a list of world targets, one frame each.
    let mut views: Vec<ViewPlan> = Vec::new();
    let mut sheet_plan: Option<SheetPlan> = None;
    if sheet {
        let box_px = size.unwrap_or([max_px.unwrap_or(SHEET_DEFAULT_MAX_PX); 2]);
        let subset_names = call.strings("scenes", MAX_SHEET_SCENES, &mut problems);
        let subset = if subset_names.is_empty() {
            None
        } else {
            Some(subset_names.as_slice())
        };
        match plan_contact_sheet(&draft.document, subset, columns, box_px) {
            Ok(plan) => sheet_plan = Some(plan),
            Err(e) => problems.add("contact_sheet", e),
        }
    } else if problems_is_true {
        if id_names.is_empty() {
            problems.add("ids", "problems:true crops each id in ids; give ids");
        }
        for (i, name) in id_names.iter().enumerate() {
            let path = format!("problems[{i}]");
            let target = target_value(
                draft,
                Some(&Value::String(name.clone())),
                &[],
                &path,
                &mut problems,
            );
            views.push(ViewPlan {
                label: Some(name.clone()),
                target,
                scale,
                max_px: default_max_px,
                size,
                only: Vec::new(),
                problem: Some(ProblemMeta {
                    label: Some(name.clone()),
                    code: None,
                    severity: None,
                    source: classify_keyword(draft, name),
                }),
            });
        }
    } else if problems_value.is_some_and(|v| !matches!(v, Value::Bool(_))) {
        let items = call.list("problems", MAX_CROPS, &mut problems);
        for (i, item) in items.iter().enumerate() {
            if let Some(view) = problem_view(draft, item, i, &view_defaults, &mut problems) {
                views.push(view);
            }
        }
    } else {
        plan_crops(draft, &call, &view_defaults, &mut views, &mut problems);
    }
    problems.check()?;
    if !draft.vision {
        return Ok(ToolResult::error(
            "This model cannot see pictures. Use get_state and the measured bounds instead.",
        ));
    }
    let render_opts = RenderOpts {
        dark,
        grid,
        before: before.as_ref(),
        before_doc: before_doc_owned.as_ref(),
        beside: reference.as_ref(),
        compare: compare_mode.unwrap_or(CompareMode::SideBySide),
        highlights: &highlights,
        highlights_truncated,
        highlight_color,
        highlight_width,
        max_bytes,
    };
    if sheet {
        let Some(plan) = sheet_plan else {
            return Ok(ToolResult::error(
                "The contact sheet could not be planned; see the problems in this call.",
            ));
        };
        return render_contact_sheet(draft, host, plan, &only_ids, &render_opts);
    }
    let total_views = views.len();
    let fair = (MAX_TOTAL_BYTES / total_views.max(1)).max(16_384);
    let byte_limit = max_bytes.unwrap_or(MAX_IMAGE_BYTES).min(fair).max(1024);
    let mut pictures: Vec<Picture> = Vec::new();
    let mut view_values: Vec<Value> = Vec::new();
    let mut warnings: Vec<Value> = Vec::new();
    let mut first_error: Option<String> = None;
    let mut spent = 0usize;
    let mut first_success: Option<usize> = None;
    for (i, view) in views.iter().enumerate() {
        let frame = view_frame(view);
        let rendered = render_view_picture(host, draft, &frame, &view.only, &render_opts);
        match rendered {
            Ok(done) => match bounded(done.png, byte_limit) {
                Ok(picture) => {
                    spent += picture.bytes.len();
                    let actual_px = decode(&picture.bytes)
                        .map(|(image, _)| [image.width(), image.height()])
                        .unwrap_or(frame.px);
                    if first_success.is_none() {
                        first_success = Some(view_values.len());
                    }
                    view_values.push(view_meta(
                        i,
                        view,
                        &frame,
                        &picture,
                        &MetaArgs {
                            actual_px,
                            byte_limit,
                            extra: &done.extra,
                            highlighted: &done.highlighted,
                        },
                    ));
                    host.looked(frame.world);
                    pictures.push(picture);
                }
                Err(e) => {
                    if first_error.is_none() {
                        first_error = Some(e.clone());
                    }
                    warnings.push(json!({"code": "view_failed", "index": i, "error": e}));
                    view_values.push(json!({"index": i, "shows": frame.describe(), "error": "the picture could not be encoded within the byte limit"}));
                }
            },
            Err(e) => {
                if first_error.is_none() {
                    // Reader errors for a before picture read like render errors.
                    first_error = Some(e.clone());
                }
                warnings.push(json!({"code": "view_failed", "index": i, "error": e.clone()}));
                view_values.push(json!({"index": i, "shows": frame.describe(), "error": e}));
            }
        }
    }
    if pictures.is_empty() {
        let first = first_error.unwrap_or_else(|| "no GPU".to_string());
        return Ok(ToolResult {
            value: json!({
                "error": format!("The picture could not be rendered: {first}"),
                "say": "No picture was made. Continue from the measured bounds, or call look again with a smaller crop.",
                "drawing": geometry::content_bounds(&draft.document).map(geometry::report),
                "views": view_values,
            }),
            pictures: Vec::new(),
            error: true,
        });
    }
    let first = &view_values[first_success.expect("a picture succeeded")];
    let mut value = json!({
        "shows": first["shows"].clone(),
        "note": first["note"].clone(),
    });
    if total_views == 1 {
        for key in ["scale_reduced", "layout", "reference_error"] {
            if let Some(inner) = first.get(key) {
                value[key] = inner.clone();
            }
        }
    }
    value["views"] = json!(view_values);
    if !warnings.is_empty() {
        value["warnings"] = json!(warnings);
    }
    if highlights_truncated > 0 {
        value["highlights_truncated"] = json!(highlights_truncated);
    }
    if total_views > 1 {
        value["bytes_total"] = json!(spent);
        value["byte_budget"] = json!(MAX_TOTAL_BYTES);
    }
    draft.looks += pictures.len() as u32;
    draft.strokes_since_look = 0;
    Ok(ToolResult {
        value,
        pictures,
        error: false,
    })
}

fn problem_view(
    draft: &Draft,
    item: &Value,
    index: usize,
    defaults: &ViewDefaults,
    problems: &mut Problems,
) -> Option<ViewPlan> {
    let path = format!("problems[{index}]");
    let view = |target: Rect, meta: ProblemMeta| ViewPlan {
        label: meta.label.clone(),
        target,
        scale: defaults.scale,
        max_px: defaults.max_px,
        size: defaults.size,
        only: defaults.only.to_vec(),
        problem: Some(meta),
    };
    match item {
        Value::String(word) => {
            let target = target_value(draft, Some(item), &[], &path, problems);
            Some(view(
                target,
                ProblemMeta {
                    label: None,
                    code: None,
                    severity: None,
                    source: classify_keyword(draft, word),
                },
            ))
        }
        Value::Array(_) => {
            let rect = rect_value(item, &path, problems)?;
            Some(view(
                padded(rect),
                ProblemMeta {
                    label: None,
                    code: None,
                    severity: None,
                    source: "rect".to_string(),
                },
            ))
        }
        Value::Object(map) => {
            let label = first_str(map, &["label", "title", "name", "say", "message", "note"]);
            let code = first_str(map, &["code"]);
            let severity = first_str(map, &["severity", "level"]);
            let meta = |source: &str| ProblemMeta {
                label: label.clone(),
                code: code.clone(),
                severity: severity.clone(),
                source: source.to_string(),
            };
            if let Some(id) = first_str(map, &["id", "element"]) {
                let target = target_value(draft, Some(&Value::String(id)), &[], &path, problems);
                Some(view(target, meta("id")))
            } else if let Some(crop) = map
                .get("crop")
                .or_else(|| map.get("rect"))
                .or_else(|| map.get("zone"))
            {
                if crop.is_string() {
                    let target = target_value(draft, Some(crop), &[], &path, problems);
                    Some(view(target, meta("id")))
                } else {
                    let rect = rect_value(crop, &path, problems)?;
                    Some(view(padded(rect), meta("rect")))
                }
            } else if map.contains_key("at") {
                let rect = rect_value(item, &path, problems)?;
                Some(view(padded(rect), meta("rect")))
            } else {
                problems.add(&path, "a problem needs id, crop, rect or at with box");
                None
            }
        }
        other => {
            problems.add(
                &path,
                format!(
                    "expected an id, [x,y,w,h] or an object with id, crop or rect, got {other}"
                ),
            );
            None
        }
    }
}

fn plan_crops(
    draft: &Draft,
    call: &Object,
    defaults: &ViewDefaults,
    views: &mut Vec<ViewPlan>,
    problems: &mut Problems,
) {
    let items: Option<Vec<Value>> = if call.has("crops") {
        Some(call.list("crops", MAX_CROPS, problems))
    } else {
        match call.get("crop") {
            Some(Value::Array(list)) if !list.is_empty() && list.iter().any(|v| !v.is_number()) => {
                Some(list.clone())
            }
            _ => None,
        }
    };
    let Some(items) = items else {
        let target = target_value(draft, call.get("crop"), defaults.only, "crop", problems);
        views.push(ViewPlan {
            label: None,
            target,
            scale: defaults.scale,
            max_px: defaults.max_px,
            size: defaults.size,
            only: defaults.only.to_vec(),
            problem: None,
        });
        return;
    };
    for (i, item) in items.iter().enumerate() {
        let path = if call.has("crops") {
            format!("crops[{i}]")
        } else {
            format!("crop[{i}]")
        };
        match item {
            Value::String(_) | Value::Array(_) => {
                let target = target_value(draft, Some(item), &[], &path, problems);
                views.push(ViewPlan {
                    label: None,
                    target,
                    scale: defaults.scale,
                    max_px: defaults.max_px,
                    size: defaults.size,
                    only: defaults.only.to_vec(),
                    problem: None,
                });
            }
            Value::Object(_) => {
                let object = Object::read(
                    item,
                    &path,
                    &[
                        ("crop", &["region", "area", "rect", "view"]),
                        ("label", &["title", "name"]),
                        ("scale", &["zoom"]),
                        ("max_px", &["max_pixels"]),
                        ("size", &["px"]),
                        ("ids", &["only", "elements"]),
                    ],
                    problems,
                );
                let item_scale = object.number("scale", 0.05..=8.0, problems).or(defaults.scale);
                let item_max_px = object
                    .integer("max_px", 16..=4096, problems)
                    .map(|n| n as u32)
                    .unwrap_or(defaults.max_px);
                let item_size = match object.get("size") {
                    Some(value) => px_size_from(value, &format!("{path}.size"), problems).or(defaults.size),
                    None => defaults.size,
                };
                if item_size.is_some() && item_scale.is_some() && object.has("scale") {
                    problems.add(
                        format!("{path}.size"),
                        "give size or scale, not both: size already fixes the scale",
                    );
                }
                let item_only = if object.has("ids") {
                    let names = object.strings("ids", 500, problems);
                    draft.resolve(&names, &format!("{path}.ids"), problems)
                } else {
                    defaults.only.to_vec()
                };
                let crop_value = object.get("crop");
                let target = match crop_value {
                    Some(value) => target_value(draft, Some(value), &[], &format!("{path}.crop"), problems),
                    None => target_value(draft, Some(item), &[], &path, problems),
                };
                views.push(ViewPlan {
                    label: object.text("label", 120, problems),
                    target,
                    scale: item_scale,
                    max_px: item_max_px,
                    size: item_size,
                    only: item_only,
                    problem: None,
                });
            }
            other => problems.add(
                &path,
                format!("expected [x,y,w,h], a keyword, id, group, scene or an object with crop, got {other}"),
            ),
        }
    }
}

/// The part of the world to show: the crop argument, the ids, or the default.
fn target_value(
    draft: &Draft,
    crop: Option<&Value>,
    ids: &[String],
    path: &str,
    problems: &mut Problems,
) -> Rect {
    let of = |ids: &[String]| ink_selection(&draft.document, |e| ids.contains(&e.id));
    let all = ink_bounds(&draft.document);
    let added: std::collections::HashSet<&str> = draft.added().map(|e| e.id.as_str()).collect();
    let drawn = ink_selection(&draft.document, |e| added.contains(e.id.as_str()));
    match crop {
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
                    let found = draft.resolve(&[name.to_owned()], path, &mut missing);
                    if found.is_empty() {
                        problems.add(path, format!("{name:?} is not [x,y,w,h], \"drawing\", \"page\", \"all\", an element id or a group"));
                    }
                    padded(of(&found).unwrap_or(draft.canvas))
                }
            }
        }
        Some(Value::Array(list))
            if list.len() != 4 || list.iter().any(|v| args::number(v).is_none()) =>
        {
            problems.add(path, "expected [x,y,w,h]");
            draft.canvas
        }
        Some(value) => rect_value(value, path, problems).unwrap_or(draft.canvas),
    }
}

/// Parses a world rectangle from [x,y,w,h], a JSON text of one, or an
/// at+box / x,y,w,h object.
fn rect_value(value: &Value, path: &str, problems: &mut Problems) -> Option<Rect> {
    let parsed;
    let value = match value {
        Value::String(text) if text.trim_start().starts_with(['[', '{']) => {
            match serde_json::from_str::<Value>(text) {
                Ok(inner) => {
                    parsed = inner;
                    &parsed
                }
                Err(_) => value,
            }
        }
        other => other,
    };
    let rect = match value {
        Value::Array(list) if list.len() == 4 => {
            let mut out = [0.0f32; 4];
            for i in 0..4 {
                out[i] = args::number(&list[i])?;
            }
            Some(out)
        }
        Value::Object(map) => {
            let num = |key: &str| map.get(key).and_then(args::number);
            if let (Some(x), Some(y), Some(w), Some(h)) = (num("x"), num("y"), num("w"), num("h")) {
                Some([x, y, w, h])
            } else {
                let pair = |key: &str| -> Option<[f32; 2]> {
                    let list = map.get(key)?.as_array()?;
                    if list.len() != 2 {
                        return None;
                    }
                    Some([args::number(&list[0])?, args::number(&list[1])?])
                };
                match (pair("at"), pair("box").or_else(|| pair("size"))) {
                    (Some(at), Some(size)) => Some([at[0], at[1], size[0], size[1]]),
                    _ => None,
                }
            }
        }
        _ => None,
    };
    match rect {
        Some(rect) if rect[2] < 0.0 || rect[3] < 0.0 => {
            problems.add(path, "width and height must not be negative");
            None
        }
        Some(rect) => Some(rect),
        None => {
            problems.add(path, "expected [x,y,w,h]");
            None
        }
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
        // Framing math is measured against a fixed page, not the ambient default.
        d.canvas = [0.0, 0.0, 1200.0, 800.0];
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
        // Framing math is measured against a fixed page, not the ambient default.
        d.canvas = [0.0, 0.0, 1200.0, 800.0];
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

    #[test]
    fn multiple_crops_return_one_picture_each_with_honest_views() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        run(
            &mut d,
            "draw",
            json!({"group":"fish","strokes":[{"points":[[100,100],[300,200]]}]}),
        );
        let mut host = Recorder::default();
        let result = call(
            &mut d,
            "look",
            &json!({"crops":[[0,0,200,100],"fish",{"crop":[400,0,200,100],"label":"side","scale":2}]}),
            &mut host,
        );
        assert!(!result.error, "{}", result.value);
        assert_eq!(result.pictures.len(), 3);
        let views = result.value["views"].as_array().unwrap();
        assert_eq!(views.len(), 3);
        assert_eq!(result.value["shows"], views[0]["shows"]);
        assert_eq!(views[2]["label"], "side");
        assert_eq!(views[2]["shows"]["pixels"], json!([400, 200]));
        assert!(result.value["bytes_total"].as_u64().is_some());
        for (i, picture) in result.pictures.iter().enumerate() {
            let (image, _) = decode(&picture.bytes).unwrap();
            assert_eq!(
                json!([image.width(), image.height()]),
                views[i]["actual"]["pixels"],
                "view {i} actual pixels"
            );
            assert_eq!(views[i]["resized"], false);
            assert!(
                picture.bytes.len()
                    <= views[i]["requested"]["byte_limit"].as_u64().unwrap() as usize
            );
        }
        assert_eq!(host.looks.len(), 3);
        assert_eq!(d.looks, 3);
    }

    #[test]
    fn too_many_crops_and_conflicting_fields_are_refused() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        let many: Vec<Value> = (0..9).map(|i| json!([i * 10, 0, 10, 10])).collect();
        assert!(fails(&mut d, "look", json!({"crops":many})).contains("crops"));
        assert!(
            fails(
                &mut d,
                "look",
                json!({"crop":"drawing","crops":[[0,0,10,10]]})
            )
            .contains("not both")
        );
        assert!(
            fails(
                &mut d,
                "look",
                json!({"crop":[0,0,100,100],"size":[100,100],"scale":1})
            )
            .contains("not both")
        );
        assert!(
            fails(
                &mut d,
                "look",
                json!({"contact_sheet":true,"crop":"drawing"})
            )
            .contains("contact_sheet")
        );
        assert!(
            fails(
                &mut d,
                "look",
                json!({"contact_sheet":true,"before":"base"})
            )
            .contains("contact_sheet")
        );
        assert!(fails(&mut d, "look", json!({"before":"base","beside":"x"})).contains("not both"));
        assert!(fails(&mut d, "look", json!({"columns":2})).contains("columns"));
    }

    #[test]
    fn export_size_and_max_px_are_honoured_and_reported() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        let mut host = Recorder::default();
        let result = call(
            &mut d,
            "look",
            &json!({"crop":[0,0,192,108],"size":[1920,1080]}),
            &mut host,
        );
        assert!(!result.error, "{}", result.value);
        assert_eq!(result.value["shows"]["pixels"], json!([1920, 1080]));
        assert!((result.value["shows"]["scale"].as_f64().unwrap() - 10.0).abs() < 1e-4);
        assert_eq!(
            result.value["views"][0]["requested"]["size"],
            json!([1920, 1080])
        );
        let (image, _) = decode(&result.pictures[0].bytes).unwrap();
        assert_eq!([image.width(), image.height()], [1920, 1080]);
        let wide = run(
            &mut d,
            "look",
            json!({"crop":[0,0,7000,700],"scale":0.3,"max_px":4096}),
        );
        assert!(wide.get("scale_reduced").is_none(), "{wide}");
        // 7000x700 at scale 0.3, with the short side padded to the 8:1 limit.
        assert_eq!(wide["shows"]["pixels"], json!([2100, 263]));
    }

    fn two_scene_draft() -> Draft {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        run(
            &mut d,
            "shapes",
            json!({"shapes": [
                {"id": "a1", "kind": "rect", "at": [20, 20], "box": [60, 40]},
                {"id": "b1", "kind": "rect", "at": [420, 20], "box": [60, 40]},
            ]}),
        );
        run(
            &mut d,
            "scenes",
            json!({"set": [
                {"id": "sa", "at": [0, 0], "box": [300, 200], "label": "Ink"},
                {"id": "sb", "at": [400, 0], "box": [300, 200], "label": "Shapes"},
            ]}),
        );
        d
    }

    #[test]
    fn contact_sheet_labels_every_scene_and_honours_a_subset() {
        let mut d = two_scene_draft();
        let mut host = Recorder::default();
        let result = call(
            &mut d,
            "look",
            &json!({"contact_sheet":true,"size":[800,600]}),
            &mut host,
        );
        assert!(!result.error, "{}", result.value);
        assert_eq!(result.pictures.len(), 1);
        let views = result.value["views"].as_array().unwrap();
        assert_eq!(views.len(), 2);
        assert_eq!(views[0]["label"], "Ink");
        assert!(
            views[0]["label_drawn"]
                .as_str()
                .unwrap()
                .starts_with("1. Ink"),
            "{}",
            views[0]
        );
        assert_eq!(views[1]["n"], json!(2));
        assert_eq!(result.value["contact_sheet"]["scenes"], json!(2));
        let (image, _) = decode(&result.pictures[0].bytes).unwrap();
        assert_eq!(
            json!([image.width(), image.height()]),
            result.value["actual"]["pixels"]
        );
        assert_eq!(host.looks.len(), 2);
        let subset = run(
            &mut d,
            "look",
            json!({"contact_sheet":true,"scenes":["sb"]}),
        );
        assert_eq!(subset["views"].as_array().unwrap().len(), 1);
        assert_eq!(subset["views"][0]["id"], "sb");
        assert!(
            fails(
                &mut d,
                "look",
                json!({"contact_sheet":true,"scenes":["nope"]})
            )
            .contains("nope")
        );
    }

    #[test]
    fn long_scene_labels_truncate_with_an_ellipsis() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        run(
            &mut d,
            "scenes",
            json!({"set": [{"id": "s", "at": [0, 0], "box": [300, 200], "label": "A very long scene label that cannot fit in one small cell"}]}),
        );
        let result = call(
            &mut d,
            "look",
            &json!({"contact_sheet":true,"size":[320,240]}),
            &mut Recorder::default(),
        );
        assert!(!result.error, "{}", result.value);
        let view = &result.value["views"][0];
        assert_eq!(view["truncated"], true);
        assert!(
            view["label_drawn"].as_str().unwrap().ends_with('\u{2026}'),
            "{view}"
        );
    }

    #[test]
    fn before_base_compares_side_by_side_and_diff_marks_changes() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        run(
            &mut d,
            "draw",
            json!({"strokes":[{"points":[[10,10],[90,90]]}]}),
        );
        let mut host = Recorder::default();
        let result = call(
            &mut d,
            "look",
            &json!({"crop":[0,0,200,100],"before":"base"}),
            &mut host,
        );
        assert!(!result.error, "{}", result.value);
        assert_eq!(result.value["layout"]["before_px"], json!([0, 0, 800, 400]));
        assert_eq!(
            result.value["layout"]["after_px"],
            json!([812, 0, 800, 400])
        );
        let (image, _) = decode(&result.pictures[0].bytes).unwrap();
        assert_eq!([image.width(), image.height()], [1612, 400]);

        let mut dark_bytes = Vec::new();
        image::RgbaImage::from_pixel(50, 50, image::Rgba([10, 10, 10, 255]))
            .write_to(&mut Cursor::new(&mut dark_bytes), ImageFormat::Png)
            .unwrap();
        let diff = call(
            &mut d,
            "look",
            &json!({"crop":[0,0,100,100],"before":STANDARD.encode(dark_bytes),"compare":"diff"}),
            &mut Recorder::default(),
        );
        assert!(!diff.error, "{}", diff.value);
        let compare = &diff.value["views"][0]["compare"];
        assert_eq!(compare["mode"], "diff");
        assert!(
            compare["changed_fraction"].as_f64().unwrap() > 0.9,
            "{compare}"
        );
        let (image, _) = decode(&diff.pictures[0].bytes).unwrap();
        assert!(
            image
                .pixels()
                .any(|p| *p == image::Rgba([255, 45, 85, 255]))
        );
    }

    #[test]
    fn an_explicit_prior_document_can_be_the_before_state() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        let mut old = Document::default();
        let mut e = Element::new("rect", 0.0, 0.0);
        e.id = "old".into();
        (e.w, e.h) = (50.0, 50.0);
        old.elements.push(e);
        let result = call(
            &mut d,
            "look",
            &json!({"crop":[0,0,100,100],"before":{"document":serde_json::to_value(&old).unwrap()}}),
            &mut Recorder::default(),
        );
        assert!(!result.error, "{}", result.value);
        assert!(result.value["views"][0]["layout"]["before_px"].is_array());
        assert!(
            fails(&mut d, "look", json!({"before":{"document":{"nope":1}}})).contains("document")
        );
    }

    #[test]
    fn highlights_outline_specified_and_changed_elements() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        run(
            &mut d,
            "shapes",
            json!({"shapes":[{"id":"box1","kind":"rect","at":[10,10],"box":[100,50]}]}),
        );
        let mut host = Recorder::default();
        let result = call(
            &mut d,
            "look",
            &json!({"crop":[0,0,200,100],"highlight_changed":true}),
            &mut host,
        );
        assert!(!result.error, "{}", result.value);
        let hl = result.value["views"][0]["highlighted"].as_array().unwrap();
        assert_eq!(hl.len(), 1, "{}", result.value);
        assert_eq!(hl[0]["id"], "box1");
        assert_eq!(hl[0]["kind"], "added");
        let px = hl[0]["px"].as_array().unwrap();
        let (image, _) = decode(&result.pictures[0].bytes).unwrap();
        let corner = image.get_pixel(
            px[0].as_f64().unwrap() as u32,
            px[1].as_f64().unwrap() as u32,
        );
        assert_eq!(*corner, image::Rgba([224, 49, 49, 255]));
        let specified = run(
            &mut d,
            "look",
            json!({"crop":[0,0,200,100],"highlight":["box1"],"highlight_color":"#00ff00"}),
        );
        assert_eq!(specified["views"][0]["highlighted"][0]["kind"], "specified");
        assert!(fails(&mut d, "look", json!({"highlight":["nope"]})).contains("nope"));

        let mut d2 = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        let mut e = Element::new("rect", 10.0, 10.0);
        e.id = "gone".into();
        (e.w, e.h) = (20.0, 20.0);
        std::sync::Arc::make_mut(&mut d2.base).elements.push(e);
        let deleted = call(
            &mut d2,
            "look",
            &json!({"crop":[0,0,100,100],"highlight_changed":true}),
            &mut Recorder::default(),
        );
        assert_eq!(
            deleted.value["views"][0]["highlighted"][0]["kind"],
            "deleted"
        );
    }

    #[test]
    fn problems_crop_each_id_and_zone() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        run(
            &mut d,
            "shapes",
            json!({"shapes":[{"id":"title","kind":"rect","at":[10,10],"box":[80,30]}]}),
        );
        let mut host = Recorder::default();
        let result = call(
            &mut d,
            "look",
            &json!({"problems":[{"id":"title","code":"overflow","severity":"high"},[300,300,100,80]]}),
            &mut host,
        );
        assert!(!result.error, "{}", result.value);
        assert_eq!(result.pictures.len(), 2);
        let views = result.value["views"].as_array().unwrap();
        assert_eq!(views[0]["problem"]["code"], "overflow");
        assert_eq!(views[0]["problem"]["severity"], "high");
        assert_eq!(views[0]["problem"]["source"], "id");
        assert_eq!(views[1]["problem"]["source"], "rect");
        let world: Vec<f64> = views[0]["shows"]["world"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect();
        assert!(world[0] <= 10.0 && world[1] <= 10.0, "{views:?}");
        assert!(fails(&mut d, "look", json!({"problems":["nope"]})).contains("problems[0]"));
        let by_ids = run(&mut d, "look", json!({"problems":true,"ids":["title"]}));
        assert_eq!(by_ids["views"].as_array().unwrap().len(), 1);
        assert_eq!(by_ids["views"][0]["label"], "title");
    }

    #[test]
    fn changed_elements_reports_added_modified_and_deleted() {
        let mut base = Document::default();
        for (id, x) in [("keep", 0.0), ("move", 100.0), ("gone", 200.0)] {
            let mut e = Element::new("rect", x, 0.0);
            e.id = id.into();
            (e.w, e.h) = (10.0, 10.0);
            base.elements.push(e);
        }
        let mut current = base.clone();
        current.elements.retain(|e| e.id != "gone");
        for e in &mut current.elements {
            if e.id == "move" {
                e.x = 150.0;
            }
        }
        let mut added = Element::new("rect", 300.0, 0.0);
        added.id = "new".into();
        (added.w, added.h) = (10.0, 10.0);
        current.elements.push(added);
        let changed = changed_elements(&base, &current);
        let summary: Vec<(&str, &str)> = changed
            .iter()
            .map(|c| (c.id.as_str(), c.kind.name()))
            .collect();
        assert_eq!(
            summary,
            vec![("move", "modified"), ("new", "added"), ("gone", "deleted")]
        );
    }

    #[test]
    fn rust_planning_helpers_resolve_crops_and_sheets() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        run(
            &mut d,
            "shapes",
            json!({"shapes":[{"id":"b1","kind":"rect","at":[20,20],"box":[60,40]}]}),
        );
        run(
            &mut d,
            "scenes",
            json!({"set":[{"id":"sa","at":[0,0],"box":[300,200],"label":"Ink"}]}),
        );
        let doc = &d.document;
        let canvas = [0.0, 0.0, 1200.0, 800.0];
        assert_eq!(
            crop_target(doc, canvas, &CropSpec::Rect([5.0, 6.0, 70.0, 80.0])).unwrap(),
            [5.0, 6.0, 70.0, 80.0]
        );
        assert_eq!(
            crop_target(doc, canvas, &CropSpec::Name("page".into())).unwrap(),
            canvas
        );
        assert_eq!(
            crop_target(doc, canvas, &CropSpec::Name("sa".into())).unwrap(),
            [0.0, 0.0, 300.0, 200.0]
        );
        assert!(crop_target(doc, canvas, &CropSpec::Name("nope".into())).is_err());
        let plan = plan_contact_sheet(doc, None, None, [800, 600]).unwrap();
        assert_eq!(plan.total, 1);
        assert_eq!(plan.scenes[0].label, "Ink");
        assert_eq!(plan.scenes[0].frame.px, plan.layout.cells[0].image);
        assert!(plan_contact_sheet(&Document::default(), None, None, [800, 600]).is_err());
    }

    #[test]
    fn script_look_gets_the_same_multi_crop_result() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        let outcome = super::super::script::run_in(
            &mut d,
            "canvas.look({crops:[[0,0,100,100],[0,0,50,50]]}); 'seen'",
            &super::super::script::Context::default(),
            &mut Recorder::default(),
        );
        assert!(outcome.ok, "{:?}", outcome.error);
        assert_eq!(outcome.pictures.len(), 2);
    }
}
