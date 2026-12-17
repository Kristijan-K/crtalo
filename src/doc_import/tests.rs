//! Contract tests for the frozen types (F00): serde shapes, stable names, key rules, option-hash
//! independence and the disabled entry points. Each test names the rule it protects.

use super::api::*;
use super::fake::{self, TestCx};
use super::registry;
use super::types::*;

fn sample_node(key: &str, data: Payload) -> Node {
    Node {
        key: ObjectKey::new(key).unwrap(),
        z: 3,
        parent_group: None,
        rect: RectPt {
            x: 1.5,
            y: 2.0,
            w: 30.0,
            h: 4.0,
        },
        transform: Affine([0.0, 1.0, -1.0, 0.0, 5.0, 6.0]),
        clip: Some(Clip {
            rect: RectPt::default(),
            space: Space::Page,
        }),
        style: Paint {
            fill: Some(Srgb([1, 2, 3])),
            opacity: 0.5,
            dash: DashStyle::Dotted,
            ..Paint::default()
        },
        data,
        fallback: Some(AssetKey::of(b"fallback")),
    }
}

/// Every payload variant survives a serde round trip. Adjacent tagging is what makes the sequence
/// and string variants representable; an internally tagged newtype would fail here at runtime.
#[test]
fn every_payload_variant_round_trips_through_serde() {
    let payloads = vec![
        Payload::Text(vec![Paragraph {
            runs: vec![Run {
                text: "a\nb".into(),
                family: "Serif".into(),
                size_pt: 12.5,
                bold: true,
                italic: true,
                color: Some(Srgb([9, 8, 7])),
                link: Some("link text".into()),
            }],
            align: Align::Justify,
            indent_pt: 4.0,
            bullet: Some("•".into()),
            line_spacing: Some(1.2),
        }]),
        Payload::Geometry(Primitive {
            kind: PrimKind::RoundRect,
        }),
        Payload::Path(PathData {
            points: vec![[0.0, 0.0], [3.0, 4.0]],
            closed: true,
        }),
        Payload::Group,
        Payload::Connector(Endpoints {
            from: EndPoint {
                target: Some(ObjectKey::new("box").unwrap()),
                anchor: Some([0.5, 1.0]),
                point: None,
            },
            to: EndPoint {
                target: None,
                anchor: None,
                point: Some([9.0, 9.0]),
            },
            heads: [Head::None, Head::Arrow],
            route: Route::Elbow,
        }),
        Payload::Image {
            asset: AssetKey::of(b"img"),
            crop: Crop {
                fractions: [0.1, 0.2, 0.5, 0.6],
            },
        },
        Payload::Table(Grid {
            rows: 1,
            cols: 2,
            cells: vec![Cell {
                row: 0,
                col: 1,
                addr: "B1".into(),
                display: "1,000".into(),
                value: CellValue::Number(1000.0),
                format: Some("#,##0".into()),
            }],
            header: true,
            merges: vec![Merge {
                row: 0,
                col: 0,
                rows: 1,
                cols: 2,
            }],
        }),
        Payload::Chart(SeriesSpec {
            kind: ChartKind::Line,
            title: Some("t".into()),
            categories: vec!["Q1".into()],
            series: vec![Series {
                name: "s".into(),
                values: vec![None, Some(2.0)],
            }],
            source: vec!["Sheet1!A1:B2".into()],
        }),
        Payload::Background { fill: None },
        Payload::Unsupported {
            code: IssueCode::UnsupportedObject,
        },
    ];
    for payload in payloads {
        let node = sample_node("n", payload.clone());
        let text = serde_json::to_string(&node).expect("serialize");
        let back: Node = serde_json::from_str(&text).expect("deserialize");
        assert_eq!(back, node, "round trip changed {text}");
    }
}

#[test]
fn cell_values_keep_missing_distinct_from_zero() {
    let missing = serde_json::to_string(&CellValue::Missing).unwrap();
    let zero = serde_json::to_string(&CellValue::Number(0.0)).unwrap();
    assert_ne!(
        missing, zero,
        "a missing cached value must never serialize as zero"
    );
    let back: CellValue = serde_json::from_str(&zero).unwrap();
    assert_eq!(back, CellValue::Number(0.0));
}

/// Stable names: the wire string of every issue code is the one `as_str` reports. A renamed variant
/// would otherwise change saved reports silently.
#[test]
fn issue_codes_have_one_stable_wire_name() {
    use IssueCode::*;
    let all = [
        FontSubstituted,
        FlattenedGroup,
        MissingRenderer,
        UnreadableText,
        OcrUncertain,
        NotesTooLong,
        StaleFormula,
        TableSplit,
        DependencyMissing,
        UnsupportedProtection,
        BudgetExceeded,
        StaleBase,
        ScopeDenied,
        AiMismatch,
        UnsupportedObject,
        UnsupportedFormat,
        MalformedInput,
        ImportDisabled,
        Cancelled,
        IoFailed,
        CapabilityMissing,
        HiddenExcluded,
        CellTooLarge,
        SourceChanged,
        NotesOmitted,
        Internal,
    ];
    for code in all {
        let json = serde_json::to_string(&code).unwrap();
        assert_eq!(json, format!("\"{}\"", code.as_str()));
    }
    assert_eq!(FontSubstituted.as_str(), "font_substituted");
    assert_eq!(StaleBase.as_str(), "stale_base");
}

#[test]
fn keys_reject_empty_long_and_control_text() {
    assert!(UnitKey::new("").is_err());
    assert!(UnitKey::new(&"k".repeat(257)).is_err());
    assert!(UnitKey::new("a\nb").is_err());
    assert!(UnitKey::new("a\u{7}b").is_err());
    assert_eq!(UnitKey::new(&"k".repeat(256)).unwrap().as_str().len(), 256);
    assert!(ObjectKey::new("ok-1").is_ok());
}

#[test]
fn keys_round_trip_as_plain_strings() {
    let key = ObjectKey::new("shape/7").unwrap();
    assert_eq!(serde_json::to_string(&key).unwrap(), "\"shape/7\"");
    assert!(serde_json::from_str::<ObjectKey>("\"\"").is_err());
}

#[test]
fn content_keys_serialize_as_hex_and_reject_bad_text() {
    let asset = AssetKey::of(b"bytes");
    let text = serde_json::to_string(&asset).unwrap();
    assert_eq!(text.len(), 66);
    assert_eq!(serde_json::from_str::<AssetKey>(&text).unwrap(), asset);
    assert!(serde_json::from_str::<AssetKey>("\"abc\"").is_err());
    let source = SourceId::of(b"deck");
    let back: SourceId = serde_json::from_str(&serde_json::to_string(&source).unwrap()).unwrap();
    assert_eq!(back, source);
}

#[test]
fn colours_are_hex_strings_and_strict() {
    let text = serde_json::to_string(&Srgb([0x1f, 0x2a, 0x44])).unwrap();
    assert_eq!(text, "\"#1f2a44\"");
    assert!(serde_json::from_str::<Srgb>("\"#12\"").is_err());
    assert!(serde_json::from_str::<Srgb>("\"#zzzzzz\"").is_err());
}

#[test]
fn format_extensions_ignore_case_and_never_guess() {
    assert_eq!(Format::from_extension("PPTX"), Some(Format::Pptx));
    assert_eq!(Format::from_extension("Pdf"), Some(Format::Pdf));
    assert_eq!(Format::from_extension("doc"), None);
    assert_eq!(Format::Xlsx.extension(), "xlsx");
}

#[test]
fn issue_detail_is_cut_for_display() {
    let long = "x".repeat(500);
    let issue = Issue::new(IssueCode::UnreadableText, Severity::Warn).with_detail(&long);
    assert_eq!(issue.detail.chars().count(), MAX_DETAIL_CHARS);
    assert!(issue.detail.ends_with('…'));
    let short = Issue::new(IssueCode::Internal, Severity::Info).with_detail("short");
    assert_eq!(short.detail, "short");
}

#[test]
fn option_groups_hash_independently() {
    let convert = ConvertOptions::default();
    let plan = PlanOptions {
        units: vec![fake::spec("u1")],
        scenes: SceneMode::Scenes,
        layout: Layout::default(),
        anchor: [0.0, 0.0],
        notes: false,
        include_charts: false,
        destination: Destination::Current,
        frames: FramesPolicy::Preserve,
    };
    let ai = AiOptions::default();
    let base = OptionHashes::new(&convert, &plan, &ai);

    // Changing only the unit selection never reruns extraction or AI.
    let mut reselected = plan.clone();
    reselected.units = vec![fake::spec("u2")];
    let after = OptionHashes::new(&convert, &reselected, &ai);
    assert_eq!(after.data, base.data);
    assert_eq!(after.ai, base.ai);
    assert_eq!(after.placement, base.placement);

    // A layout change touches placement only.
    let mut moved = plan.clone();
    moved.layout = Layout::Vertical;
    let after = OptionHashes::new(&convert, &moved, &ai);
    assert_eq!(after.data, base.data);
    assert_eq!(after.ai, base.ai);
    assert_ne!(after.placement, base.placement);

    // A model change touches AI only.
    let mut model = ai.clone();
    model.model = "other".into();
    let after = OptionHashes::new(&convert, &plan, &model);
    assert_eq!(after.data, base.data);
    assert_eq!(after.placement, base.placement);
    assert_ne!(after.ai, base.ai);

    // A notes toggle changes the data (notes are content) and the placement projection that carries it.
    let mut notes = convert;
    notes.notes = true;
    assert_ne!(OptionHashes::new(&notes, &plan, &ai).data, base.data);
}

#[test]
fn job_identities_are_random() {
    assert_ne!(JobId::random(), JobId::random());
}

#[test]
fn cancellation_is_seen_by_every_reader_call() {
    let cx = TestCx::default();
    cx.cancel.cancel();
    assert_eq!(cx.read().check(), Err(Fault::Cancelled));
}

#[test]
fn faults_map_to_stable_issue_codes() {
    assert_eq!(Fault::Budget("x".into()).code(), IssueCode::BudgetExceeded);
    assert_eq!(Fault::Stale("x".into()).code(), IssueCode::StaleBase);
    assert_eq!(Fault::Refused("x".into()).code(), IssueCode::ScopeDenied);
    let issue = Fault::Malformed("zip directory".into()).to_issue();
    assert_eq!(issue.severity, Severity::Block);
    assert_eq!(issue.code, IssueCode::MalformedInput);
}

#[test]
fn synthetic_reader_probes_three_units_in_order() {
    let cx = TestCx::default();
    let manifest = fake::Synthetic
        .probe(&fake::snapshot(), &cx.read())
        .unwrap();
    let ordinals: Vec<u32> = manifest.units.iter().map(|u| u.ordinal).collect();
    assert_eq!(ordinals, vec![1, 2, 3]);
    let hidden: Vec<&str> = manifest
        .units
        .iter()
        .filter(|u| u.hidden)
        .map(|u| u.key.as_str())
        .collect();
    assert_eq!(hidden, vec!["u3"]);
    assert!(!manifest.caps.renderer.is_available());
}

#[test]
fn synthetic_unit_two_carries_an_object_that_cannot_be_read() {
    let cx = TestCx::default();
    let unit = fake::Synthetic
        .extract(&fake::snapshot(), &fake::spec("u2"), &cx.read())
        .unwrap();
    assert!(
        unit.objects
            .iter()
            .any(|n| matches!(n.data, Payload::Unsupported { .. }) && n.fallback.is_none())
    );
}

const _: () = assert!(
    !registry::IMPORT_ENABLED,
    "import must stay disabled in F00"
);

#[test]
fn disabled_entry_points_refuse_instead_of_succeeding() {
    for format in [Format::Pptx, Format::Pdf, Format::Xlsx] {
        assert!(matches!(
            registry::reader_for(format),
            Err(Fault::Unsupported(_))
        ));
    }
    let base = BaseSnapshot {
        identity: "d".into(),
        revision: 1,
        digest: "0".into(),
        document: std::sync::Arc::new(crate::scene::Document::default()),
        presentation: false,
        allocator_seed: [0; 16],
    };
    let prepared_units: Vec<LocalUnit> = Vec::new();
    let opts = PlanOptions {
        units: Vec::new(),
        scenes: SceneMode::Scenes,
        layout: Layout::default(),
        anchor: [0.0, 0.0],
        notes: false,
        include_charts: false,
        destination: Destination::Current,
        frames: FramesPolicy::Preserve,
    };
    assert!(matches!(
        plan(&base, &prepared_units, &opts, JobId::random(), 1),
        Err(Fault::Unsupported(_))
    ));
}
