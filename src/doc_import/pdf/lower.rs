//! Native lowering: turns one [`PageIr`] into ordinary editable Crtalo elements.
//!
//! Coordinates are converted from display points (top-left, y down) to world units at 96 dpi by
//! default (`pt × 4/3`). Text blocks become editable text elements, simple rules and fills become
//! native lines and rectangles, safe images become content-addressed image elements, inferred
//! tables become native table elements, and every region that cannot be represented safely is
//! kept as an explicit preserved region. With a local raster helper present, preserved regions
//! can be flattened to locked cropped image elements; without it they stay labelled placeholders
//! with an explicit warning. Refused pages are never rasterized and never expose source content.

use std::collections::HashSet;
use std::io::Cursor;
use std::path::Path;

use crate::scene::{
    Align, Author, Dash, Element, Font as SceneFont, Hand, ImageData, Style, TableData,
};

use super::display::{Encoded, PathSeg, RectPt, rect_area, rect_intersect};
use super::error::{Fault, Issue, Res, Severity};
use super::font::Family;
use super::limits::{Deadline, Limits};
use super::raster;
use super::{
    ExtractOptions, PageIr, PdfReader, PreservedRegion, Shape, ShapeKind, Tools, merge_preserved,
};

/// Default world units per point: 96 world units per inch (`pt × 4/3`).
pub const DEFAULT_SCALE: f32 = 4.0 / 3.0;

#[derive(Debug, Clone, PartialEq)]
pub struct LowerOptions {
    /// World units per display point. Defaults to 4/3 (smart-import §8.1).
    pub scale: f32,
    pub include_text: bool,
    pub include_images: bool,
    pub include_tables: bool,
    /// Use the optional local raster helper to flatten preserved regions when it is present.
    pub raster_fallback: bool,
    /// Long edge in pixels requested from the raster helper (clamped by the helper).
    pub raster_long_edge: u32,
}

impl Default for LowerOptions {
    fn default() -> Self {
        Self {
            scale: DEFAULT_SCALE,
            include_text: true,
            include_images: true,
            include_tables: true,
            raster_fallback: true,
            raster_long_edge: 1600,
        }
    }
}

/// Image bytes produced by lowering, named with Crtalo's content-address scheme
/// (`sha256-<64 hex>.<png|jpg|webp|svg>`). Stage these bytes with the existing asset store.
#[derive(Debug, Clone, PartialEq)]
pub struct PageAsset {
    pub name: String,
    pub bytes: Vec<u8>,
    pub mime: &'static str,
    pub natural: [f32; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreservedHandling {
    /// Flattened to a locked image element cropped from the local raster helper's page render.
    RasterCrop,
    /// Kept as a locked labelled placeholder rectangle; no verified rendition was available.
    Placeholder,
    /// Content is covered by a native covering object and is not exposed (no element of its own).
    NativeCover,
}

/// How one preserved source region ended up in the lowered page.
#[derive(Debug, Clone, PartialEq)]
pub struct LoweredPreserved {
    pub bbox_pt: RectPt,
    /// Stable reason code; never carries source text.
    pub reason: &'static str,
    pub handling: PreservedHandling,
    /// The locked image or placeholder element covering this region, if any.
    pub element_id: Option<String>,
}

/// Result of lowering one PDF page to native editable Crtalo elements.
#[derive(Debug, Clone, PartialEq)]
pub struct NativePage {
    pub ordinal: u32,
    pub label: String,
    pub extent_pt: [f64; 2],
    pub extent_world: [f32; 2],
    pub rotate: u32,
    /// Ordered native elements (paint order; later elements draw above earlier ones).
    pub elements: Vec<Element>,
    /// Content-addressed assets referenced by image elements above.
    pub assets: Vec<PageAsset>,
    /// Every preserved region and how it was handled.
    pub preserved: Vec<LoweredPreserved>,
    pub issues: Vec<Issue>,
    /// Set when the page was refused (for example a redaction annotation); no content is exposed.
    pub refused: Option<&'static str>,
    /// Little decodable text over a dominant image: local OCR is worth offering (opt-in).
    pub scan_suspect: bool,
    /// Human-readable warnings, including missing optional helper notices.
    pub warnings: Vec<String>,
    /// True when the raster helper produced at least one sanitized crop for this page.
    pub used_raster: bool,
    /// Version string of the raster helper when it was actually used.
    pub raster_version: Option<String>,
}

struct RasterSource<'a> {
    raster: &'a raster::Raster,
    pdf: &'a [u8],
    ordinal: u32,
    long_edge: u32,
    work_dir: &'a Path,
    extent: [f64; 2],
    full: Option<Result<image::DynamicImage, String>>,
}

impl<'a> RasterSource<'a> {
    fn crop(&mut self, region: &RectPt) -> Result<(Vec<u8>, [f32; 2]), String> {
        if self.full.is_none() {
            let rendered = match raster::render_png(self.raster, self.pdf, self.ordinal, self.long_edge, self.work_dir) {
                Ok(png) => image::load_from_memory(&png).map_err(|e| format!("cannot decode rendered page: {e}")),
                Err(e) => Err(match e {
                    Fault::Budget(w) => format!("raster render exceeded budget ({w})"),
                    Fault::Tool(why) => format!("raster helper unavailable ({why})"),
                    other => format!("raster helper failed: {other}"),
                }),
            };
            self.full = Some(rendered);
        }
        let img = match self.full.as_ref().expect("filled above") {
            Ok(img) => img,
            Err(e) => return Err(e.clone()),
        };
        let (pw, ph) = (img.width() as f64, img.height() as f64);
        let (ew, eh) = (self.extent[0].max(1e-6), self.extent[1].max(1e-6));
        let clamp_region = rect_intersect(region, &[0.0, 0.0, ew, eh]);
        if rect_area(&clamp_region) <= 1e-9 {
            return Err("preserved region is outside the page".into());
        }
        let sx = pw / ew;
        let sy = ph / eh;
        let x0 = (clamp_region[0] * sx).floor().clamp(0.0, (pw - 1.0).max(0.0)) as u32;
        let y0 = (clamp_region[1] * sy).floor().clamp(0.0, (ph - 1.0).max(0.0)) as u32;
        let x1 = (clamp_region[2] * sx).ceil().clamp((x0 + 1) as f64, pw) as u32;
        let y1 = (clamp_region[3] * sy).ceil().clamp((y0 + 1) as f64, ph) as u32;
        let cropped = img.crop_imm(x0, y0, x1 - x0, y1 - y0);
        let mut png = Vec::new();
        cropped
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .map_err(|e| format!("cannot encode preserved crop: {e}"))?;
        Ok((png, [cropped.width() as f32, cropped.height() as f32]))
    }
}

/// Lowers an already extracted page without running optional helpers. Preserved regions become
/// locked placeholders (a warning says raster fallback was not run). Use [`convert_page`] for the
/// full open → extract → lower path with the optional raster helper.
pub fn lower_page(ir: &PageIr, opts: &LowerOptions) -> NativePage {
    let out = lower_inner(ir, opts, None, Some("raster helper not run by lower_page"));
    out
}

/// Opens a PDF snapshot, extracts one page (one-based ordinal) and lowers it to native elements.
///
/// Optional helpers are used only when present: with `tools.raster` set and
/// `opts.raster_fallback` enabled, non-refused preserved regions are flattened to locked crops of a
/// sanitized page render; without the helper, or when it fails, the regions stay locked
/// placeholders and an explicit warning is returned. Refused pages are never rasterized.
pub fn convert_page(
    bytes: &[u8],
    ordinal: u32,
    opts: &LowerOptions,
    tools: &Tools,
    work_dir: &Path,
) -> Res<NativePage> {
    if !opts.scale.is_finite() || opts.scale <= 0.0 || opts.scale > 100.0 {
        return Err(Fault::Unsupported("lowering scale"));
    }
    let reader = PdfReader::open(bytes, Limits::default())?;
    let extract = ExtractOptions {
        include_images: opts.include_images,
        include_tables: opts.include_tables,
    };
    let ir = reader.extract_page(ordinal, &extract, Deadline::none())?;
    if ir.refused.is_some() {
        return Ok(lower_inner(&ir, opts, None, None));
    }
    if !opts.raster_fallback {
        return Ok(lower_inner(&ir, opts, None, None));
    }
    match tools.raster.as_ref() {
        Some(r) => {
            let mut source = RasterSource {
                raster: r,
                pdf: bytes,
                ordinal,
                long_edge: opts.raster_long_edge,
                work_dir,
                extent: ir.extent_pt,
                full: None,
            };
            Ok(lower_inner(&ir, opts, Some(&mut source), None))
        }
        None => Ok(lower_inner(&ir, opts, None, Some("raster helper not installed"))),
    }
}

/// Convenience wrapper around [`convert_page`] with default options (4/3 world scale, all content
/// kinds included, raster fallback enabled when the helper is present).
pub fn convert_page_default(bytes: &[u8], ordinal: u32, tools: &Tools, work_dir: &Path) -> Res<NativePage> {
    convert_page(bytes, ordinal, &LowerOptions::default(), tools, work_dir)
}

fn fresh_id() -> String {
    format!("el_pdf_{}", uuid::Uuid::new_v4().simple())
}

fn hex(rgb: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])
}

fn is_near_black(rgb: [u8; 3]) -> bool {
    rgb[0] <= 0x2a && rgb[1] <= 0x2a && rgb[2] <= 0x2a
}

fn has_opaque_fill_behind(ir: &PageIr, bbox: RectPt, order: u32) -> bool {
    const EPS: f64 = 1.0;
    ir.shapes.iter().any(|s| {
        s.order < order
            && s.fill.is_some()
            && s.opacity >= 0.25
            && s.kind == ShapeKind::Rect
            && bbox[0] >= s.bbox[0] - EPS
            && bbox[1] >= s.bbox[1] - EPS
            && bbox[2] <= s.bbox[2] + EPS
            && bbox[3] <= s.bbox[3] + EPS
    })
}

fn clip_label(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

fn scale_of(opts: &LowerOptions) -> f32 {
    if opts.scale.is_finite() && opts.scale > 0.0 && opts.scale <= 100.0 {
        opts.scale
    } else {
        DEFAULT_SCALE
    }
}

fn add_warning(warnings: &mut Vec<String>, msg: String) {
    if !msg.is_empty() && !warnings.iter().any(|w| *w == msg) {
        warnings.push(msg);
    }
}

fn push_issue(issues: &mut Vec<Issue>, code: &'static str, severity: Severity, page: u32, count: u32, detail: &'static str) {
    if count == 0 {
        return;
    }
    if let Some(existing) = issues.iter_mut().find(|i| i.code == code && i.page == Some(page)) {
        existing.count = existing.count.saturating_add(count);
        existing.severity = existing.severity.max(severity);
    } else {
        issues.push(Issue { code, severity, page: Some(page), count, detail });
    }
}

fn placeholder_element(bbox: RectPt, scale: f32, reason: &str) -> Element {
    let (x, y, w, h) = (
        bbox[0] as f32 * scale,
        bbox[1] as f32 * scale,
        ((bbox[2] - bbox[0]) as f32 * scale).max(1.0),
        ((bbox[3] - bbox[1]) as f32 * scale).max(1.0),
    );
    let mut e = Element::new("rect", 0.0, 0.0);
    e.id = fresh_id();
    e.x = x;
    e.y = y;
    e.w = w;
    e.h = h;
    e.label = Some(clip_label(&format!("Preserved region: {reason}"), 4_000));
    e.style = Style {
        stroke: "auto".into(),
        fill: "#8a93b21c".into(),
        stroke_width: 1.0,
        corner_radius: 2.0,
        roughness: 0.0,
        opacity: 1.0,
        fill_style: crate::scene::FillStyle::Solid,
        fill_angle: None,
        dash: Dash::Dashed,
        route: crate::scene::Route::Straight,
        arrow_start: None,
        arrow_end: None,
        arrow_size: None,
        font: Some(SceneFont::Sans),
        font_size: Some(11.0),
        align: Some(Align::Left),
        text_color: None,
        ..Style::default()
    };
    e.author = Some(Author::Import);
    e.hand = Some(Hand::Clean);
    e.locked = true;
    e
}

fn raster_image_element(bbox: RectPt, scale: f32, asset: &str, natural: [f32; 2], reason: &str) -> Element {
    let mut e = Element::new("image", 0.0, 0.0);
    e.id = fresh_id();
    e.x = bbox[0] as f32 * scale;
    e.y = bbox[1] as f32 * scale;
    e.w = ((bbox[2] - bbox[0]) as f32 * scale).max(1.0);
    e.h = ((bbox[3] - bbox[1]) as f32 * scale).max(1.0);
    e.style = Style {
        stroke: "transparent".into(),
        fill: "transparent".into(),
        stroke_width: 0.0,
        corner_radius: 0.0,
        roughness: 0.0,
        opacity: 1.0,
        fill_style: crate::scene::FillStyle::Solid,
        fill_angle: None,
        dash: Dash::Solid,
        route: crate::scene::Route::Straight,
        arrow_start: None,
        arrow_end: None,
        arrow_size: None,
        font: None,
        font_size: None,
        align: None,
        text_color: None,
        ..Style::default()
    };
    e.image = Some(ImageData {
        asset: asset.to_owned(),
        natural,
        alt: Some(format!("Preserved region: {reason}")),
        ..ImageData::default()
    });
    e.author = Some(Author::Import);
    e.hand = Some(Hand::Clean);
    e.locked = true;
    e
}

fn lower_inner(
    ir: &PageIr,
    opts: &LowerOptions,
    mut raster: Option<&mut RasterSource<'_>>,
    raster_unavailable: Option<&'static str>,
) -> NativePage {
    let scale = scale_of(opts);
    let extent_world = [ir.extent_pt[0] as f32 * scale, ir.extent_pt[1] as f32 * scale];
    let mut issues = ir.issues.clone();
    let mut warnings: Vec<String> = Vec::new();
    let mut elements: Vec<Element> = Vec::new();
    let mut assets: Vec<PageAsset> = Vec::new();
    let mut asset_names: HashSet<String> = HashSet::new();
    let mut preserved: Vec<LoweredPreserved> = Vec::new();
    let mut used_raster = false;
    let mut raster_version = None;
    let mut raster_fail_warned = false;

    if let Some(why) = ir.refused {
        // Refused pages are never exposed as native content and are never sent to a raster helper.
        let bbox = [0.0, 0.0, ir.extent_pt[0], ir.extent_pt[1]];
        let e = placeholder_element(bbox, scale, why);
        let id = e.id.clone();
        elements.push(e);
        preserved.push(LoweredPreserved {
            bbox_pt: bbox,
            reason: "page_refused",
            handling: PreservedHandling::Placeholder,
            element_id: Some(id),
        });
        add_warning(
            &mut warnings,
            format!("page refused ({why}); preserved as a locked non-editable placeholder and not rasterized"),
        );
        return NativePage {
            ordinal: ir.ordinal,
            label: ir.label.clone(),
            extent_pt: ir.extent_pt,
            extent_world,
            rotate: ir.rotate,
            elements,
            assets,
            preserved,
            issues,
            refused: ir.refused,
            scan_suspect: false,
            warnings,
            used_raster,
            raster_version,
        };
    }

    // (paint order, insertion sequence, element)
    let mut ordered: Vec<(u32, u32, Element)> = Vec::new();
    // Regions noticed while lowering that need the same placeholder/raster handling as reader
    // preserved regions.
    let mut extra_fallbacks: Vec<PreservedRegion> = Vec::new();
    let mut deferred_text: Vec<PreservedRegion> = Vec::new();
    let mut seq = 0u32;
    let mut push = |order: u32, e: Element| {
        let s = seq;
        seq = seq.wrapping_add(1);
        ordered.push((order, s, e));
    };

    // ---- text blocks ---------------------------------------------------------------
    if opts.include_text {
        for block in &ir.blocks {
            if block.rtl {
                add_preserved_text(&mut deferred_text, &mut issues, ir.ordinal, block.bbox, block.order, "rtl_text_unshaped", "right-to-left text preserved; bidi shaping is not verified");
                continue;
            }
            if block.clip_partial {
                add_preserved_text(&mut deferred_text, &mut issues, ir.ordinal, block.bbox, block.order, "clipped_text", "partly clipped text preserved as a region");
                continue;
            }
            let text = block.text.clone();
            if text.trim().is_empty() {
                continue;
            }
            let size_world = (block.size_pt as f32 * scale).clamp(1.0, 2_000.0);
            let lines = block.lines.len().max(1) as f32;
            let bw = (block.bbox[2] - block.bbox[0]) as f32 * scale;
            let bh = (block.bbox[3] - block.bbox[1]) as f32 * scale;
            let line_h = size_world * 1.3;
            let (stroke, text_color) =
                if is_near_black(block.fill) && !has_opaque_fill_behind(ir, block.bbox, block.order) {
                    ("auto".into(), None)
                } else {
                    let c = hex(block.fill);
                    (c.clone(), Some(c))
                };
            let mut e = Element::new("text", 0.0, 0.0);
            e.id = fresh_id();
            let rotated = block.angle_deg.abs() > 0.01;
            let (w, h) = if rotated {
                // Build the box in the text's own frame and rotate it about the same centre.
                let uw = ((block.unrotated[0] as f32 * scale) * 1.08 + 2.0).max(4.0);
                let uh = (block.unrotated[1] as f32 * scale).max(line_h).max(1.0);
                let cx = (block.bbox[0] + block.bbox[2]) as f32 * 0.5 * scale;
                let cy = (block.bbox[1] + block.bbox[3]) as f32 * 0.5 * scale;
                e.x = cx - uw / 2.0;
                e.y = cy - uh / 2.0;
                e.rotation = block.angle_deg;
                (uw, uh)
            } else {
                let w = (bw * 1.08 + 2.0).max(4.0);
                let h = bh.max(lines * line_h).max(1.0);
                e.x = block.bbox[0] as f32 * scale;
                e.y = block.bbox[1] as f32 * scale;
                (w, h)
            };
            e.w = w;
            e.h = h;
            e.label = Some(clip_label(&text, 50_000));
            e.style = Style {
                stroke,
                fill: "transparent".into(),
                stroke_width: 0.0,
                corner_radius: 0.0,
                roughness: 0.0,
                opacity: 1.0,
                fill_style: crate::scene::FillStyle::Solid,
                fill_angle: None,
                dash: Dash::Solid,
                route: crate::scene::Route::Straight,
                arrow_start: None,
                arrow_end: None,
                arrow_size: None,
                font: Some(match block.family {
                    Family::Serif => SceneFont::Serif,
                    Family::Mono => SceneFont::Mono,
                    Family::Hand => SceneFont::Hand,
                    Family::Sans => SceneFont::Sans,
                }),
                font_size: Some(size_world),
                align: Some(Align::Left),
                text_color,
                ..Style::default()
            };
            e.author = Some(Author::Import);
            e.hand = Some(Hand::Clean);
            push(block.order, e);
        }
    } else if !ir.blocks.is_empty() {
        add_warning(&mut warnings, format!("{} text blocks excluded by options", ir.blocks.len()));
    }

    // ---- tables --------------------------------------------------------------------
    let active_tables: Vec<&super::Table> = if opts.include_tables { ir.tables.iter().collect() } else { Vec::new() };
    if opts.include_tables {
        for t in &ir.tables {
            let cols = t.cells.iter().map(Vec::len).max().unwrap_or(0);
            let bytes: usize = t.cells.iter().flatten().map(String::len).sum();
            if t.cells.is_empty() || cols == 0 || t.cells.len() > 2_000 || cols > 200 || bytes > 500_000 {
                let bbox = rect_intersect(&t.bbox, &[0.0, 0.0, ir.extent_pt[0], ir.extent_pt[1]]);
                let e = placeholder_element(bbox, scale, "table_too_large");
                let id = e.id.clone();
                push(t.order, e);
                preserved.push(LoweredPreserved {
                    bbox_pt: bbox,
                    reason: "table_too_large",
                    handling: PreservedHandling::Placeholder,
                    element_id: Some(id),
                });
                add_warning(&mut warnings, "inferred table exceeds native table limits; kept as a preserved placeholder".into());
                continue;
            }
            let mut rows = t.cells.clone();
            for row in &mut rows {
                row.resize(cols, String::new());
            }
            let mut e = Element::new("table", 0.0, 0.0);
            e.id = fresh_id();
            e.x = t.bbox[0] as f32 * scale;
            e.y = t.bbox[1] as f32 * scale;
            e.w = (((t.bbox[2] - t.bbox[0]) as f32) * scale).max(8.0);
            e.h = (((t.bbox[3] - t.bbox[1]) as f32) * scale).max(8.0);
            e.table = Some(TableData { rows, header: false, row_ids: Vec::new() });
            e.style = Style {
                stroke: "auto".into(),
                fill: "auto".into(),
                stroke_width: scale.max(0.5),
                corner_radius: 0.0,
                roughness: 0.0,
                opacity: 1.0,
                fill_style: crate::scene::FillStyle::Solid,
                fill_angle: None,
                dash: Dash::Solid,
                route: crate::scene::Route::Straight,
                arrow_start: None,
                arrow_end: None,
                arrow_size: None,
                font: Some(SceneFont::Sans),
                font_size: Some((10.0 * scale).clamp(1.0, 2_000.0)),
                align: Some(Align::Left),
                text_color: None,
                ..Style::default()
            };
            e.author = Some(Author::Import);
            e.hand = Some(Hand::Clean);
            push(t.order, e);
        }
    }

    // ---- native shapes -------------------------------------------------------------
    for s in &ir.shapes {
        if s.kind == ShapeKind::Line && active_tables.iter().any(|t| is_table_grid_line(s, t)) {
            continue;
        }
        if s.fill.is_none() && s.stroke.is_none() {
            continue;
        }
        let stroke = s
            .stroke
            .map(|rgb| {
                if is_near_black(rgb) && !has_opaque_fill_behind(ir, s.bbox, s.order) {
                    "auto".into()
                } else {
                    hex(rgb)
                }
            })
            .unwrap_or_else(|| "transparent".into());
        let fill = s.fill.map(hex).unwrap_or_else(|| "transparent".into());
        let stroke_width = if s.stroke.is_some() { (s.stroke_width as f32 * scale).clamp(0.5, 100.0) } else { 0.0 };
        let kind_str = match s.kind {
            ShapeKind::Rect => "rect",
            ShapeKind::Ellipse => "ellipse",
            ShapeKind::Line => "line",
            ShapeKind::Path => "freehand",
        };
        let mut e = Element::new(kind_str, 0.0, 0.0);
        e.id = fresh_id();
        let mut corner_radius = 0.0f32;
        match s.kind {
            ShapeKind::Rect => {
                e.x = s.bbox[0] as f32 * scale;
                e.y = s.bbox[1] as f32 * scale;
                e.w = ((s.bbox[2] - s.bbox[0]) as f32 * scale).max(0.0);
                e.h = ((s.bbox[3] - s.bbox[1]) as f32 * scale).max(0.0);
                corner_radius = (s.corner_radius as f32 * scale).max(0.0);
            }
            ShapeKind::Ellipse => {
                e.x = s.bbox[0] as f32 * scale;
                e.y = s.bbox[1] as f32 * scale;
                e.w = ((s.bbox[2] - s.bbox[0]) as f32 * scale).max(0.0);
                e.h = ((s.bbox[3] - s.bbox[1]) as f32 * scale).max(0.0);
            }
            ShapeKind::Line => {
                if let Some([p0, p1]) = s.line_pts {
                    e.x = s.bbox[0] as f32 * scale;
                    e.y = s.bbox[1] as f32 * scale;
                    e.w = ((s.bbox[2] - s.bbox[0]) as f32 * scale).max(0.0);
                    e.h = ((s.bbox[3] - s.bbox[1]) as f32 * scale).max(0.0);
                    e.points = vec![
                        [((p0[0] - s.bbox[0]) as f32) * scale, ((p0[1] - s.bbox[1]) as f32) * scale],
                        [((p1[0] - s.bbox[0]) as f32) * scale, ((p1[1] - s.bbox[1]) as f32) * scale],
                    ];
                } else {
                    let horizontal = (s.bbox[2] - s.bbox[0]) >= (s.bbox[3] - s.bbox[1]);
                    if horizontal {
                        let cy = (s.bbox[1] + s.bbox[3]) / 2.0;
                        e.x = s.bbox[0] as f32 * scale;
                        e.y = cy as f32 * scale;
                        e.w = ((s.bbox[2] - s.bbox[0]) as f32 * scale).max(0.0);
                        e.h = 0.0;
                        e.points = vec![[0.0, 0.0], [e.w, 0.0]];
                    } else {
                        let cx = (s.bbox[0] + s.bbox[2]) / 2.0;
                        e.x = cx as f32 * scale;
                        e.y = s.bbox[1] as f32 * scale;
                        e.w = 0.0;
                        e.h = ((s.bbox[3] - s.bbox[1]) as f32 * scale).max(0.0);
                        e.points = vec![[0.0, 0.0], [0.0, e.h]];
                    }
                }
            }
            ShapeKind::Path => {
                e.x = s.bbox[0] as f32 * scale;
                e.y = s.bbox[1] as f32 * scale;
                e.w = ((s.bbox[2] - s.bbox[0]) as f32 * scale).max(0.0);
                e.h = ((s.bbox[3] - s.bbox[1]) as f32 * scale).max(0.0);
                e.d = Some(format_svg_path(&s.segs, s.bbox[0], s.bbox[1], scale));
                e.closed = s.closed;
            }
        }
        e.style = Style {
            stroke,
            fill,
            stroke_width,
            corner_radius,
            roughness: 0.0,
            opacity: s.opacity.clamp(0.0, 1.0),
            fill_style: crate::scene::FillStyle::Solid,
            fill_angle: None,
            dash: Dash::Solid,
            route: crate::scene::Route::Straight,
            arrow_start: None,
            arrow_end: None,
            arrow_size: None,
            font: None,
            font_size: None,
            align: None,
            text_color: None,
            ..Style::default()
        };
        e.author = Some(Author::Import);
        e.hand = Some(Hand::Clean);
        push(s.order, e);
    }

    // ---- extracted images ----------------------------------------------------------
    if opts.include_images {
        for img in &ir.images {
            let bytes: &[u8] = match &img.data {
                Encoded::Png(b) => b.as_slice(),
                Encoded::Jpeg(b) => b.as_slice(),
            };
            let (natural, name) = match crate::assets::sniff(bytes) {
                Ok((actual_ext, natural)) => (natural, crate::assets::name_for(bytes, actual_ext)),
                Err(why) => {
                    extra_fallbacks.push(PreservedRegion { bbox: img.bbox, reason: "invalid_image", order_min: img.order, order_max: img.order });
                    add_warning(&mut warnings, format!("extracted image was rejected by validation: {why}"));
                    continue;
                }
            };
            if natural.iter().any(|n| *n < 1.0 || *n > 100_000.0) {
                extra_fallbacks.push(PreservedRegion { bbox: img.bbox, reason: "invalid_image", order_min: img.order, order_max: img.order });
                add_warning(&mut warnings, "extracted image natural size is out of range; kept as a preserved region".into());
                continue;
            }
            if asset_names.insert(name.clone()) {
                let mime = if name.ends_with(".png") { "image/png" } else { "image/jpeg" };
                assets.push(PageAsset { name: name.clone(), bytes: bytes.to_vec(), mime, natural });
            }
            let mut e = Element::new("image", 0.0, 0.0);
            e.id = fresh_id();
            e.x = img.bbox[0] as f32 * scale;
            e.y = img.bbox[1] as f32 * scale;
            e.w = (((img.bbox[2] - img.bbox[0]) as f32) * scale).max(1.0);
            e.h = (((img.bbox[3] - img.bbox[1]) as f32) * scale).max(1.0);
            e.image = Some(ImageData { asset: name, natural, ..ImageData::default() });
            e.style = Style {
                stroke: "transparent".into(),
                fill: "transparent".into(),
                stroke_width: 0.0,
                corner_radius: 0.0,
                roughness: 0.0,
                opacity: 1.0,
                fill_style: crate::scene::FillStyle::Solid,
                fill_angle: None,
                dash: Dash::Solid,
                route: crate::scene::Route::Straight,
                arrow_start: None,
                arrow_end: None,
                arrow_size: None,
                font: None,
                font_size: None,
                align: None,
                text_color: None,
                ..Style::default()
            };
            e.author = Some(Author::Import);
            e.hand = Some(Hand::Clean);
            push(img.order, e);
        }
    }

    // ---- preserved regions ---------------------------------------------------------
    // Regions from the reader plus any text or images that lowering declined to place.
    let mut fallback_regions: Vec<PreservedRegion> = Vec::new();
    let page_box = [0.0, 0.0, ir.extent_pt[0], ir.extent_pt[1]];
    for p in ir.preserved.iter().chain(extra_fallbacks.iter()).chain(deferred_text.iter()) {
        if p.reason == "page_refused" {
            continue;
        }
        let clamped = rect_intersect(&p.bbox, &page_box);
        if rect_area(&clamped) <= 1e-9 {
            continue;
        }
        fallback_regions.push(PreservedRegion {
            bbox: clamped,
            reason: p.reason,
            order_min: p.order_min,
            order_max: p.order_max,
        });
    }
    fallback_regions = merge_preserved(&fallback_regions, 4.0);

    // Per-page fallback density threshold (anti-jigsaw cap): collapse overly fragmented or
    // predominantly preserved pages to a single full-page raster image / placeholder.
    let page_area = (ir.extent_pt[0] * ir.extent_pt[1]).max(1.0);
    let fallback_area: f64 = fallback_regions.iter().map(|r| rect_area(&r.bbox)).sum();
    if fallback_regions.len() > 8 || fallback_area > 0.60 * page_area {
        ordered.clear();
        fallback_regions = vec![PreservedRegion {
            bbox: page_box,
            reason: "page_flattened_complex",
            order_min: u32::MAX,
            order_max: u32::MAX,
        }];
        push_issue(
            &mut issues,
            "page_flattened_complex",
            Severity::Warn,
            ir.ordinal,
            1,
            "page has many complex regions; flattened to a single image",
        );
    }

    // Fully covered text: the covering visible object is lowered natively (or preserved as its
    // own region), and no underlying text is exposed. Record the region explicitly.
    for bbox in &ir.covered_text {
        let clamped = rect_intersect(bbox, &page_box);
        let b = if rect_area(&clamped) > 1e-9 { clamped } else { *bbox };
        preserved.push(LoweredPreserved {
            bbox_pt: b,
            reason: "covered_content_suppressed",
            handling: PreservedHandling::NativeCover,
            element_id: None,
        });
    }

    let mut preserved_ordered: Vec<(u32, u32, Element)> = Vec::new();
    if !fallback_regions.is_empty() {
        if opts.raster_fallback {
            if raster.is_none() {
                let why = raster_unavailable.unwrap_or("raster helper not installed");
                add_warning(
                    &mut warnings,
                    format!("{why}; {} preserved region(s) kept as locked placeholders", fallback_regions.len()),
                );
            }
        } else {
            add_warning(
                &mut warnings,
                format!("raster fallback disabled; {} preserved region(s) kept as locked placeholders", fallback_regions.len()),
            );
        }
        for region in fallback_regions {
            let bbox = region.bbox;
            let reason = region.reason;
            let mut handled: Option<(String, PreservedHandling)> = None;
            if opts.raster_fallback {
                if let Some(src) = raster.as_deref_mut() {
                    match src.crop(&bbox) {
                        Ok((png, natural)) => {
                            let name = crate::assets::name_for(&png, "png");
                            if asset_names.insert(name.clone()) {
                                assets.push(PageAsset { name: name.clone(), bytes: png, mime: "image/png", natural });
                            }
                            let r_world = [
                                bbox[0] as f32 * scale,
                                bbox[1] as f32 * scale,
                                bbox[2] as f32 * scale,
                                bbox[3] as f32 * scale,
                            ];
                            ordered.retain(|(order, _, elem)| {
                                !(*order <= region.order_max
                                    && world_rect_contains(&r_world, &elem_world_bbox(elem), 1.0))
                            });
                            let e = raster_image_element(bbox, scale, &name, natural, reason);
                            let id = e.id.clone();
                            let s = seq;
                            seq = seq.wrapping_add(1);
                            preserved_ordered.push((region.order_max, s, e));
                            used_raster = true;
                            raster_version = Some(src.raster.version.clone());
                            handled = Some((id, PreservedHandling::RasterCrop));
                        }
                        Err(why) => {
                            if !raster_fail_warned {
                                add_warning(&mut warnings, format!("{why}; preserved regions kept as locked placeholders"));
                                raster_fail_warned = true;
                            }
                        }
                    }
                }
            }
            if handled.is_none() {
                let e = placeholder_element(bbox, scale, reason);
                let id = e.id.clone();
                let s = seq;
                seq = seq.wrapping_add(1);
                preserved_ordered.push((region.order_max, s, e));
                handled = Some((id, PreservedHandling::Placeholder));
            }
            let (elem_id, handling) = handled.expect("assigned above");
            preserved.push(LoweredPreserved {
                bbox_pt: bbox,
                reason,
                handling,
                element_id: Some(elem_id),
            });
        }
        push_issue(&mut issues, "preserved_region", Severity::Info, ir.ordinal, preserved.len() as u32, "visible content preserved as a non-editable region");
    }

    ordered.extend(preserved_ordered);
    ordered.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    elements.extend(ordered.into_iter().map(|(_, _, e)| e));

    NativePage {
        ordinal: ir.ordinal,
        label: ir.label.clone(),
        extent_pt: ir.extent_pt,
        extent_world,
        rotate: ir.rotate,
        elements,
        assets,
        preserved,
        issues,
        refused: None,
        scan_suspect: ir.scan_suspect,
        warnings,
        used_raster,
        raster_version,
    }
}

fn add_preserved_text(
    deferred: &mut Vec<PreservedRegion>,
    issues: &mut Vec<Issue>,
    page: u32,
    bbox: RectPt,
    order: u32,
    reason: &'static str,
    detail: &'static str,
) {
    if deferred.iter().any(|p| p.bbox == bbox && p.reason == reason) {
        return;
    }
    deferred.push(PreservedRegion {
        bbox,
        reason,
        order_min: order,
        order_max: order,
    });
    push_issue(issues, "text_preserved", Severity::Warn, page, 1, detail);
}

fn fmt_coord(v: f64) -> String {
    let s = format!("{v:.2}");
    if let Some(trimmed) = s.strip_suffix(".00") {
        trimmed.to_owned()
    } else if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        s
    }
}

/// Formats `PathSeg`s into an SVG `d` string in local world coordinates relative to `(ox, oy)`.
fn format_svg_path(segs: &[PathSeg], ox: f64, oy: f64, scale: f32) -> String {
    use std::fmt::Write;
    let s = scale as f64;
    let mut out = String::new();
    for seg in segs {
        if !out.is_empty() {
            out.push(' ');
        }
        match *seg {
            PathSeg::Move(p) => {
                let _ = write!(out, "M{} {}", fmt_coord((p[0] - ox) * s), fmt_coord((p[1] - oy) * s));
            }
            PathSeg::Line(p) => {
                let _ = write!(out, "L{} {}", fmt_coord((p[0] - ox) * s), fmt_coord((p[1] - oy) * s));
            }
            PathSeg::Cubic(c1, c2, p) => {
                let _ = write!(
                    out,
                    "C{} {} {} {} {} {}",
                    fmt_coord((c1[0] - ox) * s),
                    fmt_coord((c1[1] - oy) * s),
                    fmt_coord((c2[0] - ox) * s),
                    fmt_coord((c2[1] - oy) * s),
                    fmt_coord((p[0] - ox) * s),
                    fmt_coord((p[1] - oy) * s),
                );
            }
            PathSeg::Close => out.push('Z'),
        }
    }
    out
}

fn elem_world_bbox(e: &Element) -> [f32; 4] {
    if e.rotation.abs() <= 0.01 {
        return [e.x, e.y, e.x + e.w, e.y + e.h];
    }
    let cx = e.x + e.w * 0.5;
    let cy = e.y + e.h * 0.5;
    let rad = e.rotation.to_radians();
    let (sin, cos) = (rad.sin(), rad.cos());
    let mut out = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
    for (px, py) in [(e.x, e.y), (e.x + e.w, e.y), (e.x + e.w, e.y + e.h), (e.x, e.y + e.h)] {
        let dx = px - cx;
        let dy = py - cy;
        let rx = cx + dx * cos - dy * sin;
        let ry = cy + dx * sin + dy * cos;
        out[0] = out[0].min(rx);
        out[1] = out[1].min(ry);
        out[2] = out[2].max(rx);
        out[3] = out[3].max(ry);
    }
    out
}

fn world_rect_contains(outer: &[f32; 4], inner: &[f32; 4], tol: f32) -> bool {
    inner[0] >= outer[0] - tol
        && inner[1] >= outer[1] - tol
        && inner[2] <= outer[2] + tol
        && inner[3] <= outer[3] + tol
}

fn is_table_grid_line(s: &Shape, t: &super::Table) -> bool {
    if s.kind != ShapeKind::Line {
        return false;
    }
    let within = s.bbox[0] >= t.bbox[0] - 2.0
        && s.bbox[2] <= t.bbox[2] + 2.0
        && s.bbox[1] >= t.bbox[1] - 2.0
        && s.bbox[3] <= t.bbox[3] + 2.0;
    if !within {
        return false;
    }
    let w = s.bbox[2] - s.bbox[0];
    let h = s.bbox[3] - s.bbox[1];
    if w >= h {
        let cy = (s.bbox[1] + s.bbox[3]) / 2.0;
        t.ys.iter().any(|y| (y - cy).abs() <= 1.5)
    } else {
        let cx = (s.bbox[0] + s.bbox[2]) / 2.0;
        t.xs.iter().any(|x| (x - cx).abs() <= 1.5)
    }
}

