//! The merge window: the review, Apply and Cancel, Compare, read-only windows, the AI reply rules, and the
//! lineage a Save as writes. The merge engine itself is tested in src/merge/tests.rs.
use super::merge::{self, Stage};
use super::tests::{rect_at, state};
use super::{AppState, Modal};
use crate::ai::Event;
use crate::merge::engine::{Choice, Hunk};
use crate::merge::lineage::{self, ForkHow};
use crate::scene::Patch;
use crate::scene::{Document, Element};

/// A drawing with r1 and r2, then a copy of it made before either side changes. Ours is the original
/// (which takes its drawing id); theirs is the copy. Both move r1, differently: a conflict.
pub(crate) fn conflicting_pair() -> (Document, Document, Document) {
    let mut original = state().store.document.clone();
    original.elements = vec![rect_at("r1", 100.0, 100.0), rect_at("r2", 500.0, 100.0)];
    let copy = lineage::fork(&mut original, ForkHow::SaveAs, "Ana", 1_000);
    let base = original.clone();
    let mut ours = original;
    ours.elements[0].x = 300.0;
    let mut theirs = copy;
    theirs.elements[0].y = 300.0;
    (base, ours, theirs)
}

fn element<'a>(doc: &'a Document, id: &str) -> &'a Element {
    doc.elements
        .iter()
        .find(|e| e.id == id)
        .unwrap_or_else(|| panic!("{id} is not in the drawing"))
}

/// A window whose drawing is ours, with theirs merged in and the review shown. Also returns ours as
/// it was before the merge began (the review frames the box, which changes the view, never the drawing).
fn reviewing() -> (AppState, Document) {
    let (_, ours, theirs) = conflicting_pair();
    let mut s = state();
    s.store.document = ours.clone();
    s.begin_merge(theirs, None, false, Stage::Reviewing);
    assert!(s.merge.is_some(), "{:?}", s.error);
    (s, ours)
}

#[test]
fn merge_is_in_the_palette_and_found_by_compose() {
    let actions = crate::app::action_registry::all_actions(&state());
    let found = crate::app::action_registry::search(&actions, "compose");
    assert!(
        found.iter().any(|(a, _)| a.id == "file.merge"),
        "compose finds Merge drawing"
    );
    let entry = actions
        .iter()
        .find(|a| a.id == "file.merge")
        .expect("the entry");
    assert_eq!(entry.title, "Merge drawing…");
    assert!(
        actions.iter().any(|a| a.id == "file.compare"),
        "Compare with is listed"
    );
}

#[test]
fn a_fork_with_one_conflict_has_one_hunk_to_choose() {
    let (s, _) = reviewing();
    let review = s.merge.as_ref().unwrap();
    assert_eq!(review.conflicts(), 1);
    assert_eq!(review.open(), 1);
    assert_eq!(review.result.kind, crate::merge::engine::Kind::ThreeWay);
    let hunk = &review.result.hunks[0];
    assert!(
        hunk.area[2] > 0.0 && hunk.area[3] > 0.0,
        "the box has an area"
    );
}

#[test]
fn ours_theirs_and_both_change_the_previewed_result() {
    let (mut s, _) = reviewing();
    s.merge_choose("1", "theirs");
    let r1 = element(s.preview.as_ref().unwrap(), "r1").clone();
    assert_eq!((r1.x, r1.y), (100.0, 300.0), "theirs moved it");
    s.merge_choose("1", "ours");
    let r1 = element(s.preview.as_ref().unwrap(), "r1").clone();
    assert_eq!((r1.x, r1.y), (300.0, 100.0), "ours moved it");
    s.merge_choose("1", "both");
    let both = s.preview.as_ref().unwrap();
    assert_eq!(
        both.elements.len(),
        3,
        "ours' r1, theirs' r1 under a fresh id, and r2"
    );
    assert_eq!(s.merge.as_ref().unwrap().open(), 0);
}

#[test]
fn apply_is_one_history_entry_and_undo_restores_the_drawing() {
    let (mut s, before) = reviewing();
    let steps = s.store.history().count();
    s.merge_choose("1", "theirs");
    s.apply_merge(false);
    assert!(s.merge.is_none(), "the review is over");
    assert!(s.preview.is_none());
    assert_eq!(
        element(&s.store.document, "r1").y,
        300.0,
        "theirs is applied"
    );
    assert_eq!(
        s.store.history().count(),
        steps + 1,
        "one history entry for the whole merge"
    );
    assert!(s.error.is_none(), "{:?}", s.error);
    s.undo(false);
    // Undo keeps the window's view (pan and zoom are not history); the drawing itself is restored exactly.
    assert_eq!(
        s.store.document.elements, before.elements,
        "undo restores the elements exactly"
    );
    assert_eq!(s.store.document.meta, before.meta, "and the meta");
}

#[test]
fn cancel_leaves_the_drawing_as_it_was() {
    let (mut s, before) = reviewing();
    s.merge_choose("1", "theirs");
    s.cancel_merge();
    assert!(s.merge.is_none());
    assert!(s.preview.is_none());
    assert_eq!(s.store.document, before);
    assert!(
        !s.store.can_undo() || s.store.history().count() == 0,
        "nothing was committed"
    );
}

#[test]
fn apply_refuses_while_a_conflict_has_no_choice_unless_told_to_keep_ours() {
    let (mut s, _) = reviewing();
    s.apply_merge(false);
    assert!(s.merge.is_some(), "the review stays open");
    s.apply_merge(true);
    assert!(s.merge.is_none(), "keep ours for the unresolved conflict");
    assert_eq!(element(&s.store.document, "r1").x, 300.0, "ours kept");
}

#[test]
fn apply_in_an_ended_live_session_is_refused_and_the_review_stays() {
    let (mut s, before) = reviewing();
    s.collab.ended = Some("The host stopped sharing".into());
    s.merge_choose("1", "theirs");
    s.apply_merge(false);
    assert!(s.merge.is_some(), "the review is kept");
    assert!(s.preview.is_some());
    assert_eq!(
        s.store.document.elements, before.elements,
        "nothing is applied"
    );
    assert_eq!(
        s.status,
        crate::app::collab::SESSION_ENDED_REFUSAL,
        "the refusal is the window's message"
    );
}

#[test]
fn compare_cannot_apply() {
    let (_, ours, theirs) = conflicting_pair();
    let mut s = state();
    s.store.document = ours;
    let before = s.store.document.elements.clone();
    let steps = s.store.history().count();
    s.begin_merge(theirs, None, true, Stage::Reviewing);
    s.merge_choose("1", "theirs");
    s.apply_merge(true);
    assert!(s.merge.is_some(), "compare keeps its review");
    assert_eq!(
        s.store.document.elements, before,
        "the drawing's elements are not changed"
    );
    assert_eq!(s.store.history().count(), steps, "nothing is committed");
    assert!(s.status.contains("Compare only"), "{}", s.status);
}

#[test]
fn keep_ours_puts_an_applied_change_back() {
    let (_, ours, theirs) = conflicting_pair();
    let mut s = state();
    s.store.document = ours;
    s.begin_merge(theirs, None, false, Stage::Reviewing);
    // r2 is untouched by both sides; theirs only moved r1 (the conflict). Make an applied change: add one.
    let mut extra = rect_at("theirs-new", 900.0, 100.0);
    extra.kind = "rect".into();
    s.merge
        .as_mut()
        .unwrap()
        .result
        .applied
        .push(crate::merge::engine::Change {
            id: "theirs-new".into(),
            what: crate::merge::engine::What::Added,
            fields: Vec::new(),
        });
    s.merge.as_mut().unwrap().result.doc.elements.push(extra);
    s.merge_toggle_revert("theirs-new");
    let preview = s.preview.as_ref().unwrap();
    assert!(
        preview.elements.iter().all(|e| e.id != "theirs-new"),
        "the reverted addition is not shown"
    );
}

#[test]
fn a_dropped_drawing_asks_open_or_merge() {
    let mut s = state();
    assert!(s.ask_about_dropped_drawing(&[std::path::PathBuf::from("/tmp/x.rune-canvas.json")]));
    assert_eq!(s.modal, Modal::DropChoice);
    s.cancel_dropped_drawing();
    assert!(
        !s.ask_about_dropped_drawing(&[std::path::PathBuf::from("/tmp/photo.png")]),
        "only drawings"
    );
}

#[test]
fn save_as_writes_the_fork_into_the_copy_and_not_the_original() {
    let dir = std::env::temp_dir().join(format!("crtalo-merge-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    let original = dir.join("ours.rune-canvas.json");
    let copy = dir.join("copy.rune-canvas.json");
    let mut doc = state().store.document.clone();
    doc.elements = vec![rect_at("r1", 100.0, 100.0)];
    std::fs::write(&original, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
    let mut s = state();
    s.store.document = doc;
    s.file = Some(original.clone());
    s.save_named(copy.clone()).expect("save as");
    let written: Document = serde_json::from_str(&std::fs::read_to_string(&copy).unwrap()).unwrap();
    let lineage = written.meta.lineage.as_ref().expect("the copy has lineage");
    let fork = lineage.fork.as_ref().expect("the copy records its fork");
    assert_eq!(fork.how, ForkHow::SaveAs);
    assert_eq!(fork.by, s.collab_display_name());
    assert!(!lineage.drawing_id.is_empty());
    assert!(
        lineage.base_doc.is_some(),
        "the copy carries its starting point"
    );
    let original_now: Document =
        serde_json::from_str(&std::fs::read_to_string(&original).unwrap()).unwrap();
    assert!(
        original_now
            .meta
            .lineage
            .as_ref()
            .is_none_or(|l| l.base_doc.is_none() && l.fork.is_none()),
        "the original never gets a base or a fork"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_copy_merges_back_three_way_against_its_base() {
    let (mut base, ours, theirs) = conflicting_pair();
    let found = merge::merge_base(&ours, &theirs).expect("the base is found");
    // The base is read back as a file is, so the retired default fill is already dropped.
    for e in &mut base.elements {
        crate::scene::retire_default_fill(e);
    }
    assert_eq!(
        found.elements, base.elements,
        "the base is the state the copy was made from"
    );
}

/// Writes an ours/theirs pair from a real drawing for the visual check (run with --ignored):
/// CRTALO_MERGE_SRC is the drawing, CRTALO_MERGE_OUT the folder. Theirs moves one element (a conflict
/// with ours' move), recolours another, deletes a third and adds a new one.
#[test]
#[ignore]
fn write_a_visual_check_pair() {
    let src = std::env::var("CRTALO_MERGE_SRC").expect("CRTALO_MERGE_SRC");
    let out =
        std::path::PathBuf::from(std::env::var("CRTALO_MERGE_OUT").expect("CRTALO_MERGE_OUT"));
    std::fs::create_dir_all(&out).unwrap();
    let (mut source, _) =
        crate::persistence::load(std::path::Path::new(&src)).expect("the drawing loads");
    source.elements.retain(|e| {
        e.kind != "arrow" && e.kind != "connector" && e.kind != "image" && e.kind != "svg"
    });
    source.elements.truncate(12);
    let copy = lineage::fork(
        &mut source,
        ForkHow::SaveAs,
        "Ana",
        lineage::now_ms() - 3 * 86_400_000,
    );
    let mut ours = source;
    let mut theirs = copy;
    if ours.elements.len() < 4 {
        panic!("the drawing needs at least four elements");
    }
    // The smallest elements are the ones edited, so each box stays small.
    let mut by_size: Vec<usize> = (0..ours.elements.len()).collect();
    by_size.sort_by(|&i, &j| {
        let (a, b) = (&ours.elements[i], &ours.elements[j]);
        (a.w * a.h)
            .partial_cmp(&(b.w * b.h))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let (moved_at, recoloured_at, deleted_at) = (by_size[0], by_size[1], by_size[2]);
    let mut moved = ours.elements[moved_at].clone();
    moved.x += 240.0;
    ours.elements[moved_at] = moved;
    let mut moved_theirs = theirs.elements[moved_at].clone();
    moved_theirs.y += 180.0;
    theirs.elements[moved_at] = moved_theirs;
    theirs.elements[recoloured_at].style.fill = "#2f9e44".into();
    theirs.elements.remove(deleted_at);
    let mut added = crate::scene::Element::new("rect", 0.0, 0.0);
    added.id = "theirs-new".into();
    added.x = theirs.elements[recoloured_at].x + 260.0;
    added.y = theirs.elements[recoloured_at].y + 40.0;
    added.w = 180.0;
    added.h = 90.0;
    theirs.elements.push(added);
    std::fs::write(
        out.join("ours.rune-canvas.json"),
        serde_json::to_string_pretty(&ours).unwrap(),
    )
    .unwrap();
    std::fs::write(
        out.join("theirs.rune-canvas.json"),
        serde_json::to_string_pretty(&theirs).unwrap(),
    )
    .unwrap();
}

fn hunk_of(s: &AppState) -> Hunk {
    s.merge.as_ref().unwrap().result.hunks[0].clone()
}

/// A patch as an AI job's finished run sends it.
fn ai_patch(upsert: Vec<Element>, delete: Vec<String>, summary: &str) -> Patch {
    Patch {
        base_revision: 0,
        operation_id: "ai_merge".into(),
        summary: summary.into(),
        delete_ids: delete,
        upsert_elements: upsert,
        components: None,
        tokens: None,
        named_styles: None,
        lineage: None,
    }
}

#[test]
fn an_ai_job_result_inside_its_box_becomes_the_ai_choice_with_its_explanation() {
    let (mut s, _) = reviewing();
    let hunk = hunk_of(&s);
    let [x, y, _, _] = hunk.area;
    let claim = crate::app::tests::start_job_in(
        &mut s,
        "ses_merge",
        crate::claims::Area::Region([x, y, x + 400.0, y + 300.0]),
    );
    s.merge
        .as_mut()
        .unwrap()
        .jobs
        .insert(claim, hunk.id.clone());
    let steps = s.store.history().count();
    let mut rt = crate::app::tests::rt_for(s);
    let inside = rect_at("r1", x + 20.0, y + 20.0);
    rt.state
        .tx
        .send(Event::Finished {
            session_id: "ses_merge".into(),
            patch: Some(ai_patch(
                vec![inside],
                vec![],
                "Kept theirs' move\nand ours' colour",
            )),
        })
        .unwrap();
    rt.update(|s, tx| {
        s.poll(tx);
    });
    let review = rt.state.merge.as_ref().expect("the review stays open");
    assert_eq!(review.open(), 0, "the box has a choice");
    assert!(matches!(
        review.result.hunks[0].choice,
        Some(Choice::Elements(_))
    ));
    assert_eq!(
        review.tags.get("1"),
        Some(&merge::Tag::Ai("Kept theirs' move".into())),
        "the explanation is the first line of the summary"
    );
    assert!(rt.state.error.is_none(), "{:?}", rt.state.error);
    assert_eq!(
        rt.state.store.history().count(),
        steps,
        "the AI result is not committed"
    );
    assert!(
        rt.state
            .jobs
            .iter()
            .all(|j| j.claim != claim || !j.working()),
        "the AI job ended (the review's own claim is still held)"
    );
}

#[test]
fn an_ai_job_result_outside_its_box_is_refused_and_changes_nothing() {
    let (mut s, _) = reviewing();
    let hunk = hunk_of(&s);
    let [x, y, w, _] = hunk.area;
    let claim = crate::app::tests::start_job_in(
        &mut s,
        "ses_refuse",
        crate::claims::Area::Region([x, y, x + 400.0, y + 300.0]),
    );
    s.merge
        .as_mut()
        .unwrap()
        .jobs
        .insert(claim, hunk.id.clone());
    let mut rt = crate::app::tests::rt_for(s);
    let outside = rect_at("far", x + w + 500.0, y);
    rt.state
        .tx
        .send(Event::Finished {
            session_id: "ses_refuse".into(),
            patch: Some(ai_patch(vec![outside], vec![], "Moved far away")),
        })
        .unwrap();
    rt.update(|s, tx| {
        s.poll(tx);
    });
    let review = rt.state.merge.as_ref().unwrap();
    assert!(
        review.result.hunks[0].choice.is_none(),
        "the box keeps its conflict"
    );
    assert!(
        rt.state
            .error
            .as_deref()
            .unwrap_or("")
            .contains("outside its box"),
        "{:?}",
        rt.state.error
    );
}

#[test]
fn edit_on_the_canvas_done_makes_an_edited_choice_with_no_history() {
    let (mut s, before) = reviewing();
    let steps = s.store.history().count();
    s.merge_begin_edit("1");
    assert!(s.merge.as_ref().unwrap().edit.is_some());
    assert_eq!(s.store.history().count(), steps, "Edit writes no history");
    // A normal edit inside the box goes through the same commit path a tool uses.
    let mut edited = s.store.document.clone();
    edited.elements.iter_mut().find(|e| e.id == "r1").unwrap().x += 10.0;
    assert!(s.commit(edited), "an edit inside the box stands");
    assert_eq!(s.store.history().count(), steps, "still no history");
    s.merge_done_edit();
    let review = s.merge.as_ref().unwrap();
    assert!(review.edit.is_none());
    assert_eq!(review.tags.get("1"), Some(&merge::Tag::Edited));
    assert!(matches!(
        review.result.hunks[0].choice,
        Some(Choice::Elements(_))
    ));
    assert_eq!(
        element(s.preview.as_ref().unwrap(), "r1").x,
        310.0,
        "the edit is shown"
    );
    assert_eq!(
        s.store.document.elements, before.elements,
        "the drawing itself is ours until Apply"
    );
    assert_eq!(s.store.history().count(), steps);
}

#[test]
fn edit_refuses_a_change_outside_its_box_and_cancel_restores() {
    let (mut s, before) = reviewing();
    s.merge_begin_edit("1");
    let mut outside = s.store.document.clone();
    outside
        .elements
        .iter_mut()
        .find(|e| e.id == "r2")
        .unwrap()
        .x += 5.0;
    assert!(!s.commit(outside), "r2 is not in the box");
    assert_eq!(s.status, "Only the elements in this box can change");
    let mut moved = s.store.document.clone();
    moved.elements.iter_mut().find(|e| e.id == "r1").unwrap().x += 10_000.0;
    assert!(
        !s.commit(moved),
        "moving a box element out of the box is refused"
    );
    s.merge_cancel_edit();
    assert!(s.merge.as_ref().unwrap().edit.is_none());
    assert_eq!(
        s.store.document.elements, before.elements,
        "cancel restores the drawing"
    );
    assert!(s.merge.as_ref().unwrap().result.hunks[0].choice.is_none());
}

#[test]
fn compare_opens_and_closes_beside_its_box() {
    let (mut s, _) = reviewing();
    s.merge_toggle_compare("1");
    assert_eq!(s.merge.as_ref().unwrap().compare_hunk.as_deref(), Some("1"));
    s.merge_close_compare();
    assert!(s.merge.as_ref().unwrap().compare_hunk.is_none());
}

#[test]
fn a_merge_waits_behind_a_running_job_and_applies_when_it_runs() {
    let (_, ours, theirs) = conflicting_pair();
    let mut s = state();
    s.store.document = ours;
    // An AI job holds the whole drawing: the review's claim queues behind it.
    let ai_claim = super::tests::start_job_in(&mut s, "ses_busy", crate::claims::Area::Whole);
    s.begin_merge(theirs, None, false, Stage::Reviewing);
    assert!(s.merge.is_some(), "{:?}", s.error);
    assert!(
        s.merge_waiting().is_some(),
        "the review's claim waits for the AI job"
    );
    s.merge_choose("1", "theirs");
    s.apply_merge(false);
    assert!(
        s.merge.is_some(),
        "Apply does nothing while its claim waits"
    );
    assert!(s.status.starts_with("Waiting for "), "{}", s.status);

    // The AI job ends: the waiting claim runs, and Apply goes through.
    s.stop_job(ai_claim);
    assert!(
        s.merge_waiting().is_none(),
        "the claim runs once the job ends"
    );
    s.apply_merge(false);
    assert!(s.merge.is_none(), "{:?}", s.error);
    assert_eq!(
        element(&s.store.document, "r1").y,
        300.0,
        "theirs' move is applied"
    );
}

#[test]
fn an_ai_merge_on_a_box_is_not_held_up_by_the_review_own_claim() {
    let (mut s, _) = reviewing();
    assert!(
        s.merge.as_ref().unwrap().claim.is_none(),
        "a local merge creates no fake timed claim job"
    );
    assert!(
        s.jobs
            .iter()
            .all(|j| j.holder != super::jobs::JobHolder::Merge),
        "no JobHolder::Merge timer job is created for a local merge"
    );
    s.client = Some(crate::ai::Client::dummy_for_test());
    s.merge_ai_hunk("1");
    let box_job = s
        .jobs
        .iter()
        .find(|j| j.holder == super::jobs::JobHolder::Run)
        .expect("the AI merge job starts on demand");
    assert_ne!(
        box_job.state,
        super::jobs::JobState::Queued,
        "the AI merge is not stuck behind its own review"
    );
    assert!(s.merge_waiting().is_none());
}

#[test]
fn several_drawings_are_reviewed_one_after_another_and_cancel_stops_the_queue() {
    let (_, ours, theirs) = conflicting_pair();
    let dir = std::env::temp_dir().join(format!("crtalo-queue-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    let first = dir.join("first.rune-canvas.json");
    let second = dir.join("second.rune-canvas.json");
    std::fs::write(&first, serde_json::to_string(&theirs).unwrap()).unwrap();
    let mut other = crate::scene::Document::default();
    other.meta.title = "Second".into();
    other.elements = vec![rect_at("q1", 900.0, 900.0)];
    std::fs::write(&second, serde_json::to_string(&other).unwrap()).unwrap();

    // The first drawing is a conflict: ours takes its choice, and Apply auto-applies the unrelated second drawing.
    let mut s = state();
    s.store.document = ours.clone();
    s.start_merge_queue(vec![first.clone(), second.clone()], Stage::Reviewing)
        .unwrap();
    assert_eq!(s.merge.as_ref().unwrap().position, Some((1, 2)));
    assert_eq!(s.merge.as_ref().unwrap().queue.len(), 1);
    s.merge_take_all("ours");
    s.apply_merge(false);
    assert!(s.merge.is_none(), "the unrelated second drawing auto-applied cleanly");
    let merged = &s.store.document;
    assert!(
        element_or_none(merged, "q1").is_some(),
        "the second drawing is placed beside ours"
    );
    let merges = merged.meta.lineage.as_ref().unwrap().merges.clone();
    assert_eq!(merges.len(), 2, "each merge is recorded");
    assert!(!merges[0].from.is_empty(), "the first names its source");
    assert_eq!(merges[1].label, "Second");

    // Cancel stops the queue: the second drawing is not merged.
    let mut s = state();
    s.store.document = ours.clone();
    s.start_merge_queue(vec![first, second], Stage::Reviewing)
        .unwrap();
    s.cancel_merge();
    assert!(s.merge.is_none());
    assert!(element_or_none(&s.store.document, "q1").is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

fn element_or_none<'a>(doc: &'a Document, id: &str) -> Option<&'a Element> {
    doc.elements.iter().find(|e| e.id == id)
}

#[test]
fn the_open_drawing_cannot_be_merged_into_itself() {
    let dir = std::env::temp_dir().join(format!(
        "crtalo-self-merge-{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let ours = dir.join("ours.rune-canvas.json");
    std::fs::write(&ours, serde_json::to_string(&Document::default()).unwrap()).unwrap();
    let mut s = state();
    s.file = Some(ours.clone());
    let mut rt = crate::app::tests::rt_for(s);
    rt.update(|s, tx| s.merge_drawing(tx, false));
    rt.state
        .files
        .as_mut()
        .expect("the Merge drawing dialog opens")
        .selected = Some(ours.clone());
    rt.update(|s, _| s.files_add_merge_pick());
    assert_eq!(
        rt.state.files.as_ref().unwrap().error.as_deref(),
        Some(super::merge_queue::MERGE_INTO_ITSELF)
    );
    assert!(rt.state.files.as_ref().unwrap().merge_picks.is_empty());
    let started = rt.state.merge_from_dialog(None);
    assert_eq!(
        started.err().as_deref(),
        Some(super::merge_queue::MERGE_INTO_ITSELF)
    );
    assert!(rt.state.merge.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn zoom_out_and_fit_work_during_choosing_and_reviewing() {
    let (_, ours, theirs) = conflicting_pair();
    let mut s = state();
    s.store.document = ours;
    s.canvas_size = [1200.0, 800.0];
    s.begin_merge(theirs, None, false, Stage::Choosing);
    assert_eq!(s.modal, Modal::None, "no blocking modal at merge start");
    assert_eq!(s.merge.as_ref().unwrap().stage, Stage::Choosing);
    let z0 = s.store.document.viewport.zoom;
    assert!(z0 <= 1.0, "initial merge framing never zooms past 100%: {z0}");
    s.zoom_by(0.5);
    assert!(
        (s.store.document.viewport.zoom - z0 * 0.5).abs() < 1e-4,
        "zoom out works immediately during Choosing"
    );
    s.merge_start_manual();
    assert_eq!(s.merge.as_ref().unwrap().stage, Stage::Reviewing);
    let z1 = s.store.document.viewport.zoom;
    s.zoom_by(0.5);
    assert!(
        (s.store.document.viewport.zoom - z1 * 0.5).abs() < 1e-4,
        "zoom out works during Reviewing"
    );
    s.fit(false);
    assert!(s.store.document.viewport.zoom > 0.0, "fit succeeds during Reviewing");
}

#[test]
fn blank_canvas_and_unrelated_merges_auto_apply_without_review() {
    // 1. Blank canvas adopts theirs directly without a "Merged drawing" wrapper frame.
    let mut s = state();
    s.canvas_size = [1200.0, 800.0];
    let mut theirs = Document::default();
    theirs.elements = vec![rect_at("t1", 100.0, 100.0)];
    s.begin_merge(theirs, None, false, Stage::Choosing);
    assert!(s.merge.is_none(), "blank canvas auto-applies without diff UI");
    assert!(s.preview.is_none());
    assert_eq!(s.store.document.elements.len(), 1);
    assert_eq!(s.store.document.elements[0].id, "t1");
    assert!(s.store.can_undo(), "one undo step");

    // 2. Unrelated drawing places beside ours and auto-applies without diff UI.
    let mut other = Document::default();
    other.meta.title = "Other".into();
    other.elements = vec![rect_at("u1", 50.0, 50.0)];
    s.begin_merge(other, None, false, Stage::Choosing);
    assert!(s.merge.is_none(), "unrelated drawing auto-applies without diff UI");
    assert!(element_or_none(&s.store.document, "t1").is_some());
    assert!(element_or_none(&s.store.document, "u1").is_some());
}

#[test]
fn save_named_persists_drawing_id_to_original_for_three_way_merge() {
    let dir = std::env::temp_dir().join(format!("crtalo-save-id-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    let original = dir.join("orig.rune-canvas.json");
    let copy = dir.join("copy.rune-canvas.json");
    let mut doc = state().store.document.clone();
    doc.elements = vec![rect_at("r1", 100.0, 100.0)];
    assert!(doc.meta.lineage.is_none());
    crate::persistence::create_new(&original, &doc).unwrap();

    let mut s = state();
    s.store.document = doc;
    s.file = Some(original.clone());
    s.persistence = Some(crate::persistence::Persistence::start(
        original.clone(),
        None,
        s.waker.clone(),
    ));
    s.save_named(copy.clone()).expect("save as");

    let (orig_disk, _) = crate::persistence::load(&original).unwrap();
    let (copy_disk, _) = crate::persistence::load(&copy).unwrap();
    let orig_id = orig_disk
        .meta
        .lineage
        .as_ref()
        .map(|l| l.drawing_id.as_str())
        .unwrap_or("");
    let copy_id = copy_disk
        .meta
        .lineage
        .as_ref()
        .map(|l| l.drawing_id.as_str())
        .unwrap_or("");
    assert!(!orig_id.is_empty(), "original on disk now has a drawing_id");
    assert_eq!(orig_id, copy_id, "both versions share the same drawing_id");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn merge_open_image_diffs_two_open_tabs() {
    let (_, ours, theirs) = conflicting_pair();
    let mut s = state();
    s.store.document = ours;
    s.new_document();
    // Tab 0 has ours (parked), tab 1 is active; set tab 1 to theirs and merge tab 0 into tab 1.
    s.store.document = theirs;
    s.merge_open_image(0, false).expect("merge open tab");
    let review = s.merge.as_ref().expect("conflicting tabs open review");
    assert_eq!(review.conflicts(), 1);
    assert_eq!(review.stage, Stage::Choosing);
}

#[test]
fn resuming_pending_mcp_merge_opens_review_with_choices() {
    let (base, mut ours, theirs) = conflicting_pair();
    let ours_hash = crate::merge::hash::document(&ours);
    let mut choices = std::collections::BTreeMap::new();
    choices.insert("1".to_string(), serde_json::json!("theirs"));
    ours.meta.lineage.get_or_insert_with(Default::default).pending =
        Some(crate::merge::lineage::Pending {
            mode: "auto".into(),
            source: "theirs.rune-canvas.json".into(),
            from: String::new(),
            ours_hash,
            theirs: Box::new(theirs),
            base: Some(Box::new(base)),
            images: Vec::new(),
            choices,
        });
    let mut s = state();
    s.store.document = ours;
    s.resume_pending_merge();
    let review = s.merge.as_ref().expect("pending merge resumed");
    assert_eq!(review.stage, Stage::Reviewing);
    assert_eq!(review.open(), 0, "prior choice was restored");
    assert_eq!(element(s.preview.as_ref().unwrap(), "r1").y, 300.0);
}

#[test]
fn edit_allows_bound_connector_to_reshape_and_done_without_changes_keeps_unresolved() {
    let mut original = state().store.document.clone();
    let r1 = rect_at("r1", 100.0, 100.0);
    let r2 = rect_at("r2", 500.0, 100.0);
    let mut arrow = crate::scene::Element::default();
    arrow.id = "a1".into();
    arrow.kind = "arrow".into();
    arrow.points = vec![[220.0, 140.0], [500.0, 140.0]];
    arrow.bindings = Some(crate::scene::Bindings {
        start_id: Some("r1".into()),
        end_id: Some("r2".into()),
        ..Default::default()
    });
    original.elements = vec![r1, r2, arrow];
    let copy = lineage::fork(&mut original, ForkHow::SaveAs, "Ana", 1_000);
    let mut ours = original;
    ours.elements[0].x = 220.0;
    let mut theirs = copy;
    theirs.elements[0].y = 220.0;

    let mut s = state();
    s.store.document = ours;
    s.begin_merge(theirs, None, false, Stage::Reviewing);
    assert!(s.merge.is_some(), "{:?}", s.error);

    // Entering Edit auto-selects the editable hunk elements; Done without changes leaves it unresolved.
    s.merge_begin_edit("1");
    assert_eq!(s.selected, vec!["r1".to_string()]);
    s.merge_done_edit();
    assert!(
        s.merge.as_ref().unwrap().result.hunks[0].choice.is_none(),
        "Done with no edits must not falsely mark the box as Edited"
    );
    assert!(s.merge.as_ref().unwrap().tags.get("1").is_none());

    // Moving r1 AND reshaping its bound connector a1 (anchored to r2 outside the box) succeeds.
    s.merge_begin_edit("1");
    let mut moved = s.store.document.clone();
    moved.elements.iter_mut().find(|e| e.id == "r1").unwrap().x += 15.0;
    moved.elements.iter_mut().find(|e| e.id == "a1").unwrap().points[0][0] += 15.0;
    assert!(
        s.commit(moved),
        "moving r1 with its bound connector must not be refused: {}",
        s.status
    );
    assert!(
        s.merge.as_ref().unwrap().edit.as_ref().unwrap().refusal.is_none(),
        "no refusal after valid edit"
    );

    // Trying to edit unrelated r2 is still refused and records the refusal for inline feedback.
    let mut bad = s.store.document.clone();
    bad.elements.iter_mut().find(|e| e.id == "r2").unwrap().x += 20.0;
    assert!(!s.commit(bad));
    assert_eq!(
        s.merge
            .as_ref()
            .unwrap()
            .edit
            .as_ref()
            .unwrap()
            .refusal
            .as_deref(),
        Some("Only the elements in this box can change")
    );

    s.merge_done_edit();
    let review = s.merge.as_ref().unwrap();
    assert_eq!(review.tags.get("1"), Some(&merge::Tag::Edited));
    let preview = s.preview.as_ref().unwrap();
    assert_eq!(element(preview, "r1").x, 235.0);
    assert_eq!(element(preview, "a1").points[0][0], 235.0);
}

#[test]
fn clean_and_up_to_date_merges_show_clear_no_conflict_notices() {
    let mut original = state().store.document.clone();
    original.elements = vec![rect_at("r1", 100.0, 100.0)];
    let copy = lineage::fork(&mut original, ForkHow::SaveAs, "Ana", 1_000);

    // 1. Identical / already up-to-date copy: no conflicts, no no-op undo entry, clear notice.
    let mut s = state();
    s.store.document = original.clone();
    let steps = s.store.history().count();
    s.begin_merge(copy.clone(), None, false, Stage::Choosing);
    assert!(s.merge.is_none());
    assert_eq!(s.store.history().count(), steps, "no-op merge pushes no undo step");
    let notice = s.merge_notice.as_ref().expect("up-to-date notice shown");
    assert!(notice.title.contains("No conflicts"), "{}", notice.title);
    assert!(!notice.can_undo);

    // 2. Clean 0-conflict merge with an addition: auto-applies with undoable notice.
    let mut with_add = copy;
    with_add.elements.push(rect_at("r2", 300.0, 100.0));
    s.begin_merge(with_add, None, false, Stage::Choosing);
    assert!(s.merge.is_none());
    assert!(element_or_none(&s.store.document, "r2").is_some());
    let notice = s.merge_notice.as_ref().expect("clean merge notice shown");
    assert!(notice.title.contains("No conflicts"), "{}", notice.title);
    assert!(notice.can_undo);
    s.undo_merge_notice();
    assert!(s.merge_notice.is_none());
    assert!(element_or_none(&s.store.document, "r2").is_none());
}

#[test]
fn compare_goes_straight_to_reviewing_without_choosing_stage() {
    let (_, ours, theirs) = conflicting_pair();
    let mut s = state();
    s.store.document = ours;
    s.begin_merge(theirs, None, true, Stage::Choosing);
    let review = s.merge.as_ref().expect("compare review opens");
    assert!(review.compare);
    assert_eq!(review.stage, Stage::Reviewing);
}
