//! Drawing format compatibility. The field-coverage guard keeps every field a drawing can carry
//! listed in `tests/fixtures/drawing-fields.txt` with a feature tag, so a new field cannot reach
//! a release without deciding what an older build does with it. See design doc section 11.3.
//!
//! The kitchen sink sets every optional field of `Document`, `Meta`, `Viewport`, `Element` and
//! every struct a drawing serialises inside an element. Its gaps: a value of an enum is not a JSON
//! key, so only the variant keys of `Anchor` are covered, and `TimelineData::until` and
//! `ChartData::reveal` are never written (`serde(skip)`), so they have no key to list.
use crate::packs::format::{Dash as PartDash, FillRule, LabelAt, Paint};
use crate::persistence;
use crate::scene::{
    Align, Anchor, Arrowhead, Author, Bindings, Brush, ChartData, ClassKind, CodeData,
    ConnectorExtras, Dash, DiagramData, DiagramLang, Document, Element, Flow, FlowDirection,
    FlowLook, Font, Hand, ImageData, LaneData, LaneOrientation, LineJump, MarkdownData, Member,
    Meta, Obscure, ObscureKind, PictureSource, Port, Relation, Route, SceneSettings, SequenceData,
    ShapeData, ShapePart, SourceData, Stage, StencilRef, Style, TableData, TimelineData, Trace,
    Transition, UmlClassData, Viewport,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const FIXTURE: &str = include_str!("../tests/fixtures/drawing-fields.txt");

/// A drawing that sets every optional field it can carry. Its `requires` holds a tag this build
/// does not know, so the `requires` key is written too.
fn kitchen_sink() -> Document {
    let full = Element {
        id: "full".into(),
        kind: "chart".into(),
        x: 1.0,
        y: 2.0,
        w: 300.0,
        h: 200.0,
        label: Some("Label".into()),
        style: Style {
            stroke: "#112233".into(),
            fill: "#445566".into(),
            stroke_width: 3.0,
            corner_radius: 4.0,
            roughness: 1.0,
            opacity: 0.5,
            fill_style: crate::scene::FillStyle::Hatch,
            fill_angle: Some(45.0),
            dash: Dash::Dashed,
            route: Route::Curved,
            smart_grid: true,
            grid_step: 8.0,
            line_spacing: 12.0,
            clearance: 32.0,
            avoid_crossings: false,
            pinned_segment: Some([[1.0, 2.0], [3.0, 4.0]]),
            line_jump: LineJump::Bridge,
            arrow_start: Some(Arrowhead::Dot),
            arrow_end: Some(Arrowhead::Triangle),
            arrow_size: Some(8.0),
            font: Some(Font::Mono),
            bold: true,
            italic: true,
            font_size: Some(14.0),
            align: Some(Align::Right),
            text_color: Some("#101010".into()),
            flow: Some(Flow {
                look: FlowLook::Comet,
                speed: 120.0,
                spacing: 40.0,
                direction: FlowDirection::Both,
                color: Some("#202020".into()),
                end_color: Some("#303030".into()),
                width_pulse: 0.4,
                size: 3.0,
                scenes: vec!["s1".into()],
                delay: 0.5,
            }),
            effect: Some(crate::scene::Effect {
                kind: crate::scene::EffectKind::Orbit,
                trigger: crate::scene::EffectTrigger::Enter,
                speed: 1.5,
                intensity: 1.2,
                color: Some("#404040".into()),
                end_color: Some("#505050".into()),
                scenes: vec!["s1".into()],
                delay: 0.25,
            }),
        },
        points: vec![[0.0, 0.0], [10.0, 5.0]],
        bindings: Some(Bindings {
            start_id: Some("a".into()),
            end_id: Some("b".into()),
            start_anchor: Some(Anchor::At([0.5, 0.25])),
            end_anchor: Some(Anchor::Line(3)),
            ..Bindings::default()
        }),
        connector: Some(ConnectorExtras {
            relation: Some(Relation::Generalization),
            start_label: Some("1".into()),
            end_label: Some("0..*".into()),
        }),
        rotation: 15.0,
        group: Some("group".into()),
        parent: Some("frame".into()),
        pin: true,
        locked: true,
        hidden: true,
        author: Some(Author::Ai),
        stage: Some(Stage::Finish),
        scene: Some(SceneSettings {
            order: 2,
            hold: Some(1.5),
            speed: Some(0.5),
            transition: Transition::Cut,
            show_for: Some(6.5),
            notes: None,
            narration: Some("Welcome to the kitchen sink.".into()),
        }),
        brush: Some(Brush::Marker),
        hand: Some(Hand::Mine),
        smooth: Some(false),
        closed: true,
        d: Some("M0 0 L10 10".into()),
        pressure: vec![0.5, 0.75],
        time_ms: vec![0, 16],
        tilt: vec![[0.1, -0.2], [0.0, 0.0]],
        image: Some(ImageData {
            asset: "sha256-0000000000000000000000000000000000000000000000000000000000000000.png"
                .into(),
            natural: [640.0, 480.0],
            crop: Some([0.1, 0.1, 0.8, 0.8]),
            redact: vec![[0.0, 0.0, 0.1, 0.1]],
            obscure: vec![Obscure {
                rect: [0.2, 0.3, 0.4, 0.1],
                kind: ObscureKind::Pixelate,
                strength: 0.015,
            }],
            alt: Some("Alt text".into()),
            source: Some(PictureSource {
                format: "mermaid".into(),
                text: "flowchart LR".into(),
            }),
            spotlight: Some([0.2, 0.2, 0.6, 0.6]),
            trace: Some(Trace {
                opacity: 0.3,
                locked: true,
            }),
            colors: Vec::new(),
        }),
        code: Some(CodeData {
            text: "fn main() {}".into(),
            lang: Some("rust".into()),
            title: Some("main.rs".into()),
            line_numbers: false,
            start_line: 3,
            highlight: vec![1],
            link: Some("src/main.rs:1-2".into()),
            theme: Some("dark".into()),
        }),
        table: Some(TableData {
            rows: vec![vec!["Name".into(), "Type".into()]],
            header: false,
            row_ids: vec!["__title".into()],
        }),
        markdown: Some(MarkdownData {
            text: "# Title".into(),
            plain: true,
        }),
        lane: Some(LaneData {
            orientation: LaneOrientation::Vertical,
        }),
        source: Some(SourceData {
            format: "mermaid".into(),
            text: "graph TD".into(),
        }),
        timeline: Some(TimelineData {
            text: "2026-01-01 Start".into(),
            until: Some(1.0),
        }),
        chart: Some(ChartData {
            text: "bar\nA 1".into(),
            reveal: Some(0.5),
        }),
        diagram: Some(DiagramData {
            lang: DiagramLang::Mermaid,
            text: "flowchart LR\n  A --> B".into(),
            placed: BTreeMap::from([("A".to_string(), [0.25, 0.75])]),
            direction: Some(crate::import::graph::Direction::Right),
            reveal: Some(0.5),
        }),
        shape: Some(ShapeData {
            parts: vec![ShapePart {
                d: "M0 0 L1 0 L1 1 L0 1 Z".into(),
                paint: Paint::Stroke,
                dash: Some(PartDash::Dashed),
                width: Some(1.5),
                fill_rule: FillRule::EvenOdd,
            }],
            keep_aspect: true,
            label_at: LabelAt::Below,
            label_box: Some([0.1, 0.2, 0.5, 0.3]),
        }),
        uml_class: Some(UmlClassData {
            name: "Repository<T>".into(),
            kind: ClassKind::Abstract,
            stereotypes: vec!["entity".into()],
            attributes: vec![Member {
                id: "m_ab12cd34".into(),
                text: "- id: OrderId".into(),
                is_static: true,
                is_abstract: true,
            }],
            operations: vec![Member {
                id: "m_ef56gh78".into(),
                text: "+ find(id: Id): T".into(),
                is_static: false,
                is_abstract: true,
            }],
            literals: vec![Member {
                id: "m_ij90kl12".into(),
                text: "PENDING".into(),
                is_static: false,
                is_abstract: false,
            }],
            hide_empty: false,
        }),
        uml_sequence: Some(SequenceData {
            text: "sequenceDiagram\nA->>B: Hello\n".into(),
            reveal: Some(0.5),
        }),
        stencil: Some(StencilRef {
            pack: "bpmn".into(),
            id: "task".into(),
            version: "1.0.0".into(),
        }),
        ports: vec![Port {
            name: "e".into(),
            at: [1.0, 0.5],
        }],
        component: None,
        style_ref: None,
        palette: None,
        link: Some(crate::scene::ElementLink {
            target: crate::scene::LinkTarget::Web {
                url: "https://example.com".into(),
            },
            label: Some("Example".into()),
        }),
    };
    // One element per anchor variant that a binding can hold, so each variant key is written.
    let anchored = |id: &str, start: Option<Anchor>, end: Option<Anchor>| Element {
        id: id.into(),
        kind: "arrow".into(),
        bindings: Some(Bindings {
            start_id: Some("x".into()),
            end_id: Some("y".into()),
            start_anchor: start,
            end_anchor: end,
            ..Bindings::default()
        }),
        ..Element::default()
    };
    let rows = anchored(
        "rows",
        Some(Anchor::Row(1)),
        Some(Anchor::Mark("m1".into())),
    );
    let spots = anchored("spots", Some(Anchor::Spot([0.5, 0.5])), None);
    Document {
        version: 2,
        meta: Meta {
            lineage: None,
            stamp: None,
            title: "Kitchen sink".into(),
            grid_size: 8.0,
            paper: Some("#fbf8f1".into()),
            palette: vec!["#ff0000".into()],
            slides: Some(crate::scene::SlideSettings {
                show_for: Some(4.0),
                auto_advance: true,
                looping: true,
                controls: Default::default(),
                click_highlight: crate::scene::ClickHighlight::Glow,
                ..Default::default()
            }),
            narration: Some(crate::scene::NarrationSettings {
                voice: Some("af_heart".into()),
                rate: 1.15,
                lead_in: 0.5,
                tail: 0.7,
            }),
        },
        viewport: Viewport {
            pan_x: 4.0,
            pan_y: 5.0,
            zoom: 2.0,
        },
        elements: vec![full, rows, spots],
        embed_assets: true,
        embedded_assets: [(
            "sha256-0000000000000000000000000000000000000000000000000000000000000000.png"
                .to_string(),
            "AAAA".to_string(),
        )]
        .into_iter()
        .collect(),
        requires: ["kitchen-sink".to_string()].into_iter().collect(),
        components: Vec::new(),
        tokens: Vec::new(),
        named_styles: Vec::new(),
    }
}

/// Every JSON key path a drawing writes, as `elements[].chart.text`. An array adds `[]` to its
/// name. The keys of `embedded_assets` are asset names, not fields, so they are not descended into.
fn key_paths(document: &Document) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let value = serde_json::to_value(document).expect("a drawing serialises");
    walk_object(&value, "", &mut out);
    out
}

fn walk_object(value: &Value, prefix: &str, out: &mut BTreeSet<String>) {
    let Value::Object(map) = value else {
        return;
    };
    for (key, child) in map {
        let path = if prefix.is_empty() {
            key.clone()
        } else {
            format!("{prefix}.{key}")
        };
        out.insert(path.clone());
        if key != "embedded_assets" {
            walk_value(child, &path, out);
        }
    }
}

fn walk_value(value: &Value, path: &str, out: &mut BTreeSet<String>) {
    match value {
        Value::Object(_) => walk_object(value, path, out),
        Value::Array(items) => {
            for item in items {
                walk_value(item, &format!("{path}[]"), out);
            }
        }
        _ => {}
    }
}

/// Parses the fixture: one `<path> <tag>` per line, with `#` comments and blank lines ignored.
fn parse_fixture(text: &str) -> Result<Vec<(String, String)>, String> {
    let mut listed = Vec::new();
    for (number, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        match (parts.next(), parts.next(), parts.next()) {
            (Some(path), Some(tag), None) => listed.push((path.to_string(), tag.to_string())),
            _ => {
                return Err(format!(
                    "drawing-fields.txt line {} is not '<path> <tag>'",
                    number + 1
                ));
            }
        }
    }
    Ok(listed)
}

/// Everything wrong between the fields a drawing writes and the fixture. An empty list is a pass.
fn field_problems(
    actual: &BTreeSet<String>,
    listed: &[(String, String)],
    known: &[&str],
) -> Vec<String> {
    let mut problems = Vec::new();
    let listed_paths: BTreeSet<&str> = listed.iter().map(|(path, _)| path.as_str()).collect();
    for path in actual {
        if !listed_paths.contains(path.as_str()) {
            problems.push(format!(
                "New drawing field {path}: add it to tests/fixtures/drawing-fields.txt with a feature tag from scene::KNOWN_FEATURES, or 'baseline' only if older builds keep it intact"
            ));
        }
    }
    for (path, tag) in listed {
        if tag != "baseline" && !known.contains(&tag.as_str()) {
            problems.push(format!(
                "Field {path} has tag {tag}, which is neither 'baseline' nor in scene::KNOWN_FEATURES"
            ));
        }
        if !actual.contains(path) {
            problems.push(format!(
                "Fixture lists {path}, which the kitchen sink no longer writes; remove the line or restore the field"
            ));
        }
    }
    problems
}

#[test]
fn every_drawing_field_is_listed_with_a_known_tag() {
    let listed = parse_fixture(FIXTURE).expect("the fixture parses");
    let problems = field_problems(
        &key_paths(&kitchen_sink()),
        &listed,
        crate::scene::KNOWN_FEATURES,
    );
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// Prints the fixture for the kitchen sink, every field tagged baseline. Run once when the fixture
/// is first made, or after a field is added and its tag is decided.
#[test]
#[ignore]
fn print_drawing_fields() {
    for path in key_paths(&kitchen_sink()) {
        println!("{path} baseline");
    }
}

#[test]
fn a_new_field_without_a_line_is_reported_with_what_to_do() {
    let actual: BTreeSet<String> = ["elements[].hue".to_string()].into_iter().collect();
    let problems = field_problems(&actual, &[], &[]);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("New drawing field elements[].hue"));
    assert!(problems[0].contains("tests/fixtures/drawing-fields.txt"));
}

#[test]
fn a_tag_that_is_not_baseline_or_known_is_reported() {
    let actual: BTreeSet<String> = ["elements[].hue".to_string()].into_iter().collect();
    let listed = vec![("elements[].hue".to_string(), "future-thing".to_string())];
    let problems = field_problems(&actual, &listed, &[]);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("has tag future-thing"));
    // Once the tag is in the known list, the same line passes.
    assert!(field_problems(&actual, &listed, &["future-thing"]).is_empty());
}

#[test]
fn a_fixture_line_for_a_field_no_longer_written_is_reported() {
    let listed = vec![("elements[].gone".to_string(), "baseline".to_string())];
    let problems = field_problems(&BTreeSet::new(), &listed, &[]);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("no longer writes"));
}

#[test]
fn the_fixture_lines_are_well_formed() {
    assert!(parse_fixture("elements[].id baseline\n# note\n\n").is_ok());
    assert!(parse_fixture("elements[].id\n").is_err());
}

#[test]
fn a_drawing_without_features_is_written_exactly_as_before() {
    let text = "{\n  \"version\": 2,\n  \"meta\": {\n    \"title\": \"T\",\n    \"grid_size\": 16.0\n  },\n  \"viewport\": {\n    \"pan_x\": 0.0,\n    \"pan_y\": 0.0,\n    \"zoom\": 1.0\n  },\n  \"elements\": []\n}";
    let document = persistence::read_document(text.as_bytes()).expect("an older drawing reads");
    assert!(document.requires.is_empty());
    let bytes = persistence::document_bytes(&document).expect("it saves");
    assert_eq!(String::from_utf8(bytes).unwrap(), text);
    assert!(!text.contains("requires"));
}

#[test]
fn a_drawing_that_needs_a_newer_build_is_read_but_never_written() {
    let text = br#"{"version":2,"meta":{"title":"T","grid_size":16.0},"viewport":{"pan_x":0.0,"pan_y":0.0,"zoom":1.0},"elements":[],"requires":["future-thing"]}"#;
    let document = persistence::read_document(text).expect("a newer drawing still reads");
    assert_eq!(
        crate::scene::unknown_features(&document),
        vec!["future-thing".to_string()]
    );
    let refusal = crate::scene::read_only_refusal(&document).expect("it is read-only");
    assert_eq!(
        refusal,
        "Made with a newer Crtalo (needs: future-thing). Update Crtalo to edit this drawing. Viewing and exporting still work."
    );
    let error = persistence::document_bytes(&document).expect_err("it is never saved");
    assert!(error.contains("future-thing"), "{error}");
}

#[test]
fn a_known_drawing_reports_no_refusal() {
    let document = Document::default();
    assert!(crate::scene::unknown_features(&document).is_empty());
    assert!(crate::scene::read_only_refusal(&document).is_none());
}

#[test]
fn a_drawing_with_slide_settings_records_its_tag_when_it_is_saved() {
    let mut document = Document::default();
    document.meta.slides = Some(crate::scene::SlideSettings {
        show_for: Some(5.0),
        ..Default::default()
    });
    let text =
        String::from_utf8(persistence::document_bytes(&document).expect("it saves")).unwrap();
    let saved: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        saved["requires"],
        serde_json::json!(["scene-slides"]),
        "{text}"
    );
    // This build knows the tag, so the drawing reads back with no feature it cannot handle.
    let again = persistence::read_document(text.as_bytes()).expect("it reads back");
    assert!(crate::scene::unknown_features(&again).is_empty());
}
