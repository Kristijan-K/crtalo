//! Service-level tests of the templates functions (`crtalo.templates.list`, `create`, `open`,
//! `delete`, and `crtalo.open({ ..., template })`), each run as a real program on both engines.

use super::super::{Service, tool_call};
use crate::canvas_api::script;
use crate::templates;
use serde_json::{Value, json};
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex, atomic::AtomicUsize};
use std::time::{Duration, Instant};

fn service_in(root: &Path) -> Service {
    fs::create_dir_all(root).unwrap();
    Service {
        token: Arc::new(String::new()),
        root: Arc::new(root.to_path_buf()),
        active: Arc::new(AtomicUsize::new(0)),
        prompt_lock: Arc::new(Mutex::new(())),
        prompt_client: Arc::new(Mutex::new(None)),
        catalogue_lock: Arc::new(Mutex::new(())),
        drawing_locks: Arc::new(Mutex::new(std::collections::HashMap::new())),
        live: Arc::new(Mutex::new(std::collections::HashMap::new())),
        live_directory: Arc::new(root.join("live")),
        import_root: None,
        leases: crate::file_lease::Registry::at(root.join("leases")),
    }
}

fn body_of(reply: &Value) -> Value {
    let text = reply["content"][0]["text"].as_str().unwrap_or("null");
    serde_json::from_str(text).unwrap_or_else(|_| json!(text))
}

fn script(s: &Service, arguments: Value) -> (Value, bool) {
    let started = Instant::now();
    loop {
        let reply = tool_call(
            s,
            &json!({"name": "script", "arguments": arguments}),
            "templates-test",
        );
        let body = body_of(&reply);
        if body.to_string().contains("script workers are busy")
            && started.elapsed() < Duration::from_secs(60)
        {
            std::thread::sleep(Duration::from_millis(20));
            continue;
        }
        return (body, reply["isError"] == true);
    }
}

fn value_of(s: &Service, code: &str) -> Value {
    let (answer, error) = script(s, json!({"code": code}));
    assert!(!error && answer["ok"] == true, "{code}: {answer}");
    answer["value"].clone()
}

fn failed(s: &Service, code: &str) -> String {
    let (answer, error) = script(s, json!({"code": code}));
    assert!(
        error || answer["ok"] != true,
        "{code} should have failed: {answer}"
    );
    answer.to_string()
}

fn on_each_engine(body: impl Fn(&str)) {
    script::force_enabled(Some(true));
    for engine in ["ts", "rust"] {
        script::force_engine(Some(engine));
        body(engine);
    }
    script::force_engine(None);
    script::force_enabled(None);
}

#[test]
fn templates_list_returns_builtins_first_and_user_templates_by_name() {
    let folder = templates::test_folder("service-list");
    let s = service_in(&folder.dir.join("service"));
    templates::create("Zebra Board", None, Some("Last alphabetically")).unwrap();
    templates::create("Alpha Board", Some("flowchart"), Some("First user")).unwrap();
    on_each_engine(|engine| {
        let list = value_of(&s, "return crtalo.templates.list()");
        let items = list["templates"].as_array().unwrap();
        let builtin_count = items.iter().filter(|t| t["builtin"] == true).count();
        assert_eq!(builtin_count, templates::BUILTIN.len(), "{engine}");
        assert_eq!(items[0]["slug"], "flowchart", "{engine}");
        let user_slugs: Vec<&str> = items
            .iter()
            .filter(|t| t["builtin"] == false)
            .map(|t| t["slug"].as_str().unwrap())
            .collect();
        assert_eq!(user_slugs, ["alpha-board", "zebra-board"], "{engine}");
        let err = failed(&s, "return crtalo.templates.list({extra: 1})");
        assert!(err.contains("takes no arguments"), "{engine}: {err}");
    });
}

#[test]
fn templates_create_blank_from_and_from_id_and_open_for_editing() {
    let folder = templates::test_folder("service-create");
    let s = service_in(&folder.dir.join("service"));
    on_each_engine(|engine| {
        // 1. Blank template + drawing on its board
        let blank = value_of(
            &s,
            &format!(
                "return crtalo.templates.create({{name: 'Blank {engine}', summary: 'Empty'}})"
            ),
        );
        let slug = blank["slug"].as_str().unwrap().to_owned();
        assert_eq!(blank["mode"], "draw", "{engine}");
        assert!(
            blank["next"]
                .as_str()
                .unwrap()
                .contains("no compile step"),
            "{engine}"
        );
        let (drawn, error) = script(
            &s,
            json!({
                "id": blank["id"],
                "revision": blank["revision"],
                "code": "canvas.shapes({shapes: [{id: 'box-1', kind: 'rect', at: [100, 100], box: [120, 60], label: 'Hello'}]})"
            }),
        );
        assert!(!error && drawn["ok"] == true, "{engine}: {drawn}");

        // Reopening returns the same drawing id and sees the saved element
        let reopened = value_of(
            &s,
            &format!("return crtalo.templates.open({{slug: '{slug}'}})"),
        );
        assert_eq!(reopened["id"], blank["id"], "{engine}");
        let (ids, error) = script(
            &s,
            json!({
                "id": reopened["id"],
                "revision": reopened["revision"],
                "code": "return canvas.ids()"
            }),
        );
        assert!(!error, "{engine}: {ids}");
        assert_eq!(ids["value"], json!(["box-1"]), "{engine}");

        // 2. Copy from built-in
        let copied = value_of(
            &s,
            &format!(
                "return crtalo.templates.create({{name: 'Flow {engine}', from: 'flowchart'}})"
            ),
        );
        let (flow_ids, error) = script(
            &s,
            json!({
                "id": copied["id"],
                "revision": copied["revision"],
                "code": "return canvas.ids()"
            }),
        );
        assert!(!error, "{engine}: {flow_ids}");
        assert_eq!(flow_ids["value"].as_array().unwrap().len(), 10, "{engine}");

        // 3. Snapshot from an existing drawing (from_id)
        let source = value_of(&s, "return crtalo.open({title: 'Source', size: [800, 600]})");
        let (res, error) = script(
            &s,
            json!({
                "id": source["id"],
                "revision": source["revision"],
                "code": "canvas.shapes({shapes: [{id: 'snap-1', kind: 'ellipse', at: [200, 200], box: [100, 80], label: 'Snap'}]})"
            }),
        );
        assert!(!error && res["ok"] == true, "{engine}: {res}");
        let snapped = value_of(
            &s,
            &format!(
                "return crtalo.templates.create({{name: 'Snap {engine}', from_id: '{}'}})",
                source["id"].as_str().unwrap()
            ),
        );
        let (snap_ids, error) = script(
            &s,
            json!({
                "id": snapped["id"],
                "revision": snapped["revision"],
                "code": "return canvas.ids()"
            }),
        );
        assert!(!error, "{engine}: {snap_ids}");
        assert_eq!(snap_ids["value"], json!(["snap-1"]), "{engine}");

        // Refusals: both from and from_id, unknown keys, built-in open
        let both = failed(
            &s,
            "return crtalo.templates.create({name: 'Bad', from: 'flowchart', from_id: 'abc'})",
        );
        assert!(both.contains("not both"), "{engine}: {both}");
        let unknown_key = failed(
            &s,
            "return crtalo.templates.create({name: 'Bad', extra: true})",
        );
        assert!(unknown_key.contains("does not take extra"), "{engine}: {unknown_key}");
        let builtin_open = failed(&s, "return crtalo.templates.open({slug: 'flowchart'})");
        assert!(
            builtin_open.contains("Built-in template 'flowchart' can't be edited"),
            "{engine}: {builtin_open}"
        );
    });
}

#[test]
fn templates_delete_removes_user_template_and_refuses_builtins() {
    let folder = templates::test_folder("service-delete");
    let s = service_in(&folder.dir.join("service"));
    on_each_engine(|engine| {
        let created = value_of(
            &s,
            &format!("return crtalo.templates.create({{name: 'Temp {engine}'}})"),
        );
        let slug = created["slug"].as_str().unwrap();
        let deleted = value_of(
            &s,
            &format!("return crtalo.templates.delete({{slug: '{slug}'}})"),
        );
        assert_eq!(deleted["deleted"], slug, "{engine}");
        assert_eq!(deleted["name"], format!("Temp {engine}"), "{engine}");

        let list = value_of(&s, "return crtalo.templates.list()");
        let has_slug = list["templates"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["slug"] == slug);
        assert!(!has_slug, "{engine}: deleted template should not be listed");

        let builtin = failed(&s, "return crtalo.templates.delete({slug: 'flowchart'})");
        assert!(
            builtin.contains("Built-in templates cannot be deleted"),
            "{engine}: {builtin}"
        );
    });
}

#[test]
fn open_with_template_populates_new_drawing_and_composes_with_style() {
    let folder = templates::test_folder("service-open-template");
    let _styles = crate::styles::test_folder("service-open-template-styles");
    let s = service_in(&folder.dir.join("service"));
    let project_dir = folder.dir.join("proj");
    fs::create_dir_all(&project_dir).unwrap();
    on_each_engine(|engine| {
        let opened = value_of(
            &s,
            &format!(
                "return crtalo.open({{folder: {:?}, title: 'Flow {engine}', template: 'flowchart', style: 'default'}})",
                project_dir.to_string_lossy()
            ),
        );
        assert_eq!(
            opened["template"],
            json!({"slug": "flowchart", "name": "Flowchart"}),
            "{engine}"
        );
        assert_eq!(
            opened["style"],
            json!({"slug": "default", "name": "Default", "read": "crtalo.style('default')"}),
            "{engine}"
        );
        let (ids, error) = script(
            &s,
            json!({
                "id": opened["id"],
                "revision": opened["revision"],
                "code": "return canvas.ids()"
            }),
        );
        assert!(!error, "{engine}: {ids}");
        assert_eq!(ids["value"].as_array().unwrap().len(), 10, "{engine}");

        let unknown = failed(
            &s,
            "return crtalo.open({title: 'Bad', template: 'nope'})",
        );
        assert!(unknown.contains("No template 'nope'"), "{engine}: {unknown}");

        let with_id = failed(
            &s,
            &format!(
                "return crtalo.open({{id: '{}', template: 'flowchart'}})",
                opened["id"].as_str().unwrap()
            ),
        );
        assert!(with_id.contains("not with id"), "{engine}: {with_id}");
    });
}

#[test]
fn drawing_run_reads_templates_list_but_refuses_outside_template_functions() {
    let folder = templates::test_folder("service-drawing-refusal");
    let s = service_in(&folder.dir.join("service"));
    on_each_engine(|engine| {
        let opened = value_of(&s, "return crtalo.open({title: 'Draw', size: [800, 600]})");
        let (id, revision) = (opened["id"].clone(), opened["revision"].clone());
        let (read, error) = script(
            &s,
            json!({"id": id, "revision": revision, "code": "return crtalo.templates.list().templates.length"}),
        );
        assert!(
            !error && read["value"].as_u64().unwrap() >= 8,
            "{engine}: {read}"
        );
        for call in [
            "return crtalo.templates.create({name: 'Refused'})",
            "return crtalo.templates.open({slug: 'flowchart'})",
            "return crtalo.templates.delete({slug: 'flowchart'})",
        ] {
            let (refused, error) = script(
                &s,
                json!({"id": id, "revision": revision, "code": call}),
            );
            assert!(
                error || refused["ok"] != true,
                "{engine}: {call} should be refused in drawing run: {refused}"
            );
            assert!(
                refused.to_string().contains("own script call without id"),
                "{engine}: {refused}"
            );
        }
    });
}
