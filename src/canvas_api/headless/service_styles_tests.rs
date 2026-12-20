//! Service-level tests of the styles functions (docs/next/styles.md section 4): \`crtalo.styles.list\`, \`crtalo.style\`,
//! \`crtalo.styles.compile\` and the \`style\` argument of \`crtalo.open\`, each run as a real program on both engines.
use super::super::{Service, tool_call};
use super::export_orch::ServiceHost;
use super::persistence::{asset_dir, export_dir, location};
use super::service_styles::{Agent, compile_with, is_running};
use crate::canvas_api::render;
use crate::canvas_api::script;
use crate::scene::{Document, Element, MarkdownData};
use crate::styles;
use serde_json::{Value, json};
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex, atomic::AtomicUsize, mpsc};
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
        // Without an ai key the first compile starts an AI pass too: wait for it, or the next call finds its claim.
        wait_until_idle(&slug);
        // ai true starts the AI pass. Tests have no agent, so the pass ends by recording that as its error.
        let with_ai = value_of(
            &s,
            &format!("return crtalo.styles.compile({{slug: '{slug}', ai: true}})"),
        );
        assert_eq!(with_ai["by"], "rules", "{engine}");
        assert_eq!(with_ai["ai"], "started", "{engine}");
        assert_eq!(with_ai["job"], format!("style:{slug}"), "{engine}");
        wait_until_idle(&slug);
        let info = listed(&slug);
        assert!(!info.compiling, "{engine}");
        assert!(
            info.error
                .unwrap_or_default()
                .contains("does not run in tests"),
            "{engine}"
        );
        let off = value_of(
            &s,
            &format!("return crtalo.styles.compile({{slug: '{slug}', ai: false}})"),
        );
        assert_eq!(off["ai"], "off", "{engine}");
        assert!(off.get("job").is_none(), "{engine}");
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

/// The styles listed by name: the one style with this slug.
fn listed(slug: &str) -> styles::StyleInfo {
    styles::list()
        .into_iter()
        .find(|style| style.slug == slug)
        .unwrap()
}

/// Waits until no AI pass runs for the style. A pass that does not end fails the test.
fn wait_until_idle(slug: &str) {
    let started = Instant::now();
    while is_running(slug) {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "the AI pass for {slug} did not end"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A document holding one Markdown card with element id style_md, as the agent returns it.
fn card(markdown: &str) -> Document {
    let mut element = Element::new("markdown", 0.0, 0.0);
    element.id = "style_md".into();
    element.markdown = Some(MarkdownData {
        text: markdown.into(),
        plain: false,
    });
    let mut doc = Document::default();
    doc.elements.push(element);
    doc
}

fn agent_returning(markdown: String) -> Agent {
    Arc::new(move |_: Document, _: &str| -> Result<Document, String> { Ok(card(&markdown)) })
}

#[test]
fn the_ai_pass_writes_its_card_as_style_md_by_ai_and_clears_the_error() {
    let _folder = styles::test_folder("ai-success");
    let (slug, _) = styles::create("Ai Success", None).unwrap();
    styles::compile(&slug).unwrap();
    styles::record_error(&slug, "an old failure").unwrap();
    let seen = Arc::new(Mutex::new(String::new()));
    let seen_prompt = seen.clone();
    let agent: Agent = Arc::new(
        move |board: Document, prompt: &str| -> Result<Document, String> {
            assert!(!board.elements.is_empty(), "the agent reads the board");
            *seen_prompt.lock().unwrap() = prompt.to_owned();
            Ok(card("# Ai Success\n\n- Use ink.\n"))
        },
    );
    let answer = compile_with(&json!({"slug": slug}), agent).unwrap();
    assert_eq!(answer["by"], "rules");
    assert_eq!(answer["ai"], "started");
    assert_eq!(answer["job"], format!("style:{slug}"));
    wait_until_idle(&slug);
    let prompt = seen.lock().unwrap().clone();
    assert!(prompt.contains("style 'Ai Success'"), "{prompt}");
    assert!(
        prompt.contains("Draft from the board:\n---\nname: "),
        "{prompt}"
    );
    assert!(
        prompt.contains("Notes for AI"),
        "the rules text is in the prompt"
    );
    assert_eq!(
        styles::read(&slug).unwrap().markdown,
        "# Ai Success\n\n- Use ink.\n"
    );
    let info = listed(&slug);
    assert_eq!(info.by.as_deref(), Some("ai"));
    assert!(info.error.is_none(), "a successful pass clears the error");
    assert!(!info.compiling);
}

#[test]
fn a_bad_card_records_an_error_and_keeps_the_rules_file() {
    let _folder = styles::test_folder("ai-refused");
    let (slug, _) = styles::create("Ai Refused", None).unwrap();
    let rules = styles::compile(&slug).unwrap().markdown;
    let oversize = format!("# Big\n{}", "a".repeat(16 * 1024));
    let no_card: Agent =
        Arc::new(|_: Document, _: &str| -> Result<Document, String> { Ok(Document::default()) });
    let cases = [
        (no_card, "no style_md card"),
        (agent_returning("   \n".into()), "is empty"),
        (
            agent_returning("just prose, no heading\n".into()),
            "no heading",
        ),
        (agent_returning(oversize), "limit is 16 KiB"),
    ];
    for (agent, expected) in cases {
        let answer = compile_with(&json!({"slug": slug}), agent).unwrap();
        assert_eq!(answer["ai"], "started");
        wait_until_idle(&slug);
        let info = listed(&slug);
        let error = info.error.unwrap_or_default();
        assert!(error.contains(expected), "{expected}: {error}");
        assert!(!info.compiling, "{expected}");
        assert_eq!(styles::read(&slug).unwrap().markdown, rules, "{expected}");
        assert_eq!(info.by.as_deref(), Some("rules"), "{expected}");
    }
}

#[test]
fn a_second_compile_while_the_pass_runs_answers_already_running_and_list_shows_it() {
    let folder = styles::test_folder("ai-running");
    let s = service_in(&folder.dir.join("service"));
    let (slug, _) = styles::create("Ai Running", None).unwrap();
    let (release, gate) = mpsc::channel::<()>();
    let gate = Arc::new(Mutex::new(gate));
    let held: Agent = Arc::new(move |_: Document, _: &str| -> Result<Document, String> {
        let _ = gate.lock().unwrap().recv();
        Ok(card("# Held\n"))
    });
    let first = compile_with(&json!({"slug": slug}), held.clone()).unwrap();
    assert_eq!(first["ai"], "started");
    let second = compile_with(&json!({"slug": slug}), held.clone()).unwrap();
    assert_eq!(second["ai"], "already running");
    assert_eq!(second["job"], format!("style:{slug}"));
    assert!(listed(&slug).compiling);
    let list = value_of(&s, "return crtalo.styles.list()");
    let entry = list["styles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|style| style["slug"] == slug.as_str())
        .unwrap();
    assert_eq!(entry["compiling"], json!(true), "{list}");
    assert!(entry["error"].is_null(), "{list}");
    release.send(()).unwrap();
    wait_until_idle(&slug);
    let info = listed(&slug);
    assert!(!info.compiling);
    assert_eq!(info.by.as_deref(), Some("ai"));
}

#[test]
fn ai_false_starts_no_pass() {
    let _folder = styles::test_folder("ai-off");
    let (slug, _) = styles::create("Ai Off", None).unwrap();
    let never: Agent = Arc::new(|_: Document, _: &str| -> Result<Document, String> {
        Err("the agent must not run".into())
    });
    let answer = compile_with(&json!({"slug": slug, "ai": false}), never).unwrap();
    assert_eq!(answer["ai"], "off");
    assert!(answer.get("job").is_none(), "{answer}");
    assert!(!is_running(&slug));
    let info = listed(&slug);
    assert_eq!(info.by.as_deref(), Some("rules"));
    assert!(info.error.is_none());
}

#[test]
fn a_style_board_is_drawn_saved_exported_and_compiled_from_a_chat() {
    let folder = styles::test_folder("service-board");
    let s = service_in(&folder.dir.join("service"));
    on_each_engine(|engine| {
        let created = value_of(
            &s,
            &format!("return crtalo.styles.create({{name: 'Board {engine}'}})"),
        );
        let slug = created["slug"].as_str().unwrap().to_owned();
        let id = created["id"].as_str().unwrap().to_owned();
        assert_eq!(created["name"], format!("Board {engine}"), "{engine}");
        assert!(
            created["next"]
                .as_str()
                .unwrap()
                .contains("crtalo.styles.compile"),
            "{engine}: {created}"
        );
        let board = std::path::PathBuf::from(created["board"].as_str().unwrap());
        assert_eq!(board, styles::board_file(&slug), "{engine}");
        assert!(board.is_file(), "{engine}: the board file is written");
        // A drawing run on the new drawing: its edit is saved to the style's board file.
        let (drawn, error) = script(
            &s,
            json!({"id": id, "revision": created["revision"],
                "code": "canvas.pins({pins: [{at: [200, 240], note: 'Hatch with a 0.4 pen'}]}); return 'drawn'"}),
        );
        assert!(!error && drawn["ok"] == true, "{engine}: {drawn}");
        let saved = fs::read_to_string(&board).unwrap();
        assert!(
            saved.contains("Hatch with a 0.4 pen"),
            "{engine}: the drawing run saves to the board file"
        );
        // The export folder is the style's own. The service renders through the app binary, which unit tests cannot
        // start, so the export's path is checked on the host every export uses (as project_tests does for projects).
        let dir = folder.dir.join("service").join(&id);
        let host = ServiceHost {
            local: render::LocalHost::new(dir.clone(), asset_dir(&dir), &[]),
            dir: dir.clone(),
            exports: export_dir(&dir),
            location: location(&dir),
            crop: "drawing".into(),
            scope: "everything".into(),
            only: Vec::new(),
        };
        let path = host.export_path("drawing", "png");
        assert_eq!(
            path,
            styles::exports_of(&slug).join(format!("{slug}-drawing-001.png")),
            "{engine}"
        );
        assert!(
            styles::exports_of(&slug).is_dir(),
            "{engine}: made with the style"
        );
        let relative = host.location.as_ref().and_then(|l| l.relative(&path));
        assert_eq!(
            relative, None,
            "{engine}: a style has no project-relative path"
        );
        // Compiling reads the board as the drawing run saved it.
        let compiled = value_of(
            &s,
            &format!("return crtalo.styles.compile({{slug: '{slug}', ai: false}})"),
        );
        assert_eq!(compiled["by"], "rules", "{engine}");
        let markdown = value_of(&s, &format!("return crtalo.style('{slug}').markdown"));
        assert!(
            markdown.as_str().unwrap().contains("Hatch with a 0.4 pen"),
            "{engine}: {markdown}"
        );
    });
}

#[test]
fn styles_open_refuses_default_and_reopens_a_style_as_the_same_drawing() {
    let folder = styles::test_folder("service-board-open");
    let s = service_in(&folder.dir.join("service"));
    on_each_engine(|engine| {
        let refused = failed(&s, "return crtalo.styles.open({slug: 'default'})");
        assert!(
            refused.contains("Default can't be edited; crtalo.styles.create({name, from:'default'}) makes a copy."),
            "{engine}: {refused}"
        );
        let copied = value_of(
            &s,
            &format!("return crtalo.styles.create({{name: 'Copy {engine}', from: 'default'}})"),
        );
        let slug = copied["slug"].as_str().unwrap().to_owned();
        let first = value_of(
            &s,
            &format!("return crtalo.styles.open({{slug: '{slug}'}})"),
        );
        let again = value_of(
            &s,
            &format!("return crtalo.styles.open({{slug: '{slug}'}})"),
        );
        assert_eq!(
            first["id"], copied["id"],
            "{engine}: the open drawing is the one made"
        );
        assert_eq!(again["id"], first["id"], "{engine}: no duplicate drawing");
        assert_eq!(first["slug"], slug.as_str(), "{engine}");
        let unknown = failed(&s, "return crtalo.styles.open({slug: 'nope'})");
        assert!(unknown.contains("No style 'nope'"), "{engine}: {unknown}");
    });
}

#[test]
fn styles_create_and_open_are_refused_inside_a_drawing_run() {
    let folder = styles::test_folder("service-board-refused");
    let s = service_in(&folder.dir.join("service"));
    on_each_engine(|engine| {
        let opened = value_of(
            &s,
            "return crtalo.open({title: 'Refused', size: [800, 600]})",
        );
        let (id, revision) = (opened["id"].clone(), opened["revision"].clone());
        for code in [
            "return crtalo.styles.create({name: 'Refused'})",
            "return crtalo.styles.open({slug: 'refused'})",
        ] {
            let (refused, error) =
                script(&s, json!({"id": id, "revision": revision, "code": code}));
            assert!(error, "{engine}: {code} should be refused: {refused}");
            assert!(
                refused.to_string().contains("without id"),
                "{engine}: {refused}"
            );
        }
        assert!(
            styles::list().iter().all(|style| style.slug != "refused"),
            "{engine}: a refused create makes no style"
        );
    });
}

#[test]
fn the_default_style_is_read_with_no_argument_and_set_on_both_engines() {
    let folder = styles::test_folder("service-default");
    let s = service_in(&folder.dir.join("service"));
    styles::create("Blueprint", None).unwrap();
    styles::compile("blueprint").unwrap();
    assert_eq!(styles::default_slug(), "default");
    on_each_engine(|engine| {
        let set = value_of(&s, "return crtalo.styles.set_default({slug: 'blueprint'})");
        assert_eq!(
            set,
            json!({"default": "blueprint", "name": "Blueprint"}),
            "{engine}"
        );
        let current = value_of(&s, "return crtalo.style()");
        assert_eq!(current["slug"], "blueprint", "{engine}: {current}");
        assert_eq!(current["name"], "Blueprint", "{engine}");
        assert_eq!(current["is_default"], json!(true), "{engine}");
        let by_object = value_of(&s, "return crtalo.style({}).slug");
        assert_eq!(by_object, "blueprint", "{engine}");
        let explicit = value_of(&s, "return crtalo.style('default')");
        assert_eq!(explicit["is_default"], json!(false), "{engine}: {explicit}");
        let listed = value_of(&s, "return crtalo.styles.list()");
        assert_eq!(listed["default"], "blueprint", "{engine}: {listed}");
        let flags: Vec<Value> = listed["styles"]
            .as_array()
            .unwrap()
            .iter()
            .map(|style| style["is_default"].clone())
            .collect();
        assert_eq!(flags, vec![json!(false), json!(true)], "{engine}");
        let unknown = failed(&s, "return crtalo.styles.set_default({slug: 'nope'})");
        assert!(
            unknown.contains("No style 'nope'. Styles: default, blueprint"),
            "{engine}: {unknown}"
        );
        let no_slug = failed(&s, "return crtalo.styles.set_default({})");
        assert!(
            no_slug.contains("crtalo.styles.set_default takes {slug}"),
            "{engine}: {no_slug}"
        );
        let reset = value_of(&s, "return crtalo.styles.set_default({slug: 'default'})");
        assert_eq!(
            reset,
            json!({"default": "default", "name": "Default"}),
            "{engine}"
        );
        assert_eq!(
            value_of(&s, "return crtalo.style().slug"),
            "default",
            "{engine}"
        );
    });
    assert_eq!(
        styles::default_slug(),
        "default",
        "the run left the default as it found it"
    );
}

#[test]
fn set_default_is_refused_in_a_drawing_run_and_changes_nothing() {
    let folder = styles::test_folder("service-set-default-drawing");
    let s = service_in(&folder.dir.join("service"));
    styles::create("Blueprint", None).unwrap();
    on_each_engine(|engine| {
        let opened = value_of(
            &s,
            "return crtalo.open({title: 'Defaults', size: [800, 600]})",
        );
        let (id, revision) = (opened["id"].clone(), opened["revision"].clone());
        let (refused, error) = script(
            &s,
            json!({"id": id, "revision": revision, "code": "return crtalo.styles.set_default({slug: 'blueprint'})"}),
        );
        assert!(error, "{engine}: {refused}");
        assert!(
            refused.to_string().contains("without id"),
            "{engine}: {refused}"
        );
    });
    assert_eq!(styles::default_slug(), "default");
}

#[test]
fn an_uncompiled_default_is_refused_and_a_deleted_style_md_falls_back_on_both_engines() {
    let folder = styles::test_folder("service-default-compiled");
    let s = service_in(&folder.dir.join("service"));
    styles::create("Ink", None).unwrap();
    on_each_engine(|engine| {
        let refused = failed(&s, "return crtalo.styles.set_default({slug: 'ink'})");
        assert!(
            refused.contains("Ink isn't compiled yet. Save & compile its board first."),
            "{engine}: {refused}"
        );
        styles::compile("ink").unwrap();
        value_of(&s, "return crtalo.styles.set_default({slug: 'ink'})");
        assert_eq!(
            value_of(&s, "return crtalo.style().slug"),
            "ink",
            "{engine}"
        );
        // A style.md deleted by hand: the stored default falls back, so crtalo.style() still answers.
        std::fs::remove_file(styles::folder_of("ink").join("style.md")).unwrap();
        let fallback = value_of(&s, "return crtalo.style()");
        assert_eq!(fallback["slug"], "default", "{engine}: {fallback}");
        assert_eq!(fallback["is_default"], json!(true), "{engine}: {fallback}");
    });
    assert_eq!(styles::default_slug(), "default");
}
