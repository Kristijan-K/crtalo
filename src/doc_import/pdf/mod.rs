//! Local PDF page reader (smart-import D20–D24).
//!
//! `PdfReader::open` validates the snapshot bytes and enumerates pages. `extract_page` reads one
//! page into a [`PageIr`]: text blocks from visible glyphs, safely extracted images, rules and
//! inferred tables, plus regions that were preserved rather than read. Optional helpers (raster
//! rendering, OCR) are separate sandboxed calls reported through [`Tools`].
//!
//! Coordinates are display points: top-left origin, y down, rotation applied (D20 transform).
//! Nothing here runs document scripts, follows actions or reads embedded files.

pub mod columns;
pub mod content;
pub mod display;
pub mod document;
pub mod error;
pub mod filter;
pub mod font;
pub mod helper;
pub mod lexer;
pub mod limits;
pub mod lower;
pub mod ocr;
pub mod pages;
pub mod raster;
pub mod safety;
pub mod tables;
pub mod text;

#[cfg(test)]
mod tests;

use std::path::Path;

pub use columns::TextBlock;
#[allow(unused_imports)]
pub use display::{Affine, Encoded, ExtractedImage, PathSeg, RectPt};
pub use error::{Fault, Issue, IssueLog, Res, Severity};
pub use limits::{Deadline, Limits};
pub use ocr::{OcrOptions, OcrWord};
pub use tables::{Rule, Table};
#[allow(unused_imports)]
pub use lower::{convert_page, convert_page_default, lower_page, LoweredPreserved, LowerOptions, NativePage, PageAsset, PreservedHandling};

use content::Scan;
use document::Doc;
use display::{rect_area, rect_contains};
use pages::{PageGeom, PageNode};

/// Helpers found on this machine. Missing helpers are normal and reported, never fatal.
#[derive(Debug, Clone, Default)]
pub struct Tools {
    pub raster: Option<raster::Raster>,
    pub ocr: Option<ocr::Tesseract>,
}

impl Tools {
    /// Probes both helpers. `None` means "look in the trusted directories".
    pub fn probe(raster_path: Option<&Path>, tesseract_path: Option<&Path>) -> Self {
        Self { raster: raster::probe(raster_path), ocr: ocr::probe(tesseract_path) }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PageInfo {
    pub ordinal: u32,
    /// Display label ("Page N"). Page labels from the file are not interpreted.
    pub label: String,
    /// Display size in points after the D20 transform (width and height swap for 90° and 270°).
    pub size_pt: [f64; 2],
    pub rotate: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Manifest {
    pub pages: Vec<PageInfo>,
    /// Cross-reference data was damaged and objects were found by scanning.
    pub reconstructed: bool,
    pub issues: Vec<Issue>,
    /// Version of the raster helper when available; `None` means raster fallback is unavailable.
    pub raster: Option<String>,
    /// Version of the OCR helper when available; `None` means OCR is unavailable.
    pub ocr: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExtractOptions {
    pub include_images: bool,
    pub include_tables: bool,
}

impl Default for ExtractOptions {
    fn default() -> Self {
        Self { include_images: true, include_tables: true }
    }
}

/// An image that was not extracted. Its region stays a preserved region, never native pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageRef {
    pub bbox: RectPt,
    /// Stable reason code (for example `partly_covered`, `image_mask_unsupported`).
    pub reason: &'static str,
    /// Paint order across the page.
    pub order: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PageStats {
    pub ops: u64,
    pub paths: u32,
    pub glyphs_text: u32,
    pub glyphs_unreadable: u32,
    pub glyphs_suppressed_covered: u32,
    pub glyphs_suppressed_clip: u32,
    pub glyphs_invisible: u32,
    pub forms: u32,
    pub annotations: u32,
    pub inline_images: u32,
    pub images_extracted: u32,
    pub images_preserved: u32,
}

/// A simple native shape read from a painted path, in display points.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShapeKind {
    Rect,
    Ellipse,
    Line,
    Path,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    pub bbox: RectPt,
    pub kind: ShapeKind,
    /// sRGB fill colour, when the shape is filled.
    pub fill: Option<[u8; 3]>,
    /// sRGB stroke colour, when the shape is stroked.
    pub stroke: Option<[u8; 3]>,
    /// Stroke width in display points.
    pub stroke_width: f64,
    /// Fill/shape opacity (`0.0..=1.0`).
    pub opacity: f32,
    /// Corner radius in display points for rounded rectangles.
    pub corner_radius: f64,
    /// Exact endpoints in display points for 2-point lines.
    pub line_pts: Option<[[f64; 2]; 2]>,
    /// Path segments in display points when `kind == ShapeKind::Path`.
    pub segs: Vec<PathSeg>,
    /// Whether the path is closed (`kind == ShapeKind::Path`).
    pub closed: bool,
    /// Paint order across the page.
    pub order: u32,
}

/// A visible region that was deliberately not lowered to native editable content.
#[derive(Debug, Clone, PartialEq)]
pub struct PreservedRegion {
    pub bbox: RectPt,
    /// Stable reason code; never contains source text.
    pub reason: &'static str,
    /// Earliest paint order of content merged into this region.
    pub order_min: u32,
    /// Latest paint order of content merged into this region.
    pub order_max: u32,
}

/// Everything the reader produced for one page, before it becomes editor elements.
#[derive(Debug, Clone, PartialEq)]
pub struct PageIr {
    pub ordinal: u32,
    pub label: String,
    pub extent_pt: [f64; 2],
    pub rotate: u32,
    pub blocks: Vec<TextBlock>,
    /// Regions with visible content that was not read as text.
    pub unreadable: Vec<RectPt>,
    pub images: Vec<ExtractedImage>,
    pub image_refs: Vec<ImageRef>,
    /// Simple rects and rules suitable for native lowering.
    pub shapes: Vec<Shape>,
    /// Every region preserved instead of read natively (unreadable, images, unsupported shapes).
    pub preserved: Vec<PreservedRegion>,
    /// Regions whose text was removed because a later opaque object fully covered it.
    pub covered_text: Vec<RectPt>,
    pub rules: Vec<Rule>,
    pub tables: Vec<Table>,
    pub tables_rejected: u32,
    /// Little text over a large image: likely a scan, so per-page OCR is worth offering.
    pub scan_suspect: bool,
    /// Set when the page must not be exposed (for example a redaction annotation).
    pub refused: Option<&'static str>,
    pub stats: PageStats,
    pub issues: Vec<Issue>,
}

pub struct PdfReader<'a> {
    doc: Doc<'a>,
    pages: Vec<PageNode>,
    open_issues: IssueLog,
}

impl<'a> PdfReader<'a> {
    pub fn open(bytes: &'a [u8], lim: Limits) -> Res<Self> {
        let doc = Doc::open(bytes, lim)?;
        let pages = pages::collect(&doc)?;
        let open_issues = doc.take_issues();
        Ok(Self { doc, pages, open_issues })
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    pub fn manifest(&self, tools: &Tools) -> Manifest {
        let pages = self
            .pages
            .iter()
            .map(|p| {
                let geom = PageGeom::new(p);
                PageInfo { ordinal: p.ordinal, label: pages::label(p.ordinal), size_pt: geom.display_size(), rotate: p.rotate }
            })
            .collect();
        Manifest {
            pages,
            reconstructed: self.doc.reconstructed,
            issues: self.open_issues.items().to_vec(),
            raster: tools.raster.as_ref().map(|r| r.version.clone()),
            ocr: tools.ocr.as_ref().map(|o| o.version.clone()),
        }
    }

    /// Reads one page (one-based ordinal). Budget overruns fail the page; nothing is truncated.
    pub fn extract_page(&self, ordinal: u32, opts: &ExtractOptions, dl: Deadline) -> Res<PageIr> {
        let node = self
            .pages
            .get((ordinal as usize).wrapping_sub(1))
            .ok_or(Fault::NoSuchPage(ordinal))?;
        let geom = PageGeom::new(node);
        let size = geom.display_size();
        let mut scan = content::scan_page(&self.doc, node, dl)?;
        let mut issues = self.doc.take_issues();
        issues.extend(std::mem::take(&mut scan.issues));
        let page = Some(ordinal);

        let mut ir = PageIr {
            ordinal,
            label: pages::label(ordinal),
            extent_pt: size,
            rotate: node.rotate,
            blocks: Vec::new(),
            unreadable: Vec::new(),
            images: Vec::new(),
            image_refs: Vec::new(),
            shapes: Vec::new(),
            preserved: Vec::new(),
            covered_text: Vec::new(),
            rules: Vec::new(),
            tables: Vec::new(),
            tables_rejected: 0,
            scan_suspect: false,
            refused: None,
            stats: PageStats { ops: scan.ops, paths: scan.paths.len() as u32, forms: scan.forms, annotations: scan.annotations, inline_images: scan.inline_images, ..Default::default() },
            issues: Vec::new(),
        };

        if let Some(why) = scan.refused {
            // Nothing from this page is exposed; the whole page becomes one preserved region.
            ir.refused = Some(why);
            ir.unreadable.push([0.0, 0.0, size[0], size[1]]);
            ir.preserved.push(PreservedRegion {
                bbox: [0.0, 0.0, size[0], size[1]],
                reason: "page_refused",
                order_min: 0,
                order_max: 0,
            });
            issues.add("page_refused", Severity::Block, page, 1, "page refused: not exposed natively");
            ir.issues = issues.into_items();
            return Ok(ir);
        }

        let occ = safety::apply_occlusion(&mut scan, size);
        ir.stats.glyphs_suppressed_covered = occ.suppressed;
        ir.stats.glyphs_suppressed_clip = scan.suppressed_by_clip;
        ir.stats.glyphs_invisible = scan.invisible_glyphs;
        ir.covered_text = merge_boxes(&occ.covered, 2.0);
        if occ.suppressed > 0 {
            issues.add("occluded_text_region_flattened", Severity::Warn, page, occ.suppressed, "text fully covered by a later opaque object was removed; the region is flattened to visible objects");
        }
        if occ.flagged > 0 {
            issues.add("occluded_text_preserved", Severity::Warn, page, occ.flagged, "partly covered text kept as a region, never native text");
        }
        if scan.invisible_glyphs > 0 {
            issues.add("invisible_text_not_visible", Severity::Info, page, scan.invisible_glyphs, "invisible text (render mode 3) was not extracted");
        }
        let hidden = hidden_images(&scan);

        let mut grouped = text::group(&scan.glyphs);
        ir.stats.glyphs_unreadable = grouped.unreadable_glyphs;
        if grouped.unreadable_glyphs > 0 {
            issues.add("unreadable_text", Severity::Warn, page, grouped.unreadable_glyphs, "visible text with no trustworthy Unicode value kept as a region");
        }
        ir.stats.glyphs_text = grouped.runs.iter().map(|r| r.glyphs).sum();

        // Image boxes and thick filled shapes stop paragraphs from merging across them.
        let mut obstacles: Vec<RectPt> = Vec::new();
        for (i, img) in scan.images.iter().enumerate() {
            if !hidden[i] {
                obstacles.push(img.bbox);
            }
        }
        let det = tables::detect(&scan.paths, &grouped.runs);
        for p in scan.paths.iter().filter(|p| p.rect && p.fill && !p.uncertain) {
            let thin = (p.bbox[2] - p.bbox[0]) <= 1.5 || (p.bbox[3] - p.bbox[1]) <= 1.5;
            if !thin {
                obstacles.push(p.bbox);
            }
        }

        let mut taken = vec![false; grouped.runs.len()];
        for &i in &det.consumed {
            if let Some(t) = taken.get_mut(i) {
                *t = true;
            }
        }
        let remaining: Vec<text::Run> = grouped
            .runs
            .drain(..)
            .enumerate()
            .filter(|(i, _)| !taken[*i])
            .map(|(_, r)| r)
            .collect();
        ir.blocks = columns::order_blocks(remaining, size[0], &obstacles);

        ir.rules = det.rules.clone();
        ir.rules.retain(|r| r.thickness <= 1.5);
        if opts.include_tables {
            ir.tables = det.tables.clone();
        } else {
            ir.tables.clear();
        }
        ir.tables_rejected = det.rejected;
        if det.rejected > 0 {
            issues.add("table_ambiguous", Severity::Info, page, det.rejected, "table grid ambiguous; kept as rules and text");
        }

        // Simple painted paths become native shapes; complex, translucent or uncertain ones are
        // preserved as regions. Fully covered paths are hidden layers and are not exposed.
        let page_rect = [0.0, 0.0, size[0], size[1]];
        let mut hidden_shapes = 0u32;
        for p in &scan.paths {
            if !p.fill && !p.stroke {
                continue;
            }
            let covered = scan.paths.iter().any(|o| o.opaque && o.order > p.order && rect_contains(&o.bbox, &p.bbox, 0.5))
                || scan.images.iter().any(|o| o.opaque && o.order > p.order && rect_contains(&o.bbox, &p.bbox, 0.5));
            if covered {
                hidden_shapes += 1;
                continue;
            }
            // Rules and lines may have zero height or width, so visibility is an extent test,
            // not an area test.
            let overlaps = p.bbox[0] <= page_rect[2]
                && p.bbox[2] >= page_rect[0]
                && p.bbox[1] <= page_rect[3]
                && p.bbox[3] >= page_rect[1];
            if !overlaps {
                continue;
            }
            if !rect_contains(&page_rect, &p.bbox, 0.5) {
                let visible = display::rect_intersect(&p.bbox, &page_rect);
                let visible = if visible[2] < visible[0] || visible[3] < visible[1] {
                    [p.bbox[0].clamp(page_rect[0], page_rect[2]), p.bbox[1].clamp(page_rect[1], page_rect[3]), p.bbox[2].clamp(page_rect[0], page_rect[2]), p.bbox[3].clamp(page_rect[1], page_rect[3])]
                } else {
                    visible
                };
                ir.preserved.push(PreservedRegion { bbox: visible, reason: "clipped_shape", order_min: p.order, order_max: p.order });
                continue;
            }
            if p.uncertain {
                ir.preserved.push(PreservedRegion { bbox: p.bbox, reason: "uncertain_shape", order_min: p.order, order_max: p.order });
                continue;
            }
            let w = (p.bbox[2] - p.bbox[0]).abs();
            let h = (p.bbox[3] - p.bbox[1]).abs();
            let opacity = if p.fill { p.fill_alpha as f32 } else { 1.0 };
            if p.rect && (p.fill || p.stroke) {
                ir.shapes.push(Shape {
                    bbox: p.bbox,
                    kind: ShapeKind::Rect,
                    fill: if p.fill { Some(p.fill_rgb) } else { None },
                    stroke: if p.stroke { Some(p.stroke_rgb) } else { None },
                    stroke_width: if p.stroke { p.line_width.max(0.1) } else { 0.0 },
                    opacity,
                    corner_radius: 0.0,
                    line_pts: None,
                    segs: Vec::new(),
                    closed: true,
                    order: p.order,
                });
            } else if p.corner_radius > 0.0 && (p.fill || p.stroke) {
                ir.shapes.push(Shape {
                    bbox: p.bbox,
                    kind: ShapeKind::Rect,
                    fill: if p.fill { Some(p.fill_rgb) } else { None },
                    stroke: if p.stroke { Some(p.stroke_rgb) } else { None },
                    stroke_width: if p.stroke { p.line_width.max(0.1) } else { 0.0 },
                    opacity,
                    corner_radius: p.corner_radius,
                    line_pts: None,
                    segs: Vec::new(),
                    closed: true,
                    order: p.order,
                });
            } else if p.ellipse && (p.fill || p.stroke) {
                ir.shapes.push(Shape {
                    bbox: p.bbox,
                    kind: ShapeKind::Ellipse,
                    fill: if p.fill { Some(p.fill_rgb) } else { None },
                    stroke: if p.stroke { Some(p.stroke_rgb) } else { None },
                    stroke_width: if p.stroke { p.line_width.max(0.1) } else { 0.0 },
                    opacity,
                    corner_radius: 0.0,
                    line_pts: None,
                    segs: Vec::new(),
                    closed: true,
                    order: p.order,
                });
            } else if let Some(pts) = p.line_pts.filter(|_| p.stroke && !p.fill) {
                ir.shapes.push(Shape {
                    bbox: p.bbox,
                    kind: ShapeKind::Line,
                    fill: None,
                    stroke: Some(p.stroke_rgb),
                    stroke_width: p.line_width.max(0.1),
                    opacity: 1.0,
                    corner_radius: 0.0,
                    line_pts: Some(pts),
                    segs: Vec::new(),
                    closed: false,
                    order: p.order,
                });
            } else if !p.rect && p.straight_axis && ((h <= 1.5 && w >= 6.0) || (w <= 1.5 && h >= 6.0)) && p.stroke {
                ir.shapes.push(Shape {
                    bbox: p.bbox,
                    kind: ShapeKind::Line,
                    fill: None,
                    stroke: Some(p.stroke_rgb),
                    stroke_width: p.line_width.max(0.1),
                    opacity: 1.0,
                    corner_radius: 0.0,
                    line_pts: None,
                    segs: Vec::new(),
                    closed: false,
                    order: p.order,
                });
            } else if !p.segs.is_empty() && (p.fill || p.stroke) {
                ir.shapes.push(Shape {
                    bbox: p.bbox,
                    kind: ShapeKind::Path,
                    fill: if p.fill { Some(p.fill_rgb) } else { None },
                    stroke: if p.stroke { Some(p.stroke_rgb) } else { None },
                    stroke_width: if p.stroke { p.line_width.max(0.1) } else { 0.0 },
                    opacity,
                    corner_radius: 0.0,
                    line_pts: None,
                    segs: p.segs.clone(),
                    closed: p.closed,
                    order: p.order,
                });
            } else {
                ir.preserved.push(PreservedRegion { bbox: p.bbox, reason: "unsupported_shape", order_min: p.order, order_max: p.order });
            }
        }
        if hidden_shapes > 0 {
            issues.add("covered_shape_suppressed", Severity::Info, page, hidden_shapes, "shapes fully covered by a later opaque object were not exposed");
        }

        // Images: extract only what no later object covers, else preserve the region.
        for (i, img) in scan.images.iter().enumerate() {
            if hidden[i] {
                continue;
            }
            let covered_partly = scan.paths.iter().any(|p| (p.opaque || p.uncertain) && p.order > img.order && rect_area(&display::rect_intersect(&p.bbox, &img.bbox)) > 0.0)
                || scan.images.iter().any(|o| (o.opaque || o.uncertain) && o.order > img.order && rect_area(&display::rect_intersect(&o.bbox, &img.bbox)) > 0.0);
            if covered_partly {
                ir.image_refs.push(ImageRef { bbox: img.bbox, reason: "partly_covered", order: img.order });
                ir.stats.images_preserved += 1;
                continue;
            }
            if img.inline {
                ir.image_refs.push(ImageRef { bbox: img.bbox, reason: "inline_image", order: img.order });
                ir.stats.images_preserved += 1;
                continue;
            }
            if !opts.include_images {
                continue;
            }
            if !rect_contains(&page_rect, &img.bbox, 0.5) {
                ir.image_refs.push(ImageRef { bbox: display::rect_intersect(&img.bbox, &page_rect), reason: "clipped_image", order: img.order });
                ir.stats.images_preserved += 1;
                continue;
            }
            if !axis_placement(img) {
                ir.image_refs.push(ImageRef { bbox: img.bbox, reason: "transformed_image", order: img.order });
                ir.stats.images_preserved += 1;
                continue;
            }
            match display::extract_image(&self.doc, img, &self.doc.lim) {
                Ok(x) => {
                    ir.images.push(x);
                    ir.stats.images_extracted += 1;
                }
                Err(f) => {
                    ir.image_refs.push(ImageRef { bbox: img.bbox, reason: fault_reason(&f), order: img.order });
                    ir.stats.images_preserved += 1;
                }
            }
        }
        if ir.stats.images_preserved > 0 {
            issues.add("image_preserved", Severity::Info, page, ir.stats.images_preserved, "images kept as preserved regions");
        }

        // Unreadable regions from grouping come first, then any unreadable text runs.
        ir.unreadable = merge_boxes(&grouped.unreadable, 1.0);
        ir.scan_suspect = scan_suspected(&scan, &ir, size);
        if ir.scan_suspect {
            issues.add("scan_ocr_suggested", Severity::Info, page, 1, "page is mostly one image with little text; OCR can help");
        }
        // A complete preserved ledger: every region that was not lowered natively appears once.
        for r in &ir.unreadable {
            if !ir.preserved.iter().any(|p| p.bbox == *r && p.reason == "unreadable_text") {
                let (mut omin, mut omax) = (u32::MAX, 0u32);
                let mut found = false;
                for g in &scan.glyphs {
                    if g.unreadable || g.vertical || g.clip == 2 || g.text.is_none() {
                        let gb = g.bbox();
                        if gb[0] <= r[2] + 1.0 && r[0] <= gb[2] + 1.0 && gb[1] <= r[3] + 1.0 && r[1] <= gb[3] + 1.0 {
                            omin = omin.min(g.order);
                            omax = omax.max(g.order);
                            found = true;
                        }
                    }
                }
                if !found {
                    omin = 0;
                    omax = u32::MAX;
                }
                ir.preserved.push(PreservedRegion { bbox: *r, reason: "unreadable_text", order_min: omin, order_max: omax });
            }
        }
        for r in &ir.image_refs {
            ir.preserved.push(PreservedRegion { bbox: r.bbox, reason: r.reason, order_min: r.order, order_max: r.order });
        }
        ir.preserved = merge_preserved(&ir.preserved, 4.0);
        ir.issues = issues.into_items();
        Ok(ir)
    }
}

/// Merges overlapping or near boxes into coherent preserved regions.
fn merge_boxes(rects: &[RectPt], tol: f64) -> Vec<RectPt> {
    let mut out: Vec<RectPt> = Vec::new();
    for &r in rects {
        if rect_area(&r) <= 1e-9 {
            continue;
        }
        let mut cur = r;
        let mut i = 0;
        while i < out.len() {
            let o = out[i];
            let close = cur[0] <= o[2] + tol && o[0] <= cur[2] + tol && cur[1] <= o[3] + tol && o[1] <= cur[3] + tol;
            if close {
                cur = [cur[0].min(o[0]), cur[1].min(o[1]), cur[2].max(o[2]), cur[3].max(o[3])];
                out.remove(i);
                i = 0;
            } else {
                i += 1;
            }
        }
        out.push(cur);
    }
    out
}

/// Merges overlapping or near preserved regions, unioning their bboxes and paint-order ranges.
pub(crate) fn merge_preserved(regions: &[PreservedRegion], tol: f64) -> Vec<PreservedRegion> {
    let mut out: Vec<PreservedRegion> = Vec::new();
    for r in regions {
        if rect_area(&r.bbox) <= 1e-9 {
            continue;
        }
        let mut cur = r.clone();
        let mut i = 0;
        while i < out.len() {
            let o = &out[i];
            let close = cur.bbox[0] <= o.bbox[2] + tol
                && o.bbox[0] <= cur.bbox[2] + tol
                && cur.bbox[1] <= o.bbox[3] + tol
                && o.bbox[1] <= cur.bbox[3] + tol;
            if close {
                let o = out.remove(i);
                cur.bbox = [
                    cur.bbox[0].min(o.bbox[0]),
                    cur.bbox[1].min(o.bbox[1]),
                    cur.bbox[2].max(o.bbox[2]),
                    cur.bbox[3].max(o.bbox[3]),
                ];
                cur.order_min = cur.order_min.min(o.order_min);
                cur.order_max = cur.order_max.max(o.order_max);
                i = 0;
            } else {
                i += 1;
            }
        }
        out.push(cur);
    }
    out
}

/// True when the image placement maps the unit square to an upright axis-aligned box.
fn axis_placement(img: &display::ImageObj) -> bool {
    let dm = &img.dm;
    let tol = 1e-6 * (1.0 + img.bbox[0].abs() + img.bbox[1].abs() + img.bbox[2].abs() + img.bbox[3].abs());
    let upright = dm[0] > 0.0 && dm[1].abs() <= tol && dm[2].abs() <= tol && dm[3] < 0.0;
    if !upright {
        return false;
    }
    let corners = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]].map(|c| display::apply(dm, c[0], c[1]));
    let Some(b) = display::bbox_of(&corners) else { return false };
    (b[0] - img.bbox[0]).abs() <= tol && (b[1] - img.bbox[1]).abs() <= tol && (b[2] - img.bbox[2]).abs() <= tol && (b[3] - img.bbox[3]).abs() <= tol
}

/// Images that a later opaque object covers completely. They are not exposed at all.
fn hidden_images(scan: &Scan) -> Vec<bool> {
    scan.images
        .iter()
        .map(|img| {
            scan.paths.iter().any(|p| p.opaque && p.order > img.order && rect_contains(&p.bbox, &img.bbox, 0.5))
                || scan.images.iter().any(|o| o.opaque && o.order > img.order && rect_contains(&o.bbox, &img.bbox, 0.5))
        })
        .collect()
}

fn scan_suspected(scan: &Scan, ir: &PageIr, size: [f64; 2]) -> bool {
    let page_area = (size[0] * size[1]).max(1.0);
    let image_area: f64 = scan.images.iter().filter(|i| !i.stencil).map(|i| rect_area(&i.bbox)).sum();
    image_area / page_area >= 0.6 && ir.stats.glyphs_text < 20
}

/// Stable reason code for an image that was not extracted.
fn fault_reason(f: &Fault) -> &'static str {
    match f {
        Fault::Unsupported(what) => what,
        Fault::Budget(_) => "budget_exceeded",
        Fault::Malformed(_) => "malformed_image",
        _ => "image_unavailable",
    }
}

/// Renders a page to PNG through the raster helper (fallback for complex pages).
pub fn render_page_png(tools: &Tools, pdf: &[u8], ordinal: u32, long_edge: u32, work_dir: &Path) -> Res<Vec<u8>> {
    let r = tools.raster.as_ref().ok_or(Fault::Tool("raster helper not installed"))?;
    raster::render_png(r, pdf, ordinal, long_edge, work_dir)
}

/// Recognizes words in an extracted image through the OCR helper.
pub fn ocr_image(tools: &Tools, img: &ExtractedImage, opts: &OcrOptions, work_dir: &Path) -> Res<Vec<OcrWord>> {
    let t = tools.ocr.as_ref().ok_or(Fault::Tool("OCR helper not installed"))?;
    ocr::recognize(t, img, opts, work_dir)
}

/// Opens bytes and returns the manifest in one call.
pub fn probe(bytes: &[u8], tools: &Tools) -> Res<Manifest> {
    let r = PdfReader::open(bytes, Limits::default())?;
    Ok(r.manifest(tools))
}
