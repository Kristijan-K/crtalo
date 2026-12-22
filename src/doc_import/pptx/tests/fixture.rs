//! End-to-end PPTX reader and native lowering against the authored Smart Import fixtures.
//! Only the authored fixtures in `tests/fixtures/smart_import` are referenced.

use std::path::{Path, PathBuf};

use crate::assets::Assets;
use crate::scene::{
    required_features, Author, Dash, Document, Element, Route, Transition, SPEAKER_NOTES_FEATURE,
};

use super::super::{
    convert_slide, probe, ConvertOptions, IssueSeverity, PptxFile,
};

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/smart_import")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("fixture {}: {e}", path.display()))
}

struct TempAssets {
    assets: Assets,
    folder: PathBuf,
}

impl TempAssets {
    fn new() -> Self {
        let folder = std::env::temp_dir().join(format!(
            "crtalo-pptx-test-{}",
            uuid::Uuid::new_v4().simple()
        ));
        Self {
            assets: Assets::at(folder.clone()),
            folder,
        }
    }
}

impl Drop for TempAssets {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

fn validation_document(conv: &super::super::SlideConversion) -> Document {
    let mut doc = Document::default();
    doc.elements = conv.elements.clone();
    doc.elements.push(conv.scene.clone());
    doc
}

fn labels(conv: &super::super::SlideConversion) -> Vec<String> {
    conv.elements.iter().filter_map(|e| e.label.clone()).collect()
}

fn has_label(conv: &super::super::SlideConversion, needle: &str) -> bool {
    labels(conv).iter().any(|l| l.contains(needle))
}

fn issues_with<'a>(conv: &'a super::super::SlideConversion, code: &str) -> Vec<&'a super::super::Issue> {
    conv.issues.iter().filter(|i| i.code == code).collect()
}

#[test]
fn probe_basic_deck_reports_ordered_slides_labels_hidden_and_size() {
    let bytes = fixture("deck-basic.pptx");
    let manifest = probe(&bytes).unwrap();
    assert_eq!(manifest.size_pt, [960.0, 540.0]);
    assert_eq!(manifest.world_size, [1280.0, 720.0]);
    let labels: Vec<&str> = manifest.slides.iter().map(|s| s.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "Quarterly Review",
            "Slide 2",
            "Agenda",
            "Revenue by region",
            "Unicode text",
            "Shapes and text",
            "Appendix draft",
            "Photo",
            "Process",
            "Market",
            "Spacing",
            "Revenue chart",
            "Slide 13",
        ]
    );
    let ordinals: Vec<u32> = manifest.slides.iter().map(|s| s.ordinal).collect();
    assert_eq!(ordinals, (1..=13).collect::<Vec<_>>());
    let hidden: Vec<u32> = manifest.slides.iter().filter(|s| s.hidden).map(|s| s.ordinal).collect();
    assert_eq!(hidden, [7]);
    assert!(manifest.issues.iter().any(|i| {
        i.code == "hidden_slide_excluded_by_default"
            && i.severity == IssueSeverity::Info
            && i.ordinal == Some(7)
    }));
}

#[test]
fn probe_complex_deck_and_reject_non_zip() {
    let manifest = probe(&fixture("deck-complex.pptx")).unwrap();
    assert_eq!(manifest.slides.len(), 2);
    assert_eq!(manifest.slides[0].label, "Complex composition");
    assert_eq!(manifest.slides[1].label, "Chart with missing point");
    assert_eq!(probe(b"not a pptx").unwrap_err().code, "malformed_zip");
}

#[test]
fn converts_slide_title_to_text_scene_notes_and_image_asset() {
    let bytes = fixture("deck-basic.pptx");
    let temp = TempAssets::new();
    let options = ConvertOptions {
        origin: [100.0, 200.0],
        scene_order: 3,
        include_notes: true,
    };
    let conv = convert_slide(&bytes, 1, &options, &temp.assets).unwrap();
    assert_eq!(conv.ordinal, 1);
    assert_eq!(conv.label, "Quarterly Review");
    assert!(!conv.hidden);
    assert_eq!(conv.size_pt, [960.0, 540.0]);
    assert_eq!(conv.world_size, [1280.0, 720.0]);

    // Scene settings carry label, notes, order and a Cut transition.
    assert_eq!(conv.scene.kind, "scene");
    assert_eq!(conv.scene.label.as_deref(), Some("Quarterly Review"));
    assert_eq!(conv.scene.author, Some(Author::Import));
    assert_eq!((conv.scene.x, conv.scene.y, conv.scene.w, conv.scene.h), (100.0, 200.0, 1280.0, 720.0));
    let settings = conv.scene.scene.as_ref().unwrap();
    assert_eq!(settings.order, 3);
    assert_eq!(settings.transition, Transition::Slide);
    assert_eq!(settings.notes.as_deref(), Some("Open with the agenda."));

    // Locked slide-sized background is first and sits beneath the content.
    let bg = &conv.elements[0];
    assert_eq!(bg.kind, "rect");
    assert!(bg.locked);
    assert_eq!(bg.author, Some(Author::Import));
    assert_eq!((bg.x, bg.y, bg.w, bg.h), (100.0, 200.0, 1280.0, 720.0));
    assert_eq!(bg.style.fill, "#ffffff");
    assert_eq!(bg.style.stroke, "transparent");

    // Master logo becomes a real image element, stored once through Assets.
    let images: Vec<&Element> = conv.elements.iter().filter(|e| e.kind == "image").collect();
    assert_eq!(images.len(), 1);
    let image = images[0].clone();
    let data = image.image.as_ref().unwrap();
    assert!(crate::scene::valid_asset(&data.asset));
    assert_eq!(conv.assets.len(), 1);
    assert_eq!(conv.assets[0].name, data.asset);
    assert_eq!(conv.assets[0].source_part, "ppt/media/image1.png");
    assert!(temp.assets.load(&data.asset).unwrap().starts_with(b"\x89PNG"));
    assert!((image.x - 1252.0).abs() < 0.01 && (image.y - 224.0).abs() < 0.01);
    assert!((image.w - 96.0).abs() < 0.01 && (image.h - 48.0).abs() < 0.01);

    // Title and subtitle are editable text, scaled at pt * 4/3, with source colours.
    let texts: Vec<&Element> = conv.elements.iter().filter(|e| e.kind == "text").collect();
    assert_eq!(texts.len(), 2);
    let title = texts.iter().find(|e| e.label.as_deref() == Some("Quarterly Review")).unwrap();
    assert_eq!(title.style.text_color.as_deref(), Some("#000000"));
    assert!((title.style.font_size.unwrap() - 40.0 * 4.0 / 3.0).abs() < 0.05);
    assert!(has_label(&conv, "FY2026 Q4 · synthetic data"));

    let doc = validation_document(&conv);
    doc.validate().unwrap();
    assert!(required_features(&doc).contains(SPEAKER_NOTES_FEATURE));

    let excluded = convert_slide(
        &bytes,
        1,
        &ConvertOptions { include_notes: false, ..ConvertOptions::default() },
        &temp.assets,
    )
    .unwrap();
    assert_eq!(excluded.scene.scene.as_ref().unwrap().notes, None);
}

#[test]
fn blank_layout_hides_master_logo_and_master_prompts_never_appear() {
    let bytes = fixture("deck-basic.pptx");
    let temp = TempAssets::new();
    let conv = convert_slide(&bytes, 2, &ConvertOptions::default(), &temp.assets).unwrap();
    assert_eq!(conv.label, "Slide 2");
    assert!(conv.elements.iter().all(|e| e.kind != "image"), "showMasterSp=0 must hide master logo");
    let accent = conv
        .elements
        .iter()
        .find(|e| e.kind == "rect" && e.label.is_none() && !e.locked)
        .expect("layout accent bar");
    assert_eq!(accent.style.fill, "#2e75b6");
    validation_document(&conv).validate().unwrap();

    // Master instructional prompt text must not leak into any lowered element.
    for ordinal in 1..=13 {
        let conv = convert_slide(&bytes, ordinal, &ConvertOptions::default(), &temp.assets).unwrap();
        for label in labels(&conv) {
            assert!(!label.contains("Click to edit Master"), "{ordinal}: {label}");
        }
    }
}

#[test]
fn lowers_native_table_with_flattened_merge_issue() {
    let bytes = fixture("deck-basic.pptx");
    let temp = TempAssets::new();
    let conv = convert_slide(&bytes, 4, &ConvertOptions::default(), &temp.assets).unwrap();
    assert_eq!(conv.label, "Revenue by region");
    let table_el = conv.elements.iter().find(|e| e.kind == "table").expect("table");
    let table = table_el.table.as_ref().unwrap();
    assert!(table.header);
    assert_eq!(table.rows.len(), 4);
    assert_eq!(table.rows[0], ["Region", "Q3", "Q4"]);
    assert_eq!(table.rows[1], ["North", "1,200", "1,350"]);
    assert_eq!(table.rows[2], ["South", "900", "1,000"]);
    assert_eq!(table.rows[3], ["Total (Q3 and Q4 merged)", "", "4,450"]);
    let merged = issues_with(&conv, "table_merged_cells_flattened");
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].severity, IssueSeverity::Warning);
    validation_document(&conv).validate().unwrap();
}

#[test]
fn lowers_shapes_lines_images_and_zero_height_line() {
    let bytes = fixture("deck-basic.pptx");
    let temp = TempAssets::new();
    let conv = convert_slide(&bytes, 6, &ConvertOptions::default(), &temp.assets).unwrap();
    assert_eq!(conv.label, "Shapes and text");
    let rect = conv
        .elements
        .iter()
        .find(|e| e.kind == "rect" && e.label.is_none() && !e.locked)
        .expect("accent rectangle");
    assert_eq!(rect.style.fill, "#2e75b6");
    assert_eq!(rect.style.stroke, "#1f3a5f");
    assert!((rect.style.stroke_width - 2.0 * 4.0 / 3.0).abs() < 0.01);
    let ellipse = conv.elements.iter().find(|e| e.kind == "ellipse").expect("ellipse");
    assert_eq!(ellipse.style.fill, "#ffc000");
    let line = conv.elements.iter().find(|e| e.kind == "line").expect("plain line");
    assert_eq!(line.h, 0.0, "zero-height line keeps its geometry");
    assert_eq!(line.points.len(), 2);
    assert!(line.points[1][0] > 0.0);
    assert!(has_label(&conv, "Bold plus normal"));
    let centred = conv
        .elements
        .iter()
        .find(|e| e.label.as_deref() == Some("Centred label"))
        .unwrap();
    assert_eq!(centred.style.align, Some(crate::scene::Align::Center));
    let images: Vec<&Element> = conv.elements.iter().filter(|e| e.kind == "image").collect();
    assert!(images.len() >= 2, "master logo and repeated logo copy");
    let first_asset = images[0].image.as_ref().unwrap().asset.clone();
    assert!(images.iter().all(|e| e.image.as_ref().unwrap().asset == first_asset));
    assert_eq!(conv.assets.len(), 1, "repeated logo is stored once");
    validation_document(&conv).validate().unwrap();
}

#[test]
fn lowers_bound_elbow_connector_with_dash_arrow_and_anchors() {
    let bytes = fixture("deck-basic.pptx");
    let temp = TempAssets::new();
    let conv = convert_slide(&bytes, 9, &ConvertOptions::default(), &temp.assets).unwrap();
    assert_eq!(conv.label, "Process");
    let step_a = conv.elements.iter().find(|e| e.label.as_deref() == Some("Step A")).unwrap();
    let step_b = conv.elements.iter().find(|e| e.label.as_deref() == Some("Step B")).unwrap();
    let connector = conv
        .elements
        .iter()
        .find(|e| e.kind == "arrow")
        .expect("elbow connector");
    assert_eq!(connector.style.route, Route::Elbow);
    assert_eq!(connector.style.dash, Dash::Dashed);
    assert_eq!(connector.style.arrow_end, Some(crate::scene::Arrowhead::Triangle));
    let bindings = connector.bindings.as_ref().expect("bound connector");
    assert_eq!(bindings.start_id.as_deref(), Some(step_a.id.as_str()));
    assert_eq!(bindings.end_id.as_deref(), Some(step_b.id.as_str()));
    assert_eq!(bindings.start_anchor, Some(crate::scene::Anchor::At([1.0, 0.5])));
    assert_eq!(bindings.end_anchor, Some(crate::scene::Anchor::At([0.0, 0.5])));
    validation_document(&conv).validate().unwrap();
}

#[test]
fn lowers_chart_with_missing_point_kept_as_gap() {
    let bytes = fixture("deck-basic.pptx");
    let temp = TempAssets::new();
    let conv = convert_slide(&bytes, 12, &ConvertOptions::default(), &temp.assets).unwrap();
    assert_eq!(conv.label, "Revenue chart");
    let chart_el = conv.elements.iter().find(|e| e.kind == "chart").expect("chart");
    let text = &chart_el.chart.as_ref().unwrap().text;
    let parsed = crate::chart::parse(text).unwrap();
    assert_eq!(parsed.kind, crate::chart::Kind::Bar);
    assert_eq!(parsed.categories, ["Q1", "Q2", "Q3", "Q4"]);
    assert_eq!(parsed.series.len(), 1);
    assert_eq!(parsed.series[0].name, "Revenue");
    assert_eq!(parsed.series[0].values, [Some(12.0), Some(18.0), None, Some(9.0)]);
    let missing = issues_with(&conv, "chart_missing_point");
    assert_eq!(missing.len(), 1);
    assert!(missing[0].detail.contains("idx 2"), "{}", missing[0].detail);
    validation_document(&conv).validate().unwrap();
}

#[test]
fn preserves_unicode_break_bullets_numbers_and_vertical_text() {
    let bytes = fixture("deck-basic.pptx");
    let temp = TempAssets::new();
    let unicode = convert_slide(&bytes, 5, &ConvertOptions::default(), &temp.assets).unwrap();
    assert!(has_label(&unicode, "Café — naïve Zürich: 東京 ✓"));
    assert!(has_label(&unicode, "Cafe\u{301} uses a combining accent"));

    let agenda = convert_slide(&bytes, 3, &ConvertOptions::default(), &temp.assets).unwrap();
    let agenda_body = agenda
        .elements
        .iter()
        .filter(|e| e.kind == "text")
        .map(|e| e.label.clone().unwrap_or_default())
        .find(|l| l.contains("Revenue review"))
        .unwrap();
    assert_eq!(agenda_body, "• Revenue review\n• Cost base\n\n• Next quarter");

    let spacing = convert_slide(&bytes, 11, &ConvertOptions::default(), &temp.assets).unwrap();
    let body = spacing
        .elements
        .iter()
        .filter(|e| e.kind == "text")
        .map(|e| e.label.clone().unwrap_or_default())
        .find(|l| l.contains("First item"))
        .unwrap();
    assert!(body.contains("First item"));
    assert!(body.contains("\n\n"), "empty paragraph preserved: {body:?}");
    assert!(body.contains("1. Numbered one"), "{body:?}");
    assert!(body.contains("2. Numbered two"), "{body:?}");

    let market = convert_slide(&bytes, 10, &ConvertOptions::default(), &temp.assets).unwrap();
    let rotated = market.elements.iter().find(|e| e.label.as_deref() == Some("Rotated label")).unwrap();
    assert!((rotated.rotation - 90.0).abs() < 0.01);
    let vertical = market.elements.iter().find(|e| e.label.as_deref() == Some("Vertical text")).unwrap();
    assert!((vertical.rotation - 270.0).abs() < 0.01);
    assert!(vertical.w > vertical.h, "vertical text box is swapped and rotated");
    let rect = market
        .elements
        .iter()
        .find(|e| e.kind == "rect" && !e.locked)
        .unwrap();
    assert!((rect.rotation - 30.0).abs() < 0.01);
    validation_document(&market).validate().unwrap();
}

#[test]
fn hidden_slide_keeps_label_notes_and_hidden_flag_with_info_issue() {
    let bytes = fixture("deck-basic.pptx");
    let temp = TempAssets::new();
    let conv = convert_slide(&bytes, 7, &ConvertOptions::default(), &temp.assets).unwrap();
    assert_eq!(conv.label, "Appendix draft");
    assert!(conv.hidden);
    assert!(conv.scene.hidden);
    assert!(conv.elements.iter().all(|e| e.hidden));
    assert_eq!(conv.scene.scene.as_ref().unwrap().notes.as_deref(), Some("Hidden: internal only."));
    assert!(conv.issues.iter().any(|i| {
        i.code == "hidden_slide_excluded_by_default" && i.severity == IssueSeverity::Info
    }));
}

#[test]
fn complex_fixture_flattens_nested_groups_crops_images_binds_connector_and_keeps_notes_private() {
    let bytes = fixture("deck-complex.pptx");
    let temp = TempAssets::new();
    let conv = convert_slide(&bytes, 1, &ConvertOptions::default(), &temp.assets).unwrap();
    assert_eq!(conv.label, "Complex composition");
    assert!(conv.issues.iter().any(|i| i.code == "nested_group_flattened"));
    assert_eq!(
        conv.scene.scene.as_ref().unwrap().notes.as_deref(),
        Some("PRIVATE: margin target 18 percent.")
    );
    assert!(
        conv.elements
            .iter()
            .all(|e| !e.label.as_deref().unwrap_or("").contains("PRIVATE")),
        "notes must never become visible elements"
    );

    let card = conv
        .elements
        .iter()
        .find(|e| e.label.as_deref() == Some("Mixed fonts"))
        .expect("rotated card");
    assert_eq!(card.style.fill, "#ddebf7");
    assert!((card.rotation - 30.0).abs() < 0.01, "got {}", card.rotation);
    assert!((card.w - 320.0).abs() < 0.5 && (card.h - 160.0).abs() < 0.5);
    assert!((card.x + card.w / 2.0 - 312.0).abs() < 0.5);
    assert!((card.y + card.h / 2.0 - 280.0).abs() < 0.5);
    let outer = conv
        .elements
        .iter()
        .find(|e| e.label.as_deref() == Some("Outer label"))
        .expect("outer label");
    assert_eq!(card.group, outer.group);
    assert!(card.group.is_some());
    assert!((outer.x - 88.0).abs() < 0.5 && (outer.y - 408.0).abs() < 0.5);
    assert!((outer.w - 640.0).abs() < 0.5 && (outer.h - 80.0).abs() < 0.5);

    let photo = conv
        .elements
        .iter()
        .filter(|e| e.kind == "image")
        .find(|e| e.image.as_ref().unwrap().crop.is_some())
        .expect("cropped photo");
    let data = photo.image.as_ref().unwrap();
    assert_eq!(data.crop, Some([0.1, 0.2, 0.85, 0.8]));
    assert!((photo.x - 800.0).abs() < 0.5 && (photo.y - 168.0).abs() < 0.5);
    assert!((photo.w - 400.0).abs() < 0.5 && (photo.h - 240.0).abs() < 0.5);

    let source = conv.elements.iter().find(|e| e.label.as_deref() == Some("Source")).unwrap();
    let target = conv.elements.iter().find(|e| e.label.as_deref() == Some("Target")).unwrap();
    let connector = conv.elements.iter().find(|e| e.kind == "arrow").expect("bound elbow");
    assert_eq!(connector.style.route, Route::Elbow);
    assert_eq!(connector.style.dash, Dash::Dashed);
    assert_eq!(connector.style.arrow_end, Some(crate::scene::Arrowhead::Triangle));
    let bindings = connector.bindings.as_ref().unwrap();
    assert_eq!(bindings.start_id.as_deref(), Some(source.id.as_str()));
    assert_eq!(bindings.end_id.as_deref(), Some(target.id.as_str()));
    assert!((connector.x - 328.0).abs() < 0.5);
    assert!((connector.y - 468.0).abs() < 0.5);
    let start = [connector.x + connector.points[0][0], connector.y + connector.points[0][1]];
    let end = [connector.x + connector.points[1][0], connector.y + connector.points[1][1]];
    assert!((start[0] - 328.0).abs() < 0.5 && (start[1] - 540.0).abs() < 0.5, "{start:?}");
    assert!((end[0] - 800.0).abs() < 0.5 && (end[1] - 468.0).abs() < 0.5, "{end:?}");
    validation_document(&conv).validate().unwrap();

    let chart = convert_slide(&bytes, 2, &ConvertOptions::default(), &temp.assets).unwrap();
    let chart_el = chart.elements.iter().find(|e| e.kind == "chart").unwrap();
    let parsed = crate::chart::parse(&chart_el.chart.as_ref().unwrap().text).unwrap();
    assert_eq!(parsed.series[0].values, [Some(12.0), Some(18.0), None, Some(9.0)]);
    assert!(issues_with(&chart, "chart_missing_point").len() == 1);
    validation_document(&chart).validate().unwrap();
}

#[test]
fn every_basic_and_complex_slide_converts_to_a_valid_document() {
    for (name, count) in [("deck-basic.pptx", 13), ("deck-complex.pptx", 2)] {
        let bytes = fixture(name);
        let temp = TempAssets::new();
        let file = PptxFile::open(&bytes).unwrap();
        for ordinal in 1..=count {
            let conv = file
                .convert_slide(ordinal, &ConvertOptions { scene_order: ordinal, ..ConvertOptions::default() }, &temp.assets)
                .unwrap();
            assert_eq!(conv.ordinal, ordinal);
            validation_document(&conv).validate().unwrap_or_else(|e| panic!("{name} slide {ordinal}: {e}"));
            // Every image element references a stored asset name that loads back.
            for element in conv.elements.iter().filter(|e| e.kind == "image") {
                let asset = &element.image.as_ref().unwrap().asset;
                assert!(temp.assets.load(asset).is_ok(), "{name} slide {ordinal}: missing {asset}");
            }
        }
    }
}

#[test]
fn missing_slide_ordinal_is_a_clear_error() {
    let bytes = fixture("deck-basic.pptx");
    let temp = TempAssets::new();
    assert_eq!(convert_slide(&bytes, 99, &ConvertOptions::default(), &temp.assets).unwrap_err().code, "slide_not_found");
}

#[test]
fn fixture_path_exists_at_expected_sibling() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/smart_import/deck-basic.pptx");
    assert!(path.is_file(), "{}", path.display());
}

#[test]
fn pptx_tables_are_theme_native_while_white_slide_text_stays_dark_on_dark_theme() {
    let bytes = fixture("deck-basic.pptx");
    let temp = TempAssets::new();
    let dark = crate::render::Theme::on_paper(None, true);

    let mut slide1 = convert_slide(&bytes, 1, &ConvertOptions::default(), &temp.assets).unwrap();
    crate::contrast::adapt_imported_elements(&mut slide1.elements, &dark);
    let bg = slide1.elements.iter().find(|e| e.kind == "rect" && e.locked).expect("slide bg");
    assert_eq!(bg.style.fill, "#ffffff");
    let title = slide1
        .elements
        .iter()
        .find(|e| e.label.as_deref() == Some("Quarterly Review"))
        .expect("title");
    assert_eq!(title.style.text_color.as_deref(), Some("#000000"));

    let mut slide4 = convert_slide(&bytes, 4, &ConvertOptions::default(), &temp.assets).unwrap();
    let table_el = slide4.elements.iter().find(|e| e.kind == "table").expect("table");
    assert_eq!(table_el.style.stroke, "auto");
    assert_eq!(table_el.style.fill, "auto");
    assert_eq!(table_el.style.text_color, None);

    crate::contrast::adapt_imported_elements(&mut slide4.elements, &dark);
    let table_after = slide4.elements.iter().find(|e| e.kind == "table").unwrap();
    let header = dark.table_header(table_after);
    let body_ink = dark.table_cell_text(table_after, false, header);
    assert!(crate::render::Theme::contrast_ratio(body_ink, dark.panel) >= 4.5);
}
