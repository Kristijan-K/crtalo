//! Merge engine tests: one per row of the three-way table, the named cases of the design's test list,
//! the unrelated placement, and the command's exit codes.
use std::collections::BTreeMap;

use super::cli;
use super::engine::{self, Choice, HunkKind, Kind, Options, Side};
use super::lineage::{self, Fork, ForkHow, Lineage};
use crate::components::{ComponentLink, ComponentMaster};
use crate::scene::{Bindings, Document, Element};

fn rect(id: &str, x: f32, y: f32) -> Element {
    Element {
        id: id.into(),
        kind: "rect".into(),
        x,
        y,
        w: 100.0,
        h: 60.0,
        ..Default::default()
    }
}

fn arrow(id: &str, start: &str, end: &str) -> Element {
    Element {
        id: id.into(),
        kind: "arrow".into(),
        bindings: Some(Bindings {
            start_id: Some(start.into()),
            end_id: Some(end.into()),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn drawing(elements: Vec<Element>) -> Document {
    Document {
        elements,
        ..Document::default()
    }
}

fn ids(doc: &Document) -> Vec<String> {
    doc.elements.iter().map(|e| e.id.clone()).collect()
}

fn get<'a>(doc: &'a Document, id: &str) -> Option<&'a Element> {
    doc.elements.iter().find(|e| e.id == id)
}

fn moved(mut e: Element, x: f32) -> Element {
    e.x = x;
    e
}

/// Runs the three-way rows: base [a], ours and theirs given.
fn three_way(base: Vec<Element>, ours: Vec<Element>, theirs: Vec<Element>) -> engine::MergeResult {
    let base = drawing(base);
    engine::merge(&drawing(ours), &drawing(theirs), Some(&base))
}

#[test]
fn row_1_unchanged_on_both_sides() {
    let r = three_way(
        vec![rect("a", 0.0, 0.0)],
        vec![rect("a", 0.0, 0.0)],
        vec![rect("a", 0.0, 0.0)],
    );
    assert_eq!(r.kind, Kind::ThreeWay);
    assert_eq!(ids(&r.doc), ["a"]);
    assert!(r.applied.is_empty() && r.hunks.is_empty());
}

#[test]
fn row_2_only_ours_changed_takes_ours() {
    let r = three_way(
        vec![rect("a", 0.0, 0.0)],
        vec![moved(rect("a", 0.0, 0.0), 50.0)],
        vec![rect("a", 0.0, 0.0)],
    );
    assert_eq!(get(&r.doc, "a").unwrap().x, 50.0);
    assert!(r.applied.is_empty() && r.hunks.is_empty());
}

#[test]
fn row_3_only_theirs_changed_takes_theirs() {
    let r = three_way(
        vec![rect("a", 0.0, 0.0)],
        vec![rect("a", 0.0, 0.0)],
        vec![moved(rect("a", 0.0, 0.0), 70.0)],
    );
    assert_eq!(get(&r.doc, "a").unwrap().x, 70.0);
    assert_eq!(r.applied.len(), 1);
    assert_eq!(r.applied[0].id, "a");
    assert!(r.hunks.is_empty());
}

#[test]
fn row_4_both_made_the_same_change() {
    let r = three_way(
        vec![rect("a", 0.0, 0.0)],
        vec![moved(rect("a", 0.0, 0.0), 70.0)],
        vec![moved(rect("a", 0.0, 0.0), 70.0)],
    );
    assert_eq!(get(&r.doc, "a").unwrap().x, 70.0);
    assert!(r.hunks.is_empty());
}

#[test]
fn row_5_both_changed_differently_is_a_conflict() {
    let r = three_way(
        vec![rect("a", 0.0, 0.0)],
        vec![moved(rect("a", 0.0, 0.0), 50.0)],
        vec![moved(rect("a", 0.0, 0.0), 70.0)],
    );
    assert_eq!(r.hunks.len(), 1);
    assert_eq!(r.hunks[0].kind, HunkKind::Conflict);
    assert_eq!(r.hunks[0].reason, "both-changed");
    assert_eq!(r.hunks[0].fields, ["geometry"]);
    assert_eq!(
        get(&r.doc, "a").unwrap().x,
        50.0,
        "the open hunk shows ours"
    );
    let taken = engine::finish(r, Side::Theirs);
    assert_eq!(get(&taken, "a").unwrap().x, 70.0);
}

#[test]
fn row_6_deleted_here_and_unchanged_there_is_deleted() {
    let r = three_way(vec![rect("a", 0.0, 0.0)], vec![], vec![rect("a", 0.0, 0.0)]);
    assert!(r.doc.elements.is_empty() && r.hunks.is_empty());
}

#[test]
fn row_7_unchanged_here_and_deleted_there_is_deleted() {
    let r = three_way(vec![rect("a", 0.0, 0.0)], vec![rect("a", 0.0, 0.0)], vec![]);
    assert!(r.doc.elements.is_empty() && r.hunks.is_empty());
}

#[test]
fn row_8_deleted_here_changed_there_is_a_conflict() {
    let r = three_way(
        vec![rect("a", 0.0, 0.0)],
        vec![],
        vec![moved(rect("a", 0.0, 0.0), 70.0)],
    );
    assert_eq!(r.hunks.len(), 1);
    assert_eq!(r.hunks[0].reason, "deleted-here-changed-there");
    assert!(
        get(&r.doc, "a").is_none(),
        "ours (deleted) stands until a choice"
    );
    let theirs = engine::finish(r, Side::Theirs);
    assert_eq!(get(&theirs, "a").unwrap().x, 70.0);
}

#[test]
fn row_9_changed_here_and_deleted_there_is_a_conflict() {
    let r = three_way(
        vec![rect("a", 0.0, 0.0)],
        vec![moved(rect("a", 0.0, 0.0), 50.0)],
        vec![],
    );
    assert_eq!(r.hunks.len(), 1);
    assert_eq!(r.hunks[0].reason, "changed-here-deleted-there");
    assert!(get(&r.doc, "a").is_some());
    assert!(get(&engine::finish(r, Side::Theirs), "a").is_none());
}

#[test]
fn row_10_added_here_is_kept() {
    let r = three_way(vec![], vec![rect("b", 0.0, 0.0)], vec![]);
    assert_eq!(ids(&r.doc), ["b"]);
    assert!(r.applied.is_empty() && r.hunks.is_empty());
}

#[test]
fn row_11_added_there_is_added() {
    let r = three_way(vec![], vec![], vec![rect("c", 0.0, 0.0)]);
    assert_eq!(ids(&r.doc), ["c"]);
    assert_eq!(r.applied.len(), 1);
    assert!(r.hunks.is_empty());
}

#[test]
fn row_12_added_on_both_sides_under_one_id_keeps_both() {
    let r = three_way(
        vec![],
        vec![rect("b", 0.0, 0.0)],
        vec![rect("b", 300.0, 0.0)],
    );
    assert_eq!(get(&r.doc, "b").unwrap().x, 0.0);
    assert_eq!(
        get(&r.doc, "b-2").unwrap().x,
        300.0,
        "theirs gets a fresh id"
    );
    assert!(r.hunks.is_empty());
}

#[test]
fn two_forks_both_creating_rect_12_keep_both_and_the_arrow_follows_theirs() {
    let r = three_way(
        vec![],
        vec![rect("rect-12", 0.0, 0.0)],
        vec![
            rect("rect-12", 300.0, 0.0),
            rect("rect-13", 500.0, 0.0),
            arrow("arrow-1", "rect-12", "rect-13"),
        ],
    );
    assert!(r.hunks.is_empty());
    assert_eq!(get(&r.doc, "rect-12").unwrap().x, 0.0, "ours keeps its id");
    assert_eq!(
        get(&r.doc, "rect-12-2").unwrap().x,
        300.0,
        "theirs is renamed"
    );
    let bound = get(&r.doc, "arrow-1").unwrap();
    assert_eq!(
        bound.bindings.as_ref().unwrap().start_id.as_deref(),
        Some("rect-12-2")
    );
    assert_eq!(
        bound.bindings.as_ref().unwrap().end_id.as_deref(),
        Some("rect-13")
    );
}

#[test]
fn field_merge_combines_a_move_here_and_a_recolour_there() {
    let base = drawing(vec![rect("a", 0.0, 0.0)]);
    let ours = drawing(vec![moved(rect("a", 0.0, 0.0), 50.0)]);
    let mut t = rect("a", 0.0, 0.0);
    t.style.fill = "#ff0000".into();
    let r = engine::merge(&ours, &drawing(vec![t]), Some(&base));
    assert!(r.hunks.is_empty(), "different fields combine");
    let a = get(&r.doc, "a").unwrap();
    assert_eq!(a.x, 50.0);
    assert_eq!(a.style.fill, "#ff0000");
}

#[test]
fn a_fork_link_without_the_base_snapshot_conflicts_on_the_same_element() {
    // Theirs was copied from ours, but its copy carries only the manifest: no base element to merge with.
    let base = drawing(vec![rect("a", 0.0, 0.0)]);
    let mut ours = drawing(vec![moved(rect("a", 0.0, 0.0), 50.0)]);
    ours.meta.lineage = Some(Lineage {
        drawing_id: "d_aaaaaaaaaaaa".into(),
        ..Lineage::default()
    });
    let mut theirs = drawing(vec![moved(rect("a", 0.0, 0.0), 70.0)]);
    theirs.meta.lineage = Some(Lineage {
        drawing_id: "d_bbbbbbbbbbbb".into(),
        fork: Some(Fork {
            from: "d_aaaaaaaaaaaa".into(),
            at: "0000000000000000".into(),
            unix_ms: 1,
            by: String::new(),
            how: ForkHow::SaveAs,
        }),
        base: Some(lineage::manifest(&base)),
        base_doc: None,
        merges: Vec::new(),
        pending: None,
    });
    let r = engine::merge(&ours, &theirs, None);
    assert_eq!(r.kind, Kind::ThreeWay);
    assert_eq!(r.hunks.len(), 1);
    assert_eq!(r.hunks[0].reason, "both-changed");
    assert!(
        r.hunks[0].fields.is_empty(),
        "no snapshot, so no field names"
    );
}

#[test]
fn deleted_here_with_an_arrow_bound_there_is_a_conflict_never_a_dangling_binding() {
    let base = drawing(vec![rect("a", 0.0, 0.0), rect("b", 200.0, 0.0)]);
    let ours = drawing(vec![rect("b", 200.0, 0.0)]);
    let theirs = drawing(vec![
        rect("a", 0.0, 0.0),
        rect("b", 200.0, 0.0),
        arrow("arrow-1", "a", "b"),
    ]);
    let r = engine::merge(&ours, &theirs, Some(&base));
    assert_eq!(r.hunks.len(), 1);
    assert!(r.hunks[0].ids.contains(&"arrow-1".to_string()));
    assert!(r.hunks[0].ids.contains(&"a".to_string()));
    assert!(get(&r.doc, "arrow-1").is_none());
    assert!(r.doc.validate().is_ok());
    let ours_done = engine::finish(r.clone(), Side::Ours);
    assert!(get(&ours_done, "arrow-1").is_none() && get(&ours_done, "a").is_none());
    let theirs_done = engine::finish(r, Side::Theirs);
    let bound = get(&theirs_done, "arrow-1").expect("the arrow comes back");
    assert_eq!(
        bound.bindings.as_ref().unwrap().start_id.as_deref(),
        Some("a")
    );
    assert!(
        get(&theirs_done, "a").is_some(),
        "the element it points at comes back too"
    );
    assert!(theirs_done.validate().is_ok());
}

#[test]
fn z_order_keeps_both_sides_moves_and_ours_wins_a_double_move() {
    let base = drawing(vec![
        rect("a", 0.0, 0.0),
        rect("b", 200.0, 0.0),
        rect("c", 400.0, 0.0),
    ]);
    let ours = drawing(vec![
        rect("c", 400.0, 0.0),
        rect("a", 0.0, 0.0),
        rect("b", 200.0, 0.0),
    ]);
    let theirs = drawing(vec![
        rect("b", 200.0, 0.0),
        rect("c", 400.0, 0.0),
        rect("a", 0.0, 0.0),
    ]);
    let r = engine::merge(&ours, &theirs, Some(&base));
    assert_eq!(ids(&r.doc), ["b", "c", "a"]);
    assert!(r.hunks.is_empty());
}

#[test]
fn unrelated_drawings_are_placed_beside_ours_with_ids_components_and_frame() {
    let master = |id: &str, name: &str| ComponentMaster {
        id: id.into(),
        name: name.into(),
        description: String::new(),
        revision: 0,
        root_template_id: String::new(),
        size: [10.0, 10.0],
        elements: Vec::new(),
        ports: Vec::new(),
        parameters: Vec::new(),
    };
    let mut ours = drawing(vec![rect("rect-1", 0.0, 0.0)]);
    ours.components.push(master("m1", "card"));
    let mut t = rect("rect-1", 500.0, 0.0);
    t.component = Some(ComponentLink {
        master_id: "m1".into(),
        template_id: "root".into(),
        root: true,
        params: BTreeMap::new(),
        last_derived: None,
        overrides: None,
    });
    let mut theirs = drawing(vec![t, rect("rect-2", 600.0, 0.0)]);
    theirs.meta.title = "Their plan".into();
    theirs.components.push(master("m1", "card"));
    let r = engine::merge_with(&ours, &theirs, None, Options::default());
    assert_eq!(r.kind, Kind::Unrelated);
    assert!(r.hunks.is_empty());
    let placed = get(&r.doc, "rect-1-2").expect("theirs' rect-1 is renamed");
    assert!(
        placed.x >= 100.0 + 160.0,
        "placed right of ours, leaving the gap"
    );
    assert_eq!(placed.component.as_ref().unwrap().master_id, "m1-2");
    assert_eq!(r.doc.components.len(), 2);
    assert_eq!(r.doc.components[1].id, "m1-2");
    assert_eq!(r.doc.components[1].name, "card (2)");
    let frame = r
        .doc
        .elements
        .iter()
        .find(|e| e.kind == "frame")
        .expect("a frame");
    assert_eq!(frame.label.as_deref(), Some("Their plan"));
    assert_eq!(
        frame.group, placed.group,
        "the placed drawing is one group, framed"
    );
    assert!(get(&r.doc, "rect-1").is_some());
}

#[test]
fn matched_drawings_are_merged_two_way_by_content() {
    let ours = drawing(vec![
        rect("a", 0.0, 0.0),
        rect("b", 200.0, 0.0),
        rect("c", 400.0, 0.0),
    ]);
    let theirs = drawing(vec![
        rect("x1", 0.0, 0.0),
        rect("x2", 200.0, 0.0),
        rect("d", 600.0, 0.0),
    ]);
    let r = engine::merge(&ours, &theirs, None);
    assert_eq!(r.kind, Kind::Matched);
    assert_eq!(ids(&r.doc), ["a", "b", "d", "c"]);
    assert!(r.hunks.is_empty());
}

#[test]
fn two_way_conflicts_when_the_same_id_differs_and_never_deletes() {
    let ours = drawing(vec![rect("a", 0.0, 0.0), rect("gone", 900.0, 0.0)]);
    let mut t = rect("a", 0.0, 0.0);
    t.style.fill = "#00ff00".into();
    let mut lineage_a = ours.clone();
    lineage_a.meta.lineage = Some(Lineage {
        drawing_id: "d_cccccccccccc".into(),
        ..Lineage::default()
    });
    let mut lineage_t = drawing(vec![t]);
    lineage_t.meta.lineage = Some(Lineage {
        drawing_id: "d_cccccccccccc".into(),
        ..Lineage::default()
    });
    let r = engine::merge(&lineage_a, &lineage_t, None);
    assert_eq!(r.kind, Kind::TwoWay);
    assert_eq!(r.hunks.len(), 1);
    assert_eq!(r.hunks[0].reason, "both-changed");
    assert!(get(&r.doc, "gone").is_some(), "two-way never deletes");
}

#[test]
fn the_separate_option_forces_the_unrelated_placement() {
    let ours = drawing(vec![rect("a", 0.0, 0.0)]);
    let theirs = drawing(vec![rect("a", 0.0, 0.0)]);
    assert_eq!(engine::analyze(&ours, &theirs, None), Kind::Matched);
    let r = engine::merge_with(&ours, &theirs, None, Options { separate: true });
    assert_eq!(r.kind, Kind::Unrelated);
    assert_eq!(
        r.doc.elements.len(),
        3,
        "ours, a frame, and theirs' a renamed"
    );
}

#[test]
fn choosing_both_keeps_ours_and_theirs_side_by_side() {
    let r = three_way(
        vec![rect("a", 0.0, 0.0)],
        vec![moved(rect("a", 0.0, 0.0), 50.0)],
        vec![moved(rect("a", 0.0, 0.0), 70.0)],
    );
    let mut r = r;
    engine::resolve(&mut r, "1", Choice::Both).unwrap();
    assert_eq!(get(&r.doc, "a").unwrap().x, 50.0);
    assert_eq!(get(&r.doc, "a-2").unwrap().x, 70.0);
}

#[test]
fn a_meta_title_both_sides_changed_is_a_hunk_that_theirs_can_take() {
    let base = drawing(vec![]);
    let mut ours = base.clone();
    ours.meta.title = "Ours".into();
    let mut theirs = base.clone();
    theirs.meta.title = "Theirs".into();
    let mut b = base.clone();
    b.meta.title = "Start".into();
    let r = engine::merge(&ours, &theirs, Some(&b));
    assert_eq!(r.hunks.len(), 1);
    assert_eq!(r.hunks[0].reason, "meta");
    assert_eq!(r.doc.meta.title, "Ours");
    assert_eq!(engine::finish(r, Side::Theirs).meta.title, "Theirs");
}

#[test]
fn finish_records_the_merge_in_the_lineage() {
    let base = drawing(vec![rect("a", 0.0, 0.0)]);
    let r = engine::merge(
        &drawing(vec![rect("a", 0.0, 0.0)]),
        &drawing(vec![rect("a", 0.0, 0.0), rect("z", 0.0, 0.0)]),
        Some(&base),
    );
    let doc = engine::finish(r, Side::Ours);
    let merges = &doc.meta.lineage.expect("lineage recorded").merges;
    assert_eq!(merges.len(), 1);
    assert_eq!(merges[0].conflicts, 0);
}

#[test]
fn a_drawing_without_lineage_round_trips_byte_identically() {
    let text = serde_json::to_string_pretty(&drawing(vec![rect("a", 1.5, 2.0)])).unwrap();
    let back: Document = serde_json::from_str(&text).unwrap();
    assert!(back.meta.lineage.is_none());
    assert_eq!(serde_json::to_string_pretty(&back).unwrap(), text);
    assert!(!text.contains("lineage"));
}

fn temp_dir() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("crtalo-merge-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(dir: &std::path::Path, name: &str, doc: &Document) -> String {
    let path = dir.join(name);
    std::fs::write(&path, serde_json::to_string_pretty(doc).unwrap()).unwrap();
    path.to_string_lossy().into_owned()
}

fn exit(args: &[&str]) -> (i32, String) {
    let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = cli::run_with(&args, &mut out, &mut err);
    (code, String::from_utf8_lossy(&err).into_owned())
}

#[test]
fn cli_exit_codes() {
    let dir = temp_dir();
    let base = write(&dir, "base.json", &drawing(vec![rect("a", 0.0, 0.0)]));
    let ours_path = write(
        &dir,
        "ours.json",
        &drawing(vec![moved(rect("a", 0.0, 0.0), 50.0)]),
    );
    let theirs_path = write(
        &dir,
        "theirs.json",
        &drawing(vec![moved(rect("a", 0.0, 0.0), 70.0)]),
    );
    let out = dir.join("out.json").to_string_lossy().into_owned();

    // 1: a conflict is left; nothing is written.
    let (code, _) = exit(&["--base", &base, "--out", &out, &ours_path, &theirs_path]);
    assert_eq!(code, 1);
    assert!(!dir.join("out.json").exists());

    // 0: --take resolves every conflict and writes the file.
    let (code, _) = exit(&[
        "--base",
        &base,
        "--take",
        "theirs",
        "--out",
        &out,
        &ours_path,
        &theirs_path,
    ]);
    assert_eq!(code, 0);
    let written: Document = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    assert_eq!(get(&written, "a").unwrap().x, 70.0);

    // 0: unrelated-looking copies with no conflict merge cleanly.
    let (code, _) = exit(&["--out", &out, &ours_path, &base]);
    assert_eq!(code, 0);

    // 2: usage and file errors.
    assert_eq!(exit(&[&ours_path]).0, 2, "two drawings are needed");
    assert_eq!(exit(&["--bogus", &ours_path, &base]).0, 2);
    let missing = dir.join("missing.json").to_string_lossy().into_owned();
    assert_eq!(exit(&[&missing, &base]).0, 2);
    std::fs::write(dir.join("junk.json"), "not json").unwrap();
    assert_eq!(
        exit(&[&dir.join("junk.json").to_string_lossy(), &base]).0,
        2
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_separate_places_theirs_beside_ours() {
    let dir = temp_dir();
    let ours_path = write(&dir, "ours.json", &drawing(vec![rect("a", 0.0, 0.0)]));
    let theirs_path = write(&dir, "theirs.json", &drawing(vec![rect("a", 0.0, 0.0)]));
    let out = dir.join("out.json").to_string_lossy().into_owned();
    let (code, _) = exit(&["--separate", "--out", &out, &ours_path, &theirs_path]);
    assert_eq!(code, 0);
    let written: Document = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    assert_eq!(written.elements.len(), 3);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_json_summary_lists_status_and_hunks() {
    let dir = temp_dir();
    let base = write(&dir, "base.json", &drawing(vec![rect("a", 0.0, 0.0)]));
    let ours_path = write(
        &dir,
        "ours.json",
        &drawing(vec![moved(rect("a", 0.0, 0.0), 50.0)]),
    );
    let theirs_path = write(
        &dir,
        "theirs.json",
        &drawing(vec![moved(rect("a", 0.0, 0.0), 70.0)]),
    );
    let args: Vec<String> = ["--json", "--base", &base, &ours_path, &theirs_path]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let mut out = Vec::new();
    let mut err = Vec::new();
    assert_eq!(cli::run_with(&args, &mut out, &mut err), 1);
    let value: serde_json::Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(value["status"], "conflicts left: nothing written");
    assert_eq!(value["hunks"][0]["reason"], "both-changed");
    let _ = std::fs::remove_dir_all(&dir);
}
