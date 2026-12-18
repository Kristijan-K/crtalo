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
