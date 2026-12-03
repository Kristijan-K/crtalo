use super::*;
use crate::scene::{Anchor, Author};
use std::collections::HashSet;

const CASES: &[(Format, &str)] = &[
    (
        Format::Mermaid,
        include_str!("../../tests/fixtures/import/architecture.mmd"),
    ),
    (
        Format::Mermaid,
        include_str!("../../tests/fixtures/import/sequence.mmd"),
    ),
    (
        Format::Sql,
        include_str!("../../tests/fixtures/import/schema.sql"),
    ),
    (
        Format::Compose,
        include_str!("../../tests/fixtures/import/compose.yml"),
    ),
    (
        Format::OpenApi,
        include_str!("../../tests/fixtures/import/openapi.yml"),
    ),
    (
        Format::Svg,
        include_str!("../../tests/fixtures/import/sample.svg"),
    ),
    (
        Format::Table,
        include_str!("../../tests/fixtures/import/table.md"),
    ),
    (
        Format::Excalidraw,
        include_str!("../../tests/fixtures/import/drawing.excalidraw"),
    ),
];

#[test]
fn fixtures_produce_valid_elements_and_fresh_bindings() {
    for &(format, source) in CASES {
        let options = Options::default();
        let a = import(format, source, &options).unwrap_or_else(|e| panic!("{format:?}: {e}"));
        let b = import(format, source, &options).unwrap();
        let ids: HashSet<_> = a.elements.iter().map(|e| &e.id).collect();
        assert_eq!(ids.len(), a.elements.len());
        assert!(b.elements.iter().all(|e| !ids.contains(&e.id)));
        assert!(
            a.elements
                .iter()
                .all(|e| e.author == Some(Author::Import) && e.group == a.elements[0].group)
        );
        assert_eq!(a.elements[0].source.as_ref().unwrap().text, source);
        Document {
            elements: a.elements,
            ..Default::default()
        }
        .validate()
        .unwrap();
    }
}

#[test]
fn malformed_and_truncated_sources_never_panic() {
    for &(format, source) in CASES {
        let boundaries: Vec<_> = source.char_indices().map(|(i, _)| i).collect();
        for step in 0..28 {
            let end = boundaries[step * (boundaries.len() - 1) / 28];
            let fragments = [&source[..end], &source[end..]];
            for fragment in fragments {
                assert!(
                    std::panic::catch_unwind(|| {
                        let _ = detect(fragment, None);
                        let _ = import(format, fragment, &Options::default());
                    })
                    .is_ok(),
                    "{format:?} at {end}"
                );
            }
            let mutated = format!("🦊{}\0{}", &source[..end], &source[end..]);
            assert!(
                std::panic::catch_unwind(|| {
                    let _ = detect(&mutated, None);
                    let _ = import(format, &mutated, &Options::default());
                })
                .is_ok(),
                "{format:?} mutation at {end}"
            );
        }
    }
}

#[test]
fn oversized_input_is_bounded_and_rejected_by_import() {
    let input = "plain language 🦊 ".repeat(300_000);
    assert!(!detect(&input, None).is_empty());
    assert!(import(Format::Text, &input, &Options::default()).is_err());
    assert!(import(Format::Mermaid, &input, &Options::default()).is_err());
}
#[test]
fn rejects_svg_external_styles_and_handles_missing_bindings() {
    assert!(
        import(
            Format::Svg,
            r#"<svg><style>@import url(https://evil.example/x);</style></svg>"#,
            &Options::default()
        )
        .is_err()
    );
    assert!(
        import(
            Format::Svg,
            r##"<svg><rect style="fill:url(#good);stroke:url(https://evil.example/x)"/></svg>"##,
            &Options::default()
        )
        .is_err()
    );
    let json = r#"{"type":"excalidraw","elements":[{"id":"a","type":"arrow","x":0,"y":0,"points":[[0,0],[1,1]],"endBinding":{"elementId":"missing"}}]}"#;
    let drawing = import(Format::Excalidraw, json, &Options::default()).unwrap();
    assert!(
        drawing.elements[0]
            .bindings
            .as_ref()
            .unwrap()
            .end_id
            .is_none()
    );
}

#[test]
fn layout_has_disjoint_nodes_contained_groups_and_bound_edges() {
    for direction in ["TD", "BT", "LR", "RL"] {
        let source = format!(
            "flowchart {direction}\nsubgraph Frontend\nA[Browser]\nB[Gateway]\nend\nsubgraph Services\nC[Orders]\nD[Accounts]\nend\nA-->B\nB-->C\nB-->D\nC-->A\nE[Independent]"
        );
        let drawing = import(Format::Mermaid, &source, &Options::default()).unwrap();
        let nodes: Vec<_> = drawing
            .elements
            .iter()
            .filter(|e| {
                matches!(
                    e.label.as_deref(),
                    Some("Browser" | "Gateway" | "Orders" | "Accounts" | "Independent")
                )
            })
            .collect();
        assert_eq!(nodes.len(), 5);
        for (i, a) in nodes.iter().enumerate() {
            for b in nodes.iter().skip(i + 1) {
                let overlap = a.x < b.x + b.w - 0.01
                    && b.x < a.x + a.w - 0.01
                    && a.y < b.y + b.h - 0.01
                    && b.y < a.y + a.h - 0.01;
                assert!(!overlap, "{direction}: {:?} and {:?}", a.label, b.label);
            }
            if let Some(parent) = &a.parent {
                let frame = drawing.elements.iter().find(|e| &e.id == parent).unwrap();
                assert!(
                    a.x >= frame.x
                        && a.y >= frame.y
                        && a.x + a.w <= frame.x + frame.w + 0.01
                        && a.y + a.h <= frame.y + frame.h + 0.01,
                    "{direction}"
                );
            }
        }
        for arrow in drawing.elements.iter().filter(|e| e.kind == "arrow") {
            let b = arrow.bindings.as_ref().unwrap();
            assert!(b.start_id.is_some() && b.end_id.is_some());
        }
    }
    let sql = import(
        Format::Sql,
        include_str!("../../tests/fixtures/import/schema.sql"),
        &Options::default(),
    )
    .unwrap();
    assert!(sql.elements.iter().filter(|e| e.kind == "arrow").all(|e| {
        let b = e.bindings.as_ref().unwrap();
        matches!(b.start_anchor, Some(Anchor::Row(_)))
            && matches!(b.end_anchor, Some(Anchor::Row(_)))
    }));
}

/// Deliberately opt-in: generate real document files for visual checks in the existing renderer.
#[test]
#[ignore]
fn write_visual_documents() {
    let dir = std::path::Path::new("target/import-preview");
    std::fs::create_dir_all(dir).unwrap();
    for (name, format, source) in [
        ("architecture", Format::Mermaid, CASES[0].1),
        ("sequence", Format::Mermaid, CASES[1].1),
        ("schema", Format::Sql, CASES[2].1),
        ("compose", Format::Compose, CASES[3].1),
        ("openapi", Format::OpenApi, CASES[4].1),
        ("svg", Format::Svg, CASES[5].1),
        ("table", Format::Table, CASES[6].1),
        ("excalidraw", Format::Excalidraw, CASES[7].1),
    ] {
        let imported = import(
            format,
            source,
            &Options {
                at: [800.0, 500.0],
                ..Default::default()
            },
        )
        .unwrap();
        let doc = Document {
            elements: imported.elements,
            ..Default::default()
        };
        std::fs::write(
            dir.join(format!("{name}.json")),
            serde_json::to_vec_pretty(&doc).unwrap(),
        )
        .unwrap();
        std::fs::write(
            dir.join(format!("{name}-debug.svg")),
            tests::svg(&doc.elements),
        )
        .unwrap();
    }
}
