//! Service-level tests of the script-only surface, through the MCP entry point (`tool_call`), the way
//! a client reaches the service: the one listed tool, refusals by name, service-level runs, the
//! crtalo.* functions, their refusal inside a drawing run, and the fail-closed off value. Both engines
//! run the lifecycle flow (`script::force_engine`), so the TypeScript and the Rust engine are held
//! to the same answers.
use super::super::Service;
use crate::canvas_api::{Profile, script};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, atomic::AtomicUsize};
use uuid::Uuid;

/// Whether any export file was written anywhere under `dir`.
fn any_export_under(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let path = entry.path();
        if path.is_dir() {
            any_export_under(&path)
        } else {
            entry.file_name().to_string_lossy().starts_with("export-")
        }
    })
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "crtalo-service-run-{name}-{}",
        Uuid::new_v4().simple()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn service_in(root: &Path) -> Service {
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

/// One MCP `tools/call` through the service, the reply as sent.
fn call(s: &Service, name: &str, arguments: Value) -> Value {
    super::super::tool_call(
        s,
        &json!({"name": name, "arguments": arguments}),
        "service-run-test",
    )
}

/// The JSON a tool reply carries in its text.
fn text_of(reply: &Value) -> Value {
    let text = reply["content"][0]["text"].as_str().unwrap_or("null");
    serde_json::from_str(text).unwrap_or_else(|_| json!(text))
}

/// A script call's answer body (the JSON in its text), and whether the reply was an error. The
/// TypeScript workers are one pool shared by every test in the binary, so a call refused only because
/// all of them are busy is asked again (a refusal changes nothing), for up to a minute.
fn script(s: &Service, arguments: Value) -> (Value, bool) {
    let started = std::time::Instant::now();
    loop {
        let reply = call(s, "script", arguments.clone());
        let body = text_of(&reply);
        if body.to_string().contains("script workers are busy")
            && started.elapsed() < std::time::Duration::from_secs(60)
        {
            std::thread::sleep(std::time::Duration::from_millis(20));
            continue;
        }
        return (body, reply["isError"] == true);
    }
}

/// The value a successful service-level script returned; panics with the answer otherwise.
fn value_of(s: &Service, code: &str) -> Value {
    let (answer, error) = script(s, json!({ "code": code }));
    assert!(!error && answer["ok"] == true, "{code}: {answer}");
    answer["value"].clone()
}

/// Runs `body` once on each engine, with scripting on, restoring the defaults after.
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
fn the_script_only_surface_lists_one_tool_for_every_server_and_refuses_each_other_name() {
    let root = scratch("one-tool");
    let s = service_in(&root);
    for profile in [Profile::Headless, Profile::Editor, Profile::Live] {
        let names: Vec<String> = crate::canvas_api::tools(profile)
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(names, ["script"], "{profile:?}");
    }
    // Scripting off changes nothing about the list: it still lists script, and calls fail closed.
    script::force_enabled(Some(false));
    assert_eq!(crate::canvas_api::tools(Profile::Headless).len(), 1);
    script::force_enabled(None);
    // Every other name is refused in the service, cached lists included, and names its JavaScript form.
    for (name, expected) in [
        ("draw", "canvas.draw(args)"),
        ("get_state", "canvas.get_state(args)"),
        ("canvas_open", "crtalo.open(args)"),
        ("export", "crtalo.export(args)"),
        ("get_drawing", "crtalo.job(args)"),
        ("tool_reference", "canvas.tool_reference(args)"),
        ("canvas_apply_patch", "canvas.apply_patch(args)"),
    ] {
        let reply = call(&s, name, json!({}));
        assert_eq!(reply["isError"], true, "{name}: {reply}");
        let text = reply["content"][0]["text"].as_str().unwrap();
        assert!(
            text.starts_with("Crtalo is script-only: call script"),
            "{name}: {text}"
        );
        assert!(text.contains(expected), "{name} names {expected}: {text}");
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_disabled_script_fails_closed_and_names_the_off_value() {
    let root = scratch("off");
    let s = service_in(&root);
    script::force_enabled(Some(false));
    let reply = call(&s, "script", json!({"code": "return 1"}));
    assert_eq!(reply["isError"], true, "{reply}");
    assert!(reply.to_string().contains("CRTALO_SCRIPT"), "{reply}");
    // The direct tools are not offered instead: a drawing call is still refused by name.
    let direct = call(&s, "draw", json!({"id": "x", "revision": 0}));
    assert!(direct.to_string().contains("script-only"), "{direct}");
    script::force_enabled(None);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_service_level_run_answers_its_value_and_no_revision_on_both_engines() {
    let root = scratch("service-run");
    let s = service_in(&root);
    on_each_engine(|engine| {
        let (answer, error) = script(
            &s,
            json!({"code": "return [typeof crtalo.open, typeof crtalo.preview.apply, typeof layout.row, typeof canvas, typeof memory, layout.row({count: 2, size: [10, 10], gap: 5}).length]"}),
        );
        assert!(!error, "{engine}: {answer}");
        assert_eq!(answer["ok"], true, "{engine}: {answer}");
        assert_eq!(
            answer["value"],
            json!([
                "function",
                "function",
                "function",
                "undefined",
                "undefined",
                2
            ]),
            "{engine}"
        );
        assert!(answer.get("revision").is_none(), "no revision: {answer}");
        assert_eq!(answer["engine_info"]["name"], engine, "{answer}");
        assert!(answer["engine_info"]["duration_ms"].is_number(), "{answer}");
    });
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_service_level_run_takes_code_only_and_names_what_needs_a_drawing() {
    let root = scratch("service-args");
    let s = service_in(&root);
    script::force_enabled(Some(true));
    for arguments in [
        json!({"code": "return 1", "on_error": "keep"}),
        json!({"code": "return 1", "revision": 3}),
        json!({"code": "return 1", "preview": true}),
        json!({"code": "return 1", "library": "const x = 1"}),
    ] {
        let reply = call(&s, "script", arguments.clone());
        assert_eq!(reply["isError"], true, "{arguments}: {reply}");
        assert!(
            reply.to_string().contains("needs a drawing"),
            "{arguments}: {reply}"
        );
    }
    let (answer, error) = script(&s, json!({}));
    assert!(
        error && answer.to_string().contains("code is required"),
        "{answer}"
    );
    script::force_enabled(None);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_open_edit_finish_export_flow_runs_through_script_alone_on_both_engines() {
    let root = scratch("flow");
    let s = service_in(&root);
    on_each_engine(|engine| {
        // Open: a service-level run returns the new drawing's id and revision.
        let opened = value_of(&s, "return crtalo.open({title: 'Flow', mode: 'diagram'})");
        let id = opened["id"].as_str().expect("an id").to_owned();
        let revision = opened["revision"].clone();
        assert!(revision.is_number(), "{engine}: {opened}");

        // Edit and finish: one drawing run, against that id and its revision.
        let (edit, error) = script(
            &s,
            json!({
                "id": id,
                "revision": revision,
                "code": "canvas.shapes({shapes:[{id:'a', kind:'rect', at:[40,40], box:[160,70], label:'Start'}]}); return canvas.finish({summary:'one box'})",
                "on_error": "rollback"
            }),
        );
        assert!(!error && edit["ok"] == true, "{engine}: {edit}");
        let revised = edit["revision"].clone();
        assert!(
            revised.as_u64() > revision.as_u64(),
            "{engine}: the edit moves the revision"
        );

        // The drawing's job record, read through crtalo.job. The export itself renders in a child of the
        // real binary, which this unit-test binary is not, so the export is checked end to end in
        // tests/script_surface.rs; here its refusal in a drawing run is what matters (below).
        let status = value_of(&s, &format!("return crtalo.job({})", json!({"job_id": id})));
        assert_eq!(status["id"], id, "{engine}: {status}");

        // List finds the drawing by its title, read-only.
        let listed = value_of(&s, "return crtalo.list({query: 'Flow'})");
        assert!(listed.to_string().contains(&id), "{engine}: {listed}");
    });
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn outside_effects_are_refused_inside_a_drawing_run_and_read_only_functions_are_not() {
    let root = scratch("refusal");
    let s = service_in(&root);
    on_each_engine(|engine| {
        let opened = value_of(&s, "return crtalo.open({title: 'Refusal'})");
        let id = opened["id"].as_str().unwrap().to_owned();
        let revision = opened["revision"].clone();
        // Rolled back, so the drawing's revision does not move between the refusals.
        for (code, name) in [
            (
                format!(
                    "return crtalo.export({})",
                    json!({"id": id, "format": "svg"})
                ),
                "export",
            ),
            ("return crtalo.open({title: 'Nested'})".to_owned(), "open"),
            (
                format!(
                    "return crtalo.preview.discard({})",
                    json!({"id": id, "preview_token": "t"})
                ),
                "preview.discard",
            ),
        ] {
            let (answer, error) = script(
                &s,
                json!({"id": id, "revision": revision, "code": code, "on_error": "rollback"}),
            );
            assert!(error || answer["ok"] == false, "{engine} {name}: {answer}");
            let text = answer.to_string();
            assert!(
                text.contains("own script call without id"),
                "{engine} {name}: {text}"
            );
        }
        // The drawing did not move, and nothing was exported.
        let (answer, _) = script(
            &s,
            json!({"id": id, "revision": revision, "code": "return crtalo.list({query: 'Refusal'})"}),
        );
        assert_eq!(answer["ok"], true, "{engine}: {answer}");
        assert!(
            answer["value"].to_string().contains(&id),
            "{engine}: {answer}"
        );
        assert!(
            !any_export_under(&root),
            "{engine}: nothing exported in a drawing run"
        );
    });
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_program_with_no_drawing_reads_a_skill_file_through_crtalo_skill() {
    let root = scratch("skill");
    let s = service_in(&root);
    on_each_engine(|engine| {
        let text = value_of(&s, "return crtalo.skill('hand-drawing.md').text");
        assert!(text.as_str().unwrap().len() > 100, "{engine}");
        let refused = value_of(
            &s,
            "try { crtalo.skill('../Cargo.toml'); return 'read' } catch (e) { return e.message }",
        );
        assert!(
            refused.as_str().unwrap().contains("Available"),
            "{engine}: {refused}"
        );
    });
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_program_reads_an_oversized_skill_file_in_pages_and_a_section_on_both_engines() {
    let root = scratch("skill-pages");
    let s = service_in(&root);
    on_each_engine(|engine| {
        let walked = value_of(
            &s,
            "const first = crtalo.skill({file: 'scripting.md'});
             let page = first, pages = 0, expected = 0, chained = true;
             while (true) {
               pages += 1;
               if (page.offset !== expected || page.text.length === 0) chained = false;
               if (page.next_offset === null) break;
               expected = page.next_offset;
               page = crtalo.skill({file: 'scripting.md', offset: expected});
             }
             return {pages, chained, paged: first.paged, same_end: page.end === first.file_bytes};",
        );
        assert!(walked["pages"].as_u64().unwrap() >= 2, "{engine}: {walked}");
        assert_eq!(walked["chained"], true, "{engine}: {walked}");
        assert_eq!(walked["paged"], true, "{engine}: {walked}");
        assert_eq!(walked["same_end"], true, "{engine}: {walked}");
        let section = value_of(
            &s,
            "return crtalo.skill({file: 'scripting.md', section: 'Recipes'}).section",
        );
        assert_eq!(section, json!({"title": "Recipes", "level": 2}), "{engine}");
        let past = value_of(
            &s,
            "try { crtalo.skill({file: 'scripting.md', offset: 99999999}); return 'read' } catch (e) { return e.message }",
        );
        assert!(
            past.as_str().unwrap().contains("past the end"),
            "{engine}: {past}"
        );
    });
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_capabilities_list_the_javascript_functions_not_the_old_tools() {
    let caps =
        crate::canvas_api::registry::capabilities(Profile::Headless, crate::canvas_api::Mode::Draw);
    assert_eq!(caps["mcp"]["profile"], "script", "{caps}");
    assert_eq!(caps["mcp"]["tools"], json!(["script"]), "{caps}");
    assert!(caps["mcp"].get("full_tools").is_none(), "{caps}");
    let functions = &caps["script"]["functions"];
    assert!(
        functions["crtalo"]
            .as_array()
            .unwrap()
            .contains(&json!("open")),
        "{caps}"
    );
    assert!(
        functions["canvas"]
            .as_array()
            .unwrap()
            .contains(&json!("shapes")),
        "{caps}"
    );
    assert!(
        functions["canvas"]
            .as_array()
            .unwrap()
            .contains(&json!("finish")),
        "{caps}"
    );
    assert!(
        functions["layout"]
            .as_array()
            .unwrap()
            .contains(&json!("row")),
        "{caps}"
    );
}

#[test]
fn after_a_stale_revision_reads_still_run_and_writes_and_saves_are_refused() {
    let root = scratch("stale");
    let s = service_in(&root);
    on_each_engine(|engine| {
        let opened = value_of(&s, "return crtalo.open({title: 'Stale'})");
        let id = opened["id"].as_str().unwrap().to_owned();
        let first = opened["revision"].clone();
        let (edited, error) = script(
            &s,
            json!({"id": id, "revision": first, "code": "canvas.shapes({shapes:[{id:'a', kind:'rect', at:[0,0], box:[50,40], label:'One'}]}); return 1"}),
        );
        assert!(!error && edited["ok"] == true, "{engine}: {edited}");
        let current = edited["revision"].clone();
        assert!(current.as_u64() > first.as_u64(), "{engine}");

        // A stale revision: the program reads the current drawing, and says so.
        let (read, error) = script(
            &s,
            json!({"id": id, "revision": first, "code": "return [canvas.element('a').label, canvas.ids()]"}),
        );
        assert!(!error && read["ok"] == true, "{engine}: {read}");
        assert_eq!(read["read_only"], true, "{engine}: {read}");
        assert_eq!(read["value"][0], "One", "{engine}: {read}");
        assert_eq!(
            read["revision"], current,
            "{engine}: the answer names the current revision"
        );

        // A write under a stale revision is refused, and the drawing does not move.
        let (wrote, _) = script(
            &s,
            json!({"id": id, "revision": first, "code": "canvas.shapes({shapes:[{id:'z', kind:'rect', at:[0,0], box:[10,10]}]}); return 1", "on_error": "rollback"}),
        );
        assert_eq!(wrote["ok"], false, "{engine}: {wrote}");
        assert!(
            wrote.to_string().contains("only reads the drawing"),
            "{engine}: {wrote}"
        );

        // Memory a read-only program sets is not saved: a current program does not see it.
        let (_, _) = script(
            &s,
            json!({"id": id, "revision": first, "code": "memory.set('ro', 7); return 1", "on_error": "rollback"}),
        );
        let (check, error) = script(
            &s,
            json!({"id": id, "revision": current, "code": "return [memory.get('ro'), canvas.ids()]", "on_error": "rollback"}),
        );
        assert!(!error && check["ok"] == true, "{engine}: {check}");
        assert_eq!(check["value"][0], json!(null), "{engine}: {check}");
        assert_eq!(
            check["value"][1],
            json!(["a"]),
            "{engine}: the refused write left no element: {check}"
        );

        // A preview under a stale revision is a change, so it is refused outright.
        let (preview, error) = script(
            &s,
            json!({"id": id, "revision": first, "preview": true, "code": "return 1", "on_error": "rollback"}),
        );
        assert!(error || preview["ok"] == false, "{engine}: {preview}");
        assert!(
            preview.to_string().contains("preview is a change"),
            "{engine}: {preview}"
        );

        // A missing revision is still refused: a program names the revision it read.
        let (missing, error) = script(&s, json!({"id": id, "code": "return 1"}));
        assert!(
            error && missing.to_string().contains("revision is required"),
            "{engine}: {missing}"
        );
    });
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_service_level_run_takes_its_own_limit_and_refuses_a_background_job_on_both_engines() {
    // timeout_ms applies to service-level runs as well as drawing runs (script_limits.rs).
    let root = scratch("service-limits");
    let s = service_in(&root);
    on_each_engine(|engine| {
        let (answer, error) = script(&s, json!({"code": "while (true) {}", "timeout_ms": 300}));
        assert!(error, "{engine}: {answer}");
        assert_eq!(
            answer["error"]["kind"], "TimeoutExceeded",
            "{engine}: {answer}"
        );
        assert_eq!(
            answer["engine_info"]["timeout_ms"], 300,
            "{engine}: {answer}"
        );

        let (refused, error) = script(&s, json!({"code": "return 1", "timeout_ms": 120001}));
        assert!(error, "{engine}: {refused}");
        assert!(
            refused.to_string().contains("from 1 to 120000"),
            "{engine}: {refused}"
        );

        // A background job is a drawing's job record, so a service-level run cannot start one.
        let (refused, error) = script(&s, json!({"code": "return 1", "background": true}));
        assert!(error, "{engine}: {refused}");
        assert!(
            refused.to_string().contains("needs a drawing id"),
            "{engine}: {refused}"
        );
    });
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_background_job_is_started_and_polled_from_a_service_level_script_alone() {
    // The script-only agent's loop: start a job with a drawing run (background: true), then poll it from
    // a service-level run with crtalo.wait, which answers the job's record once it has finished.
    let root = scratch("service-poll");
    let s = service_in(&root);
    on_each_engine(|engine| {
        let opened = value_of(&s, "return crtalo.open({title: 'Poll', mode: 'diagram'})");
        let id = opened["id"].as_str().expect("an id").to_owned();
        let revision = opened["revision"].clone();

        let (started, error) = script(
            &s,
            json!({
                "id": id,
                "revision": revision,
                "background": true,
                "code": "for (let i = 0; i < 20; i++) { canvas.shapes({shapes: [{id: 'p' + i, kind: 'rect', at: [i * 40, 0], box: [30, 20]}]}); } return 42"
            }),
        );
        assert!(
            !error && started["status"] == "running",
            "{engine}: {started}"
        );
        assert_eq!(started["job"], json!(id), "{engine}: {started}");

        let polled = value_of(
            &s,
            &format!(
                "for (let i = 0; i < 30; i++) {{ const job = crtalo.wait({{id: '{id}', seconds: 2}}); if (job.status !== 'running') return job; }} return {{status: 'still running'}};"
            ),
        );
        assert_eq!(polled["status"], "succeeded", "{engine}: {polled}");
        assert_eq!(polled["result"]["value"], 42, "{engine}: {polled}");
        assert!(
            polled["result"]["revision"].as_u64() > revision.as_u64(),
            "{engine}: the job's edits were saved: {polled}"
        );
        let read = value_of(&s, &format!("return crtalo.job({{job_id: '{id}'}}).status"));
        assert_eq!(
            read, "succeeded",
            "{engine}: crtalo.job reads the same record"
        );
    });
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_failed_service_run_reports_its_outside_effects_and_never_claims_they_rolled_back() {
    let root = scratch("effects");
    let s = service_in(&root);
    on_each_engine(|engine| {
        let folder = crate::test_folders::visible_root("effects-project")
            .join(format!("{engine}-{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&folder).unwrap();
        let code = format!(
            "const a = crtalo.open({{title: 'Effect A', folder: {}}}); const b = crtalo.open({{title: 'Effect B', folder: {}}}); return [a.id, b.id];",
            json!(folder.to_str().unwrap()),
            json!(folder.to_str().unwrap())
        );
        let (answer, error) = script(&s, json!({"code": code}));
        assert!(!error && answer["ok"] == true, "{engine}: {answer}");
        let effects = answer["effects"].as_array().expect("effects on success");
        assert_eq!(effects.len(), 2, "{engine}: {answer}");
        assert_eq!(effects[0]["name"], "open", "{engine}: {answer}");
        let a = effects[0]["result"]["id"].as_str().unwrap().to_owned();
        let b = effects[1]["result"]["id"].as_str().unwrap().to_owned();
        assert!(
            a.len() == 32 && b.len() == 32 && a != b,
            "{engine}: {answer}"
        );

        let failed_code = format!(
            "const s = crtalo.open({{title: 'Still here', folder: {}}}); null.x;",
            json!(folder.to_str().unwrap())
        );
        let (failed, error) = script(&s, json!({"code": failed_code}));
        assert!(error && failed["ok"] == false, "{engine}: {failed}");
        assert_eq!(failed["rolled_back"], false, "{engine}: {failed}");
        let effects = failed["effects"].as_array().expect("effects on failure");
        assert_eq!(effects.len(), 1, "{engine}: {failed}");
        assert_eq!(effects[0]["name"], "open", "{engine}: {failed}");
        let id = effects[0]["result"]["id"].as_str().unwrap();
        assert_eq!(id.len(), 32, "{engine}: {failed}");
        let say = failed["say"].as_str().unwrap_or("");
        assert!(
            say.contains("already happened") && say.contains("Reuse"),
            "{engine}: {failed}"
        );
        // The drawing really exists and is listed, so the agent can reuse it.
        let listed = value_of(&s, "return crtalo.list({query: 'Still here'})");
        assert!(listed.to_string().contains(id), "{engine}: {listed}");
        let _ = fs::remove_dir_all(&folder);
    });
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn help_progress_reference_hints_and_missing_open_folders_answer_clearly() {
    let root = scratch("ergonomics");
    let s = service_in(&root);
    on_each_engine(|engine| {
        // crtalo.help works in a service-level run and describes drawing and crtalo functions.
        let list = value_of(&s, "return crtalo.help()");
        assert!(
            list.as_array().is_some_and(|a| !a.is_empty()),
            "{engine}: {list}"
        );
        let shapes = value_of(&s, "return crtalo.help('shapes')");
        assert_eq!(shapes["name"], "shapes", "{engine}: {shapes}");
        let wait = value_of(&s, "return crtalo.help('crtalo.wait')");
        assert_eq!(wait["name"], "crtalo.wait", "{engine}: {wait}");
        // progress is a no-op outside a background job, and still validates its shape.
        let noop = value_of(&s, "return crtalo.progress({note: 'nope', look: false})");
        assert_eq!(noop["ok"], true, "{engine}: {noop}");
        assert_eq!(noop["progress"], false, "{engine}: {noop}");

        for identifier in ["tools", "script", "canvas"] {
            let (answer, _) = script(&s, json!({"code": format!("return {identifier}")}));
            let message = answer["error"]["message"].as_str().unwrap_or("");
            assert!(
                message.contains("a program cannot call the script tool or tools.*; pass id and revision as tool arguments to run against a drawing; canvas.* exists only in a drawing run"),
                "{engine} {identifier}: {answer}"
            );
        }

        let missing = root.join("not-created-yet");
        let (answer, _) = script(
            &s,
            json!({"code": format!("return crtalo.open({{title: 'Missing', folder: {}}})", json!(missing.to_str().unwrap()))}),
        );
        let message = answer["error"]["message"].as_str().unwrap_or("");
        assert!(
            message.contains("does not exist") && message.contains("create it first"),
            "{engine}: {answer}"
        );
        assert!(
            !missing.exists(),
            "{engine}: nothing was created for a missing folder"
        );
    });
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_read_only_run_that_fails_says_nothing_was_kept() {
    let root = scratch("read-only-fail");
    let s = service_in(&root);
    on_each_engine(|engine| {
        let opened = value_of(&s, "return crtalo.open({title: 'ReadOnlyFail'})");
        let id = opened["id"].as_str().unwrap().to_owned();
        let first = opened["revision"].clone();
        let (edited, error) = script(
            &s,
            json!({"id": id, "revision": first, "code": "canvas.shapes({shapes:[{id:'a', kind:'rect', at:[0,0], box:[50,40]}]}); return 1"}),
        );
        assert!(!error && edited["ok"] == true, "{engine}: {edited}");
        let current = edited["revision"].clone();
        let (failed, error) = script(
            &s,
            json!({"id": id, "revision": first, "code": "canvas.shapes({shapes:[{id:'b', kind:'rect', at:[60,60], box:[50,40]}]}); throw new Error('ro boom')", "on_error": "keep"}),
        );
        assert!(error && failed["ok"] == false, "{engine}: {failed}");
        assert_eq!(failed["rolled_back"], true, "{engine}: {failed}");
        assert_ne!(
            failed["kept"], true,
            "{engine}: a read-only run kept nothing: {failed}"
        );
        assert_eq!(failed["saved"], false, "{engine}: {failed}");
        assert_eq!(failed["revision"], current, "{engine}: {failed}");
    });
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_script_finish_applies_the_saved_checklist_gate_on_both_engines() {
    // canvas.finish inside a program is the same finish as the tool's: the checklist it saved
    // refuses it with spec_failed until the checks pass (finish_warnings in script_spec.rs).
    let root = scratch("finish-gate");
    let s = service_in(&root);
    on_each_engine(|engine| {
        let opened = value_of(&s, "return crtalo.open({title: 'Gate', mode: 'diagram'})");
        let id = opened["id"].as_str().expect("an id").to_owned();
        let revision = opened["revision"].clone();

        let (first, error) = script(
            &s,
            json!({
                "id": id,
                "revision": revision,
                "on_error": "rollback",
                "code": "canvas.shapes({shapes:[{id:'a', kind:'rect', at:[40,40], box:[160,70], label:'Start'}]}); canvas.spec.set({checks:[{check:'ids_exist', ids:['missing']}]}); return canvas.finish({summary:'gated'})"
            }),
        );
        assert!(!error && first["ok"] == true, "{engine}: {first}");
        assert_eq!(first["value"]["finished"], false, "{engine}: {first}");
        assert!(
            first["value"].to_string().contains("spec_failed"),
            "{engine}: {first}"
        );

        let (second, error) = script(
            &s,
            json!({
                "id": id,
                "revision": first["revision"].clone(),
                "on_error": "rollback",
                "code": "canvas.spec.set({checks:[{check:'ids_exist', ids:['a']}]}); return canvas.finish({summary:'gated'})"
            }),
        );
        assert!(!error && second["ok"] == true, "{engine}: {second}");
        assert!(
            !second["value"].to_string().contains("spec_failed"),
            "{engine}: the passing checklist still gates: {second}"
        );
    });
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn connector_flow_runs_through_shapes_revise_and_query_on_both_engines() {
    let root = scratch("flow-api");
    let s = service_in(&root);
    on_each_engine(|engine| {
        let opened = value_of(
            &s,
            "return crtalo.open({title: 'Flow API', mode: 'diagram'})",
        );
        let id = opened["id"].as_str().expect("an id").to_owned();
        let revision = opened["revision"].clone();
        let code = r#"
            canvas.shapes({
              shapes: [
                { id: 'a', kind: 'rect', at: [40, 40], box: [120, 60], label: 'A' },
                { id: 'b', kind: 'rect', at: [240, 40], box: [120, 60], label: 'B' },
                { id: 'c', kind: 'rect', at: [440, 40], box: [120, 60], label: 'C' }
              ],
              arrows: [
                { id: 'f1', from: 'a', to: 'b', flow: true },
                { id: 'f2', from: 'b', to: 'c', flow: { look: 'comet', speed: 120, spacing: 40, direction: 'both', color: '$accent', size: 3, scenes: ['s2'], delay: 0.5 } },
                { id: 'plain', from: 'a', to: 'c', flow: false }
              ]
            });
            canvas.scenes({ set: [{ id: 's2', at: [0, 0], box: [700, 300], label: 'Part 2' }] });
            return canvas.query({ kind: 'arrow', projection: 'brief' });
        "#;
        let (answer, error) = script(
            &s,
            json!({"id": id, "revision": revision, "code": code, "on_error": "rollback"}),
        );
        assert!(!error && answer["ok"] == true, "{engine}: {answer}");
        let arrows = answer["value"].as_array().expect("arrow list");
        let find = |id: &str| {
            arrows
                .iter()
                .find(|e| e["id"].as_str() == Some(id))
                .unwrap_or_else(|| panic!("{engine}: no {id} in {answer}"))
        };
        let f1 = &find("f1")["flow"];
        assert_eq!(
            (
                f1["look"].as_str().unwrap_or("dots"),
                f1["speed"].as_f64().unwrap(),
                f1["spacing"].as_f64().unwrap(),
                f1["direction"].as_str().unwrap_or("forward"),
                f1.get("delay"),
            ),
            ("dots", 90.0, 36.0, "forward", None),
            "{engine}: {answer}"
        );
        assert!(
            (f1["size"].as_f64().unwrap() - 2.2).abs() < 1e-4,
            "{engine}: {answer}"
        );
        let f2 = &find("f2")["flow"];
        assert_eq!(f2["look"], "comet", "{engine}: {f2}");
        assert_eq!(f2["speed"], 120.0, "{engine}: {f2}");
        assert_eq!(f2["spacing"], 40.0, "{engine}: {f2}");
        assert_eq!(f2["direction"], "both", "{engine}: {f2}");
        assert_eq!(f2["color"], "$accent", "{engine}: {f2}");
        assert_eq!(f2["size"], 3.0, "{engine}: {f2}");
        assert_eq!(f2["scenes"], json!(["s2"]), "{engine}: {f2}");
        assert_eq!(f2["delay"], 0.5, "{engine}: {f2}");
        assert!(find("plain").get("flow").is_none(), "{engine}: {answer}");
        let edited = answer["revision"].clone();

        // Revise sets, changes and clears flow; query has_flow filters and brief reports it.
        let revise = r#"
            const before = canvas.query({ has_flow: true, projection: 'ids' });
            const without = canvas.query({ kind: 'arrow', has_flow: false, projection: 'ids' });
            canvas.revise({ style: [{ ids: ['f1'], flow: { look: 'dashes', direction: 'reverse', speed: 40, spacing: 20, size: 2, color: '#ff0000', delay: 1 } }] });
            const after = canvas.query({ has_flow: true, projection: 'ids' });
            const f1 = canvas.query({ kind: 'arrow', has_flow: true, projection: 'brief' })[0];
            canvas.revise({ style: [{ ids: ['f1'], flow: false }] });
            const cleared = canvas.query({ has_flow: true, projection: 'ids' });
            const full = canvas.get_state({ detail: 'full', ids: ['f2'] });
            const page = canvas.get_state({ query: { has_flow: true }, projection: 'brief' });
            return { before, without, after, f1, cleared, full, page };
        "#;
        let (answer, error) = script(
            &s,
            json!({"id": id, "revision": edited, "code": revise, "on_error": "rollback"}),
        );
        assert!(!error && answer["ok"] == true, "{engine}: {answer}");
        let v = &answer["value"];
        assert_eq!(v["before"], json!(["f1", "f2"]), "{engine}: {answer}");
        assert_eq!(v["without"], json!(["plain"]), "{engine}: {answer}");
        assert_eq!(v["after"], json!(["f1", "f2"]), "{engine}: {answer}");
        assert_eq!(v["cleared"], json!(["f2"]), "{engine}: {answer}");
        assert_eq!(v["f1"]["flow"]["look"], "dashes", "{engine}: {answer}");
        assert_eq!(
            v["f1"]["flow"]["direction"], "reverse",
            "{engine}: {answer}"
        );
        assert_eq!(v["f1"]["flow"]["speed"], 40.0, "{engine}: {answer}");
        assert_eq!(v["f1"]["flow"]["color"], "#ff0000", "{engine}: {answer}");
        let full = v["full"]["full_elements"][0]["style"]["flow"].clone();
        assert_eq!(full["look"], "comet", "{engine}: {answer}");
        assert_eq!(full["scenes"], json!(["s2"]), "{engine}: {answer}");
        let page_ids: Vec<&str> = v["page"]["full_elements"]
            .as_array()
            .expect("page elements")
            .iter()
            .filter_map(|e| e["id"].as_str())
            .collect();
        assert_eq!(page_ids, ["f2"], "{engine}: {answer}");
        assert_eq!(
            v["page"]["full_elements"][0]["flow"]["look"], "comet",
            "{engine}: {answer}"
        );

        // Flow is refused on shapes that are not connectors, and bad flow fields are named.
        let refused = r#"
            let message = '';
            try { canvas.revise({ style: [{ ids: ['a'], flow: true }] }); } catch (e) { message = String(e.message ?? e); }
            let unknown = '';
            try { canvas.shapes({ arrows: [{ from: 'a', to: 'b', flow: { look: 'dots', wat: 1 } }] }); } catch (e) { unknown = String(e.message ?? e); }
            let bad = '';
            try { canvas.shapes({ arrows: [{ from: 'a', to: 'b', flow: { speed: 1 } }] }); } catch (e) { bad = String(e.message ?? e); }
            return { message, unknown, bad };
        "#;
        let (answer, error) = script(
            &s,
            json!({"id": id, "revision": answer["revision"], "code": refused}),
        );
        assert!(!error && answer["ok"] == true, "{engine}: {answer}");
        let text = answer["value"].to_string();
        assert!(text.contains("not a connector"), "{engine}: {text}");
        assert!(
            text.contains("wat") && text.contains("known fields"),
            "{engine}: {text}"
        );
        assert!(
            text.contains("5") && text.contains("1000"),
            "{engine}: {text}"
        );

        // crtalo.export accepts flow only for videos and says so on stills.
        let export_flow = format!(
            r#"
            let png = '';
            try {{ crtalo.export({{ id: '{id}', format: 'png', flow: true }}); }} catch (e) {{ png = String(e.message ?? e); }}
            let svg = '';
            try {{ crtalo.export({{ id: '{id}', format: 'svg', flow: false }}); }} catch (e) {{ svg = String(e.message ?? e); }}
            let pdf = '';
            try {{ crtalo.export({{ id: '{id}', format: 'pdf', flow: true }}); }} catch (e) {{ pdf = String(e.message ?? e); }}
            const off = crtalo.export({{ id: '{id}', format: 'mp4', flow: false, seconds: 2 }});
            return {{ png, svg, pdf, off: off.flow, status: off.status }};
            "#
        );
        let (answer, error) = script(&s, json!({"code": export_flow}));
        assert!(!error && answer["ok"] == true, "{engine}: {answer}");
        for key in ["png", "svg", "pdf"] {
            assert!(
                answer["value"][key]
                    .as_str()
                    .is_some_and(|m| m.contains("flow only moves in videos")),
                "{engine}: {key}: {answer}"
            );
        }
        assert_eq!(answer["value"]["off"], false, "{engine}: {answer}");
        assert_eq!(answer["value"]["status"], "running", "{engine}: {answer}");
    });
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn diagram_source_prints_shapes_and_blocks_read_only_on_both_engines() {
    let root = scratch("diagram-source");
    let s = service_in(&root);
    on_each_engine(|engine| {
        let opened = value_of(
            &s,
            "return crtalo.open({title: 'Diagram source', mode: 'diagram'})",
        );
        let id = opened["id"].as_str().unwrap().to_owned();
        let revision = opened["revision"].as_u64().unwrap();
        let (answer, error) = script(
            &s,
            json!({
                "id": id,
                "revision": revision,
                "code": "canvas.shapes({shapes:[{id:'a',kind:'rect',at:[40,40],box:[120,70],label:'Alpha'},{id:'b',kind:'diamond',at:[260,40],box:[120,70],label:'Beta'}],arrows:[{id:'ab',from:'a',to:'b',label:'goes'}]}); return canvas.ids()",
            }),
        );
        assert!(!error && answer["ok"] == true, "{engine}: {answer}");
        let revision = answer["revision"].as_u64().unwrap();
        let (read, error) = script(
            &s,
            json!({
                "id": id,
                "revision": revision,
                "code": "const shapesMermaid = canvas.diagram_source({ids:['a','b','ab'], lang:'mermaid'}); const shapesD2 = canvas.diagram_source({ids:['a','b','ab'], lang:'d2'}); const one = canvas.diagram_source({element_id:'a', lang:'d2'}); return {shapesMermaid, shapesD2, one, ids: canvas.ids()}",
            }),
        );
        assert!(!error && read["ok"] == true, "{engine}: {read}");
        assert_eq!(
            read["revision"].as_u64(),
            Some(revision),
            "{engine}: a read-only call keeps the revision"
        );
        let value = &read["value"];
        let mermaid = value["shapesMermaid"]["text"].as_str().unwrap();
        assert!(
            mermaid.starts_with("flowchart ")
                && mermaid.contains("Alpha")
                && mermaid.contains("goes"),
            "{engine}: {mermaid}"
        );
        let d2 = value["shapesD2"]["text"].as_str().unwrap();
        assert!(
            d2.contains("direction:") && d2.contains("Alpha") && d2.contains("Beta"),
            "{engine}: {d2}"
        );
        assert!(
            value["one"]["text"].as_str().unwrap().contains("Alpha"),
            "{engine}: {value}"
        );
        assert!(
            value["shapesMermaid"]["warnings"].is_array(),
            "{engine}: {value}"
        );
        assert_eq!(
            value["ids"].as_array().unwrap().len(),
            3,
            "{engine}: {value}"
        );
        // An unknown id is refused and changes nothing.
        let (bad, error) = script(
            &s,
            json!({
                "id": id,
                "revision": revision,
                "code": "return canvas.diagram_source({ids:['missing']})",
                "on_error": "rollback"
            }),
        );
        assert!(error || bad["ok"] == false, "{engine}: {bad}");
    });
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn diagram_blocks_place_edit_query_and_convert_on_both_engines() {
    let root = scratch("diagram-edit");
    let s = service_in(&root);
    on_each_engine(|engine| {
        let opened = value_of(
            &s,
            "return crtalo.open({title: 'Diagram blocks', mode: 'diagram'})",
        );
        let id = opened["id"].as_str().unwrap().to_owned();
        let revision = opened["revision"].as_u64().unwrap();
        let seed = r#"
            const p = canvas.place({ diagram: { lang: 'mermaid', text: 'flowchart LR\n  A[Start] --> B[End]\n' }, at: [40, 120], box: [520, 260], element_id: 'flow' });
            canvas.shapes({ shapes: [{ id: 'note', kind: 'rect', at: [700, 140], box: [140, 70], label: 'Note' }], arrows: [{ id: 'ext', from: 'note', to: { id: 'flow', mark: 'B' } }] });
            return { placed: p.ids, ids: canvas.ids() };
        "#;
        let (answer, error) = script(&s, json!({"id": id, "revision": revision, "code": seed}));
        assert!(!error && answer["ok"] == true, "{engine}: {answer}");
        assert_eq!(
            answer["value"]["placed"],
            json!(["flow"]),
            "{engine}: {answer}"
        );
        let revision = answer["revision"].as_u64().unwrap();

        let edit = r#"
            const edited = canvas.diagram_edit({ element_id: 'flow', text: 'flowchart LR\n  A[Start] --> B[End]\n  B --> C[Done]\n', direction: 'down' });
            const state = canvas.get_state({ detail: 'full', ids: ['flow'] });
            const queried = canvas.query({ kind: 'diagram', projection: 'full' });
            return { edited, diagram: state.full_elements[0].diagram, queried: queried[0].diagram };
        "#;
        let (answer, error) = script(&s, json!({"id": id, "revision": revision, "code": edit}));
        assert!(!error && answer["ok"] == true, "{engine}: {answer}");
        assert_eq!(
            answer["revision"].as_u64(),
            Some(revision + 1),
            "{engine}: one edit is one revision"
        );
        for key in ["diagram", "queried"] {
            let summary = &answer["value"][key];
            assert_eq!(summary["lang"], "mermaid", "{engine}: {summary}");
            assert_eq!(summary["nodes"], 3, "{engine}: {summary}");
            assert_eq!(summary["edges"], 2, "{engine}: {summary}");
            assert!(summary["warnings"].is_array(), "{engine}: {summary}");
        }
        assert_eq!(
            answer["value"]["diagram"]["direction"], "down",
            "{engine}: {answer}"
        );
        let revision = answer["revision"].as_u64().unwrap();

        // Refusals keep the drawing and revision unchanged: removing a bound node names the
        // arrow, a parse error names the reason, and the state stays as it was.
        let refused = r#"
            let bound = '';
            try { canvas.diagram_edit({ element_id: 'flow', text: 'flowchart LR\n  A[Start]\n  C[Done]\n  A --> C\n' }); } catch (e) { bound = String(e.message ?? e); }
            let parse = '';
            try { canvas.diagram_edit({ element_id: 'flow', text: 'gantt\n  title X\n' }); } catch (e) { parse = String(e.message ?? e); }
            return { bound, parse, state: canvas.get_state({ detail: 'full', ids: ['flow'] }).full_elements[0].diagram };
        "#;
        let (answer, error) = script(&s, json!({"id": id, "revision": revision, "code": refused}));
        assert!(!error && answer["ok"] == true, "{engine}: {answer}");
        assert_eq!(
            answer["revision"].as_u64(),
            Some(revision),
            "{engine}: {answer}"
        );
        let bound = answer["value"]["bound"].as_str().unwrap_or("");
        assert!(
            bound.contains("ext") && bound.contains("B"),
            "{engine}: {bound}"
        );
        let parse = answer["value"]["parse"].as_str().unwrap_or("");
        assert!(
            parse.contains("not supported as a block") || parse.contains("line"),
            "{engine}: {parse}"
        );
        assert_eq!(answer["value"]["state"]["nodes"], 3, "{engine}: {answer}");

        // The D2 block and the mermaid keep shorthand both place blocks; node positions edit
        // them, and convert replaces the block with loose shapes in one revision.
        let more = r#"
            const kept = canvas.place({ mermaid: 'flowchart LR\n  A[Start] --> B[End]\n', keep: true, at: [40, 420], element_id: 'kept' });
            const d2 = canvas.place({ diagram: { lang: 'd2', text: 'api -> db: query\ndb: Database\n' }, at: [600, 420], box: [380, 220], element_id: 'd2' });
            const edited = canvas.diagram_edit({ element_id: 'd2', place: { api: [0.2, 0.5] } });
            return { kept: kept.ids, d2: d2.ids, edited, blocks: canvas.query({ kind: 'diagram', projection: 'full' }).map(e => e.diagram) };
        "#;
        let (answer, error) = script(&s, json!({"id": id, "revision": revision, "code": more}));
        assert!(!error && answer["ok"] == true, "{engine}: {answer}");
        assert_eq!(
            answer["value"]["kept"],
            json!(["kept"]),
            "{engine}: {answer}"
        );
        assert_eq!(answer["value"]["d2"], json!(["d2"]), "{engine}: {answer}");
        assert_eq!(
            answer["value"]["edited"]["diagram"]["lang"], "d2",
            "{engine}: {answer}"
        );
        let blocks = answer["value"]["blocks"].as_array().unwrap();
        assert_eq!(blocks.len(), 3, "{engine}: {answer}");
        let d2 = blocks
            .iter()
            .find(|d| d["lang"] == "d2")
            .unwrap_or_else(|| panic!("{engine}: no D2 block in {blocks:?}"));
        assert_eq!(d2["nodes"], 2, "{engine}: {d2}");
        assert_eq!(d2["edges"], 1, "{engine}: {d2}");
        let placed = d2["placed"]["api"].as_array().unwrap();
        assert!(
            (placed[0].as_f64().unwrap() - 0.2).abs() < 1e-6,
            "{engine}: {d2}"
        );
        assert!(
            (placed[1].as_f64().unwrap() - 0.5).abs() < 1e-6,
            "{engine}: {d2}"
        );
        let revision = answer["revision"].as_u64().unwrap();

        let convert = r#"
            const conv = canvas.diagram_edit({ element_id: 'd2', convert: 'shapes' });
            return { conv, diagrams: canvas.query({ kind: 'diagram', projection: 'ids' }), count: canvas.state().canvas.total };
        "#;
        let (answer, error) = script(&s, json!({"id": id, "revision": revision, "code": convert}));
        assert!(!error && answer["ok"] == true, "{engine}: {answer}");
        assert_eq!(
            answer["value"]["conv"]["converted"], "shapes",
            "{engine}: {answer}"
        );
        assert_eq!(
            answer["revision"].as_u64(),
            Some(revision + 1),
            "{engine}: {answer}"
        );
        let remaining = answer["value"]["diagrams"].as_array().unwrap();
        assert_eq!(remaining.len(), 2, "{engine}: {answer}");
        assert!(
            remaining.contains(&json!("flow")) && remaining.contains(&json!("kept")),
            "{engine}: {answer}"
        );
        assert!(
            answer["value"]["count"].as_u64().unwrap() > 3,
            "{engine}: {answer}"
        );
    });
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn headless_narration_refuses_a_fixed_camera_before_checking_the_engine() {
    let root = scratch("narration-fixed-camera");
    let s = service_in(&root);
    on_each_engine(|engine| {
        let opened = value_of(
            &s,
            "return crtalo.open({title: 'Fixed camera narration', mode: 'diagram'})",
        );
        let id = opened["id"].as_str().expect("drawing id").to_owned();
        let revision = opened["revision"].clone();
        let (edit, error) = script(
            &s,
            json!({
                "id": id,
                "revision": revision,
                "code": "canvas.shapes({shapes:[{id:'a',kind:'rect',at:[50,50],box:[180,100],label:'One'}]}); canvas.scenes({set:[{id:'s1',at:[0,0],box:[320,220],label:'One',show_for:3.0,narration:'Words for the fixed camera.'}]}); return canvas.ids()",
            }),
        );
        assert!(!error && edit["ok"] == true, "{engine}: {edit}");
        let refused = value_of(
            &s,
            &format!(
                "try {{ crtalo.export({{ id: '{id}', format: 'mp4', camera: 'fixed', narration: true }}); return 'ok' }} catch (e) {{ return String(e.message ?? e) }}"
            ),
        );
        let text = refused.as_str().unwrap_or_default();
        assert!(
            text.contains("Narration needs the camera on the scenes")
                && text.contains("Choose camera Scenes"),
            "{engine}: {refused}"
        );
        assert!(
            !text.contains("Voice is off"),
            "{engine}: the fixed camera is refused before the engine check: {refused}"
        );
    });
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn voices_and_narration_plan_are_service_functions_on_both_engines() {
    let root = scratch("narration-api");
    let s = service_in(&root);
    on_each_engine(|engine| {
        let opened = value_of(
            &s,
            "return crtalo.open({title: 'Narrated plan', mode: 'diagram'})",
        );
        let id = opened["id"].as_str().expect("drawing id").to_owned();
        let revision = opened["revision"].clone();
        let (edit, error) = script(
            &s,
            json!({
                "id": id,
                "revision": revision,
                "code": "canvas.shapes({shapes:[{id:'a',kind:'rect',at:[50,50],box:[180,100],label:'One'}]}); canvas.scenes({set:[{id:'s1',at:[0,0],box:[320,220],label:'One',show_for:3.0,narration:'Hello there.'},{id:'s2',at:[480,0],box:[320,220],label:'Two',show_for:3.0,transition:'cut',narration:'Goodbye now.'}]}); return canvas.ids()",
            }),
        );
        assert!(!error && edit["ok"] == true, "{engine}: {edit}");

        let plan = value_of(
            &s,
            &format!("return crtalo.narration_plan({{ id: '{id}' }})"),
        );
        assert_eq!(plan["count"], 2, "{engine}: {plan}");
        assert_eq!(
            plan["scenes"].as_array().unwrap().len(),
            2,
            "{engine}: {plan}"
        );
        assert_eq!(plan["scenes"][0]["id"], "s1", "{engine}: {plan}");
        assert_eq!(plan["scenes"][0]["label"], "One", "{engine}: {plan}");
        assert_eq!(plan["scenes"][0]["chars"], 12, "{engine}: {plan}");
        assert!(
            plan["scenes"][0]["seconds"].as_f64().unwrap() > 0.0,
            "{engine}: {plan}"
        );
        assert!(plan["scenes"][0]["start"].is_number(), "{engine}: {plan}");
        assert!(plan["starts"]["s1"].is_number(), "{engine}: {plan}");
        assert!(plan["seconds"].as_f64().unwrap() > 0.0, "{engine}: {plan}");
        assert!(plan["chars"].as_u64().unwrap() >= 24, "{engine}: {plan}");
        assert!(plan["duration"].as_f64().unwrap() > 0.0, "{engine}: {plan}");

        let voices = value_of(&s, "return crtalo.voices()");
        assert!(voices["engine"].is_string(), "{engine}: {voices}");
        assert!(voices["voices"].is_array(), "{engine}: {voices}");
        assert!(voices.get("leaves_machine").is_some(), "{engine}: {voices}");
        if voices["engine"] == "none" {
            assert_eq!(voices["voices"], json!([]), "{engine}: {voices}");
            assert!(voices["leaves_machine"].is_null(), "{engine}: {voices}");
            // No engine: 15 chars/s estimate for the two 12-character sentences.
            assert!(
                (plan["scenes"][0]["seconds"].as_f64().unwrap() - 0.8).abs() < 0.01,
                "{engine}: {plan}"
            );
            assert_eq!(plan["cached"], false, "{engine}: {plan}");
        }

        let message = value_of(
            &s,
            "try { crtalo.narration_plan({ id: 'missing' }); return 'ok' } catch (e) { return String(e.message ?? e) }",
        );
        assert!(
            message
                .as_str()
                .unwrap_or_default()
                .contains("Unknown drawing"),
            "{engine}: {message}"
        );
        for (option, expected) in [
            ("narration: true", "mp4 and gif"),
            ("subtitles: ['burned']", "mp4 and gif"),
        ] {
            let refused = value_of(
                &s,
                &format!(
                    "try {{ crtalo.export({{ id: '{id}', format: 'png', {option} }}); return 'ok' }} catch (e) {{ return String(e.message ?? e) }}"
                ),
            );
            assert!(
                refused.as_str().unwrap_or_default().contains(expected),
                "{engine} {option}: {refused}"
            );
        }
    });
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn shape_packs_script_api_places_stencils_binds_ports_and_revises_on_both_engines() {
    let root = scratch("shape-packs-api");
    let s = service_in(&root);
    on_each_engine(|engine| {
        let opened = value_of(
            &s,
            "return crtalo.open({title: 'Shape packs', size: [900, 600]})",
        );
        let id = opened["id"].as_str().expect("drawing id").to_owned();
        let revision = opened["revision"].as_u64().expect("revision");
        let placed = r#"
            const result = canvas.shapes({
                shapes: [
                    { id: 'gw', kind: 'shape', stencil: 'bpmn/gateway-exclusive', at: [100, 100], label: 'XOR' },
                    { id: 'raw', kind: 'shape', at: [100, 300], box: [80, 60], label: 'Raw',
                      parts: [
                        { d: 'M0 0 L1 0 L1 1 L0 1 Z', paint: 'outline' },
                        { d: 'M0 0 L1 1', paint: 'stroke', width: 1.5 }
                      ],
                      ports: [ { name: 'in', at: [0, 0.5] }, { name: 'out', at: [1, 0.5] } ] },
                    { id: 'box', kind: 'rect', at: [500, 100], box: [120, 80], label: 'Box',
                      ports: [ { name: 'n', at: [0.5, 0] }, { name: 'e', at: [1, 0.5] }, { name: 's', at: [0.5, 1] }, { name: 'w', at: [0, 0.5] } ] }
                ],
                arrows: [{ id: 'flow', from: { id: 'gw', port: 'e' }, to: { id: 'box', port: 'w' } }]
            });
            const state = canvas.get_state({ detail: 'full', ids: ['gw', 'raw', 'flow'] });
            return { result, elements: state.full_elements };
        "#;
        let (edit, error) = script(&s, json!({"id": id, "revision": revision, "code": placed}));
        assert!(!error && edit["ok"] == true, "{engine}: {edit}");
        assert_eq!(
            edit["revision"].as_u64(),
            Some(revision + 1),
            "{engine}: {edit}"
        );
        let elements = edit["value"]["elements"].as_array().unwrap();
        let find = |name: &str| {
            elements
                .iter()
                .find(|e| e["id"] == name)
                .unwrap_or_else(|| panic!("{engine}: no {name} in {elements:?}"))
        };
        let gw = find("gw");
        assert_eq!(gw["kind"], "shape", "{engine}: {gw}");
        assert_eq!(gw["w"], 50.0, "{engine}: {gw}");
        assert_eq!(gw["x"], 100.0, "{engine}: {gw}");
        assert_eq!(gw["label"], "XOR", "{engine}: {gw}");
        assert_eq!(gw["stencil"]["pack"], "bpmn", "{engine}: {gw}");
        assert_eq!(gw["stencil"]["id"], "gateway-exclusive", "{engine}: {gw}");
        assert!(
            gw["shape"]["parts"].as_array().unwrap().len() >= 2,
            "{engine}: {gw}"
        );
        assert_eq!(gw["shape"]["label_at"], "below", "{engine}: {gw}");
        assert!(
            gw["ports"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["name"] == "e"),
            "{engine}: {gw}"
        );
        assert_eq!(gw["style"]["fill"], "#ffffff", "{engine}: {gw}");
        assert_eq!(gw["style"]["stroke"], "auto", "{engine}: {gw}");
        let raw = find("raw");
        assert_eq!(
            raw["shape"]["parts"].as_array().unwrap().len(),
            2,
            "{engine}: {raw}"
        );
        assert_eq!(raw["ports"][0]["name"], "in", "{engine}: {raw}");
        let flow = find("flow");
        assert_eq!(flow["bindings"]["start_port"], "e", "{engine}: {flow}");
        assert_eq!(flow["bindings"]["end_port"], "w", "{engine}: {flow}");
        let start_at = flow["bindings"]["start_anchor"]["at"].as_array().unwrap();
        assert_eq!(
            (start_at[0].as_f64(), start_at[1].as_f64()),
            (Some(1.0), Some(0.5)),
            "{engine}: {flow}"
        );
        let end_at = flow["bindings"]["end_anchor"]["at"].as_array().unwrap();
        assert_eq!(
            (end_at[0].as_f64(), end_at[1].as_f64()),
            (Some(0.0), Some(0.5)),
            "{engine}: {flow}"
        );
        let revision = edit["revision"].as_u64().unwrap();

        // Reading stencils spends no revision and finds matches from several packs.
        let lookup = r#"
            const before = canvas.get_state({}).revision;
            const gateway = canvas.stencils({ query: 'gateway', pack: 'bpmn', limit: 5 });
            const databases = canvas.stencils({ query: 'database', limit: 100 });
            const after = canvas.get_state({}).revision;
            return { before, after, gateway, databases };
        "#;
        let (found, error) = script(&s, json!({"id": id, "revision": revision, "code": lookup}));
        assert!(!error && found["ok"] == true, "{engine}: {found}");
        assert_eq!(
            found["revision"].as_u64(),
            Some(revision),
            "{engine}: {found}"
        );
        assert_eq!(
            found["value"]["before"], found["value"]["after"],
            "{engine}: {found}"
        );
        let gateway = found["value"]["gateway"].as_array().unwrap();
        assert_eq!(gateway.len(), 5, "{engine}: {gateway:?}");
        assert!(
            gateway
                .iter()
                .all(|s| s["stencil"].as_str().unwrap().starts_with("bpmn/")),
            "{engine}: {gateway:?}"
        );
        let first = &gateway[0];
        for key in [
            "stencil", "name", "pack", "category", "type", "size", "ports", "keywords",
        ] {
            assert!(
                first.get(key).is_some(),
                "{engine}: missing {key} in {first}"
            );
        }
        let packs: std::collections::HashSet<&str> = found["value"]["databases"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|s| s["pack"].as_str())
            .collect();
        assert!(packs.len() >= 2, "{engine}: database packs {packs:?}");

        // A typo names up to five close stencils.
        let bad = r#"
            try {
                canvas.shapes({ shapes: [{ id: 'bad', kind: 'shape', stencil: 'bpmn/gateway-exclusiv', at: [0, 0] }] });
                return 'ok';
            } catch (e) { return String(e.message ?? e); }
        "#;
        let (bad, error) = script(&s, json!({"id": id, "revision": revision, "code": bad}));
        assert!(!error && bad["ok"] == true, "{engine}: {bad}");
        let message = bad["value"].as_str().unwrap_or_default();
        assert!(
            message.contains("bpmn/gateway-exclusive"),
            "{engine}: {message}"
        );

        // revise sets ports on an allowed element and resyncs a connector bound to them.
        let ports = r#"
            const moved = canvas.revise({ ports: [{ ids: ['box'], ports: [{ name: 'w', at: [0.5, 0.5] }, { name: 'e', at: [1, 0.5] }] }] });
            const flow1 = canvas.get_state({ detail: 'full', ids: ['flow'] }).full_elements[0];
            canvas.revise({ ids: ['gw'], stencil: 'bpmn/gateway-parallel' });
            const after = canvas.get_state({ detail: 'full', ids: ['gw', 'flow'] }).full_elements;
            return { moved, flow1, after };
        "#;
        let (revised, error) = script(&s, json!({"id": id, "revision": revision, "code": ports}));
        assert!(!error && revised["ok"] == true, "{engine}: {revised}");
        assert!(
            revised["revision"].as_u64().unwrap() > revision,
            "{engine}: {revised}"
        );
        let moved_at = revised["value"]["flow1"]["bindings"]["end_anchor"]["at"]
            .as_array()
            .unwrap();
        assert_eq!(
            (moved_at[0].as_f64(), moved_at[1].as_f64()),
            (Some(0.5), Some(0.5)),
            "{engine}: {revised}"
        );
        let after = revised["value"]["after"].as_array().unwrap();
        let gw2 = after.iter().find(|e| e["id"] == "gw").unwrap();
        assert_eq!(gw2["stencil"]["id"], "gateway-parallel", "{engine}: {gw2}");
        assert_eq!(gw2["label"], "XOR", "{engine}: {gw2}");
        let flow2 = after.iter().find(|e| e["id"] == "flow").unwrap();
        assert_eq!(flow2["bindings"]["start_port"], "e", "{engine}: {flow2}");
        assert_eq!(flow2["bindings"]["end_port"], "w", "{engine}: {flow2}");
        let end_at = flow2["bindings"]["end_anchor"]["at"].as_array().unwrap();
        assert_eq!(
            (end_at[0].as_f64(), end_at[1].as_f64()),
            (Some(0.5), Some(0.5)),
            "{engine}: {flow2}"
        );

        // crtalo.packs lists the installed packs and their shape counts.
        let packs = value_of(&s, "return crtalo.packs()");
        let list = packs["packs"].as_array().expect("packs array");
        let bpmn = list.iter().find(|p| p["id"] == "bpmn").expect("bpmn pack");
        assert_eq!(bpmn["name"], "BPMN 2.0", "{engine}: {bpmn}");
        assert_eq!(bpmn["enabled"], true, "{engine}: {bpmn}");
        assert!(bpmn["shapes"].as_u64().unwrap() >= 50, "{engine}: {bpmn}");
        assert!(bpmn["license"]["name"].is_string(), "{engine}: {bpmn}");
        assert!(
            list.iter().any(|p| p["id"] == "flowchart"),
            "{engine}: {packs}"
        );
    });
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn uml_script_api_places_edits_and_binds_on_both_engines() {
    let root = scratch("uml-script");
    let s = service_in(&root);
    on_each_engine(|engine| {
        let opened = value_of(
            &s,
            "return crtalo.open({title: 'UML script', mode: 'diagram'})",
        );
        let id = opened["id"].as_str().unwrap().to_owned();
        let revision = opened["revision"].as_u64().unwrap();
        let code = r#"
            const made = canvas.shapes({
                shapes: [
                    { id: 'Base', kind: 'uml_class', at: [40, 80], uml: { name: 'Base', kind: 'abstract', operations: ['+ draw(): void {abstract}'] } },
                    { id: 'Order', kind: 'uml_class', at: [360, 80], uml: { name: 'Order', kind: 'class', attributes: ['- id: OrderId'], operations: ['+ place(): void'] } }
                ],
                arrows: [
                    { id: 'inherits', from: 'Order', to: 'Base', relation: 'generalization' },
                    { id: 'calls', from: 'Base', to: { id: 'Order', field: 'place' }, relation: 'dependency', start_label: '1', end_label: '0..*' }
                ]
            });
            const edited = canvas.uml_edit({ element_id: 'Order', add_attribute: '- total: Money', add_operation: '+ cancel(): void {abstract}' });
            const whole = canvas.uml_edit({ element_id: 'Order', text: 'Order\n--\n#1 - id: OrderId\n#2 - total: Money\n- note: text\n--\n#3 + place(): void\n#4 + cancel(): void {abstract}\n' });
            const removed = canvas.uml_edit({ element_id: 'Order', remove: 'note' });
            let umlRefused = '';
            try { canvas.uml_edit({ element_id: 'Order', remove: 'place' }); } catch (e) { umlRefused = String(e.message ?? e); }
            const seq = canvas.place({ uml_sequence: 'sequenceDiagram\nparticipant A as Alice\nparticipant B as Bob\nA->>B: Hello', at: [40, 460], element_id: 'flow' });
            canvas.shapes({ arrows: [{ id: 'points_at_message', from: 'Order', to: { id: 'flow', mark: 'm:1' } }] });
            const seqEdit = canvas.sequence_edit({ element_id: 'flow', add_message: { from: 'B', to: 'A', label: 'Hi', kind: 'reply' } });
            let seqRefused = '';
            try { canvas.sequence_edit({ element_id: 'flow', text: 'sequenceDiagram\nparticipant A as Alice\n' }); } catch (e) { seqRefused = String(e.message ?? e); }
            const order = canvas.get_state({ detail: 'full', ids: ['Order'] }).full_elements[0];
            return { made: made.ids, edited: edited.ids, whole: whole.ids, removed: removed.ids, umlRefused, seq: seq.ids, seqEdit: seqEdit.sequence, seqRefused, order };
        "#;
        let (answer, error) = script(&s, json!({"id": id, "revision": revision, "code": code}));
        assert!(!error && answer["ok"] == true, "{engine}: {answer}");
        let value = &answer["value"];
        let place_id = value["made"]["Order.place"].as_str().unwrap();
        assert!(place_id.starts_with("m_"), "{engine}: {value}");
        assert_eq!(
            value["whole"]["Order.place"], place_id,
            "{engine}: text edit keeps the member id"
        );
        assert!(
            value["removed"].get("Order.note").is_none(),
            "{engine}: {value}"
        );
        let uml_refused = value["umlRefused"].as_str().unwrap_or("");
        assert!(
            uml_refused.contains("calls") && uml_refused.contains(place_id),
            "{engine}: removing a bound member names the arrow: {uml_refused}"
        );
        assert_eq!(value["seq"], json!(["flow"]), "{engine}: {value}");
        assert_eq!(value["seqEdit"]["messages"], 2, "{engine}: {value}");
        let seq_refused = value["seqRefused"].as_str().unwrap_or("");
        assert!(
            seq_refused.contains("points_at_message") && seq_refused.contains("m:1"),
            "{engine}: removing a bound message names the arrow: {seq_refused}"
        );
        let order = &value["order"];
        assert_eq!(order["uml_class"]["name"], "Order", "{engine}: {order}");
        assert_eq!(
            order["uml_class"]["attributes"].as_array().unwrap().len(),
            2,
            "{engine}: {order}"
        );
        assert_eq!(
            order["uml_class"]["attributes"][0]["id"].as_str(),
            Some(value["made"]["Order.id"].as_str().unwrap()),
            "{engine}: removed member does not disturb the rest"
        );
        let arrow = canvas_arrow(
            &s,
            &id,
            answer["revision"].as_u64().unwrap(),
            "calls",
            engine,
        );
        assert_eq!(arrow["style"]["arrow_end"], "arrow", "{engine}: {arrow}");
    });
    let _ = fs::remove_dir_all(&root);
}

fn canvas_arrow(s: &Service, id: &str, revision: u64, arrow: &str, engine: &str) -> Value {
    let (state, error) = script(
        s,
        json!({"id": id, "revision": revision, "code": format!("return canvas.get_state({{ detail: 'full', ids: ['{arrow}'] }}).full_elements[0]")}),
    );
    assert!(!error && state["ok"] == true, "{engine}: {state}");
    state["value"].clone()
}
