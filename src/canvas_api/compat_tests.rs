//! The MCP and canvas tools on a drawing a newer build wrote. Reading works; every editing tool
//! returns the editor's message, so an edit cannot drop what this build does not know.
use super::testing::Recorder;
use super::*;
use crate::scene::{Document, Element};
use serde_json::json;

const REFUSAL: &str = "Made with a newer Crtalo (needs: future-thing). Update Crtalo to edit this drawing. Viewing and exporting still work.";

fn newer() -> Draft {
    let mut rect = Element::new("rect", 100.0, 100.0);
    rect.id = "r1".into();
    let document = Document {
        elements: vec![rect],
        requires: ["future-thing".to_string()].into_iter().collect(),
        ..Document::default()
    };
    Draft::new(document, 0, Profile::Headless, Mode::Draw)
}

#[test]
fn every_editing_tool_is_refused_with_the_editor_message() {
    let editing = [
        "draw",
        "fill",
        "letter",
        "shapes",
        "revise",
        "place",
        "pins",
        "scenes",
        "callouts",
        "layout_align",
        "tidy",
        "auto_layout",
        "diagram",
        "picture",
        "edit_content",
        "timeline_edit",
        "chart_edit",
        "uml_edit",
        "sequence_edit",
        "finish",
    ];
    for name in editing {
        let mut d = newer();
        let before = d.document.clone();
        let result = call(
            &mut d,
            name,
            &json!({"revision": 0}),
            &mut Recorder::default(),
        );
        assert!(result.error, "{name} must be refused");
        assert_eq!(result.value["error"], REFUSAL, "{name}");
        assert_eq!(d.document, before, "{name} must change nothing");
    }
}

#[test]
fn reading_a_newer_drawing_still_works() {
    let mut d = newer();
    let state = call(&mut d, "get_state", &json!({}), &mut Recorder::default());
    assert!(!state.error, "{}", state.value);
    let look = call(&mut d, "look", &json!({}), &mut Recorder::default());
    assert_ne!(
        look.value.get("error"),
        Some(&json!(REFUSAL)),
        "{}",
        look.value
    );
}

#[test]
fn an_editing_call_on_an_ordinary_drawing_is_not_refused_for_features() {
    let mut rect = Element::new("rect", 100.0, 100.0);
    rect.id = "r1".into();
    let mut d = Draft::new(
        Document {
            elements: vec![rect],
            ..Document::default()
        },
        0,
        Profile::Headless,
        Mode::Draw,
    );
    let result = call(
        &mut d,
        "fill",
        &json!({"revision": 0}),
        &mut Recorder::default(),
    );
    assert_ne!(
        result.value.get("error"),
        Some(&json!(REFUSAL)),
        "{}",
        result.value
    );
}

#[test]
fn scenes_dispatch_accepts_presentation_intro_settings() {
    let mut draft = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
    let result = call(
        &mut draft,
        "scenes",
        &json!({"slides": {"intro": true, "intro_speed": 2.0, "intro_duration": 3.0, "intro_pencil": false}}),
        &mut Recorder::default(),
    );
    assert!(!result.error, "{}", result.value);
    assert_eq!(result.value["slides"]["intro"], true);
    assert_eq!(result.value["slides"]["intro_speed"], 2.0);
    assert_eq!(result.value["slides"]["intro_duration"], 3.0);
    assert_eq!(result.value["slides"]["intro_pencil"], false);
}
