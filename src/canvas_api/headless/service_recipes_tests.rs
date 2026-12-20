//! Service-level tests of script recipes (`crtalo.recipes.*`, `script {recipe, params}`), of the background
//! job functions (`crtalo.jobs.*`), and of how those meet workspaces (`crtalo.workspace.*`, the end of this file):
//! what a client sees through the one listed `script` tool, on both engines.
//! Each test that saves a recipe holds the recipes folder for itself (the folder is process-wide, so the tests that
//! use it run one at a time).

use super::super::{Service, tool_call};
use super::dispatch::tool;
use super::service_jobs;
use crate::canvas_api::registry::{self, Effect};
use crate::canvas_api::{script, script_ts};
use crate::recipes::{self, Placement, program};
use serde_json::{Map, Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, atomic::AtomicUsize};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// The program the tests save: one box per count, named by prefix. It reads its parameters from `params`.
const ROW: &str = "for (let i = 0; i < params.count; i++) { canvas.shapes({shapes: [{id: params.prefix + i, kind: 'rect', at: [i * 100, 0], box: [80, 50], label: params.prefix + i}]}); } return params.count";

/// A long program, every shape a mutating call, so a test can start it and cancel it while it runs.
const LONG: &str = "for (let i = 0; i < 900; i++) { canvas.shapes({shapes: [{id: 'c' + i, kind: 'rect', at: [(i % 30) * 40, 0], box: [30, 20]}]}); canvas.inspect({}); } return 'finished'";

/// The parameter schema of ROW.
fn row_params() -> Value {
    json!({
        "count": {"type": "integer", "default": 2, "description": "How many boxes", "min": 1, "max": 5},
        "prefix": {"type": "string", "default": "box"},
    })
}

static RECIPES_LOCK: Mutex<()> = Mutex::new(());

/// The recipes folder a test uses, held for the test's life. Dropping it empties the folder override again.
pub(super) struct Recipes {
    _lock: MutexGuard<'static, ()>,
    dir: PathBuf,
}

pub(super) fn recipes_for_test(name: &str) -> Recipes {
    let lock = RECIPES_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let dir = scratch(name);
    program::set_test_dir(Some(dir.clone()));
    Recipes { _lock: lock, dir }
}

impl Drop for Recipes {
    fn drop(&mut self) {
        program::set_test_dir(None);
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("crtalo-recipes-{name}-{}", Uuid::new_v4().simple()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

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

/// One MCP `tools/call` through the service, the reply as sent.
fn call(s: &Service, name: &str, arguments: Value) -> Value {
    tool_call(
        s,
        &json!({"name": name, "arguments": arguments}),
        "recipes-test",
    )
}

/// The JSON a tool reply carries in its text.
fn body_of(reply: &Value) -> Value {
    let text = reply["content"][0]["text"].as_str().unwrap_or("null");
    serde_json::from_str(text).unwrap_or_else(|_| json!(text))
}

/// A script call's answer body, and whether the reply was an error. A call refused only because every TypeScript
/// worker is busy (the tests share the pool) is asked again, for up to a minute: a refusal changes nothing.
fn script(s: &Service, arguments: Value) -> (Value, bool) {
    let started = Instant::now();
    loop {
        let reply = call(s, "script", arguments.clone());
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
    let (answer, error) = script(s, json!({ "code": code }));
    assert!(!error && answer["ok"] == true, "{code}: {answer}");
    answer["value"].clone()
}

/// The value a drawing program returned, with the revision its answer carries.
fn drawing_value(s: &Service, id: &str, revision: &Value, code: &str) -> (Value, Value) {
    let (answer, error) = script(s, json!({"id": id, "revision": revision, "code": code}));
    assert!(!error && answer["ok"] == true, "{code}: {answer}");
    (answer["value"].clone(), answer["revision"].clone())
}

/// The message a refused call carries, asserting that it was refused.
fn refused(s: &Service, arguments: Value) -> String {
    let (answer, error) = script(s, arguments.clone());
    assert!(error, "{arguments} should have been refused: {answer}");
    answer.to_string()
}

/// A drawing opened through the service, as a program opens it: its id and revision.
fn open(s: &Service, title: &str) -> (String, Value) {
    let opened = value_of(
        s,
        &format!(
            "return crtalo.open({})",
            json!({"title": title, "mode": "diagram"})
        ),
    );
    (
        opened["id"].as_str().expect("an id").to_owned(),
        opened["revision"].clone(),
    )
}

/// Polls a job with `crtalo.wait` until it is no longer running, and returns its record.
fn finished_job(s: &Service, id: &str) -> Value {
    value_of(
        s,
        &format!(
            "for (let i = 0; i < 60; i++) {{ const job = crtalo.wait({{id: '{id}', seconds: 2}}); if (job.status !== 'running') return job; }} return {{status: 'still running'}};"
        ),
    )
}

/// The ids of a drawing's elements, as its program reads them, and the revision its read answered at. A read is a
/// run, and a run may keep its session as a checkpoint, so the revision it returns is the one to use next.
fn ids_of(s: &Service, id: &str, revision: &Value) -> (Vec<String>, Value) {
    let (value, after) = drawing_value(s, id, revision, "return canvas.ids()");
    let ids = value
        .as_array()
        .expect("ids")
        .iter()
        .map(|v| v.as_str().unwrap_or_default().to_owned())
        .collect();
    (ids, after)
}

/// A run at a revision the drawing must still be at: its answer is a change that is kept, not a read-only one.
fn current_run(s: &Service, id: &str, revision: &Value, code: &str) -> Value {
    let (answer, error) = script(s, json!({"id": id, "revision": revision, "code": code}));
    assert!(!error && answer["ok"] == true, "{code}: {answer}");
    assert!(
        answer.get("read_only").is_none(),
        "the drawing is no longer at revision {revision}, so a change was made since: {answer}"
    );
    answer
}

/// A parse check, asked again while every TypeScript worker is busy (the tests share the pool), for up to a minute:
/// a check refused for that reason changes nothing, as a save refused for it does not.
fn check_retrying(code: &str) -> Result<(), String> {
    let started = Instant::now();
    loop {
        match script::check_syntax(code) {
            Err(message)
                if message.contains("workers are busy")
                    && started.elapsed() < Duration::from_secs(60) =>
            {
                std::thread::sleep(Duration::from_millis(20));
            }
            answer => return answer,
        }
    }
}

/// Runs `body` once on each engine, with scripting on, and restores the defaults afterwards.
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
fn a_script_recipe_is_saved_listed_run_with_params_and_deleted_on_both_engines() {
    let recipes = recipes_for_test("life");
    let s = service_in(&recipes.dir.join("service"));
    on_each_engine(|engine| {
        let name = format!("Row {engine}");
        let saved = value_of(
            &s,
            &format!(
                "return crtalo.recipes.save({})",
                json!({"name": name, "description": "Boxes in a row", "params": row_params(), "code": ROW})
            ),
        );
        assert_eq!(
            saved["id"],
            json!(format!("row-{engine}")),
            "{engine}: {saved}"
        );
        assert_eq!(
            saved["params"],
            json!(["count", "prefix"]),
            "{engine}: {saved}"
        );
        assert_eq!(saved["replaced"], false, "{engine}: {saved}");
        assert_eq!(saved["engine"], engine, "{engine}: {saved}");
        assert!(
            saved["tested"].is_null(),
            "{engine}: no test drawing was given: {saved}"
        );

        let listed = value_of(&s, "return crtalo.recipes.list()");
        let names: Vec<&Value> = listed["recipes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| &r["name"])
            .collect();
        assert!(names.contains(&&json!(name)), "{engine}: {listed}");

        let got = value_of(&s, &format!("return crtalo.recipes.get({})", json!(name)));
        assert_eq!(got["params"]["count"]["type"], "integer", "{engine}: {got}");
        assert_eq!(
            got["params"]["count"]["max"].as_f64(),
            Some(5.0),
            "{engine}: {got}"
        );
        assert_eq!(
            got["code"], ROW,
            "{engine}: the saved program is the one saved"
        );

        let (id, revision) = open(&s, "Recipe run");
        // Parameters given: the program runs with them, and the drawing takes the boxes.
        let (answer, error) = script(
            &s,
            json!({"id": id, "revision": revision, "recipe": name, "params": {"count": 3}}),
        );
        assert!(!error && answer["ok"] == true, "{engine}: {answer}");
        assert_eq!(
            answer["value"], 3,
            "{engine}: the program saw count 3: {answer}"
        );
        let after = answer["revision"].clone();
        let (ids, after) = ids_of(&s, &id, &after);
        for expected in ["box0", "box1", "box2"] {
            assert!(ids.iter().any(|i| i == expected), "{engine}: {ids:?}");
        }

        // Nothing given: every parameter takes its default (count 2, prefix box), in a new run of the same recipe.
        let (answer, error) = script(
            &s,
            json!({"id": id, "revision": after, "recipe": name, "params": {"prefix": "again"}}),
        );
        assert!(!error && answer["value"] == 2, "{engine}: {answer}");

        let deleted = value_of(
            &s,
            &format!("return crtalo.recipes.delete({})", json!(name)),
        );
        assert_eq!(deleted["deleted"], true, "{engine}: {deleted}");
        let gone = value_of(&s, "return crtalo.recipes.list()");
        assert!(
            !gone["recipes"].to_string().contains(&name),
            "{engine}: {gone}"
        );
        let missing = refused(
            &s,
            json!({"code": format!("return crtalo.recipes.get({})", json!(name))}),
        );
        assert!(missing.contains("no recipe named"), "{engine}: {missing}");
    });
}

#[test]
fn a_recipe_run_refuses_unknown_and_mistyped_params_and_a_recipe_given_with_code_before_anything_runs()
 {
    let recipes = recipes_for_test("params");
    let s = service_in(&recipes.dir.join("service"));
    on_each_engine(|engine| {
        let name = format!("Refused {engine}");
        value_of(
            &s,
            &format!(
                "return crtalo.recipes.save({})",
                json!({"name": name, "params": row_params(), "code": ROW})
            ),
        );
        let (id, revision) = open(&s, "Refusals");
        // The baseline: a successful run first (its session may be kept as a checkpoint), then the refusals.
        let base = current_run(&s, &id, &revision, "return 1")["revision"].clone();
        // Validation names the parameter by its own name ("count: must be at most 5").
        let cases = [
            (json!({"count": 9}), "count"),
            (json!({"colour": "red"}), "colour"),
            (json!({"count": "three"}), "count"),
            (json!({"count": 2.5}), "count"),
            (json!({"prefix": 7}), "prefix"),
        ];
        for (params, named) in cases {
            let message = refused(
                &s,
                json!({"id": id, "revision": base, "recipe": name, "params": params}),
            );
            assert!(message.contains(named), "{engine} {params}: {message}");
        }
        let both = refused(
            &s,
            json!({"id": id, "revision": base, "recipe": name, "code": "return 1"}),
        );
        assert!(
            both.contains("give recipe or code, not both"),
            "{engine}: {both}"
        );
        let alone = refused(
            &s,
            json!({"id": id, "revision": base, "code": "return 1", "params": {"count": 1}}),
        );
        assert!(
            alone.contains("params goes with recipe"),
            "{engine}: {alone}"
        );
        let unknown = refused(
            &s,
            json!({"id": id, "revision": base, "recipe": "No such recipe"}),
        );
        assert!(unknown.contains("no recipe named"), "{engine}: {unknown}");

        // The refusals changed nothing: the revision taken before them is still the drawing's current one.
        let answer = current_run(&s, &id, &base, "return 1");
        assert_eq!(answer["value"], 1, "{engine}: {answer}");
    });
}

#[test]
fn saving_refuses_a_program_that_does_not_parse_a_failing_test_a_taken_name_and_a_panel_recipe_and_keeps_nothing()
 {
    let recipes = recipes_for_test("saving");
    let s = service_in(&recipes.dir.join("service"));
    on_each_engine(|engine| {
        let (id, revision) = open(&s, "Test drawing");

        let broken = refused(
            &s,
            json!({"code": format!("return crtalo.recipes.save({})", json!({"name": format!("Broken {engine}"), "code": "const = ;"}))}),
        );
        assert!(
            broken.contains("does not parse on the"),
            "{engine}: {broken}"
        );
        assert!(broken.contains(engine), "{engine}: {broken}");

        let built_in = refused(
            &s,
            json!({"code": format!("return crtalo.recipes.save({})", json!({"name": "metrics dashboard", "code": "return 1"}))}),
        );
        assert!(built_in.contains("built-in recipe"), "{engine}: {built_in}");

        let failing = refused(
            &s,
            json!({"code": format!("return crtalo.recipes.save({})", json!({"name": format!("Fails {engine}"), "code": "throw new Error('boom')", "test": id}))}),
        );
        assert!(
            failing.contains("failed, so nothing was saved"),
            "{engine}: {failing}"
        );
        assert!(failing.contains("boom"), "{engine}: {failing}");
        let listed = value_of(&s, "return crtalo.recipes.list()");
        assert!(!listed.to_string().contains("Fails"), "{engine}: {listed}");

        // A test that succeeds saves, and its preview changes nothing on the test drawing.
        let passing = value_of(
            &s,
            &format!(
                "return crtalo.recipes.save({})",
                json!({
                    "name": format!("Probe {engine}"),
                    "code": "canvas.shapes({shapes: [{id: 'probe', kind: 'rect', at: [0, 0], box: [10, 10]}]}); return 1",
                    "test": id,
                })
            ),
        );
        assert_eq!(passing["tested"]["ok"], true, "{engine}: {passing}");
        let (ids, _) = ids_of(&s, &id, &revision);
        assert!(
            !ids.iter().any(|i| i == "probe"),
            "{engine}: the test changed the drawing: {ids:?}"
        );

        // A name taken needs replace; with replace the saved recipe is replaced.
        let again = refused(
            &s,
            json!({"code": format!("return crtalo.recipes.save({})", json!({"name": format!("Probe {engine}"), "code": "return 2"}))}),
        );
        assert!(
            again.contains("already a saved script recipe"),
            "{engine}: {again}"
        );
        let replaced = value_of(
            &s,
            &format!(
                "return crtalo.recipes.save({})",
                json!({"name": format!("Probe {engine}"), "code": "return 2", "replace": true})
            ),
        );
        assert_eq!(replaced["replaced"], true, "{engine}: {replaced}");
        assert_eq!(
            value_of(
                &s,
                &format!(
                    "return crtalo.recipes.get({})",
                    json!(format!("Probe {engine}"))
                )
            )["code"],
            "return 2",
            "{engine}"
        );

        // A recipe the Automation panel made is never replaced by a script, and is not a script recipe.
        // The shape the panel saves: a template with placeholders and one parameter for its picker.
        let panel = recipes::RecipeDefinition {
            id: format!("panel-{engine}"),
            title: format!("Panel {engine}"),
            category: "Mine".into(),
            description: String::new(),
            source: recipes::RecipeSource::User,
            params: vec![recipes::ParamDef {
                name: "note".into(),
                label: "Note".into(),
                kind: recipes::ParamKind::Text,
                default: json!(""),
                required: false,
                help: String::new(),
                options: vec![],
                min: None,
                max: None,
                max_length: None,
                max_items: None,
                item_fields: vec![],
            }],
            template: "return 1".into(),
            thumbnail_svg: None,
            program: false,
        };
        recipes::save_user_recipe(&recipes.dir, &panel).unwrap();
        let over = refused(
            &s,
            json!({"code": format!("return crtalo.recipes.save({})", json!({"name": format!("Panel {engine}"), "code": "return 2", "replace": true}))}),
        );
        assert!(
            over.contains("made in the Automation panel"),
            "{engine}: {over}"
        );
        let read = refused(
            &s,
            json!({"code": format!("return crtalo.recipes.get({})", json!(format!("Panel {engine}")))}),
        );
        assert!(
            read.contains("made in the Automation panel"),
            "{engine}: {read}"
        );
        let run = refused(
            &s,
            json!({"id": id, "revision": revision, "recipe": format!("Panel {engine}")}),
        );
        assert!(
            run.contains("made in the Automation panel"),
            "{engine}: {run}"
        );
        // The panel's file is still there, untouched.
        let still = recipes::load_user_recipe(&recipes.dir, &format!("panel-{engine}")).unwrap();
        assert!(!still.program, "{engine}");
        assert_eq!(still.template, "return 1", "{engine}");
    });
}

#[test]
fn a_saved_recipe_runs_as_a_background_job_polled_with_wait_from_a_service_run_on_both_engines() {
    let recipes = recipes_for_test("background");
    let s = service_in(&recipes.dir.join("service"));
    on_each_engine(|engine| {
        let name = format!("Background row {engine}");
        value_of(
            &s,
            &format!(
                "return crtalo.recipes.save({})",
                json!({"name": name, "params": row_params(), "code": ROW})
            ),
        );
        let (id, revision) = open(&s, "Background recipe");
        let started = value_of(
            &s,
            &format!(
                "return crtalo.recipes.run({})",
                json!({"id": id, "revision": revision, "name": name, "params": {"count": 4, "prefix": "bg"}})
            ),
        );
        assert_eq!(started["status"], "running", "{engine}: {started}");
        assert_eq!(started["job"], json!(id), "{engine}: {started}");

        let polled = finished_job(&s, &id);
        assert_eq!(polled["status"], "succeeded", "{engine}: {polled}");
        assert_eq!(polled["result"]["value"], 4, "{engine}: {polled}");
        let after = polled["result"]["revision"].clone();
        assert!(after.as_u64() > revision.as_u64(), "{engine}: {polled}");
        let (ids, _) = ids_of(&s, &id, &after);
        for expected in ["bg0", "bg1", "bg2", "bg3"] {
            assert!(ids.iter().any(|i| i == expected), "{engine}: {ids:?}");
        }
    });
}

#[test]
fn jobs_script_starts_a_background_run_and_jobs_cancel_and_list_manage_it_on_both_engines() {
    let recipes = recipes_for_test("jobs");
    let s = service_in(&recipes.dir.join("service"));
    on_each_engine(|engine| {
        let (id, revision) = open(&s, "Jobs");
        let started = value_of(
            &s,
            &format!(
                "return crtalo.jobs.script({})",
                json!({"id": id, "revision": revision, "code": LONG})
            ),
        );
        assert_eq!(started["status"], "running", "{engine}: {started}");
        assert_eq!(started["job"], json!(id), "{engine}: {started}");

        let listed = value_of(
            &s,
            &format!("return crtalo.jobs.list({})", json!({"id": id})),
        );
        assert_eq!(listed["jobs"][0]["status"], "running", "{engine}: {listed}");
        assert_eq!(listed["jobs"][0]["stage"], "script", "{engine}: {listed}");

        std::thread::sleep(Duration::from_millis(500));
        let asked = value_of(&s, &format!("return crtalo.jobs.cancel({})", json!(id)));
        assert_eq!(asked["status"], "cancelling", "{engine}: {asked}");
        let done = finished_job(&s, &id);
        assert_eq!(done["status"], "cancelled", "{engine}: {done}");
        // The run kept what it drew before the cancel, so the drawing has moved on from the revision it opened at.
        let fresh = done["result"]["revision"].clone();

        // The job stays listed among the script jobs, with how it ended.
        let all = value_of(&s, "return crtalo.jobs.list()");
        let entry = all["jobs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|j| j["job"] == json!(id))
            .unwrap_or_else(|| panic!("{engine}: {all}"));
        assert_eq!(entry["status"], "cancelled", "{engine}: {entry}");
        assert_eq!(entry["ok"], false, "{engine}: {entry}");

        // A job id that names no drawing lists nothing; a listing takes only id.
        let none = value_of(&s, "return crtalo.jobs.list({id: 'nothing'})");
        assert_eq!(none["jobs"], json!([]), "{engine}: {none}");
        let extra = refused(&s, json!({"code": "return crtalo.jobs.list({all: true})"}));
        assert!(extra.contains("is not an argument"), "{engine}: {extra}");

        // Starting and cancelling change something outside the drawing: a drawing run refuses them by name.
        let inside = refused(
            &s,
            json!({"id": id, "revision": fresh, "code": format!("return crtalo.jobs.script({})", json!({"id": id, "code": "return 1"}))}),
        );
        assert!(
            inside.contains("changes something outside the drawing"),
            "{engine}: {inside}"
        );
        // Listing is a read, and a drawing run may read it.
        let (listing, _) = drawing_value(
            &s,
            &id,
            &fresh,
            "return crtalo.jobs.list({id: 'nothing'}).jobs.length",
        );
        assert_eq!(listing, 0, "{engine}");
    });
}

#[test]
fn jobs_script_hands_the_job_every_argument_it_was_given_on_both_engines() {
    let recipes = recipes_for_test("passthrough");
    let s = service_in(&recipes.dir.join("service"));
    on_each_engine(|engine| {
        let (id, revision) = open(&s, "Passthrough");
        // Memory is kept by a run; clear is a script argument the wrapper does not read, so only the job can act on it.
        let (_, kept) = drawing_value(&s, &id, &revision, "memory.set('kept', 1); return 1");
        let started = value_of(
            &s,
            &format!(
                "return crtalo.jobs.script({})",
                json!({
                    "id": id,
                    "revision": kept,
                    "code": "return memory.get('kept') == null ? 'cleared' : 'kept'",
                    "clear": ["memory"],
                    // An argument script does not know: the job must get it as it was written, and not refuse it.
                    "notes": {"name": "w1", "regions": [[0, 0, 10, 10]]},
                })
            ),
        );
        assert_eq!(started["status"], "running", "{engine}: {started}");
        let done = finished_job(&s, &id);
        assert_eq!(done["status"], "succeeded", "{engine}: {done}");
        assert_eq!(
            done["result"]["clear"],
            json!(["memory"]),
            "{engine}: the job got clear: {done}"
        );
        assert_eq!(
            done["result"]["value"], "cleared",
            "{engine}: the job cleared memory: {done}"
        );
    });
}

#[test]
fn background_args_passes_every_argument_on_unchanged_and_sets_background_and_refuses_a_start_without_a_drawing()
 {
    let given = json!({
        "id": "0123456789abcdef0123456789abcdef",
        "revision": 3,
        "code": "return 1",
        "on_error": "rollback",
        "clear": ["memory"],
        "notes": {"name": "w1", "regions": [[0, 0, 10, 10]], "ttl_minutes": 30},
    });
    let map = given.as_object().unwrap().clone();
    let out = service_jobs::background_args(map.clone(), "jobs.script").unwrap();
    assert_eq!(out.len(), map.len() + 1, "{out:?}");
    for (key, value) in &map {
        assert_eq!(&out[key], value, "{key} changed on the way to the job");
    }
    assert_eq!(out["background"], Value::Bool(true));

    let no_id = service_jobs::background_args(
        Map::from_iter([("code".to_owned(), json!("return 1"))]),
        "jobs.script",
    )
    .unwrap_err();
    assert!(no_id.contains("needs the drawing id"), "{no_id}");
    let not_background = service_jobs::background_args(
        Map::from_iter([
            ("id".to_owned(), json!("a")),
            ("background".to_owned(), json!(false)),
        ]),
        "jobs.script",
    )
    .unwrap_err();
    assert!(
        not_background.contains("always starts a background job"),
        "{not_background}"
    );
}

#[test]
fn a_program_declares_its_params_and_keeps_its_own_line_numbers_and_the_panel_lists_it() {
    let recipes = recipes_for_test("catalog");
    let def = program::definition("Row catalog", ROW, "Boxes", &row_params()).unwrap();
    recipes::save_user_recipe(&recipes.dir, &def).unwrap();

    let (catalog, warnings) = recipes::catalog(Some(&recipes.dir));
    assert!(warnings.is_empty(), "{warnings:?}");
    let found = catalog
        .iter()
        .find(|d| d.id == "row-catalog")
        .expect("the panel lists it");
    assert!(found.program);
    let code = recipes::resolve(found, &json!({"count": 3}), Placement::at(0.0, 0.0)).unwrap();
    assert!(
        code.starts_with(r#"var params = {"count":3,"prefix":"box"}; for (let i = 0;"#),
        "{code}"
    );
    assert_eq!(
        code.lines().count(),
        ROW.lines().count(),
        "the program's lines are its own: {code}"
    );
    check_retrying(&code).expect("the program the panel would run parses");

    // A recipe with no parameters is a program too; its parameter object is empty and any value is refused.
    let hello = program::definition("Say hi", "return 'hi'", "", &Value::Null).unwrap();
    assert!(hello.params.is_empty());
    assert_eq!(
        program::program_code(&hello, &json!({})).unwrap(),
        "var params = {}; return 'hi'"
    );
    assert!(program::program_code(&hello, &json!({"x": 1})).is_err());
}

#[test]
fn a_parameter_schema_is_checked_by_name_before_anything_is_kept() {
    let schema_error = |schema: Value| {
        program::definition("Schema", "return 1", "", &schema)
            .unwrap_err()
            .to_string()
    };
    assert!(schema_error(json!({"count": {"type": "integer"}})).contains("params.count.default"));
    assert!(
        schema_error(json!({"count": {"type": "number", "default": 1, "colour": 2}}))
            .contains("params.count.colour")
    );
    assert!(
        schema_error(json!({"count": {"type": "float", "default": 1}}))
            .contains("float is not a type")
    );
    assert!(
        schema_error(json!({"count": {"type": "string", "default": "x", "min": 1}}))
            .contains("params.count.min")
    );
    assert!(
        schema_error(json!({"Bad Name": {"type": "string", "default": "x"}}))
            .contains("not a parameter name")
    );
    assert!(
        schema_error(json!({"pick": {"type": "select", "default": "c", "options": ["a", "b"]}}))
            .contains("pick")
    );
    assert!(
        schema_error(json!({"count": {"type": "integer", "default": 1, "min": 2, "max": 1}}))
            .contains("count")
    );
    // A select with its options and a default among them is a valid schema.
    let ok = program::definition(
        "Pick",
        "return params.pick",
        "",
        &json!({"pick": {"type": "select", "default": "a", "options": ["a", "b"]}}),
    );
    assert!(ok.is_ok(), "{ok:?}");
    // A name needs a letter or a digit, and is never given the panel's fallback id.
    assert!(program::id_of("!!!").is_err());
    assert_eq!(program::id_of("Row  One!").unwrap(), "row-one");
}

#[test]
fn the_parse_check_runs_on_each_engine_and_says_what_does_not_parse_without_running_it() {
    on_each_engine(|engine| {
        assert!(check_retrying("return canvas.ids()").is_ok(), "{engine}");
        let message = check_retrying("const = ;").unwrap_err();
        assert!(!message.is_empty(), "{engine}");
        // A check runs nothing: a program that would throw parses, and nothing is thrown.
        assert!(
            check_retrying("throw new Error('never run')").is_ok(),
            "{engine}"
        );
    });
    // The TypeScript engine is what a run uses here when its runtime is installed; the check follows it.
    if script_ts::runtime().is_some() {
        script::force_engine(Some("ts"));
        assert_eq!(script::effective_engine(), "ts");
        script::force_engine(None);
    }
}

#[test]
fn a_saved_recipe_is_a_script_only_surface_function_listed_with_its_effect() {
    let s = service_in(&scratch("help").join("service"));
    let (id, revision) = open(&s, "Help");
    let (listed, _) = drawing_value(&s, &id, &revision, "return canvas.help()");
    let names: Vec<String> = listed
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["kind"] == "service")
        .map(|entry| entry["name"].as_str().unwrap().to_owned())
        .collect();
    for name in [
        "crtalo.jobs.script",
        "crtalo.jobs.cancel",
        "crtalo.jobs.list",
        "crtalo.recipes.save",
        "crtalo.recipes.list",
        "crtalo.recipes.get",
        "crtalo.recipes.delete",
        "crtalo.recipes.run",
    ] {
        assert!(
            names.iter().any(|n| n == name),
            "{name} is not listed: {names:?}"
        );
    }
    let effect = |name: &str| {
        listed
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["name"] == name)
            .map(|entry| entry["effect"].clone())
    };
    // Each carries its own line: the script tool's first sentence would describe the whole tool instead.
    let summary = |name: &str| {
        listed
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["name"] == name)
            .and_then(|entry| entry["summary"].as_str().map(str::to_owned))
            .unwrap_or_default()
    };
    assert!(
        summary("crtalo.recipes.save").contains("recipe"),
        "{}",
        summary("crtalo.recipes.save")
    );
    assert!(
        !summary("crtalo.jobs.cancel").starts_with("Run a JavaScript"),
        "{}",
        summary("crtalo.jobs.cancel")
    );
    assert_eq!(effect("crtalo.jobs.list"), Some(json!("read")));
    assert_eq!(effect("crtalo.recipes.get"), Some(json!("read")));
    assert_eq!(effect("crtalo.jobs.script"), Some(json!("outside")));
    assert_eq!(effect("crtalo.recipes.save"), Some(json!("outside")));
}

// ---- Workspaces meeting background jobs and recipes (docs/next/script-workspaces.md sections 3, 7 and 8) ----

/// Three boxes, one per id, inside a region of 400 by 300: the program a workspace job runs.
const WRITE_THREE: &str = "for (let i = 0; i < 3; i++) { canvas.shapes({shapes: [{id: 'wj' + i, kind: 'rect', at: [i * 100, 0], box: [80, 50]}]}); } return 3";

/// A drawing with one seed box, opened by a service-level run: its id and the revision the seed left it at.
fn drawing_with_seed(s: &Service, title: &str) -> (String, Value) {
    let (id, revision) = open(s, title);
    let (_, after) = drawing_value(
        s,
        &id,
        &revision,
        "canvas.shapes({shapes: [{id: 'seed', kind: 'rect', at: [600, 0], box: [80, 50], label: 'Seed'}]}); return 1",
    );
    (id, after)
}

/// A workspace over `region` of a drawing, begun by a service-level run: its id.
fn begin(s: &Service, id: &str, region: Value) -> String {
    value_of(
        s,
        &format!(
            "return crtalo.workspace.begin({})",
            json!({"id": id, "region": region})
        ),
    )["workspace"]
        .as_str()
        .expect("a workspace id")
        .to_owned()
}

/// Polls a workspace's background job with `crtalo.workspace.status` until it is no longer running, and returns its
/// record. A workspace job is polled this way, not with `wait`, which reads drawing jobs.
fn finished_workspace_job(s: &Service, workspace: &str) -> Value {
    let started = Instant::now();
    loop {
        let job = value_of(
            s,
            &format!("return crtalo.workspace.status({}).job", json!(workspace)),
        );
        if job["status"] != json!("running") {
            return job;
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "workspace {workspace} still running: {job}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Commits a workspace from a service-level run: the commit's answer.
fn commit(s: &Service, workspace: &str) -> Value {
    value_of(
        s,
        &format!("return crtalo.workspace.commit({})", json!(workspace)),
    )
}

#[test]
fn a_workspace_job_started_by_jobs_script_is_polled_and_committed_as_one_revision_on_both_engines()
{
    let dir = scratch("ws-job");
    let s = service_in(&dir.join("service"));
    on_each_engine(|engine| {
        let (id, base) = drawing_with_seed(&s, &format!("Workspace job {engine}"));
        let ws = begin(&s, &id, json!([0, 0, 400, 300]));
        let started = value_of(
            &s,
            &format!(
                "return crtalo.jobs.script({})",
                json!({"id": id, "workspace": ws, "code": WRITE_THREE})
            ),
        );
        assert_eq!(started["status"], "running", "{engine}: {started}");
        assert_eq!(started["job"], json!(ws), "{engine}: {started}");

        let job = finished_workspace_job(&s, &ws);
        assert_eq!(job["status"], "succeeded", "{engine}: {job}");
        // The run wrote its copy only: until the commit, the drawing has no box of the job's.
        let (before, current) = ids_of(&s, &id, &base);
        assert!(
            !before.iter().any(|i| i.starts_with("wj")),
            "{engine}: {before:?}"
        );

        let commit = commit(&s, &ws);
        assert_eq!(commit["committed"], true, "{engine}: {commit}");
        assert_eq!(commit["base_revision"], base, "{engine}: {commit}");
        assert_eq!(
            commit["revision"].as_u64(),
            current.as_u64().map(|c| c + 1),
            "{engine}: one commit is one new revision: {commit}"
        );
        let (after, _) = ids_of(&s, &id, &commit["revision"]);
        for expected in ["wj0", "wj1", "wj2", "seed"] {
            assert!(after.iter().any(|i| i == expected), "{engine}: {after:?}");
        }
    });
}

#[test]
fn jobs_list_shows_a_workspace_job_and_jobs_cancel_stops_it_as_script_cancel_does_on_both_engines()
{
    let dir = scratch("ws-cancel");
    let s = service_in(&dir.join("service"));
    on_each_engine(|engine| {
        let (id, base) = drawing_with_seed(&s, &format!("Workspace cancel {engine}"));
        let ws = begin(&s, &id, json!([0, 0, 1200, 800]));
        let started = value_of(
            &s,
            &format!(
                "return crtalo.jobs.script({})",
                json!({"id": id, "workspace": ws, "code": LONG})
            ),
        );
        assert_eq!(started["status"], "running", "{engine}: {started}");
        std::thread::sleep(Duration::from_millis(500));

        // Listed for its drawing and among all script jobs, by its workspace id, with no stage (it is polled by status).
        let entry_in = |listed: &Value| {
            listed["jobs"]
                .as_array()
                .unwrap()
                .iter()
                .find(|j| j["job"] == json!(ws))
                .cloned()
        };
        let listed = value_of(
            &s,
            &format!("return crtalo.jobs.list({})", json!({"id": id})),
        );
        let entry = entry_in(&listed).unwrap_or_else(|| panic!("{engine}: {listed}"));
        assert_eq!(entry["status"], "running", "{engine}: {entry}");
        assert_eq!(entry["workspace"], json!(ws), "{engine}: {entry}");
        assert!(entry.get("stage").is_none(), "{engine}: {entry}");
        let all = value_of(&s, "return crtalo.jobs.list()");
        assert!(entry_in(&all).is_some(), "{engine}: {all}");

        // jobs.cancel stops it the way script {cancel} does, and it ends cancelled, having written only its copy.
        let asked = value_of(&s, &format!("return crtalo.jobs.cancel({})", json!(ws)));
        assert_eq!(asked["status"], "cancelling", "{engine}: {asked}");
        let done = finished_workspace_job(&s, &ws);
        assert_eq!(done["status"], "cancelled", "{engine}: {done}");
        let listed = value_of(
            &s,
            &format!("return crtalo.jobs.list({})", json!({"id": id})),
        );
        let entry = entry_in(&listed).unwrap_or_else(|| panic!("{engine}: {listed}"));
        assert_eq!(entry["status"], "cancelled", "{engine}: {entry}");
        assert_eq!(entry["ok"], false, "{engine}: {entry}");

        // Once it has ended, both routes refuse a cancel by name.
        let by_jobs = refused(
            &s,
            json!({"code": format!("return crtalo.jobs.cancel({})", json!(ws))}),
        );
        assert!(
            by_jobs.contains("No script is running in workspace"),
            "{engine}: {by_jobs}"
        );
        let by_script = refused(&s, json!({"cancel": ws}));
        assert!(
            by_script.contains("No script is running in workspace"),
            "{engine}: {by_script}"
        );

        // Discarding the workspace ends its listing; the drawing never changed.
        value_of(
            &s,
            &format!("return crtalo.workspace.discard({})", json!(ws)),
        );
        let listed = value_of(
            &s,
            &format!("return crtalo.jobs.list({})", json!({"id": id})),
        );
        assert!(entry_in(&listed).is_none(), "{engine}: {listed}");
        let (ids, _) = ids_of(&s, &id, &base);
        assert!(!ids.iter().any(|i| i.starts_with('c')), "{engine}: {ids:?}");
    });
}

#[test]
fn a_saved_recipe_runs_in_a_workspace_as_a_script_call_and_as_a_background_job_on_both_engines() {
    let recipes = recipes_for_test("ws-recipe");
    let s = service_in(&recipes.dir.join("service"));
    on_each_engine(|engine| {
        let name = format!("Workspace row {engine}");
        value_of(
            &s,
            &format!(
                "return crtalo.recipes.save({})",
                json!({"name": name, "params": row_params(), "code": ROW})
            ),
        );
        let (id, base) = drawing_with_seed(&s, &format!("Workspace recipe {engine}"));
        let ws = begin(&s, &id, json!([0, 0, 400, 300]));

        // script {id, workspace, recipe, params}: one call in the foreground, on the copy.
        let (answer, error) = script(
            &s,
            json!({"id": id, "workspace": ws, "recipe": name, "params": {"count": 2, "prefix": "fg"}}),
        );
        assert!(!error && answer["ok"] == true, "{engine}: {answer}");
        assert_eq!(answer["value"], 2, "{engine}: {answer}");

        // crtalo.recipes.run with the workspace: a background job on the same copy, polled by its status.
        let started = value_of(
            &s,
            &format!(
                "return crtalo.recipes.run({})",
                json!({"id": id, "workspace": ws, "name": name, "params": {"count": 1, "prefix": "bg"}})
            ),
        );
        assert_eq!(started["job"], json!(ws), "{engine}: {started}");
        let job = finished_workspace_job(&s, &ws);
        assert_eq!(job["status"], "succeeded", "{engine}: {job}");

        let (_, current) = ids_of(&s, &id, &base);
        let commit = commit(&s, &ws);
        assert_eq!(
            commit["revision"].as_u64(),
            current.as_u64().map(|c| c + 1),
            "{engine}: {commit}"
        );
        let (after, _) = ids_of(&s, &id, &commit["revision"]);
        for expected in ["fg0", "fg1", "bg0"] {
            assert!(after.iter().any(|i| i == expected), "{engine}: {after:?}");
        }
    });
}

#[test]
fn a_recipe_test_on_a_leased_drawing_is_a_dry_run_and_a_preview_touching_the_lease_is_refused_on_apply_on_both_engines()
 {
    let recipes = recipes_for_test("ws-lease");
    let s = service_in(&recipes.dir.join("service"));
    on_each_engine(|engine| {
        let (id, base) = drawing_with_seed(&s, &format!("Leased test {engine}"));
        // The lease covers the area the recipe draws in.
        let ws = begin(&s, &id, json!([0, 0, 400, 300]));

        // recipes.save({test}) runs the program as a preview: it passes, the drawing stays at its revision, and
        // the recipe is kept.
        let name = format!("Leased row {engine}");
        let saved = value_of(
            &s,
            &format!(
                "return crtalo.recipes.save({})",
                json!({"name": name, "params": row_params(), "code": ROW, "test": id})
            ),
        );
        assert_eq!(saved["saved"], true, "{engine}: {saved}");
        assert_eq!(saved["tested"]["ok"], true, "{engine}: {saved}");
        let (ids, current) = ids_of(&s, &id, &base);
        assert!(
            !ids.iter().any(|i| i.starts_with("box")),
            "{engine}: {ids:?}"
        );

        // The same program as an ordinary preview behaves the same: the token is issued, and applying it is
        // refused by the lease, before anything is saved.
        let (answer, error) = script(
            &s,
            json!({"id": id, "revision": current, "code": "canvas.shapes({shapes: [{id: 'probe', kind: 'rect', at: [10, 10], box: [40, 30]}]}); return 1", "preview": true}),
        );
        assert!(!error && answer["ok"] == true, "{engine}: {answer}");
        let token = answer["preview_token"]
            .as_str()
            .unwrap_or_else(|| panic!("{engine}: {answer}"))
            .to_owned();
        let refusal = refused(
            &s,
            json!({"code": format!("return crtalo.preview.apply({})", json!({"id": id, "preview_token": token}))}),
        );
        assert!(refusal.contains("Nothing was saved"), "{engine}: {refusal}");
        assert!(refusal.contains("holds"), "{engine}: {refusal}");
        value_of(
            &s,
            &format!(
                "return crtalo.preview.discard({})",
                json!({"id": id, "preview_token": token})
            ),
        );
        value_of(
            &s,
            &format!("return crtalo.workspace.discard({})", json!(ws)),
        );
    });
}

#[test]
fn the_workspace_job_and_recipe_functions_are_listed_with_their_effects_and_refused_by_name_in_a_drawing_run_on_both_engines()
 {
    let dir = scratch("ws-surface");
    let s = service_in(&dir.join("service"));
    on_each_engine(|engine| {
        let (id, revision) = drawing_with_seed(&s, &format!("Surface {engine}"));
        let in_scope = |js: &str| {
            js.starts_with("workspace.") || js.starts_with("jobs.") || js.starts_with("recipes.")
        };

        // canvas.help() lists each one with the effect the registry gives it. It is a drawing-run function (a service run
        // has crtalo and layout only), and a read may move the revision on, so later calls use the one it answers.
        let (help, revision) = drawing_value(&s, &id, &revision, "return canvas.help()");
        let listing = help.as_array().expect("the listing");
        for function in registry::SERVICE_FUNCTIONS
            .iter()
            .filter(|f| in_scope(f.js))
        {
            let name = format!("crtalo.{}", function.js);
            let entry = listing
                .iter()
                .find(|e| e["name"] == json!(name))
                .unwrap_or_else(|| panic!("{engine}: {name} is not in canvas.help()"));
            let expected = match function.effect {
                Effect::ReadOnly => "read",
                Effect::Outside => "outside",
            };
            assert_eq!(entry["effect"], expected, "{engine}: {name}");
        }

        // get_state.capabilities names each one in the crtalo list.
        let state = tool(&s, "get_state", &json!({"id": id})).unwrap();
        let caps: Value =
            serde_json::from_str(state["content"][0]["text"].as_str().unwrap()).unwrap();
        let crtalo_names = caps["capabilities"]["script"]["functions"]["crtalo"].to_string();
        for function in registry::SERVICE_FUNCTIONS
            .iter()
            .filter(|f| in_scope(f.js))
        {
            assert!(
                crtalo_names.contains(&format!("\"{}\"", function.js)),
                "{engine}: {} is not in capabilities: {crtalo_names}",
                function.js
            );
        }

        // A drawing run refuses each outside-effect function by name, before it does anything.
        for function in registry::SERVICE_FUNCTIONS
            .iter()
            .filter(|f| in_scope(f.js) && f.effect == Effect::Outside)
        {
            let refusal = refused(
                &s,
                json!({"id": id, "revision": revision, "code": format!("return crtalo.{}({{id: '{id}'}})", function.js)}),
            );
            assert!(
                refusal.contains("changes something outside the drawing"),
                "{engine}: crtalo.{} was not refused in a drawing run: {refusal}",
                function.js
            );
        }
        // The read-only ones run in a drawing run: a listing is a read.
        let (counts, _) = drawing_value(
            &s,
            &id,
            &revision,
            &format!(
                "return [crtalo.workspace.list({{id: '{id}'}}).count, crtalo.jobs.list({{id: '{id}'}}).jobs.length, crtalo.recipes.list().recipes.length]"
            ),
        );
        assert_eq!(
            counts.as_array().map(Vec::len),
            Some(3),
            "{engine}: {counts}"
        );
    });
}
