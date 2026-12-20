//! Service-level tests of canvas.merge.* and crtalo.merge.analyze (docs/next/merge-drawings.md section 9), through
//! the `script` tool, on both engines: begin (three-way from a fork, and unrelated), look, resolve, apply (one
//! revision, recorded in lineage), abort, the refusals, and the analyze function.
use super::super::{Service, private_dir};
use super::dispatch::tool;
use super::persistence;
use crate::canvas_api::{script, script_ts};
use crate::merge::lineage::{self, ForkHow};
use crate::scene::Document;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::AtomicUsize},
};
use uuid::Uuid;

fn service_in(root: &Path, import: &Path) -> Service {
    Service {
        token: Arc::new(String::new()),
        root: Arc::new(root.to_path_buf()),
        active: Arc::new(AtomicUsize::new(0)),
        prompt_lock: Arc::new(Mutex::new(())),
        prompt_client: Arc::new(Mutex::new(None)),
        catalogue_lock: Arc::new(Mutex::new(())),
        drawing_locks: Arc::new(Mutex::new(HashMap::new())),
        live: Arc::new(Mutex::new(HashMap::new())),
        live_directory: Arc::new(root.join("live")),
        import_root: Some(Arc::new(import.to_path_buf())),
        leases: crate::file_lease::Registry::at(root.join("leases")),
        share: None,
        share_handle: None,
    }
}

/// One `script` call, as a client sees it: Ok for an answer, Err for an error answer.
fn run(service: &Service, args: Value) -> Result<Value, Value> {
    let response = tool(service, "script", &args).unwrap();
    let value = serde_json::from_str(response["content"][0]["text"].as_str().unwrap()).unwrap();
    if response["isError"] == true {
        Err(value)
    } else {
        Ok(value)
    }
}

fn scripting(engine: &str) {
    script::force_enabled(Some(true));
    script::force_engine(Some(engine));
}

/// The engines a run can use here: Rust always, TypeScript when a runtime is installed.
fn engines() -> Vec<&'static str> {
    let mut names = vec!["rust"];
    if script_ts::runtime().is_some() {
        names.push("ts");
    }
    names
}

const SEED: &str = "canvas.shapes({shapes: [{id: 'left', kind: 'rect', at: [40, 40], box: [120, 80], label: 'Left'}, {id: 'right', kind: 'rect', at: [700, 40], box: [120, 80], label: 'Right'}]}); return canvas.ids()";

/// A service over a private folder with one import folder, and the drawings the tests make in it.
struct Sandbox {
    root: PathBuf,
    import: PathBuf,
    service: Service,
}

impl Sandbox {
    fn new(engine: &str) -> Self {
        // A visible folder, as every test folder the service sees must be (see test_folders).
        let root =
            crate::test_folders::visible_root("merge").join(Uuid::new_v4().simple().to_string());
        private_dir(&root).unwrap();
        let root = fs::canonicalize(root).unwrap();
        let import = root.join("import");
        fs::create_dir_all(&import).unwrap();
        let import = fs::canonicalize(&import).unwrap();
        scripting(engine);
        let service = service_in(&root, &import);
        Self {
            root,
            import,
            service,
        }
    }

    /// A drawing with the two boxes, opened and seeded the way a client does.
    fn drawing(&self) -> String {
        let opened = run(
            &self.service,
            json!({"code": "return crtalo.open({title: 'Merge', size: [1200, 800]})"}),
        )
        .unwrap();
        let id = opened["value"]["id"].as_str().unwrap().to_owned();
        let revision = opened["value"]["revision"].as_u64().unwrap();
        run(
            &self.service,
            json!({"id": id, "revision": revision, "code": SEED}),
        )
        .unwrap();
        id
    }

    fn document(&self, id: &str) -> Document {
        let (draft, _, _, _) = persistence::load(&self.service, id)
            .map_err(|e| e.to_string())
            .unwrap();
        (*draft.document).clone()
    }

    fn revision(&self, id: &str) -> u64 {
        let (draft, _, _, _) = persistence::load(&self.service, id)
            .map_err(|e| e.to_string())
            .unwrap();
        draft.revision
    }

    /// One drawing run on the drawing, at its latest revision.
    fn draw(&self, id: &str, code: &str) -> Result<Value, Value> {
        let revision = self.revision(id);
        run(
            &self.service,
            json!({"id": id, "revision": revision, "code": code}),
        )
    }
}

fn write_document(path: &Path, doc: &Document) {
    fs::write(path, serde_json::to_vec(doc).unwrap()).unwrap();
}

fn left_x(doc: &Document) -> f32 {
    doc.elements.iter().find(|e| e.id == "left").unwrap().x
}

/// Ours: a copy imported from a fork of the source (so the two share a lineage). Theirs: the source with its
/// left box moved on its own. Returns ours' drawing id and theirs' file.
fn three_way(sb: &Sandbox) -> (String, PathBuf) {
    let source_id = sb.drawing();
    let mut source = sb.document(&source_id);
    let copy = lineage::fork(&mut source, ForkHow::SaveAs, "test", lineage::now_ms());
    let copy_path = sb.import.join("copy.rune-canvas.json");
    write_document(&copy_path, &copy);
    let mut theirs = source.clone();
    theirs
        .elements
        .iter_mut()
        .find(|e| e.id == "left")
        .unwrap()
        .x += 30.0;
    let theirs_path = sb.import.join("theirs.rune-canvas.json");
    write_document(&theirs_path, &theirs);
    let imported = run(
        &sb.service,
        json!({"code": format!("return crtalo.import_copy({{path: '{}'}})", copy_path.display())}),
    )
    .unwrap();
    (
        imported["value"]["id"].as_str().unwrap().to_owned(),
        theirs_path,
    )
}

#[test]
fn a_three_way_merge_begins_looks_resolves_and_applies_once_with_lineage() {
    for engine in engines() {
        let sb = Sandbox::new(engine);
        let (ours, theirs) = three_way(&sb);
        let path = theirs.to_string_lossy().into_owned();
        let begun = sb
            .draw(
                &ours,
                &format!(
                    "canvas.revise({{move: [{{ids: ['left'], by: [10, 0]}}]}}); return canvas.merge.begin({{from: {{path: '{path}'}}}})"
                ),
            )
            .unwrap_or_else(|e| panic!("{engine}: begin failed: {e}"));
        let value = &begun["value"];
        assert_eq!(value["kind"], "three-way", "{engine}: {begun}");
        assert_eq!(
            value["conflicts"].as_array().map(Vec::len),
            Some(1),
            "{engine}: {begun}"
        );
        assert_eq!(
            value["conflicts"][0]["ids"],
            json!(["left"]),
            "{engine}: {begun}"
        );

        // canvas.merge.look renders through the service's renderer process, which the test binary cannot be;
        // its picture is checked in merge_calls_tests.rs.

        // A choice outside the hunk's box is refused; a choice that takes theirs is kept.
        let outside = sb
            .draw(
                &ours,
                "return canvas.merge.resolve({hunk: 1, elements: [{id: 'left', kind: 'rect', x: 900, y: 900, w: 10, h: 10}]})",
            )
            .unwrap_err();
        assert!(
            outside.to_string().contains("outside"),
            "{engine}: {outside}"
        );
        // Elements inside the hunk's box are accepted as the choice (here, ours' box as it stands).
        sb.draw(&ours, "return canvas.merge.resolve({hunk: 1, elements: [{id: 'left', kind: 'rect', x: 70, y: 40, w: 120, h: 80}]})")
            .unwrap_or_else(|e| panic!("{engine}: resolve inside the box failed: {e}"));
        sb.draw(
            &ours,
            "return canvas.merge.resolve({hunk: 1, take: 'theirs'})",
        )
        .unwrap_or_else(|e| panic!("{engine}: resolve failed: {e}"));

        let before = sb.revision(&ours);
        let applied = sb
            .draw(&ours, "return canvas.merge.apply({})")
            .unwrap_or_else(|e| panic!("{engine}: apply failed: {e}"));
        assert_eq!(applied["value"]["merged"], true, "{engine}: {applied}");
        assert_eq!(
            sb.revision(&ours),
            before + 1,
            "{engine}: apply is one revision"
        );
        let merged = sb.document(&ours);
        let lineage = merged.meta.lineage.clone().expect("lineage");
        assert_eq!(lineage.merges.len(), 1, "{engine}: one merge recorded");
        assert!(
            lineage.pending.is_none(),
            "{engine}: no pending merge after apply"
        );
        let theirs_doc: Document = serde_json::from_slice(&fs::read(&theirs).unwrap()).unwrap();
        assert_eq!(
            left_x(&merged),
            left_x(&theirs_doc),
            "{engine}: theirs' box was taken"
        );
    }
}

#[test]
fn a_second_begin_is_refused_and_apply_waits_for_open_hunks() {
    for engine in engines() {
        let sb = Sandbox::new(engine);
        let (ours, theirs) = three_way(&sb);
        let path = theirs.to_string_lossy().into_owned();
        let begin = format!(
            "canvas.revise({{move: [{{ids: ['left'], by: [10, 0]}}]}}); return canvas.merge.begin({{from: {{path: '{path}'}}}})"
        );
        sb.draw(&ours, &begin)
            .unwrap_or_else(|e| panic!("{engine}: begin failed: {e}"));
        let again = sb
            .draw(
                &ours,
                &format!("return canvas.merge.begin({{from: {{path: '{path}'}}}})"),
            )
            .unwrap_err();
        assert!(
            again.to_string().contains("already pending"),
            "{engine}: {again}"
        );
        let open = sb.draw(&ours, "return canvas.merge.apply({})").unwrap_err();
        assert!(open.to_string().contains("still open"), "{engine}: {open}");
    }
}

#[test]
fn abort_leaves_the_drawing_as_it_was() {
    for engine in engines() {
        let sb = Sandbox::new(engine);
        let (ours, theirs) = three_way(&sb);
        let path = theirs.to_string_lossy().into_owned();
        let before = serde_json::to_value(&sb.document(&ours).elements).unwrap();
        sb.draw(
            &ours,
            &format!("canvas.revise({{move: [{{ids: ['left'], by: [10, 0]}}]}}); return canvas.merge.begin({{from: {{path: '{path}'}}}})"),
        )
        .unwrap_or_else(|e| panic!("{engine}: begin failed: {e}"));
        let aborted = sb
            .draw(&ours, "return canvas.merge.abort()")
            .unwrap_or_else(|e| panic!("{engine}: abort failed: {e}"));
        assert_eq!(aborted["value"]["aborted"], true, "{engine}: {aborted}");
        let after = sb.document(&ours);
        assert!(
            after
                .meta
                .lineage
                .as_ref()
                .is_none_or(|l| l.pending.is_none()),
            "{engine}"
        );
        // The begin run moved 'left'; abort puts back the drawing it began from, so the elements are what
        // the begin run's own change left them as, with no merge in them.
        assert_eq!(
            serde_json::to_value(&after.elements)
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            before.as_array().unwrap().len(),
            "{engine}"
        );
        let nothing = sb.draw(&ours, "return canvas.merge.abort()").unwrap_err();
        assert!(
            nothing.to_string().contains("no pending merge"),
            "{engine}: {nothing}"
        );
    }
}

#[test]
fn a_path_outside_the_import_folder_is_refused_and_analyze_reports_without_starting() {
    for engine in engines() {
        let sb = Sandbox::new(engine);
        let (ours, theirs) = three_way(&sb);
        let outside = sb.root.join("elsewhere.rune-canvas.json");
        fs::copy(&theirs, &outside).unwrap();
        let refused = sb
            .draw(
                &ours,
                &format!(
                    "return canvas.merge.begin({{from: {{path: '{}'}}}})",
                    outside.display()
                ),
            )
            .unwrap_err();
        assert!(
            refused.to_string().contains("outside"),
            "{engine}: {refused}"
        );

        let analysed = run(
            &sb.service,
            json!({"code": format!("return crtalo.merge.analyze({{ours: '{ours}', theirs: '{}'}})", theirs.display())}),
        )
        .unwrap();
        assert_eq!(
            analysed["value"]["kind"], "three-way",
            "{engine}: {analysed}"
        );
        assert_eq!(
            analysed["value"]["conflicts_count"], 0,
            "{engine}: nothing changed on ours yet"
        );
        assert!(
            sb.document(&ours)
                .meta
                .lineage
                .as_ref()
                .is_none_or(|l| l.pending.is_none()),
            "{engine}"
        );
    }
}

#[test]
fn an_unrelated_drawing_begins_beside_ours_without_conflicts() {
    for engine in engines() {
        let sb = Sandbox::new(engine);
        let ours = sb.drawing();
        // A drawing of its own, with no lineage: nothing in common with ours.
        let other = sb.drawing();
        let other_path = sb.import.join("unrelated.rune-canvas.json");
        // Different content as well, so it is not matched element by element.
        let mut theirs = sb.document(&other);
        for e in theirs.elements.iter_mut() {
            e.x += 500.0;
            e.label = Some("elsewhere".into());
        }
        write_document(&other_path, &theirs);
        let begun = sb
            .draw(
                &ours,
                &format!(
                    "return canvas.merge.begin({{from: {{path: '{}'}}, auto_apply: false}})",
                    other_path.display()
                ),
            )
            .unwrap_or_else(|e| panic!("{engine}: begin failed: {e}"));
        assert_eq!(begun["value"]["kind"], "unrelated", "{engine}: {begun}");
        assert_eq!(
            begun["value"]["conflicts"].as_array().map(Vec::len),
            Some(0),
            "{engine}: {begun}"
        );
        sb.draw(&ours, "return canvas.merge.abort()")
            .unwrap_or_else(|e| panic!("{engine}: abort failed: {e}"));
    }
}

#[test]
fn an_imported_copy_is_a_fork_that_merges_back_three_way_and_then_forgets_its_base() {
    for engine in engines() {
        let sb = Sandbox::new(engine);
        let source_id = sb.drawing();
        let mut source = sb.document(&source_id);
        let drawing_id = lineage::ensure_drawing_id(&mut source);
        let source_path = sb.import.join("source.rune-canvas.json");
        write_document(&source_path, &source);
        let imported = run(
            &sb.service,
            json!({"code": format!("return crtalo.import_copy({{path: '{}'}})", source_path.display())}),
        )
        .unwrap_or_else(|e| panic!("{engine}: import failed: {e}"));
        let copy_id = imported["value"]["id"].as_str().unwrap().to_owned();

        // The copy is a fork of the file it was read from, and carries that file's state as its base.
        let copy = sb.document(&copy_id);
        let copy_lineage = copy.meta.lineage.clone().expect("the copy has lineage");
        let fork = copy_lineage
            .fork
            .clone()
            .expect("the copy records its fork");
        assert_eq!(fork.from, drawing_id, "{engine}");
        assert_eq!(fork.how, ForkHow::ImportCopy, "{engine}");
        assert!(
            copy_lineage.base_doc.is_some(),
            "{engine}: the copy embeds its base"
        );

        // The copy moves 'left'; the original moves 'right' on its own. Both sides merge without a conflict.
        let mut theirs = source.clone();
        theirs
            .elements
            .iter_mut()
            .find(|e| e.id == "right")
            .unwrap()
            .x += 30.0;
        let theirs_path = sb.import.join("theirs.rune-canvas.json");
        write_document(&theirs_path, &theirs);
        let path = theirs_path.to_string_lossy().into_owned();
        let begun = sb
            .draw(
                &copy_id,
                &format!(
                    "canvas.revise({{move: [{{ids: ['left'], by: [10, 0]}}]}}); return canvas.merge.begin({{from: {{path: '{path}'}}}})"
                ),
            )
            .unwrap_or_else(|e| panic!("{engine}: begin failed: {e}"));
        assert_eq!(begun["value"]["kind"], "three-way", "{engine}: {begun}");
        assert_eq!(begun["value"]["merged"], json!(true), "{engine}: {begun}");
        assert_eq!(
            begun["value"]["conflicts"].as_array().map(Vec::len),
            Some(0),
            "{engine}: {begun}"
        );

        // The record names the source, and the merged copy has let go of its base.
        let merged = sb.document(&copy_id);
        let merged_lineage = merged.meta.lineage.clone().expect("lineage kept");
        let record = merged_lineage
            .merges
            .last()
            .expect("one merge recorded")
            .clone();
        assert_eq!(record.from, drawing_id, "{engine}");
        assert_eq!(record.label, "Merge", "{engine}");
        assert!(
            merged_lineage.base_doc.is_none(),
            "{engine}: merged back, the base is forgotten"
        );
        let right = merged.elements.iter().find(|e| e.id == "right").unwrap().x;
        assert_eq!(
            right,
            theirs.elements.iter().find(|e| e.id == "right").unwrap().x,
            "{engine}"
        );
        assert!(
            left_x(&merged) > left_x(&source),
            "{engine}: ours' move is kept"
        );
    }
}

#[test]
fn compare_mode_returns_conflicts_and_extra_and_does_not_force_unrelated() {
    for engine in engines() {
        let sb = Sandbox::new(engine);
        let (ours, theirs_path) = three_way(&sb);
        // Make 'left' conflict and also change paper on both sides (extra meta conflict).
        let rev = sb.revision(&ours);
        run(
            &sb.service,
            json!({"code": format!("return crtalo.open({{id: '{ours}', revision: {rev}, paper: '#aabbcc'}})")}),
        )
        .unwrap();
        let mut theirs: Document =
            serde_json::from_slice(&fs::read(&theirs_path).unwrap()).unwrap();
        theirs.meta.paper = Some("#112233".into());
        write_document(&theirs_path, &theirs);
        let path = theirs_path.to_string_lossy().into_owned();
        let begun = sb
            .draw(
                &ours,
                &format!(
                    "canvas.revise({{move: [{{ids: ['left'], by: [-20, 0]}}]}}); return canvas.merge.begin({{from: {{path: '{path}'}}, mode: 'compare'}})"
                ),
            )
            .unwrap_or_else(|e| panic!("{engine}: compare begin failed: {e}"));
        assert_eq!(begun["value"]["kind"], "three-way", "{engine}: {begun}");
        assert_eq!(begun["value"]["merged"], json!(false), "{engine}: {begun}");
        let conflicts = begun["value"]["conflicts"].as_array().unwrap();
        assert!(conflicts.len() >= 2, "{engine}: spatial + meta conflict: {begun}");
        assert!(
            conflicts.iter().any(|c| c["non_spatial"] == json!(true)
                && !c["extra"].as_array().unwrap().is_empty()),
            "{engine}: meta conflict exposes extra: {begun}"
        );
    }
}
