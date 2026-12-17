//! Tests against the synthetic smart-import PDF fixtures (C04). The fixtures live in the sibling
//! `crtalo-si-fixtures` checkout; when that checkout is absent the fixture tests skip cleanly.

use std::path::{Path, PathBuf};

use super::*;
use crate::scene::{Document, Element};

fn fixture_dir() -> Option<PathBuf> {
    let local = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../crtalo-si-fixtures/tests/fixtures/smart_import");
    local.is_dir().then_some(local)
}

fn fixture(name: &str) -> Option<Vec<u8>> {
    let p = fixture_dir()?.join(name);
    match std::fs::read(p) {
        Ok(b) => Some(b),
        Err(_) => None,
    }
}

fn extract(bytes: &[u8], ordinal: u32) -> PageIr {
    PdfReader::open(bytes, Limits::default())
        .expect("opens")
        .extract_page(ordinal, &ExtractOptions::default(), Deadline::none())
        .expect("extracts")
}

fn all_block_text(ir: &PageIr) -> String {
    ir.blocks.iter().map(|b| b.text.clone()).collect::<Vec<_>>().join("\n")
}

fn flat_lines(ir: &PageIr) -> Vec<String> {
    ir.blocks.iter().flat_map(|b| b.lines.iter().cloned()).collect()
}

fn text_labels(page: &NativePage) -> Vec<String> {
    page.elements
        .iter()
        .filter(|e| e.kind == "text")
        .filter_map(|e| e.label.clone())
        .collect()
}

fn labels_in_order(page: &NativePage) -> Vec<String> {
    page.elements
        .iter()
        .filter_map(|e| e.label.clone())
        .collect()
}

fn validate(page: &NativePage) {
    let doc = Document { elements: page.elements.clone(), ..Document::default() };
    doc.validate().unwrap_or_else(|e| panic!("lowered page must be a valid document: {e}"));
}

fn has_issue_code(ir: &PageIr, code: &str) -> bool {
    ir.issues.iter().any(|i| i.code == code)
}

fn corner_expectations(name: &str) -> Option<(char, char)> {
    let mut chars = name.chars();
    let vert = chars.next()?;
    let horiz = chars.next()?;
    matches!((vert, horiz), ('T' | 'B', 'L' | 'R')).then_some((vert, horiz))
}

fn assert_corners(ir: &PageIr) {
    let [w, h] = ir.extent_pt;
    for label in ["TL", "TR", "BL", "BR"] {
        let block = ir
            .blocks
            .iter()
            .find(|b| b.text == label)
            .unwrap_or_else(|| panic!("page {} missing corner label {label}: {:?}", ir.ordinal, ir.blocks));
        let (vert, horiz) = corner_expectations(label).unwrap();
        let cx = (block.bbox[0] + block.bbox[2]) / 2.0;
        let cy = (block.bbox[1] + block.bbox[3]) / 2.0;
        if vert == 'T' {
            assert!(cy < h * 0.25, "{label} at top of page {} (y={cy}, h={h})", ir.ordinal);
        } else {
            assert!(cy > h * 0.75, "{label} at bottom of page {} (y={cy}, h={h})", ir.ordinal);
        }
        if horiz == 'L' {
            assert!(cx < w * 0.25, "{label} at left of page {} (x={cx}, w={w})", ir.ordinal);
        } else {
            assert!(cx > w * 0.75, "{label} at right of page {} (x={cx}, w={w})", ir.ordinal);
        }
    }
}

#[test]
fn fixture_pages_rotated_manifest_extents_rotate_and_crop() {
    let Some(bytes) = fixture("pages-rotated.pdf") else {
        eprintln!("skipped: smart_import fixtures not present");
        return;
    };
    let tools = Tools::default();
    let manifest = probe(&bytes, &tools).expect("probe");
    let expected = [
        ([612.0, 792.0], 0u32),
        ([612.0, 792.0], 90),
        ([612.0, 792.0], 180),
        ([752.0, 572.0], 270),
        ([600.0, 800.0], 0),
    ];
    assert_eq!(manifest.pages.len(), 5);
    for (info, (size, rotate)) in manifest.pages.iter().zip(expected) {
        assert_eq!(info.rotate, rotate, "page {}", info.ordinal);
        assert!((info.size_pt[0] - size[0]).abs() < 0.5, "page {} width {:?}", info.ordinal, info.size_pt);
        assert!((info.size_pt[1] - size[1]).abs() < 0.5, "page {} height {:?}", info.ordinal, info.size_pt);
        assert_eq!(info.label, format!("Page {}", info.ordinal));
    }
    let body = [
        "Rotation 0 page",
        "Rotation 90 page",
        "Rotation 180 page",
        "Rotation 270 page with origin and crop",
        "UserUnit 2 page",
    ];
    for (i, expect_body) in body.iter().enumerate() {
        let ir = extract(&bytes, i as u32 + 1);
        assert!((ir.extent_pt[0] - expected[i].0[0]).abs() < 0.5, "page {} extent", i + 1);
        assert!((ir.extent_pt[1] - expected[i].0[1]).abs() < 0.5, "page {} extent", i + 1);
        assert_eq!(ir.rotate, expected[i].1);
        let texts = flat_lines(&ir);
        assert!(texts.iter().any(|t| t == expect_body), "page {} body missing: {texts:?}", i + 1);
        assert_corners(&ir);
        assert!(!all_block_text(&ir).contains("OUTSIDE CROP"), "cropped-out text exposed on page {}", i + 1);
        if i == 3 {
            assert_eq!(ir.blocks.len(), 5, "page 4 should have 4 corners + body: {:?}", ir.blocks);
            assert!(has_issue_code(&ir, "occluded_text_region_flattened") == false);
        }
        // Lower every page: native text elements for all visible runs, including rotated labels.
        let lowered = lower_page(&ir, &LowerOptions::default());
        validate(&lowered);
        assert!(!lowered.elements.is_empty(), "page {} lowers to elements", i + 1);
        let labels = text_labels(&lowered);
        assert!(labels.iter().any(|l| l == expect_body), "page {} lowered text missing body: {labels:?}", i + 1);
        for corner in ["TL", "TR", "BL", "BR"] {
            assert!(labels.iter().any(|l| l == corner), "page {} lowered text missing {corner}: {labels:?}", i + 1);
        }
        for l in labels_in_order(&lowered) {
            assert!(!l.contains("OUTSIDE CROP"));
            assert!(!l.contains("CONFIDENTIAL"));
        }
        let world = [ir.extent_pt[0] as f32 * 4.0 / 3.0, ir.extent_pt[1] as f32 * 4.0 / 3.0];
        assert!((lowered.extent_world[0] - world[0]).abs() < 0.01);
        assert!((lowered.extent_world[1] - world[1]).abs() < 0.01);
    }
}

#[test]
fn fixture_pages_inherited_overrides_rotate() {
    let Some(bytes) = fixture("pages-inherited.pdf") else {
        eprintln!("skipped: smart_import fixtures not present");
        return;
    };
    let manifest = probe(&bytes, &Tools::default()).expect("probe");
    assert_eq!(manifest.pages.len(), 2);
    assert_eq!(manifest.pages[0].rotate, 90);
    assert_eq!(manifest.pages[0].size_pt, [300.0, 400.0]);
    assert_eq!(manifest.pages[1].rotate, 0);
    assert_eq!(manifest.pages[1].size_pt, [400.0, 300.0]);
    for (i, body) in ["Inherited Rotate 90 page", "Explicit Rotate 0 page"].iter().enumerate() {
        let ir = extract(&bytes, i as u32 + 1);
        let texts = flat_lines(&ir);
        assert!(texts.iter().any(|t| t == body), "{texts:?}");
        assert_corners(&ir);
        let lowered = lower_page(&ir, &LowerOptions::default());
        validate(&lowered);
        for corner in ["TL", "TR", "BL", "BR"] {
            assert!(text_labels(&lowered).iter().any(|l| l == corner), "missing {corner}");
        }
    }
}

#[test]
fn fixture_columns_reading_order_accent_and_rule() {
    let Some(bytes) = fixture("columns.pdf") else {
        eprintln!("skipped: smart_import fixtures not present");
        return;
    };
    let manifest = probe(&bytes, &Tools::default()).expect("probe");
    assert_eq!(manifest.pages.len(), 1);
    assert_eq!(manifest.pages[0].size_pt, [612.0, 792.0]);
    let ir = extract(&bytes, 1);
    let lines = flat_lines(&ir);
    let expected = [
        "Two-column reading order",
        "Left column line one continues the first paragraph.",
        "Left column line two wraps the same sentence here.",
        "Left column line three begins a second paragraph.",
        "Left column line four ends the left column.",
        "Right column line one starts after the left column.",
        "Right column line two is read after all left lines.",
        "Résumé text uses a WinAnsi accent in this line.",
        "Right column line four ends the right column.",
    ];
    assert_eq!(lines, expected, "reading order must be heading, left column, right column");
    assert!(ir.blocks.len() >= 3, "heading + left column + right column: {:?}", ir.blocks);
    // A horizontal rule must not join the columns or become text.
    assert_eq!(ir.rules.len(), 1, "rules: {:?}", ir.rules);
    let rule = &ir.rules[0];
    assert!(rule.horizontal);
    assert!((rule.bbox[0] - 60.0).abs() < 0.5 && (rule.bbox[2] - 552.0).abs() < 0.5);
    assert!((rule.bbox[1] - 72.0).abs() < 0.5 && (rule.bbox[3] - 72.0).abs() < 0.5);

    let lowered = lower_page(&ir, &LowerOptions::default());
    validate(&lowered);
    let labels = text_labels(&lowered);
    let joined = labels.join("\n");
    for s in expected {
        assert!(joined.contains(s), "lowered text missing {s:?}");
    }
    // The rule is a native line, not placeholder text.
    let line = lowered
        .elements
        .iter()
        .find(|e| e.kind == "line")
        .expect("horizontal rule lowered as native line");
    let s = 4.0 / 3.0;
    assert!((line.x - 60.0 * s).abs() < 0.01);
    assert!((line.y - 72.0 * s).abs() < 0.01);
    assert!((line.w - 492.0 * s).abs() < 0.01);
    assert!(line.h.abs() < 0.01);
    assert!(line.style.stroke_width > 0.0);
    assert!(lowered.elements.iter().all(|e| !e.locked), "all columns content is native editable");
}

#[test]
fn fixture_objects_form_image_mask_scan_and_covered_text() {
    let Some(bytes) = fixture("objects.pdf") else {
        eprintln!("skipped: smart_import fixtures not present");
        return;
    };
    let manifest = probe(&bytes, &Tools::default()).expect("probe");
    assert_eq!(manifest.pages.len(), 3);

    // Page 1: form XObject text, RGB image and stencil image mask.
    let p1 = extract(&bytes, 1);
    let texts = flat_lines(&p1);
    assert!(texts.iter().any(|t| t == "Form and image objects"), "{texts:?}");
    assert!(texts.iter().any(|t| t == "Inside a form XObject"), "{texts:?}");
    assert_eq!(p1.images.len(), 2, "RGB image + image mask: refs {:?}", p1.image_refs);
    assert!(p1.image_refs.is_empty(), "image mask should be extracted safely: {:?}", p1.image_refs);
    let mut dims: Vec<(u32, u32)> = p1.images.iter().map(|i| (i.width, i.height)).collect();
    dims.sort();
    assert_eq!(dims, vec![(8, 8), (8, 8)]);
    // The mask is encoded as RGBA PNG with the non-stroking fill colour.
    let mask = p1
        .images
        .iter()
        .find(|i| matches!(&i.data, Encoded::Png(b) if png_is_rgba(b)))
        .expect("image mask extracted as RGBA PNG");
    let decoded = image::load_from_memory(match &mask.data { Encoded::Png(b) => b.as_slice(), _ => unreachable!() }).unwrap().to_rgba8();
    let has_blue = decoded.pixels().any(|px| px[2] > 150 && px[0] < 30 && px[3] == 255);
    assert!(has_blue, "stencil mask pixels use the 0,0.5,0.8 fill colour");
    let lowered1 = lower_page(&p1, &LowerOptions::default());
    validate(&lowered1);
    assert_eq!(lowered1.elements.iter().filter(|e| e.kind == "image").count(), 2);
    assert!(text_labels(&lowered1).iter().any(|l| l == "Inside a form XObject"));
    assert!(lowered1.assets.iter().all(|a| crate::scene::valid_asset(&a.name)));

    // Page 2: full-page grey scan, no text, OCR suggested but opt-in only.
    let p2 = extract(&bytes, 2);
    assert!(p2.blocks.is_empty(), "scan has no text layer: {:?}", p2.blocks);
    assert_eq!(p2.images.len(), 1);
    assert_eq!((p2.images[0].width, p2.images[0].height), (340, 440));
    assert!(p2.scan_suspect);
    assert!(has_issue_code(&p2, "scan_ocr_suggested"));
    assert!(p2.issues.iter().any(|i| i.code == "scan_ocr_suggested" && i.severity == Severity::Info));
    let lowered2 = lower_page(&p2, &LowerOptions::default());
    validate(&lowered2);
    assert_eq!(lowered2.elements.len(), 1);
    assert_eq!(lowered2.elements[0].kind, "image");
    assert!(lowered2.scan_suspect);
    assert!(text_labels(&lowered2).is_empty(), "no duplicate OCR text layer");

    // Page 3: covered confidential text and invisible OCR layer are never exposed.
    let p3 = extract(&bytes, 3);
    let visible = flat_lines(&p3);
    assert_eq!(visible, vec!["Public summary".to_string(), "Visible paragraph after cover.".to_string()]);
    let all = all_block_text(&p3);
    assert!(!all.contains("CONFIDENTIAL-4417"));
    assert!(!all.contains("HIDDEN-OCR-LAYER"));
    assert!(has_issue_code(&p3, "occluded_text_region_flattened"));
    assert!(p3.issues.iter().any(|i| i.code == "occluded_text_region_flattened" && i.severity == Severity::Warn));
    assert!(has_issue_code(&p3, "invisible_text_not_visible"));
    assert!(!p3.covered_text.is_empty(), "covered region is recorded explicitly");
    let lowered3 = lower_page(&p3, &LowerOptions::default());
    validate(&lowered3);
    let labels = labels_in_order(&lowered3);
    let all_labels = labels.join("\n");
    assert!(all_labels.contains("Public summary"), "labels={labels:?} preserved={:?}", lowered3.preserved);
    assert!(all_labels.contains("Visible paragraph after cover."));
    assert!(!all_labels.contains("CONFIDENTIAL-4417"), "covered text leaked: {all_labels}");
    assert!(!all_labels.contains("HIDDEN-OCR-LAYER"), "invisible text leaked: {all_labels}");
    assert!(lowered3
        .preserved
        .iter()
        .any(|p| p.reason == "covered_content_suppressed" && p.handling == PreservedHandling::NativeCover));
    assert!(lowered3.elements.iter().any(|e| e.kind == "rect" && e.style.fill == "#ffffff"));
}

fn png_is_rgba(bytes: &[u8]) -> bool {
    bytes.len() > 26 && bytes.starts_with(b"\x89PNG\r\n\x1a\n") && bytes[25] == 6
}

#[test]
fn lowering_tables_shapes_and_preserved_regions_are_native_or_explicit() {
    // A complete grid becomes a native table, without duplicate grid lines or cell text.
    let mut content = String::new();
    for y in [600, 630, 660] {
        content += &format!("72 {y} m 372 {y} l S ");
    }
    for x in [72, 172, 272, 372] {
        content += &format!("{x} 600 m {x} 660 l S ");
    }
    for (row, y) in [(0, 642), (1, 612)] {
        for (col, x) in [(0, 80), (1, 180), (2, 280)] {
            content += &format!("BT /F1 10 Tf {x} {y} Td ({}{}) Tj ET ", ["A", "B", "C"][col], row + 1);
        }
    }
    let bytes = Pdf::one_page(content.as_bytes(), HELV, "[0 0 612 792]");
    let ir = page(&bytes);
    assert_eq!(ir.tables.len(), 1);
    let lowered = lower_page(&ir, &LowerOptions::default());
    validate(&lowered);
    let tables: Vec<&Element> = lowered.elements.iter().filter(|e| e.kind == "table").collect();
    assert_eq!(tables.len(), 1);
    let rows = &tables[0].table.as_ref().unwrap().rows;
    assert_eq!(rows[0], vec!["A1", "B1", "C1"]);
    assert_eq!(rows[1], vec!["A2", "B2", "C2"]);
    assert!(text_labels(&lowered).is_empty(), "table text must not repeat as text blocks");
    assert!(lowered.elements.iter().all(|e| e.kind != "line"), "grid rules must not repeat over the table");

    // Simple filled rect and stroked rule become native editable shapes in paint order.
    let content = b"1 0 0 rg 20 40 100 50 re f 0 0 1 RG 2 w 20 120 m 200 120 l S";
    let bytes = Pdf::one_page(content, HELV, "[0 0 612 792]");
    let ir = page(&bytes);
    let lowered = lower_page(&ir, &LowerOptions { scale: 1.0, ..LowerOptions::default() });
    validate(&lowered);
    let rect = lowered.elements.iter().find(|e| e.kind == "rect").expect("filled rect");
    assert_eq!(rect.style.fill, "#ff0000");
    assert_eq!(rect.style.stroke, "transparent");
    assert_eq!((rect.x, rect.y, rect.w, rect.h), (20.0, 792.0 - 90.0, 100.0, 50.0));
    let line = lowered.elements.iter().find(|e| e.kind == "line").unwrap_or_else(|| panic!("stroked line; shapes={:?} elements={:?} preserved={:?}", ir.shapes, lowered.elements, lowered.preserved));
    assert_eq!(line.style.stroke, "#0000ff");
    assert!((line.style.stroke_width - 2.0).abs() < 0.01);
    assert_eq!((line.x, line.w, line.h), (20.0, 180.0, 0.0));
    let ri = lowered.elements.iter().position(|e| e.kind == "rect").unwrap();
    let li = lowered.elements.iter().position(|e| e.kind == "line").unwrap();
    assert!(ri < li, "paint order preserved");
}

#[test]
fn preserved_regions_use_raster_crop_when_helper_present_or_warn_and_placeholder() {
    // Symbolic font without an encoding: the visible text stays a preserved region.
    let mut p = Pdf::new();
    p.obj(1, "<< /Type /Catalog /Pages 2 0 R >>")
        .obj(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 120] >>")
        .obj(3, "<< /Type /Page /Parent 2 0 R /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>")
        .obj(4, "<< /Type /Font /Subtype /TrueType /BaseFont /Mystery /FontDescriptor 6 0 R >>")
        .obj(6, "<< /Type /FontDescriptor /FontName /Mystery /Flags 4 /Ascent 800 /Descent -200 >>")
        .stream(5, "", b"BT /F1 12 Tf 20 80 Td (ABC) Tj ET");
    let bytes = p.finish("/Root 1 0 R");
    let ir = page(&bytes);
    assert!(ir.blocks.is_empty());
    assert!(ir.preserved.iter().any(|r| r.reason == "unreadable_text"));

    // Pure lowering never runs helpers: explicit placeholder + warning.
    let pure = lower_page(&ir, &LowerOptions { scale: 1.0, ..LowerOptions::default() });
    validate(&pure);
    assert_eq!(pure.preserved.len(), 1);
    assert_eq!(pure.preserved[0].handling, PreservedHandling::Placeholder);
    let ph = pure.elements.iter().find(|e| e.id == pure.preserved[0].element_id.clone().unwrap()).unwrap();
    assert!(ph.locked && ph.kind == "rect");
    assert!(ph.label.as_deref().unwrap().contains("unreadable_text"));
    assert!(!pure.used_raster);
    assert!(pure.warnings.iter().any(|w| w.contains("raster")), "warnings {:?}", pure.warnings);

    // convert_page without a raster helper: explicit placeholder and a clear warning.
    let no_tools = Tools::default();
    let work = std::env::temp_dir();
    let no_raster = convert_page(&bytes, 1, &LowerOptions::default(), &no_tools, &work).unwrap();
    validate(&no_raster);
    assert_eq!(no_raster.preserved[0].handling, PreservedHandling::Placeholder);
    assert!(no_raster.assets.is_empty());
    assert!(!no_raster.used_raster);
    assert!(
        no_raster.warnings.iter().any(|w| w.contains("raster helper not installed")),
        "missing helper must be warned explicitly: {:?}",
        no_raster.warnings
    );

    // With pdftoppm installed, the preserved region becomes a locked cropped image asset.
    if let Some(raster) = raster::probe(None) {
        let tools = Tools { raster: Some(raster), ocr: None };
        let opts = LowerOptions { scale: 1.0, raster_long_edge: 300, ..LowerOptions::default() };
        let with_raster = convert_page(&bytes, 1, &opts, &tools, &work).unwrap();
        validate(&with_raster);
        assert!(with_raster.used_raster, "helper should be used: {:?}", with_raster.warnings);
        assert_eq!(with_raster.preserved[0].handling, PreservedHandling::RasterCrop);
        assert_eq!(with_raster.assets.len(), 1);
        assert!(crate::scene::valid_asset(&with_raster.assets[0].name));
        let elem = with_raster
            .elements
            .iter()
            .find(|e| e.id == with_raster.preserved[0].element_id.clone().unwrap())
            .unwrap();
        assert_eq!(elem.kind, "image");
        assert!(elem.locked);
        assert_eq!(elem.image.as_ref().unwrap().asset, with_raster.assets[0].name);
        assert!(with_raster.raster_version.is_some());
    } else {
        eprintln!("skipped raster crop leg: pdftoppm not installed");
    }
}

#[test]
fn refused_pages_are_never_rasterized_and_expose_no_source_content() {
    let mut p = Pdf::new();
    p.obj(1, "<< /Type /Catalog /Pages 2 0 R >>")
        .obj(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792] >>")
        .obj(3, &format!("<< /Type /Page /Parent 2 0 R /Resources {HELV} /Contents 5 0 R /Annots [6 0 R] >>"))
        .obj(4, "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>")
        .obj(6, "<< /Type /Annot /Subtype /Redact /Rect [0 0 100 100] >>")
        .stream(5, "", b"BT /F1 12 Tf 72 700 Td (Sensitive) Tj ET");
    let bytes = p.finish("/Root 1 0 R");
    let tools = Tools { raster: raster::probe(None), ocr: None };
    let work = std::env::temp_dir();
    let page = convert_page(&bytes, 1, &LowerOptions::default(), &tools, &work).unwrap();
    validate(&page);
    assert_eq!(page.refused, Some("redaction annotation"));
    assert!(!page.used_raster);
    assert!(page.assets.is_empty());
    assert_eq!(page.elements.len(), 1);
    assert!(page.elements[0].locked);
    assert_eq!(page.elements[0].kind, "rect");
    assert!(!page.elements[0].label.as_deref().unwrap_or("").contains("Sensitive"));
    assert_eq!(page.preserved.len(), 1);
    assert_eq!(page.preserved[0].reason, "page_refused");
    assert_eq!(page.preserved[0].handling, PreservedHandling::Placeholder);
    assert!(page.warnings.iter().any(|w| w.contains("refused")));
}
