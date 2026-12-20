//! Service-level tests of the templates functions (`crtalo.templates.list`, `create`, `open`,
//! `delete`, `canvas.place({ template })`, and `crtalo.open({ ..., template })`), each run as a
//! real program on both engines.

use super::super::{Service, tool_call};
use crate::canvas_api::script;
use crate::templates;
use base64::{Engine as _, engine::general_purpose::STANDARD};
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
        share: None,
        share_handle: None,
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
fn templates_list_returns_empty_then_user_templates_by_name() {
    let folder = templates::test_folder("service-list");
    let s = service_in(&folder.dir.join("service"));
    on_each_engine(|engine| {
        let initial = value_of(&s, "return crtalo.templates.list()");
        let initial_items = initial["templates"].as_array().unwrap();
        assert!(initial_items.is_empty(), "{engine}: {initial_items:?}");
    });

    templates::create("Zebra Board", None, Some("Last alphabetically")).unwrap();
    templates::create("Alpha Board", None, Some("First user")).unwrap();
    on_each_engine(|engine| {
        let list = value_of(&s, "return crtalo.templates.list()");
        let items = list["templates"].as_array().unwrap();
        let slugs: Vec<&str> = items
            .iter()
            .map(|t| t["slug"].as_str().unwrap())
            .collect();
        assert_eq!(slugs, ["alpha-board", "zebra-board"], "{engine}");
        let err = failed(&s, "return crtalo.templates.list({extra: 1})");
        assert!(err.contains("takes no arguments"), "{engine}: {err}");
    });
}

#[test]
fn templates_create_blank_and_from_and_open_for_editing() {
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

        // 2. Copy from existing user template
        let copied = value_of(
            &s,
            &format!(
                "return crtalo.templates.create({{name: 'Copy {engine}', from: '{slug}'}})"
            ),
        );
        let (copy_ids, error) = script(
            &s,
            json!({
                "id": copied["id"],
                "revision": copied["revision"],
                "code": "return canvas.ids()"
            }),
        );
        assert!(!error, "{engine}: {copy_ids}");
        assert_eq!(copy_ids["value"], json!(["box-1"]), "{engine}");

        // Refusals: from_id removed, unknown keys
        let from_id_err = failed(
            &s,
            "return crtalo.templates.create({name: 'Bad', from_id: 'abc'})",
        );
        assert!(
            from_id_err.contains("does not take from_id"),
            "{engine}: {from_id_err}"
        );
        let unknown_key = failed(
            &s,
            "return crtalo.templates.create({name: 'Bad', extra: true})",
        );
        assert!(
            unknown_key.contains("does not take extra"),
            "{engine}: {unknown_key}"
        );
    });
}

#[test]
fn templates_paste_with_place_and_open_with_template() {
    let folder = templates::test_folder("service-paste-and-open");
    let _styles = crate::styles::test_folder("service-paste-and-open-styles");
    let s = service_in(&folder.dir.join("service"));
    let project_dir = folder.dir.join("proj");
    fs::create_dir_all(&project_dir).unwrap();
    let img_data = format!(
        "data:image/png;base64,{}",
        STANDARD.encode(crate::canvas_api::testing::png(80, 40))
    );

    on_each_engine(|engine| {
        let tmpl = value_of(
            &s,
            &format!("return crtalo.templates.create({{name: 'Card {engine}', summary: 'Box and image'}})"),
        );
        let slug = tmpl["slug"].as_str().unwrap().to_owned();
        let draw_code = format!(
            "canvas.shapes({{shapes: [{{id: 'card-1', kind: 'rect', at: [40, 40], box: [160, 80], label: 'Item'}}]}});\
             canvas.place({{image: {:?}, at: [40, 140], box: 80, id: 'img-1'}});",
            img_data
        );
        let (drawn, error) = script(
            &s,
            json!({
                "id": tmpl["id"],
                "revision": tmpl["revision"],
                "code": draw_code
            }),
        );
        assert!(!error && drawn["ok"] == true, "{engine}: {drawn}");

        // 1. Paste twice via canvas.place({ template, at }) into another drawing
        let target = value_of(&s, "return crtalo.open({title: 'Target', size: [1200, 800]})");
        let paste_code = format!(
            "const a = canvas.place({{template: '{slug}', at: [60, 60]}});\
             const b = canvas.place({{template: '{slug}', at: [400, 60]}});\
             return {{a: a.ids, b: b.ids}};"
        );
        let (pasted, error) = script(
            &s,
            json!({
                "id": target["id"],
                "revision": target["revision"],
                "code": paste_code
            }),
        );
        assert!(!error && pasted["ok"] == true, "{engine}: {pasted}");
        let ids_a = pasted["value"]["a"].as_array().unwrap();
        let ids_b = pasted["value"]["b"].as_array().unwrap();
        assert_eq!(ids_a.len(), 2, "{engine}");
        assert_eq!(ids_b.len(), 2, "{engine}");
        for id in ids_b {
            assert!(!ids_a.contains(id), "{engine}: duplicate id {id}");
        }

        // 2. Open a new drawing with crtalo.open({ ..., template, style: 'default' })
        let opened = value_of(
            &s,
            &format!(
                "return crtalo.open({{folder: {:?}, title: 'From {engine}', template: '{slug}', style: 'default'}})",
                project_dir.to_string_lossy()
            ),
        );
        assert_eq!(
            opened["template"],
            json!({"slug": slug, "name": format!("Card {engine}")}),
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
        assert_eq!(ids["value"].as_array().unwrap().len(), 2, "{engine}: {ids}");

        let unknown = failed(
            &s,
            "return crtalo.open({title: 'Bad', template: 'nope'})",
        );
        assert!(unknown.contains("No template 'nope'"), "{engine}: {unknown}");

        let with_id = failed(
            &s,
            &format!(
                "return crtalo.open({{id: '{}', template: '{slug}'}})",
                opened["id"].as_str().unwrap()
            ),
        );
        assert!(with_id.contains("not with id"), "{engine}: {with_id}");
    });
}

#[test]
fn templates_delete_removes_user_template() {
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
            !error && read["value"].as_u64().is_some(),
            "{engine}: {read}"
        );
        for call in [
            "return crtalo.templates.create({name: 'Refused'})",
            "return crtalo.templates.open({slug: 'any-template'})",
            "return crtalo.templates.delete({slug: 'any-template'})",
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
