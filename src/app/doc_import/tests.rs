//! Window-level tests for Smart Import: the phases, the identity rules for late events, selection and range
//! rules, conversion, retry and exclude, the AI fallback, the stale-drawing refusal, and Apply's one commit
//! with its single undo step. The backend is the fake, so no file is read.
use std::path::PathBuf;
use std::sync::Arc;

use rune::TextEdit;

use super::bridge::{
    Cancel, Fault, Mode, SourceToken, StagedAsset, StyleChoice, UNAVAILABLE_REASON, default_backend,
};
use super::controller::{DocImport, Phase, UnitStatus, parse_ranges};
use super::events::{Event, JobId, Kind};
use super::fake::FakeBackend;
use crate::app::tests::state;
use crate::app::{AppState, Modal};
use crate::scene::Element;

fn window(fake: FakeBackend) -> (AppState, Arc<FakeBackend>) {
    let mut s = state();
    let fake = Arc::new(fake);
    s.doc_import.backend = fake.clone();
    (s, fake)
}

fn path() -> PathBuf {
    PathBuf::from("/tmp/deck.pptx")
}

/// Opens the window and waits for the probe.
fn open(s: &mut AppState) {
    s.doc_import_begin(path());
    s.doc_import.settle();
}

/// Converts the selection and waits for the workers.
fn convert(s: &mut AppState) {
    s.doc_import_convert();
    s.doc_import.settle();
}

#[test]
fn probing_selects_the_visible_units_and_leaves_hidden_ones_unticked() {
    let (mut s, _) = window(FakeBackend::ready());
    open(&mut s);
    assert_eq!(s.doc_import.phase, Phase::Select);
    assert_eq!(s.modal, Modal::DocImport);
    assert_eq!(s.doc_import.selected, [true, true, false, true, true]);
    assert_eq!(s.doc_import.selected_count(), 4);
    assert!(
        s.doc_import.options.scenes,
        "a deck gets one scene per slide"
    );
}

#[test]
fn an_unavailable_backend_refuses_before_any_work_starts() {
    let mut s = state();
    s.doc_import_begin(path());
    assert_eq!(s.modal, Modal::None);
    assert_eq!(s.doc_import.phase, Phase::Closed);
    assert_eq!(s.error.as_deref(), Some(UNAVAILABLE_REASON));
}

#[test]
fn a_file_that_cannot_be_read_is_reported_and_can_only_close() {
    let (mut s, fake) = window(FakeBackend {
        probe_error: Some("This presentation is password protected".into()),
        ..FakeBackend::ready()
    });
    open(&mut s);
    assert_eq!(s.doc_import.phase, Phase::Failed);
    assert!(s.doc_import.notice.as_deref().unwrap().contains("password"));
    s.doc_import_escape();
    assert_eq!(s.modal, Modal::None);
    assert!(!s.doc_import.is_open());
    assert!(
        fake.discarded.lock().unwrap().is_empty(),
        "nothing was snapshotted"
    );
}

#[test]
fn range_text_is_read_as_inclusive_one_based_numbers_and_refused_when_wrong() {
    assert_eq!(parse_ranges("2, 5-7", 10, "slide").unwrap(), [2, 5, 6, 7]);
    assert_eq!(parse_ranges("3 3 1-2", 10, "slide").unwrap(), [1, 2, 3]);
    assert_eq!(
        parse_ranges("2–3", 10, "slide").unwrap(),
        [2, 3],
        "en dash works too"
    );
    assert!(parse_ranges("", 10, "slide").is_err());
    assert!(
        parse_ranges("7-5", 10, "slide")
            .unwrap_err()
            .contains("backwards")
    );
    assert!(parse_ranges("0", 10, "slide").is_err());
    assert!(
        parse_ranges("11", 10, "slide")
            .unwrap_err()
            .contains("1 to 10")
    );
    assert!(parse_ranges("two", 10, "slide").is_err());
}

#[test]
fn a_range_selects_only_visible_units_and_says_which_hidden_ones_it_skipped() {
    let (mut s, _) = window(FakeBackend::ready());
    open(&mut s);
    s.doc_import.range = TextEdit::new("2-4");
    s.doc_import.apply_range().unwrap();
    assert_eq!(s.doc_import.selected, [false, true, false, true, false]);
    let note = s.doc_import.range_error.clone().unwrap();
    assert!(note.contains("hidden"), "{note}");
    assert!(note.contains("tick it"), "{note}");

    // A range that does not parse changes nothing and says why.
    s.doc_import.range = TextEdit::new("9-1");
    assert!(s.doc_import.apply_range().is_err());
    assert_eq!(s.doc_import.selected, [false, true, false, true, false]);
}

#[test]
fn converting_runs_one_automatic_conversion_per_selected_unit() {
    let (mut s, fake) = window(FakeBackend::ready());
    open(&mut s);
    convert(&mut s);
    assert_eq!(s.doc_import.phase, Phase::Review);
    assert_eq!(
        fake.calls(),
        [
            "s1:auto:true:true",
            "s2:auto:true:true",
            "s4:auto:true:true",
            "s5:auto:true:true"
        ]
    );
    let keys: Vec<String> = s.doc_import.chosen().into_iter().map(|(k, _)| k).collect();
    assert_eq!(keys, ["s1", "s2", "s4", "s5"]);
    assert_eq!(s.doc_import.apply_blocker(), None);
    assert_eq!(s.doc_import.focus.as_deref(), Some("s1"));
}

#[test]
fn apply_adds_every_unit_as_one_undo_step_with_scenes_in_source_order() {
    let (mut s, _) = window(FakeBackend::ready());
    open(&mut s);
    convert(&mut s);
    let before = s.store.document.elements.clone();
    assert!(s.doc_import_apply());
    assert_eq!(
        s.modal,
        Modal::None,
        "a successful import closes the window"
    );
    assert!(!s.doc_import.is_open());

    let added: Vec<&Element> = s
        .store
        .document
        .elements
        .iter()
        .skip(before.len())
        .collect();
    let scenes: Vec<&str> = added
        .iter()
        .filter(|e| e.kind == "scene")
        .map(|e| e.id.as_str())
        .collect();
    assert_eq!(scenes, ["s1-scene", "s2-scene", "s4-scene", "s5-scene"]);
    assert!(s.status.starts_with("Imported 4 slides"), "{}", s.status);

    // One undo removes the whole addition, and the drawing is what it was.
    s.undo(false);
    assert_eq!(s.store.document.elements, before);
}

#[test]
fn turning_scenes_off_converts_again_without_scene_elements() {
    let (mut s, fake) = window(FakeBackend::ready());
    open(&mut s);
    s.doc_import.set_scenes(false);
    convert(&mut s);
    assert!(fake.calls().iter().all(|c| c.ends_with(":false:true")));
    assert!(s.doc_import_apply());
    assert!(s.store.document.elements.iter().all(|e| e.kind != "scene"));
}

#[test]
fn a_block_issue_keeps_apply_refused_and_the_drawing_unchanged() {
    let (mut s, _) = window(FakeBackend {
        block: vec!["s4".into()],
        ..FakeBackend::ready()
    });
    open(&mut s);
    convert(&mut s);
    let before = s.store.document.elements.clone();
    assert!(
        s.doc_import
            .apply_blocker()
            .unwrap()
            .contains("cannot be read safely")
    );
    assert!(!s.doc_import_apply());
    assert_eq!(s.store.document.elements, before);
    assert_eq!(s.doc_import.phase, Phase::Review);
    assert_eq!(s.modal, Modal::DocImport);
}

#[test]
fn a_failed_unit_blocks_apply_until_it_is_retried() {
    let (mut s, _) = window(FakeBackend {
        fail_once: vec!["s2".into()],
        ..FakeBackend::ready()
    });
    open(&mut s);
    convert(&mut s);
    assert!(matches!(
        s.doc_import.status_of("s2"),
        Some(UnitStatus::Failed(_))
    ));
    assert!(
        s.doc_import
            .apply_blocker()
            .unwrap()
            .contains("retry it or exclude it")
    );
    assert!(!s.doc_import_apply());

    s.doc_import_retry("s2");
    s.doc_import.settle();
    assert_eq!(s.doc_import.status_of("s2"), Some(&UnitStatus::Ready));
    assert_eq!(s.doc_import.apply_blocker(), None);
    assert!(s.doc_import_apply());
}

#[test]
fn excluding_a_failed_unit_lets_the_rest_import() {
    let (mut s, _) = window(FakeBackend {
        fail_always: vec!["s2".into()],
        ..FakeBackend::ready()
    });
    open(&mut s);
    convert(&mut s);
    s.doc_import.exclude("s2");
    assert_eq!(s.doc_import.apply_blocker(), None);
    assert!(s.doc_import_apply());
    assert!(
        !s.store
            .document
            .elements
            .iter()
            .any(|e| e.id.starts_with("s2"))
    );
    assert!(s.store.document.elements.iter().any(|e| e.id == "s1-box"));
}

#[test]
fn ai_redraw_replaces_the_automatic_result_and_a_failed_redraw_falls_back() {
    let (mut s, fake) = window(FakeBackend {
        fail_redraw: vec!["s4".into()],
        ..FakeBackend::ready()
    });
    open(&mut s);
    s.doc_import.set_mode_for_selected(Mode::Redraw);
    convert(&mut s);
    assert_eq!(s.doc_import.status_of("s1"), Some(&UnitStatus::Redrawn));
    assert!(matches!(
        s.doc_import.status_of("s4"),
        Some(UnitStatus::RedrawFailed(_))
    ));
    assert!(fake.calls().contains(&"s1:redraw:true:true".to_owned()));
    // A failed redraw is not a blocker: the automatic version is what gets imported.
    assert_eq!(s.doc_import.apply_blocker(), None);
    assert!(s.doc_import_apply());
    assert!(
        s.store
            .document
            .elements
            .iter()
            .any(|e| e.id == "ai-s1-box")
    );
    assert!(s.store.document.elements.iter().any(|e| e.id == "s4-box"));
    assert!(
        !s.store
            .document
            .elements
            .iter()
            .any(|e| e.id == "ai-s4-box")
    );
}

#[test]
fn changing_the_redraw_style_drops_redraws_but_keeps_the_automatic_results() {
    let (mut s, _) = window(FakeBackend::ready());
    open(&mut s);
    s.doc_import.set_mode_for_selected(Mode::Redraw);
    convert(&mut s);
    assert!(s.doc_import.redrawn.contains_key("s1"));
    s.doc_import.set_redraw_style(StyleChoice::Clean);
    assert!(s.doc_import.redrawn.is_empty());
    assert!(s.doc_import.automatic.contains_key("s1"));
    let first: String = s.doc_import.chosen()[0].1.elements[0].id.clone();
    assert_eq!(
        first, "s1-box",
        "without a redraw the automatic result is used"
    );
}

#[test]
fn a_drawing_that_changed_underneath_the_review_needs_a_replan_before_apply() {
    let (mut s, _) = window(FakeBackend::ready());
    open(&mut s);
    convert(&mut s);
    let mut next = s.store.document.clone();
    next.meta.title = "Edited meanwhile".into();
    assert!(s.commit(next));
    assert!(s.doc_import.stale(s.store.revision));
    let before = s.store.document.elements.clone();
    assert!(!s.doc_import_apply());
    assert!(s.doc_import.notice.as_deref().unwrap().contains("Replan"));
    assert_eq!(s.store.document.elements, before);

    s.doc_import_replan();
    assert!(!s.doc_import.stale(s.store.revision));
    assert!(s.doc_import_apply());
}

#[test]
fn escape_backs_out_of_review_and_then_closes_releasing_the_source() {
    let (mut s, fake) = window(FakeBackend::ready());
    open(&mut s);
    convert(&mut s);
    s.doc_import_escape();
    assert_eq!(s.doc_import.phase, Phase::Select);
    assert_eq!(s.modal, Modal::DocImport);
    s.doc_import_escape();
    assert_eq!(s.modal, Modal::None);
    assert!(!s.doc_import.is_open());
    assert_eq!(*fake.discarded.lock().unwrap(), [SourceToken(7)]);
}

#[test]
fn cancelling_during_conversion_leaves_no_trace_in_the_drawing() {
    let (mut s, fake) = window(FakeBackend::ready());
    open(&mut s);
    let before = s.store.document.clone();
    s.doc_import_convert();
    s.cancel_doc_import();
    // Whatever the worker still reports is dropped; the drawing is untouched.
    s.doc_import.settle();
    assert_eq!(s.modal, Modal::None);
    assert_eq!(s.store.document, before);
    assert_eq!(s.status, "Import cancelled. The drawing is unchanged.");
    assert_eq!(fake.discarded.lock().unwrap().len(), 1);
}

#[test]
fn a_second_apply_after_success_changes_nothing() {
    let (mut s, _) = window(FakeBackend::ready());
    open(&mut s);
    convert(&mut s);
    assert!(s.doc_import_apply());
    let count = s.store.document.elements.len();
    assert!(!s.doc_import_apply(), "the window is closed");
    assert_eq!(s.store.document.elements.len(), count);
}

#[test]
fn events_from_another_run_or_attempt_are_dropped() {
    let (mut s, _) = window(FakeBackend::ready());
    open(&mut s);
    let job = s.doc_import.job.unwrap();
    let generation = s.doc_import.generation;
    let event = |job: JobId, generation: u64, seq: u64, unit: Option<&str>, attempt: u32| Event {
        job,
        generation,
        unit: unit.map(str::to_owned),
        attempt,
        seq,
        kind: Kind::Finished,
    };
    // Another job, another generation: refused.
    assert!(
        !s.doc_import
            .accept(&event(JobId(job.0 ^ 1), generation, 10_000, None, 0))
    );
    assert!(
        !s.doc_import
            .accept(&event(job, generation + 1, 10_001, None, 0))
    );
    // The current run is accepted once; a replay with the same sequence is not.
    assert!(
        s.doc_import
            .accept(&event(job, generation, 10_002, None, 0))
    );
    assert!(
        !s.doc_import
            .accept(&event(job, generation, 10_002, None, 0))
    );
    // A unit event must carry the unit's current attempt.
    s.doc_import.attempts.insert("s1".into(), 2);
    assert!(
        !s.doc_import
            .accept(&event(job, generation, 10_003, Some("s1"), 1))
    );
    assert!(
        s.doc_import
            .accept(&event(job, generation, 10_004, Some("s1"), 2))
    );
}

#[test]
fn the_default_backend_refuses_every_bridge_request() {
    let s = state();
    let backend = default_backend();
    assert!(!backend.available());
    assert!(!s.doc_import.backend.available());
    let cancel = Cancel::new();
    let probe = backend.probe(std::path::Path::new("/tmp/deck.pptx"), &cancel);
    assert!(matches!(
        probe,
        Err(Fault::Unavailable(ref message)) if message == UNAVAILABLE_REASON
    ));
    let convert = backend.convert(
        SourceToken(1),
        "s1",
        Mode::Automatic,
        s.doc_import.convert_options(),
        None,
        &cancel,
    );
    assert!(matches!(
        convert,
        Err(Fault::Unavailable(ref message)) if message == UNAVAILABLE_REASON
    ));
}

#[test]
fn a_backend_can_be_injected_by_constructor_or_through_app_state() {
    let fake = Arc::new(FakeBackend::ready());
    let waker = std::sync::Arc::new(std::sync::Mutex::new(None));
    let built = DocImport::with_backend(waker, fake.clone());
    assert!(built.backend.available());
    assert_eq!(built.phase, Phase::Closed);
    assert!(!built.is_open());

    let mut s = state();
    s.set_doc_import_backend(fake.clone());
    open(&mut s);
    assert_eq!(s.doc_import.phase, Phase::Select);
    let probe = s
        .doc_import
        .backend
        .probe(std::path::Path::new("/tmp/deck.pptx"), &Cancel::new());
    assert_eq!(probe.unwrap().units.len(), 5);
    assert_eq!(fake.calls().len(), 0);
}

#[test]
fn dropping_one_supported_document_opens_the_window_and_other_drops_stay_ordinary() {
    let (mut s, _) = window(FakeBackend::ready());
    assert!(!s.route_dropped_document(&[PathBuf::from("/tmp/photo.png")]));
    assert!(!s.route_dropped_document(&[path(), PathBuf::from("/tmp/more.pdf")]));
    assert_eq!(s.modal, Modal::None);
    assert!(s.route_dropped_document(&[path()]));
    assert_eq!(s.modal, Modal::DocImport);
    s.doc_import.settle();
    assert_eq!(s.doc_import.phase, Phase::Select);
    // A second drop while the window is open is left alone.
    assert!(!s.route_dropped_document(&[PathBuf::from("/tmp/other.pdf")]));
}

#[test]
fn dropping_a_document_without_an_available_backend_does_not_take_the_drop() {
    let mut s = state();
    assert!(!s.route_dropped_document(&[path()]));
    assert_eq!(s.modal, Modal::None);
    assert!(!s.doc_import.is_open());
}

#[test]
fn the_cancel_flag_is_shared_with_the_worker() {
    let cancel = Cancel::new();
    let worker = cancel.clone();
    assert!(!worker.is_cancelled());
    cancel.cancel();
    assert!(worker.is_cancelled());
}

#[test]
fn a_redraw_is_refused_without_a_ready_agent() {
    let (mut s, _) = window(FakeBackend::default());
    open(&mut s);
    convert(&mut s);
    let result = s.doc_import.run_redraw("s1");
    assert!(result.unwrap_err().contains("set up an agent"));
}

#[test]
fn the_palette_offers_import_and_explains_when_this_build_cannot_run_it() {
    use crate::app::action_registry::{all_actions, availability};
    let mut unavailable = state();
    let action = all_actions(&unavailable)
        .into_iter()
        .find(|a| a.id == "file.import_document")
        .expect("the action is listed");
    assert_eq!(
        availability(&unavailable, &action).unwrap_err(),
        UNAVAILABLE_REASON
    );

    let (ready, _) = window(FakeBackend::ready());
    assert!(availability(&ready, &action).is_ok());
    unavailable.doc_import.backend = ready.doc_import.backend.clone();
    assert!(availability(&unavailable, &action).is_ok());
}

fn temp_dir(label: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "crtalo-doc-import-{label}-{}",
        uuid::Uuid::new_v4().simple()
    ))
}

/// One valid PNG staged in `dir`, named by its content address.
fn staged_png(dir: &std::path::Path, label: &str, side: u32) -> (StagedAsset, Vec<u8>) {
    let bytes = crate::canvas_api::testing::png(side, side.max(8));
    let (extension, _) = crate::assets::sniff(&bytes).unwrap();
    let name = crate::assets::name_for(&bytes, extension);
    std::fs::create_dir_all(dir).unwrap();
    let path = dir.join(format!(
        "{label}-{}.{extension}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::write(&path, &bytes).unwrap();
    (StagedAsset { name, path }, bytes)
}

fn window_with_asset(asset: StagedAsset, asset_folder: &std::path::Path) -> AppState {
    let mut s = state();
    s.assets = crate::assets::Assets::at(asset_folder.to_path_buf());
    s.doc_import.backend = Arc::new(FakeBackend {
        asset: Some(asset),
        ..FakeBackend::ready()
    });
    s
}

#[test]
fn assets_are_staged_privately_until_apply_then_installed_in_the_asset_folder() {
    let stage_dir = temp_dir("stage-ok");
    let asset_dir = temp_dir("assets-ok");
    let (asset, bytes) = staged_png(&stage_dir, "picture", 24);
    let mut s = window_with_asset(asset.clone(), &asset_dir);
    open(&mut s);
    convert(&mut s);
    let before = s.store.document.clone();
    assert!(
        !asset_dir.join(&asset.name).exists(),
        "nothing is written before Apply"
    );
    assert_eq!(s.store.document, before);
    assert_eq!(s.doc_import.apply_blocker(), None);

    assert!(s.doc_import_apply());
    assert!(s.modal == Modal::None);
    let installed = asset_dir.join(&asset.name);
    assert_eq!(std::fs::read(&installed).unwrap(), bytes);
    assert!(
        s.store
            .document
            .elements
            .iter()
            .any(|e| e.kind == "image" && e.image.as_ref().is_some_and(|i| i.asset == asset.name))
    );
    assert!(
        crate::assets::missing_in(&s.store.document, std::slice::from_ref(&asset_dir)).is_empty()
    );
    // Undo removes the elements; the content-addressed file stays because undo/redo may need it.
    s.undo(false);
    assert_eq!(s.store.document, before);
    assert!(installed.exists());
    let _ = std::fs::remove_dir_all(&stage_dir);
    let _ = std::fs::remove_dir_all(&asset_dir);
}

#[test]
fn unsafe_or_mismatched_staged_asset_names_are_refused_before_any_write() {
    let stage_dir = temp_dir("stage-bad-name");
    let asset_dir = temp_dir("assets-bad-name");
    let (mut asset, _) = staged_png(&stage_dir, "picture", 24);
    asset.name = "../escape.png".into();
    let mut s = window_with_asset(asset.clone(), &asset_dir);
    open(&mut s);
    convert(&mut s);
    let before = s.store.document.clone();
    assert!(!s.doc_import_apply());
    assert_eq!(s.store.document, before);
    assert_eq!(s.modal, Modal::DocImport);
    let notice = s.doc_import.notice.clone().unwrap();
    assert!(
        notice.contains("content address") || notice.contains("Invalid geometry"),
        "{notice}"
    );
    assert!(!asset_dir.parent().unwrap().join("escape.png").exists());
    assert!(!asset_dir.join("../escape.png").exists());

    let (mut mismatch, _) = staged_png(&stage_dir, "actual", 24);
    let (other, _) = staged_png(&stage_dir, "other", 32);
    mismatch.name = other.name;
    let mut s = window_with_asset(mismatch, &asset_dir);
    open(&mut s);
    convert(&mut s);
    let before = s.store.document.clone();
    assert!(!s.doc_import_apply());
    assert_eq!(s.store.document, before);
    assert!(
        s.doc_import
            .notice
            .as_deref()
            .unwrap()
            .contains("does not match its content name")
    );
    assert!(std::fs::read_dir(&asset_dir).map_or(true, |mut d| d.next().is_none()));
    let _ = std::fs::remove_dir_all(&stage_dir);
    let _ = std::fs::remove_dir_all(&asset_dir);
}

#[test]
fn an_existing_file_with_different_bytes_is_never_overwritten() {
    let stage_dir = temp_dir("stage-conflict");
    let asset_dir = temp_dir("assets-conflict");
    let (asset, _) = staged_png(&stage_dir, "picture", 24);
    std::fs::create_dir_all(&asset_dir).unwrap();
    let existing = asset_dir.join(&asset.name);
    std::fs::write(&existing, b"tampered bytes").unwrap();
    let mut s = window_with_asset(asset.clone(), &asset_dir);
    open(&mut s);
    convert(&mut s);
    let before = s.store.document.clone();
    assert!(!s.doc_import_apply());
    assert_eq!(s.store.document, before);
    assert_eq!(std::fs::read(&existing).unwrap(), b"tampered bytes");
    assert!(
        s.doc_import
            .notice
            .as_deref()
            .unwrap()
            .contains("already exists")
    );
    let _ = std::fs::remove_dir_all(&stage_dir);
    let _ = std::fs::remove_dir_all(&asset_dir);
}

#[test]
fn a_refused_commit_rolls_back_the_asset_it_just_installed() {
    let stage_dir = temp_dir("stage-refused");
    let asset_dir = temp_dir("assets-refused");
    let (asset, _) = staged_png(&stage_dir, "picture", 24);
    let mut s = window_with_asset(asset.clone(), &asset_dir);
    open(&mut s);
    convert(&mut s);
    let before = s.store.document.clone();
    // A version preview makes commit refuse before the store changes.
    s.versions.preview = Some((temp_dir("preview").join("v.json"), before.clone()));
    assert!(!s.doc_import_apply());
    assert_eq!(s.store.document, before);
    assert_eq!(s.modal, Modal::DocImport);
    assert_eq!(s.doc_import.phase, Phase::Review);
    assert!(
        !asset_dir.join(&asset.name).exists(),
        "the newly installed file was rolled back"
    );
    assert!(
        s.doc_import
            .notice
            .as_deref()
            .unwrap()
            .contains("version preview")
    );
    let _ = std::fs::remove_dir_all(&stage_dir);
    let _ = std::fs::remove_dir_all(&asset_dir);
}
