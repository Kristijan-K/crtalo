//! The shipped skill examples, replayed through the same tool dispatcher the MCP service uses.
//! Only the tools that need the service (canvas_open, export and wait) are left out.
use super::testing::Recorder;
use super::*;
use crate::scene::Document;
use serde_json::{Value, json};
use std::collections::HashSet;

/// Replays the calls of an example that `call` can run, filling `$revision` from the drawing.
/// As the service does, each call gets a new draft of the drawing the last call left.
fn replay(example: &str) -> (Document, Vec<String>) {
    let example: Value = serde_json::from_str(example).expect("an example is JSON");
    let mut document = Document::default();
    let mut revision = 0;
    let mut host = Recorder::default();
    let mut ran = Vec::new();
    for step in example["calls"].as_array().expect("calls") {
        let tool = step["tool"].as_str().expect("a tool name");
        if matches!(tool, "canvas_open" | "export" | "wait") {
            continue;
        }
        let mut args = step["arguments"].clone();
        let map = args.as_object_mut().expect("arguments");
        map.remove("id");
        if map.get("revision").and_then(Value::as_str) == Some("$revision") {
            map.insert("revision".into(), json!(revision));
        }
        let mut draft = Draft::new(document.clone(), revision, Profile::Headless, Mode::Diagram);
        let result = call(&mut draft, tool, &args, &mut host);
        assert!(!result.error, "{tool} failed: {}", result.value);
        (document, revision) = ((*draft.document).clone(), draft.revision);
        ran.push(tool.to_owned());
    }
    (document, ran)
}

#[test]
fn the_sales_chart_example_replays_and_its_ids_stay_apart_from_its_groups() {
    // The examples are replayed through the direct dispatcher, so they run under the explicit full surface.
    let _surface =
        crate::canvas_api::registry::pin_surface(crate::canvas_api::registry::Surface::Full);
    let (document, ran) = replay(include_str!(
        "../../skills/crtalo/examples/sales-chart.json"
    ));
    assert!(ran.iter().any(|t| t == "callouts"), "{ran:?}");
    assert!(ran.iter().any(|t| t == "pins"), "{ran:?}");
    let groups: HashSet<&str> = document
        .elements
        .iter()
        .filter_map(|e| e.group.as_deref())
        .collect();
    assert!(!groups.is_empty());
    for e in &document.elements {
        assert!(
            !groups.contains(e.id.as_str()),
            "{} is both an element id and a group name",
            e.id
        );
    }
}
