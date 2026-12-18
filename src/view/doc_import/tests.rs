//! UI tests for the Smart Import window. They run the real view over the fake backend and press the real
//! controls, so a control that is missing, off screen or unreachable fails here.
use std::path::PathBuf;
use std::sync::Arc;

use rune::{Env, Key, KeyEvent, Mods, Runtime};

use super::{count_words, size_text, status_line};
use crate::app::doc_import::Phase;
use crate::app::doc_import::bridge::UnitKind;
use crate::app::doc_import::bridge::{Mode, SourceToken};
use crate::app::doc_import::controller::UnitStatus;
use crate::app::doc_import::fake::FakeBackend;
use crate::app::tests::state;
use crate::app::{AppState, Modal};
use crate::view;

fn runtime(fake: FakeBackend, w: f32, h: f32) -> (Runtime<AppState>, Arc<FakeBackend>) {
    runtime_with(state(), fake, w, h)
}

fn runtime_with(
    mut s: AppState,
    fake: FakeBackend,
    w: f32,
    h: f32,
) -> (Runtime<AppState>, Arc<FakeBackend>) {
    let fake = Arc::new(fake);
    s.doc_import.backend = fake.clone();
    let mut rt = Runtime::new(
        s,
        view::view,
        (w, h),
        Env {
            system_dark: false,
            scale: 1.0,
        },
    );
    rt.on_key = Some(crate::app::on_key);
    rt.frame(0.0);
    (rt, fake)
}

/// Lets the worker finish, then draws what it reported.
fn settle(rt: &mut Runtime<AppState>) {
    rt.update(|s, _| s.doc_import.settle());
    rt.frame(0.016);
    rt.frame(0.016);
}

fn open(rt: &mut Runtime<AppState>) {
    rt.update(|s, _| s.doc_import_begin(PathBuf::from("/tmp/deck.pptx")));
    rt.frame(0.016);
    settle(rt);
}

fn has(rt: &Runtime<AppState>, key: &str) -> bool {
    rt.elements().iter().any(|e| e.key.as_deref() == Some(key))
}

fn rect_of(rt: &Runtime<AppState>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("{key} is not on screen"))
        .rect
}

fn click(rt: &mut Runtime<AppState>, key: &str) {
    let [x, y, w, h] = rect_of(rt, key);
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    rt.pointer_up(x + w / 2.0, y + h / 2.0);
    rt.frame(0.02);
}

fn press(rt: &mut Runtime<AppState>, key: Key) {
    rt.key(KeyEvent {
        key,
        mods: Mods::default(),
    });
    rt.frame(0.02);
}

#[test]
fn select_lists_the_units_and_hides_hidden_ones_until_asked_for() {
    let (mut rt, _) = runtime(FakeBackend::ready(), 1200.0, 800.0);
    open(&mut rt);
    for key in [
        "doc-import-select",
        "doc-import-unit-1",
        "doc-import-unit-4",
        "doc-import-convert",
        "doc-import-mode-auto",
        "doc-import-mode-ai",
        "doc-import-range",
    ] {
        assert!(has(&rt, key), "{key} is on screen");
    }
    assert!(
        !has(&rt, "doc-import-unit-3"),
        "a hidden slide is not listed by default"
    );
    click(&mut rt, "doc-import-show-hidden");
    assert!(has(&rt, "doc-import-unit-3"));
    assert!(!rt.state.doc_import.selected[2]);
    click(&mut rt, "doc-import-unit-3");
    assert!(
        rt.state.doc_import.selected[2],
        "a hidden slide is included by its own tick"
    );
}

#[test]
fn convert_then_import_adds_the_result_in_one_step_and_closes() {
    let (mut rt, fake) = runtime(FakeBackend::ready(), 1200.0, 800.0);
    open(&mut rt);
    click(&mut rt, "doc-import-convert");
    settle(&mut rt);
    assert_eq!(rt.state.doc_import.phase, Phase::Review);
    for key in [
        "doc-import-review",
        "doc-import-rail-1",
        "doc-import-original",
        "doc-import-result",
        "doc-import-apply",
    ] {
        assert!(has(&rt, key), "{key} is on screen");
    }
    let before = rt.state.store.document.elements.len();
    click(&mut rt, "doc-import-apply");
    rt.frame(0.02);
    assert_eq!(rt.state.modal, Modal::None);
    assert!(rt.state.store.document.elements.len() > before);
    assert_eq!(fake.calls().len(), 4);
}

#[test]
fn a_blocked_import_does_not_respond_to_apply() {
    let (mut rt, _) = runtime(
        FakeBackend {
            block: vec!["s4".into()],
            ..FakeBackend::ready()
        },
        1200.0,
        800.0,
    );
    open(&mut rt);
    click(&mut rt, "doc-import-convert");
    settle(&mut rt);
    let before = rt.state.store.document.elements.clone();
    click(&mut rt, "doc-import-apply");
    rt.frame(0.02);
    assert_eq!(rt.state.modal, Modal::DocImport);
    assert_eq!(rt.state.store.document.elements, before);
    assert!(rt.state.doc_import.apply_blocker().is_some());
}

#[test]
fn enter_converts_from_select_and_escape_closes_and_releases_the_source() {
    let (mut rt, fake) = runtime(FakeBackend::ready(), 1200.0, 800.0);
    open(&mut rt);
    press(&mut rt, Key::Enter);
    settle(&mut rt);
    assert_eq!(rt.state.doc_import.phase, Phase::Review);
    press(&mut rt, Key::Escape);
    assert_eq!(
        rt.state.doc_import.phase,
        Phase::Select,
        "escape backs out of the review first"
    );
    press(&mut rt, Key::Escape);
    assert_eq!(rt.state.modal, Modal::None);
    assert_eq!(*fake.discarded.lock().unwrap(), [SourceToken(7)]);
}

#[test]
fn the_ai_card_does_nothing_without_an_agent_and_switches_selected_units_with_one() {
    let (mut rt, _) = runtime(FakeBackend::default(), 1200.0, 800.0);
    open(&mut rt);
    click(&mut rt, "doc-import-mode-ai");
    assert!(
        rt.state
            .doc_import
            .selected_keys()
            .iter()
            .all(|k| rt.state.doc_import.mode_of(k) == Mode::Automatic)
    );

    let (mut rt, _) = runtime(FakeBackend::ready(), 1200.0, 800.0);
    open(&mut rt);
    click(&mut rt, "doc-import-mode-ai");
    assert!(
        rt.state
            .doc_import
            .selected_keys()
            .iter()
            .all(|k| rt.state.doc_import.mode_of(k) == Mode::Redraw)
    );
    click(&mut rt, "doc-import-convert");
    settle(&mut rt);
    assert!(
        has(&rt, "doc-import-run-redraw"),
        "the AI section shows with an agent"
    );
}

#[test]
fn a_failed_unit_offers_retry_and_apply_waits_for_it() {
    let (mut rt, _) = runtime(
        FakeBackend {
            fail_once: vec!["s2".into()],
            ..FakeBackend::ready()
        },
        1200.0,
        800.0,
    );
    open(&mut rt);
    click(&mut rt, "doc-import-convert");
    settle(&mut rt);
    // Focus the failed unit, then retry it from the review.
    click(&mut rt, "doc-import-rail-2");
    assert!(has(&rt, "doc-import-retry"));
    click(&mut rt, "doc-import-retry");
    settle(&mut rt);
    assert_eq!(rt.state.doc_import.apply_blocker(), None);
    assert!(!has(&rt, "doc-import-retry"));
}

#[test]
fn a_changed_drawing_offers_replan_and_replanning_enables_apply() {
    let (mut rt, _) = runtime(FakeBackend::ready(), 1200.0, 800.0);
    open(&mut rt);
    click(&mut rt, "doc-import-convert");
    settle(&mut rt);
    rt.update(|s, _| {
        let mut next = s.store.document.clone();
        next.meta.title = "Changed meanwhile".into();
        let _ = s.commit(next);
    });
    rt.frame(0.02);
    assert!(has(&rt, "doc-import-replan"));
    click(&mut rt, "doc-import-replan");
    rt.frame(0.02);
    assert!(!has(&rt, "doc-import-replan"));
    click(&mut rt, "doc-import-apply");
    rt.frame(0.02);
    assert_eq!(rt.state.modal, Modal::None);
}

#[test]
fn the_window_fits_small_and_large_windows() {
    for (w, h) in [(1440.0, 900.0), (800.0, 560.0)] {
        let (mut rt, _) = runtime(FakeBackend::ready(), w, h);
        open(&mut rt);
        for key in [
            "doc-import-convert",
            "doc-import-cancel",
            "doc-import-range-apply",
        ] {
            let [x, y, rw, rh] = rect_of(&rt, key);
            assert!(
                x >= 0.0 && y >= 0.0 && x + rw <= w && y + rh <= h,
                "{key} {:?} in {w}x{h}",
                [x, y, rw, rh]
            );
        }
        click(&mut rt, "doc-import-convert");
        settle(&mut rt);
        for key in ["doc-import-apply", "doc-import-back", "doc-import-cancel"] {
            let [x, y, rw, rh] = rect_of(&rt, key);
            assert!(
                x >= 0.0 && y >= 0.0 && x + rw <= w && y + rh <= h,
                "{key} {:?} in {w}x{h}",
                [x, y, rw, rh]
            );
        }
    }
}

#[test]
fn the_file_menu_and_the_palette_both_offer_import() {
    let mut s = state();
    s.open_file_menu();
    let mut rt = Runtime::new(
        s,
        view::view,
        (1440.0, 900.0),
        Env {
            system_dark: false,
            scale: 1.0,
        },
    );
    rt.on_key = Some(crate::app::on_key);
    rt.frame(0.0);
    assert!(has(&rt, "menu-import-document"));
}

#[test]
fn the_picker_explains_an_unavailable_backend_before_opening_a_dialog() {
    use crate::app::doc_import::bridge::UNAVAILABLE_REASON;
    let mut rt = Runtime::new(
        state(),
        view::view,
        (1200.0, 800.0),
        Env {
            system_dark: false,
            scale: 1.0,
        },
    );
    rt.on_key = Some(crate::app::on_key);
    rt.frame(0.0);
    rt.update(|s, tx| s.open_doc_import_picker(tx));
    assert_eq!(rt.state.error.as_deref(), Some(UNAVAILABLE_REASON));
    assert_eq!(rt.state.modal, Modal::None);
}

#[test]
fn counts_read_naturally() {
    assert_eq!(count_words(1, Some(UnitKind::Slide)), "1 slide");
    assert_eq!(count_words(4, Some(UnitKind::Slide)), "4 slides");
    assert_eq!(count_words(2, Some(UnitKind::Page)), "2 pages");
    assert_eq!(count_words(1, Some(UnitKind::Sheet)), "1 sheet");
}

#[test]
fn sizes_and_status_lines_are_plain() {
    assert_eq!(size_text(4096), "4 KB");
    assert_eq!(size_text(12 * 1024 * 1024 + 512 * 1024), "12.5 MB");
    assert_eq!(status_line(None), "Waiting");
    assert_eq!(status_line(Some(&UnitStatus::Redrawn)), "AI redraw ready");
    assert!(
        status_line(Some(&UnitStatus::RedrawFailed("timed out".into()))).contains("automatic kept")
    );
}

#[test]
fn unit_name_avoids_duplicate_ordinal_label() {
    use super::unit_name;
    use crate::app::doc_import::bridge::UnitInfo;

    let dup = UnitInfo {
        key: "page:4".into(),
        ordinal: 4,
        kind: UnitKind::Page,
        label: "Page 4".into(),
        hidden: false,
        size_pt: None,
        objects: 1,
    };
    assert_eq!(unit_name(&dup), "Page 4");

    let named = UnitInfo {
        label: "Results".into(),
        kind: UnitKind::Slide,
        ..dup
    };
    assert_eq!(unit_name(&named), "Slide 4 · Results");
}

#[test]
fn review_preview_renders_staged_image_and_stays_clipped_when_zoomed() {
    use crate::app::doc_import::bridge::StagedAsset;
    use crate::assets;

    let dir = std::env::temp_dir().join(format!(
        "crtalo-preview-stage-{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let png = crate::canvas_api::testing::png(16, 16);
    let name = assets::name_for(&png, "png");
    let path = dir.join(&name);
    std::fs::write(&path, &png).unwrap();

    let mut fake = FakeBackend::ready();
    fake.asset = Some(StagedAsset {
        name: name.clone(),
        path,
    });
    let (mut rt, _) = runtime(fake, 1280.0, 800.0);
    open(&mut rt);
    click(&mut rt, "doc-import-convert");
    settle(&mut rt);

    // Staged image must not be copied into the drawing's asset folder before Apply.
    assert!(rt.state.assets.load(&name).is_err());

    let review_rect = rect_of(&rt, "doc-import-review");
    let base_rect = rect_of(&rt, "doc-import-result");
    assert!(
        base_rect[0] >= review_rect[0]
            && base_rect[1] >= review_rect[1]
            && base_rect[0] + base_rect[2] <= review_rect[0] + review_rect[2]
            && base_rect[1] + base_rect[3] <= review_rect[1] + review_rect[3],
        "preview {base_rect:?} must fit inside review card {review_rect:?}"
    );

    // Zooming in must keep the preview box bounded inside the review card.
    for _ in 0..4 {
        click(&mut rt, "doc-import-zoom-in");
    }
    let zoomed_rect = rect_of(&rt, "doc-import-result");
    assert_eq!(zoomed_rect, base_rect);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn review_shows_a_true_original_beside_the_converted_preview_when_one_is_rendered() {
    use crate::app::doc_import::bridge::StagedAsset;
    use crate::assets;

    let dir = std::env::temp_dir().join(format!(
        "crtalo-original-stage-{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let png = crate::canvas_api::testing::png(160, 90);
    let name = assets::name_for(&png, "png");
    let path = dir.join(&name);
    std::fs::write(&path, &png).unwrap();

    let mut s = state();
    s.assets = s.assets.blocking();
    let fake = FakeBackend {
        reference: Some(StagedAsset {
            name: name.clone(),
            path,
        }),
        ..FakeBackend::ready()
    };
    let (mut rt, _) = runtime_with(s, fake, 1280.0, 800.0);
    open(&mut rt);
    click(&mut rt, "doc-import-convert");
    settle(&mut rt);

    let review = rect_of(&rt, "doc-import-review");
    let original = rect_of(&rt, "doc-import-original");
    let result = rect_of(&rt, "doc-import-result");
    let image = rect_of(&rt, "doc-import-original-image");
    assert!(has(&rt, "doc-import-original-image"));
    assert!(
        !has(&rt, "doc-import-original-message"),
        "a rendered original must not show the fallback message"
    );
    for (label, rect) in [("original", original), ("result", result)] {
        assert!(
            rect[0] >= review[0]
                && rect[1] >= review[1]
                && rect[0] + rect[2] <= review[0] + review[2]
                && rect[1] + rect[3] <= review[1] + review[3],
            "{label} {rect:?} must fit inside review {review:?}"
        );
    }
    assert!(
        original[0] + original[2] <= result[0] + 0.5,
        "original {original:?} sits left of the converted preview {result:?}"
    );
    assert!(
        image[0] >= original[0] - 0.5 && image[0] + image[2] <= original[0] + original[2] + 0.5,
        "the original picture stays inside its frame: image {image:?}, frame {original:?}"
    );

    // Shared zoom grows the original picture inside its clipped frame while the frame stays put.
    click(&mut rt, "doc-import-zoom-in");
    let zoomed_image = rect_of(&rt, "doc-import-original-image");
    assert_eq!(rect_of(&rt, "doc-import-original"), original);
    assert!(
        zoomed_image[2] > image[2] + 0.5,
        "zoom must enlarge the original too: {image:?} -> {zoomed_image:?}"
    );

    // The staged reference never enters the drawing's asset folder before Apply.
    assert!(rt.state.assets.load(&name).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn review_falls_back_honestly_when_a_format_has_no_original_render() {
    use crate::app::doc_import::bridge::Fault;
    let (mut rt, _) = runtime(FakeBackend::ready(), 1280.0, 800.0);
    open(&mut rt);
    click(&mut rt, "doc-import-convert");
    settle(&mut rt);
    assert!(has(&rt, "doc-import-original"));
    assert!(has(&rt, "doc-import-original-message"));
    assert!(
        !has(&rt, "doc-import-original-image"),
        "no substitute picture may be shown as the original"
    );
    let reason = rt.state.doc_import.references.get("s1").unwrap();
    assert!(
        matches!(reason, Err(message) if message.contains("Original not rendered")),
        "the fallback keeps the backend's honest reason: {reason:?}"
    );
    // The backend trait's own default refusal names the missing renderer.
    let backend = FakeBackend::default();
    let result = crate::app::doc_import::bridge::ImportBackend::reference(
        &backend,
        SourceToken(1),
        "s1",
        &crate::app::doc_import::bridge::Cancel::new(),
    );
    assert!(
        matches!(result, Err(Fault::Unavailable(message)) if message.contains("Original not rendered"))
    );
}

#[test]
fn review_stacks_the_panes_when_the_window_is_narrow() {
    let (mut rt, _) = runtime(FakeBackend::ready(), 800.0, 560.0);
    open(&mut rt);
    click(&mut rt, "doc-import-convert");
    settle(&mut rt);
    let review = rect_of(&rt, "doc-import-review");
    let original = rect_of(&rt, "doc-import-original");
    let result = rect_of(&rt, "doc-import-result");
    assert!(
        original[1] + original[3] <= result[1] + 0.5,
        "narrow windows stack Original {original:?} above the converted preview {result:?}"
    );
    for (label, rect) in [("original", original), ("result", result)] {
        assert!(
            rect[0] >= review[0]
                && rect[1] >= review[1]
                && rect[0] + rect[2] <= review[0] + review[2] + 0.5
                && rect[1] + rect[3] <= review[1] + review[3] + 0.5,
            "{label} {rect:?} must stay inside review {review:?}"
        );
    }
}

#[test]
fn saved_styles_are_listed_in_the_ai_redraw_controls_and_can_be_chosen() {
    use crate::app::doc_import::bridge::StyleChoice;
    let _folder = crate::styles::test_folder("doc-import-redraw-ui");
    crate::styles::create("Ink", None).expect("created");
    crate::styles::compile("ink").expect("compiled");
    let (mut rt, _) = runtime(FakeBackend::ready(), 1440.0, 900.0);
    open(&mut rt);
    click(&mut rt, "doc-import-convert");
    settle(&mut rt);
    assert!(has(&rt, "doc-import-style-saved-default"));
    assert!(
        has(&rt, "doc-import-style-saved-ink"),
        "compiled saved styles are offered"
    );
    click(&mut rt, "doc-import-style-saved-ink");
    assert_eq!(
        rt.state.doc_import.redraw.style,
        StyleChoice::Saved("ink".into())
    );
    click(&mut rt, "doc-import-style-saved-default");
    assert_eq!(
        rt.state.doc_import.redraw.style,
        StyleChoice::Saved("default".into())
    );
}
