//! Service-level tests of the styles functions (docs/next/styles.md section 4): \`crtalo.styles.list\`, \`crtalo.style\`,
//! \`crtalo.styles.compile\` and the \`style\` argument of \`crtalo.open\`, each run as a real program on both engines.
use super::super::{Service, tool_call};
use crate::canvas_api::script;
use crate::styles;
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

/// The JSON a tool reply carries in its text.
fn body_of(reply: &Value) -> Value {
    let text = reply["content"][0]["text"].as_str().unwrap_or("null");
    serde_json::from_str(text).unwrap_or_else(|_| json!(text))
}

/// A script call's answer body, and whether the reply was an error. A refusal because every TypeScript worker is
/// busy (the tests share the pool) is asked again for up to a minute: a refusal changes nothing.
fn script(s: &Service, arguments: Value) -> (Value, bool) {
    let started = Instant::now();
    loop {
        let reply = tool_call(
            s,
            &json!({"name": "script", "arguments": arguments}),
            "styles-test",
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

/// The value a service-level program returned; panics with the answer when it did not succeed.
fn value_of(s: &Service, code: &str) -> Value {
    let (answer, error) = script(s, json!({"code": code}));
    assert!(!error && answer["ok"] == true, "{code}: {answer}");
    answer["value"].clone()
}

/// The message a refused or failed program carries, asserting that it failed.
fn failed(s: &Service, code: &str) -> String {
    let (answer, error) = script(s, json!({"code": code}));
    assert!(
        error || answer["ok"] != true,
        "{code} should have failed: {answer}"
    );
    answer.to_string()
}

/// Runs body once on each engine, with scripting on, and restores the defaults afterwards.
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
fn styles_list_and_style_read_in_a_service_run_on_both_engines() {
    let folder = styles::test_folder("service-read");
    let s = service_in(&folder.dir.join("service"));
    styles::create("Ink Sketch", None).unwrap();
    on_each_engine(|engine| {
        let list = value_of(&s, "return crtalo.styles.list()");
        let slugs: Vec<&str> = list["styles"]
            .as_array()
            .unwrap()
            .iter()
            .map(|style| style["slug"].as_str().unwrap())
            .collect();
        assert_eq!(slugs, ["default", "ink-sketch"], "{engine}");
        assert_eq!(
            list["styles"][1]["stale"],
            json!(true),
            "{engine}: not compiled yet"
        );
        assert_eq!(list["styles"][0]["builtin"], json!(true), "{engine}");
        let markdown = value_of(&s, "return crtalo.style('default').markdown");
        assert!(
            markdown.as_str().unwrap().starts_with("---\nname: Default"),
            "{engine}"
        );
        let by_object = value_of(&s, "return crtalo.style({slug: 'default'}).name");
        assert_eq!(by_object, "Default", "{engine}");
        let unknown = failed(&s, "return crtalo.style('nope')");
        assert!(
            unknown.contains("No style 'nope'. Styles: default, ink-sketch"),
            "{engine}: {unknown}"
        );
        let uncompiled = failed(&s, "return crtalo.style('ink-sketch')");
        assert!(
            uncompiled.contains("not compiled yet"),
            "{engine}: {uncompiled}"
        );
    });
}

#[test]
fn styles_compile_writes_the_style_that_then_reads_and_refuses_the_default() {
    let folder = styles::test_folder("service-compile");
    let s = service_in(&folder.dir.join("service"));
    on_each_engine(|engine| {
        let (slug, _) = styles::create(&format!("Compile {engine}"), None).unwrap();
        let answer = value_of(
            &s,
            &format!("return crtalo.styles.compile({{slug: '{slug}'}})"),
        );
        assert_eq!(answer["slug"], slug.as_str(), "{engine}");
        assert_eq!(answer["by"], "rules", "{engine}");
        assert!(answer["bytes"].as_u64().unwrap() > 0, "{engine}");
        // ai is accepted and ignored until the AI pass exists.
        let with_ai = value_of(
            &s,
            &format!("return crtalo.styles.compile({{slug: '{slug}', ai: true}})"),
        );
        assert_eq!(with_ai["by"], "rules", "{engine}");
        let read = value_of(&s, &format!("return crtalo.style('{slug}').markdown"));
        assert!(
            read.as_str().unwrap().contains("Notes for AI"),
            "{engine}: {read}"
        );
        let default = failed(&s, "return crtalo.styles.compile({slug: 'default'})");
        assert!(default.contains("already the style"), "{engine}: {default}");
        let extra = failed(
            &s,
            &format!("return crtalo.styles.compile({{slug: '{slug}', by: 'me'}})"),
        );
        assert!(extra.contains("does not take by"), "{engine}: {extra}");
    });
}

#[test]
fn a_drawing_run_reads_a_style_but_is_refused_compile() {
    let folder = styles::test_folder("service-drawing");
    let s = service_in(&folder.dir.join("service"));
    on_each_engine(|engine| {
        let (slug, _) = styles::create(&format!("Drawing {engine}"), None).unwrap();
        let opened = value_of(
            &s,
            "return crtalo.open({title: 'Styled', size: [800, 600]})",
        );
        let (id, revision) = (opened["id"].clone(), opened["revision"].clone());
        let (read, error) = script(
            &s,
            json!({"id": id, "revision": revision, "code": "return crtalo.style('default').slug"}),
        );
        assert!(!error && read["value"] == "default", "{engine}: {read}");
        let (refused, error) = script(
            &s,
            json!({"id": id, "revision": revision, "code": format!("return crtalo.styles.compile({{slug: '{slug}'}})")}),
        );
        assert!(
            error,
            "{engine}: compile should be refused in a drawing run: {refused}"
        );
        assert!(
            refused.to_string().contains("without id"),
            "{engine}: {refused}"
        );
    });
}

#[test]
fn open_names_the_style_it_is_given_and_refuses_an_unknown_one_before_opening() {
    let folder = styles::test_folder("service-open");
    let s = service_in(&folder.dir.join("service"));
    on_each_engine(|engine| {
        let opened = value_of(
            &s,
            "return crtalo.open({title: 'Styled', size: [800, 600], style: 'default'})",
        );
        assert_eq!(opened["style"]["slug"], "default", "{engine}: {opened}");
        assert_eq!(opened["style"]["name"], "Default", "{engine}");
        assert_eq!(
            opened["style"]["read"], "crtalo.style('default')",
            "{engine}"
        );
        assert!(
            opened["id"].is_string() && opened["revision"].is_number(),
            "{engine}: {opened}"
        );
        let plain = value_of(&s, "return crtalo.open({title: 'Plain', size: [800, 600]})");
        assert!(plain.get("style").is_none(), "{engine}: {plain}");
        let refused = failed(
            &s,
            "return crtalo.open({title: 'Nope', size: [800, 600], style: 'missing'})",
        );
        assert!(
            refused.contains("No style 'missing'. Styles: default"),
            "{engine}: {refused}"
        );
    });
}
