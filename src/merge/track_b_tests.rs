//! Track B of docs/next/collab-finish.md: the merge records name their source, a copy forgets its base once
//! merged back, a dangling reference is a conflict, and several drawings merge in turn from the command line.
use super::cli;
use super::engine::{self, HunkKind, Kind, Side};
use super::lineage::{self, ForkHow, Lineage};
use crate::scene::{Document, Element};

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

fn drawing(elements: Vec<Element>) -> Document {
    Document {
        elements,
        ..Document::default()
    }
}

fn get<'a>(doc: &'a Document, id: &str) -> Option<&'a Element> {
    doc.elements.iter().find(|e| e.id == id)
}

fn with_lineage(mut doc: Document, id: &str, title: &str) -> Document {
    doc.meta.title = title.into();
    if !id.is_empty() {
        doc.meta.lineage = Some(Lineage {
            drawing_id: id.into(),
            ..Lineage::default()
        });
    }
    doc
}

fn table(id: &str) -> Element {
    Element {
        id: id.into(),
        kind: "table".into(),
        w: 200.0,
        h: 80.0,
        table: Some(crate::scene::TableData {
            rows: vec![
                vec!["label".into(), "value".into()],
                vec!["x".into(), "1".into()],
            ],
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn chart(id: &str, table: &str) -> Element {
    Element {
        id: id.into(),
        kind: "chart".into(),
        w: 300.0,
        h: 200.0,
        chart: Some(crate::scene::ChartData {
            text: format!("chart bar\ndata_from {table}\n"),
            ..Default::default()
        }),
        ..Default::default()
    }
}

#[test]
fn a_chart_whose_table_the_other_side_deleted_is_a_conflict_never_a_dangling_link() {
    let base = drawing(vec![table("t1"), chart("c1", "t1")]);
    let ours = drawing(vec![table("t1"), chart("c1", "t1")]);
    let theirs = drawing(vec![chart("c1", "t1")]);
    let r = engine::merge(&ours, &theirs, Some(&base));
    assert_eq!(r.hunks.len(), 1, "the deletion and the chart form one hunk");
    assert_eq!(r.hunks[0].kind, HunkKind::Conflict);
    assert!(
        r.hunks[0].reason.contains("dangling-reference"),
        "{}",
        r.hunks[0].reason
    );
    assert!(r.hunks[0].ids.contains(&"c1".to_string()));
    assert!(r.hunks[0].ids.contains(&"t1".to_string()));
    // Keeping ours keeps the table and the chart as they were.
    let kept = engine::finish(r.clone(), Side::Ours);
    assert!(kept.validate().is_ok());
    assert!(get(&kept, "t1").is_some());
    assert!(kept.validate().is_ok());
    // Taking theirs deletes the table, so the chart may not keep pointing at it.
    let taken = engine::finish(r, Side::Theirs);
    assert!(get(&taken, "t1").is_none());
    let chart = get(&taken, "c1").expect("the chart stays");
    let text = &chart.chart.as_ref().unwrap().text;
    assert!(
        !text.contains("data_from t1"),
        "a link to a deleted table is kept: {text}"
    );
    assert!(
        text.contains("x,1"),
        "the chart keeps the table's last rows: {text}"
    );
    assert!(taken.validate().is_ok());
}

#[test]
fn every_merge_records_the_other_drawings_id_and_title_as_from_and_label() {
    // Three-way: theirs is a copy of ours.
    let mut ours = with_lineage(drawing(vec![rect("a", 0.0, 0.0)]), "d_aaaaaaaaaaaa", "Ours");
    let mut copy = lineage::fork(&mut ours, ForkHow::SaveAs, "Ana", 1);
    copy.meta.title = "Copy".into();
    copy.elements.push(rect("z", 0.0, 300.0));
    let r = engine::merge(&ours, &copy, None);
    assert_eq!(r.kind, Kind::ThreeWay);
    let doc = engine::finish(r, Side::Ours);
    let record = doc.meta.lineage.as_ref().unwrap().merges[0].clone();
    assert_eq!(record.from, "d_aaaaaaaaaaaa");
    assert_eq!(record.label, "Copy");

    // Unrelated, with an id of its own.
    let other = with_lineage(
        drawing(vec![rect("q", 900.0, 900.0)]),
        "d_cccccccccccc",
        "Other",
    );
    let r = engine::merge(&ours, &other, None);
    assert_eq!(r.kind, Kind::Unrelated);
    let doc = engine::finish(r, Side::Ours);
    let record = doc
        .meta
        .lineage
        .as_ref()
        .unwrap()
        .merges
        .last()
        .unwrap()
        .clone();
    assert_eq!(record.from, "d_cccccccccccc");
    assert_eq!(record.label, "Other");

    // Unrelated, with no id: the record has no "from" at all (null in the design).
    let plain = with_lineage(drawing(vec![rect("p", 900.0, 1500.0)]), "", "Plain");
    let r = engine::merge(&ours, &plain, None);
    let doc = engine::finish(r, Side::Ours);
    let record = doc
        .meta
        .lineage
        .as_ref()
        .unwrap()
        .merges
        .last()
        .unwrap()
        .clone();
    assert_eq!(record.from, "");
    assert_eq!(record.label, "Plain");
    let text = serde_json::to_string(&record).unwrap();
    assert!(
        !text.contains("\"from\""),
        "no from for a drawing without an id: {text}"
    );
    assert!(text.contains("\"label\":\"Plain\""), "{text}");
}

#[test]
fn a_copy_forgets_its_base_once_a_three_way_merge_moves_it_on_and_its_next_copy_records_a_fresh_one()
 {
    let mut original = with_lineage(
        drawing(vec![rect("a", 0.0, 0.0), rect("b", 200.0, 0.0)]),
        "d_aaaaaaaaaaaa",
        "Original",
    );
    let copy = lineage::fork(&mut original, ForkHow::SaveAs, "Ana", 1);
    assert!(copy.meta.lineage.as_ref().unwrap().base_doc.is_some());
    // The copy is edited, and the original moves on.
    let mut ours = copy.clone();
    ours.elements[0].x = 50.0;
    let mut theirs = original.clone();
    theirs.elements.push(rect("z", 0.0, 300.0));
    let r = engine::merge(&ours, &theirs, None);
    assert_eq!(r.kind, Kind::ThreeWay);
    assert!(r.hunks.is_empty());
    let merged = engine::finish(r, Side::Ours);
    let lineage = merged.meta.lineage.clone().unwrap();
    assert!(
        lineage.base_doc.is_none(),
        "the merged copy keeps no embedded base"
    );
    assert!(
        lineage.base.is_some(),
        "its manifest stays as the record of where it came from"
    );
    assert_eq!(lineage.merges.len(), 1);
    // The next copy made from it records a fresh base: the merged state.
    let mut merged_copy = merged.clone();
    let next = lineage::fork(&mut merged_copy, ForkHow::SaveAs, "Ana", 2);
    let next_lineage = next.meta.lineage.clone().unwrap();
    let mut clean = merged.clone();
    clean.meta.lineage = None;
    for e in &mut clean.elements {
        crate::scene::retire_default_fill(e);
    }
    assert_eq!(lineage::base_snapshot(&next_lineage), Some(clean));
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

fn run(args: &[&str]) -> (i32, String, String) {
    let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = cli::run_with(&args, &mut out, &mut err);
    (
        code,
        String::from_utf8_lossy(&out).into_owned(),
        String::from_utf8_lossy(&err).into_owned(),
    )
}

#[test]
fn cli_several_drawings_merge_in_turn_and_stop_at_the_first_conflict() {
    let dir = temp_dir();
    let out = dir.join("out.json").to_string_lossy().into_owned();
    let at = |x: f32| rect("a", x, 0.0);
    // Ours and theirs share a lineage with no base, so a changed element is a conflict.
    let ours = write(
        &dir,
        "ours.json",
        &with_lineage(drawing(vec![at(50.0)]), "d_aaaaaaaaaaaa", "Ours"),
    );
    let copy = write(
        &dir,
        "copy.json",
        &with_lineage(drawing(vec![at(70.0)]), "d_aaaaaaaaaaaa", "Copy"),
    );
    let one = write(
        &dir,
        "one.json",
        &with_lineage(drawing(vec![rect("b", 0.0, 0.0)]), "", "One"),
    );
    let two = write(
        &dir,
        "two.json",
        &with_lineage(drawing(vec![rect("c", 0.0, 0.0)]), "", "Two"),
    );

    // 1: the conflict at the second file stops the run; nothing is written and the rest is not merged.
    let (code, text, _) = run(&["--out", &out, &ours, &copy, &one]);
    assert_eq!(code, 1, "{text}");
    assert!(!dir.join("out.json").exists());
    assert!(text.contains("== theirs 1 of 2"), "{text}");
    assert!(text.contains("not merged: "), "{text}");
    let (code, json, _) = run(&["--json", &ours, &copy, &one]);
    assert_eq!(code, 1);
    let value: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(value["status"], "conflicts left: nothing written");
    assert_eq!(value["steps"].as_array().unwrap().len(), 1);
    assert_eq!(value["not_merged"].as_array().unwrap().len(), 1);

    // 0: unrelated drawings land one after the other beside ours.
    let (code, text, err) = run(&["--out", &out, &ours, &one, &two]);
    assert_eq!(code, 0, "{text}{err}");
    let (code, _, _) = run(&[
        "--out",
        &dir.join("plain.json").to_string_lossy(),
        &ours,
        &one,
        &two,
    ]);
    assert_eq!(code, 0);
    let written: Document =
        serde_json::from_str(&std::fs::read_to_string(dir.join("plain.json")).unwrap()).unwrap();
    // Each drawing is placed as one framed group, so the frames add elements of their own.
    assert!(get(&written, "a").is_some());
    let b = get(&written, "b").expect("one is placed");
    let c = get(&written, "c").expect("two is placed");
    assert!(c.x > b.x, "two lands beside one, further along");

    // 0: --take resolves the conflict, and each merge records its source.
    let (code, text, _) = run(&["--take", "theirs", "--out", &out, &ours, &copy, &one, &two]);
    assert_eq!(code, 0, "{text}");
    let written: Document = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    assert_eq!(get(&written, "a").unwrap().x, 70.0);
    let merges = written.meta.lineage.as_ref().unwrap().merges.clone();
    assert_eq!(merges.len(), 3);
    assert_eq!(merges[0].from, "d_aaaaaaaaaaaa");
    assert_eq!(merges[0].label, "Copy");
    assert_eq!(merges[2].label, "Two");

    // 2: --base names the base of one THEIRS only, and every file is read before any merge.
    let (code, _, err) = run(&[&ours, &copy, &one, "--base", &ours]);
    assert_eq!(code, 2, "{err}");
    let missing = dir.join("missing.json").to_string_lossy().into_owned();
    assert_eq!(run(&[&ours, &one, &missing]).0, 2);
    assert_eq!(run(&[&ours]).0, 2, "one drawing is not enough");
    let _ = std::fs::remove_dir_all(&dir);
}

fn master(id: &str) -> crate::components::ComponentMaster {
    serde_json::from_value(serde_json::json!({"id": id, "name": format!("Card {id}")})).unwrap()
}

fn named_style(id: &str) -> crate::components::NamedStyle {
    serde_json::from_value(serde_json::json!({"id": id, "name": format!("Style {id}")})).unwrap()
}

fn linked(mut e: Element, master_id: &str) -> Element {
    e.component = Some(
        serde_json::from_value(serde_json::json!({"master_id": master_id, "template_id": "t1"}))
            .unwrap(),
    );
    e
}

#[test]
fn a_master_one_side_deleted_while_the_other_side_still_uses_it_is_a_conflict_kept_by_default() {
    let mut base = drawing(vec![linked(rect("a", 0.0, 0.0), "m1")]);
    base.components = vec![master("m1")];
    let ours = base.clone();
    // Theirs deleted the master and left the instance linked to it.
    let mut theirs = base.clone();
    theirs.components.clear();
    let r = engine::merge(&ours, &theirs, Some(&base));
    assert_eq!(r.hunks.len(), 1, "one library conflict");
    assert_eq!(r.hunks[0].reason, "library");
    assert_eq!(r.hunks[0].extra[0].key, "component:m1");
    // Ours keeps the master and the instance's link.
    let kept = engine::finish(r.clone(), Side::Ours);
    assert_eq!(kept.components.len(), 1);
    assert!(get(&kept, "a").unwrap().component.is_some());
    // Theirs removes the master; the instance keeps its look and loses the link, so nothing dangles.
    let taken = engine::finish(r, Side::Theirs);
    assert!(taken.components.is_empty());
    assert!(get(&taken, "a").unwrap().component.is_none());
}

#[test]
fn a_master_deleted_with_its_instances_detached_is_a_plain_deletion() {
    let mut base = drawing(vec![linked(rect("a", 0.0, 0.0), "m1")]);
    base.components = vec![master("m1")];
    let ours = base.clone();
    let mut theirs = base.clone();
    theirs.components.clear();
    theirs.elements[0].component = None;
    let r = engine::merge(&ours, &theirs, Some(&base));
    assert!(r.hunks.is_empty(), "nothing still uses the master");
    let doc = engine::finish(r, Side::Ours);
    assert!(doc.components.is_empty());
    assert!(get(&doc, "a").unwrap().component.is_none());
}

#[test]
fn a_named_style_one_side_deleted_while_the_other_side_still_uses_it_is_a_conflict() {
    let mut base = drawing(vec![rect("a", 0.0, 0.0)]);
    base.elements[0].style_ref = Some("s1".into());
    base.named_styles = vec![named_style("s1")];
    let ours = base.clone();
    let mut theirs = base.clone();
    theirs.named_styles.clear();
    let r = engine::merge(&ours, &theirs, Some(&base));
    assert_eq!(r.hunks.len(), 1);
    assert_eq!(r.hunks[0].extra[0].key, "style:s1");
    assert_eq!(
        get(&engine::finish(r.clone(), Side::Ours), "a")
            .unwrap()
            .style_ref
            .as_deref(),
        Some("s1")
    );
    let taken = engine::finish(r, Side::Theirs);
    assert!(taken.named_styles.is_empty());
    assert!(get(&taken, "a").unwrap().style_ref.is_none());
}

#[test]
fn a_copy_saved_and_read_back_merges_back_with_no_changes_either_way() {
    // Elements made in code carry the default fill, which a load drops (the retired plan default), so the
    // same element must hash the same in memory and after a save and read back.
    let mut original = with_lineage(
        drawing(vec![rect("rect-1", 0.0, 0.0), rect("rect-2", 200.0, 0.0)]),
        "d_aaaaaaaaaaaa",
        "Original",
    );
    let copy = lineage::fork(&mut original, ForkHow::SaveAs, "Ana", 1);
    let saved = serde_json::to_vec_pretty(&copy).unwrap();
    let read_back = crate::persistence::read_document(&saved).unwrap();
    let r = engine::merge(&original, &read_back, None);
    assert_eq!(r.kind, Kind::ThreeWay);
    assert!(
        r.applied.is_empty(),
        "no change from theirs: {:?}",
        r.applied
    );
    assert!(
        r.hunks.is_empty(),
        "no conflict: {:?}",
        r.hunks.iter().map(|h| h.reason.clone()).collect::<Vec<_>>()
    );

    let saved_original = serde_json::to_vec_pretty(&original).unwrap();
    let original_back = crate::persistence::read_document(&saved_original).unwrap();
    let r = engine::merge(&original_back, &copy, None);
    assert!(
        r.applied.is_empty(),
        "no change from theirs: {:?}",
        r.applied
    );
    assert!(
        r.hunks.is_empty(),
        "no conflict: {:?}",
        r.hunks.iter().map(|h| h.reason.clone()).collect::<Vec<_>>()
    );
}
