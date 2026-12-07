//! A drawing a newer build wrote opens read-only in the editor: it can be viewed, and every way of
//! writing it is refused, so this build cannot drop what the newer one added.
use super::DocumentAction;
use super::tests::state;
use crate::persistence;
use crate::scene::Element;
use std::path::{Path, PathBuf};

const NEWER: &str = r#"{"version":2,"meta":{"title":"Plan","grid_size":16.0},"viewport":{"pan_x":0.0,"pan_y":0.0,"zoom":1.0},"elements":[{"id":"r1","kind":"rect","x":0.0,"y":0.0,"w":100.0,"h":50.0}],"requires":["future-thing"]}"#;
const REFUSAL: &str = "Made with a newer OpenDraw (needs: future-thing). Update OpenDraw to edit this drawing. Viewing and exporting still work.";

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "opendraw-compat-{name}-{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Opens `text` as the drawing `dir/plan.rune-canvas.json`, the way the editor opens a file.
fn open(dir: &Path, text: &str) -> (super::AppState, PathBuf) {
    let path = dir.join("plan.rune-canvas.json");
    std::fs::write(&path, text).unwrap();
    let (document, bytes) = persistence::load(&path).unwrap();
    let mut s = state();
    s.perform_document_action(DocumentAction::Open {
        path: path.clone(),
        document,
        bytes,
    })
    .unwrap();
    (s, path)
}

fn cleared(s: &super::AppState) -> crate::scene::Document {
    let mut next = s.store.document.clone();
    next.elements.clear();
    next
}

#[test]
fn a_newer_drawing_says_why_it_is_read_only_when_it_opens() {
    let dir = temp("status");
    let (s, _) = open(&dir, NEWER);
    assert_eq!(s.status, REFUSAL);
    assert_eq!(s.store.document.elements.len(), 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_newer_drawing_can_still_be_viewed() {
    let dir = temp("view");
    let (s, _) = open(&dir, NEWER);
    assert_eq!(s.drawn_document().elements.len(), 1);
    assert_eq!(s.drawn_document().elements[0].id, "r1");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_edit_to_a_newer_drawing_is_refused_and_changes_nothing() {
    let dir = temp("edit");
    let (mut s, _) = open(&dir, NEWER);
    let before = s.store.document.clone();
    assert!(!s.commit(cleared(&s)));
    assert_eq!(s.store.document, before);
    assert_eq!(s.status, REFUSAL);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn save_and_save_as_are_refused_for_a_newer_drawing() {
    let dir = temp("save");
    let (mut s, path) = open(&dir, NEWER);
    let original = std::fs::read(&path).unwrap();
    assert_eq!(s.save_current(), Err(REFUSAL.to_string()));
    let copy = dir.join("copy.rune-canvas.json");
    assert_eq!(s.save_named(copy.clone(), false), Err(REFUSAL.to_string()));
    assert!(
        !copy.exists(),
        "Save As must not write a copy that drops data"
    );
    assert_eq!(std::fs::read(&path).unwrap(), original);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn autosave_is_off_for_a_newer_drawing_and_its_file_is_untouched() {
    let dir = temp("autosave");
    let (mut s, path) = open(&dir, NEWER);
    let original = std::fs::read(&path).unwrap();
    s.queue_save();
    assert!(!s.saving);
    assert_eq!(s.status, REFUSAL);
    s.persistence.as_ref().unwrap().flush().unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), original);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_drawing_without_features_stays_editable() {
    let dir = temp("plain");
    let plain = NEWER.replace(",\"requires\":[\"future-thing\"]", "");
    let (mut s, _) = open(&dir, &plain);
    assert_eq!(s.status, "Opened");
    let mut next = s.store.document.clone();
    next.elements.push(Element::new("rect", 300.0, 300.0));
    assert!(s.commit(next));
    assert_eq!(s.store.document.elements.len(), 2);
    std::fs::remove_dir_all(dir).unwrap();
}
