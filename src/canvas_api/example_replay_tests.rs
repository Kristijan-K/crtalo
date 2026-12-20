//! Replays every shipped skill example through the script-only service, as an agent sends it: each call is one
//! `script` call through the MCP entry point (`tool_call`), with its placeholders filled in as the bench fills
//! them (`$folder`, `$image`, `$drawing`, `$job`, `$revision`, `$workspace`, `$workspace_N`). Every call must
//! succeed, except the calls bench/expectations.json declares as failing, each of which must fail with the text
//! declared for it. Both script engines run (TypeScript when a JavaScript runtime is installed).
//!
//! What this test does not render: a picture is made by a child process that runs this program, which under
//! `cargo test` is the test binary, so `canvas.look` calls are replayed as no-ops, and the exports, video and
//! job renders (`--skip-video` in the bench) are skipped with their waits. `bench/run.py examples` renders all of
//! them with the built binary and compares the pictures. Each example's drawing must keep every element id apart
//! from the group names.
//!
//! Included from service.rs, so the service's own types and entry point are in scope.
use super::{Service, tool_call};
use crate::canvas_api::{script, script_ts, skill, testing::png};
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::AtomicUsize},
    time::{Duration, Instant},
};
use uuid::Uuid;

const EXPECTATIONS: &str = include_str!("../../bench/expectations.json");

/// The export formats a replay leaves out (the bench does the same under --skip-video).
const VIDEO: [&str; 4] = [
    "format: 'mp4'",
    "format: \"mp4\"",
    "format: 'gif'",
    "format: \"gif\"",
];

/// The calls an example declares as failing: their index and the text the failure must carry.
fn declared_failures(example: &str) -> Vec<(usize, String)> {
    let all: Value = serde_json::from_str(EXPECTATIONS).expect("bench/expectations.json");
    all[example]["expected_failures"]
        .as_array()
        .map(|list| {
            list.iter()
                .map(|entry| {
                    (
                        entry["index"].as_u64().expect("an index") as usize,
                        entry["contains"].as_str().unwrap_or_default().to_owned(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The picture an example declares (bench/fixtures), or the generated block the others are measured against.
fn picture(example: &str) -> Vec<u8> {
    let all: Value = serde_json::from_str(EXPECTATIONS).expect("bench/expectations.json");
    match all[example]["image"].as_str() {
        Some(name) => {
            let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("bench/fixtures")
                .join(name);
            fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        }
        None => png(400, 240),
    }
}

/// The engines an example runs on, as bench/expectations.json declares them (both when none is declared).
fn engines_of(example: &str) -> Vec<String> {
    let all: Value = serde_json::from_str(EXPECTATIONS).expect("bench/expectations.json");
    match all[example]["engines"].as_array() {
        Some(list) => list
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        None => vec!["rust".to_owned(), "ts".to_owned()],
    }
}

/// Why an example runs on fewer engines than the others (its `engines_note` in bench/expectations.json).
fn engines_note(example: &str) -> String {
    let all: Value = serde_json::from_str(EXPECTATIONS).expect("bench/expectations.json");
    all[example]["engines_note"]
        .as_str()
        .unwrap_or("no reason given")
        .to_owned()
}

/// A service rooted in its own folder, as the tests of this module use them.
fn service_in(root: &Path) -> Service {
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
        import_root: None,
        leases: crate::file_lease::Registry::at(root.join("leases")),
        share: None,
        share_handle: None,
    }
}

/// One `script` call through the MCP entry point; the answer's body and whether the reply was an error. The
/// TypeScript workers are shared, so a call refused only because they are all busy is asked again.
fn script_call(service: &Service, arguments: Value) -> (Value, bool) {
    let started = Instant::now();
    loop {
        let reply = tool_call(
            service,
            &json!({"name": "script", "arguments": arguments.clone()}),
            "example-replay",
        );
        let text = reply["content"][0]["text"].as_str().unwrap_or("null");
        let body: Value = serde_json::from_str(text).unwrap_or_else(|_| json!(text));
        if body.to_string().contains("script workers are busy")
            && started.elapsed() < Duration::from_secs(60)
        {
            std::thread::sleep(Duration::from_millis(20));
            continue;
        }
        return (body, reply["isError"] == true);
    }
}

/// What the replay has learned so far: the placeholder values, as the bench keeps them.
#[derive(Default)]
struct Ctx {
    values: HashMap<String, String>,
    revision: u64,
    workspaces: usize,
    document: Option<PathBuf>,
}

impl Ctx {
    fn set_revision(&mut self, revision: u64) {
        self.revision = revision;
        self.values
            .insert("revision".to_owned(), revision.to_string());
    }

    /// Replaces each $token whole (so $workspace_1 is not $workspace then _1); unknown tokens stay as written.
    fn fill(&self, text: &str) -> String {
        let mut out = String::new();
        let mut rest = text;
        while let Some(at) = rest.find('$') {
            out.push_str(&rest[..at]);
            let tail = &rest[at + 1..];
            let len = tail
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .count();
            let name = &tail[..len];
            match self.values.get(name) {
                Some(value) if len > 0 => out.push_str(value),
                _ => out.push_str(&rest[at..at + 1 + len]),
            }
            rest = &tail[len..];
        }
        out.push_str(rest);
        out
    }

    /// The arguments with placeholders filled in. A value that is only $revision is the revision, a number.
    fn fill_value(&self, value: &Value) -> Value {
        match value {
            Value::String(text) if text == "$revision" => json!(self.revision),
            Value::String(text) => json!(self.fill(text)),
            Value::Array(items) => Value::Array(items.iter().map(|v| self.fill_value(v)).collect()),
            Value::Object(map) => Value::Object(
                map.iter()
                    .map(|(key, item)| (key.clone(), self.fill_value(item)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }

    /// What a successful answer hands on, as the bench's `_script_value_update` and `_update_ctx` do.
    fn learn(&mut self, program: &str, answer: &Value) {
        if let Some(revision) = answer["revision"].as_u64() {
            self.set_revision(revision);
        }
        // A paused run's answer names the run a later resume call sends back ($run).
        if answer["status"] == "waiting"
            && let Some(run) = answer["run"].as_str()
        {
            self.values.insert("run".to_owned(), run.to_owned());
        }
        let Some(value) = answer.get("value").filter(|v| v.is_object()) else {
            return;
        };
        let id = value["id"].as_str().map(str::to_owned);
        if (program.contains("crtalo.open(") || program.contains("crtalo.create_drawing("))
            && let Some(id) = &id
        {
            self.values.insert("drawing".to_owned(), id.clone());
            if program.contains("crtalo.create_drawing(") {
                self.values.insert("job".to_owned(), id.clone());
            }
        }
        if let (Some(_), Some(revision)) = (&id, value["revision"].as_u64()) {
            self.set_revision(revision);
        }
        if value["status"] == "succeeded"
            && let Some(revision) = value["result"]["revision"].as_u64()
        {
            self.set_revision(revision);
        }
        if program.contains("crtalo.workspace.begin(")
            && let Some(workspace) = value["workspace"].as_str()
        {
            self.workspaces += 1;
            self.values
                .insert("workspace".to_owned(), workspace.to_owned());
            self.values.insert(
                format!("workspace_{}", self.workspaces),
                workspace.to_owned(),
            );
        }
        if let Some(path) = value["document_path"].as_str() {
            self.document = Some(PathBuf::from(path));
        }
    }
}

/// The folder the replays work in: example-replay under the first visible test base (see test_folders).
fn replay_root() -> PathBuf {
    crate::test_folders::visible_root("example-replay")
}

/// Replays one example on one engine, returning every problem found.
fn replay(
    service: &Service,
    example: &str,
    spec: &Value,
    scratch: &Path,
    engine: &str,
) -> Vec<String> {
    let folder = scratch.join("project");
    fs::create_dir_all(&folder).expect("project folder");
    // A stamp an example saves goes to this replay's own folder, never the user's library.
    crate::stamps::set_test_dir(Some(scratch.join("stamps")));
    let image = scratch.join("screenshot.png");
    fs::write(&image, picture(example)).expect("picture");
    let mut ctx = Ctx::default();
    ctx.values
        .insert("folder".to_owned(), folder.display().to_string());
    ctx.values
        .insert("image".to_owned(), image.display().to_string());
    let expected = declared_failures(example);
    let mut problems = Vec::new();
    let mut video_skipped = false;
    let calls = spec["calls"].as_array().expect("calls");
    for (i, call) in calls.iter().enumerate() {
        let program = skill::program_of(&call["arguments"]);
        // A call that needs a render (an export, a video, a plan with a video) or a job that one made.
        let renders = VIDEO.iter().any(|format| program.contains(format))
            || program.contains("crtalo.export(")
            || (program.contains("crtalo.create_drawing(") && program.contains("video"));
        if renders {
            video_skipped = true;
            continue;
        }
        if video_skipped
            && (program.contains("crtalo.wait(")
                || program.contains("crtalo.job(")
                || program.contains("'$job'"))
        {
            continue;
        }
        // The program goes to the service as one string, with its placeholders filled in. canvas.look
        // becomes a call that returns null: its picture is rendered by the bench, not here.
        let mut arguments = ctx.fill_value(&call["arguments"]);
        // A resume or cancel call has no program: its arguments are sent as they are.
        if let Some(map) = arguments.as_object_mut()
            && call["arguments"].get("code").is_some()
        {
            map.insert(
                "code".to_owned(),
                json!(ctx.fill(&program.replace("canvas.look(", "(() => null)("))),
            );
        }
        let (mut answer, mut failed) = script_call(service, arguments.clone());
        // A wait that still says running is sent again, as the bench sends it, until the job settles.
        let started = Instant::now();
        while !failed
            && program.contains("crtalo.wait(")
            && answer["value"]["status"] == "running"
            && started.elapsed() < Duration::from_secs(120)
        {
            (answer, failed) = script_call(service, arguments.clone());
        }
        let declared = expected.iter().find(|(index, _)| *index == i);
        match (failed, declared) {
            (true, Some((_, contains))) => {
                if !answer.to_string().contains(contains.as_str()) {
                    problems.push(format!(
                        "{engine} {example} call {i}: declared failure without {contains:?}: {answer}"
                    ));
                }
                ctx.learn(&program, &answer);
            }
            (true, None) => problems.push(format!(
                "{engine} {example} call {i} failed: {}",
                answer.to_string().chars().take(400).collect::<String>()
            )),
            (false, Some(_)) => problems.push(format!(
                "{engine} {example} call {i}: a declared failure succeeded"
            )),
            (false, None) => {
                ctx.learn(&program, &answer);
                if let Some(export) = answer["value"]["export"].as_object()
                    && export.get("format").and_then(Value::as_str) == Some("png")
                {
                    let path = export
                        .get("path")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let bytes = fs::read(path).unwrap_or_default();
                    if !bytes.starts_with(b"\x89PNG") {
                        problems.push(format!("{engine} {example} call {i}: no PNG at {path:?}"));
                    }
                }
            }
        }
    }
    // The drawing keeps every element id apart from the group names (the rule the sales chart relies on).
    if ctx.document.is_none() && !video_skipped {
        problems.push(format!("{engine} {example}: no drawing document was saved"));
    }
    if let Some(path) = &ctx.document {
        match fs::read_to_string(path) {
            Ok(text) => {
                let document: Value = serde_json::from_str(&text).expect("a drawing document");
                let elements = document["elements"].as_array().cloned().unwrap_or_default();
                let groups: BTreeSet<&str> = elements
                    .iter()
                    .filter_map(|e| e["group"].as_str())
                    .collect();
                for element in &elements {
                    if let Some(id) = element["id"].as_str()
                        && groups.contains(id)
                    {
                        problems.push(format!(
                            "{engine} {example}: {id} is both an element id and a group name"
                        ));
                    }
                }
            }
            Err(e) => problems.push(format!(
                "{engine} {example}: the drawing cannot be read: {e}"
            )),
        }
    }
    crate::stamps::set_test_dir(None);
    problems
}

#[test]
fn every_shipped_example_replays_through_the_script_only_service_on_each_engine() {
    script::force_enabled(Some(true));
    let mut engines = vec!["rust"];
    if script_ts::runtime().is_some() {
        engines.push("ts");
    } else {
        eprintln!("no JavaScript runtime here: the TypeScript replay is skipped");
    }
    let mut problems = Vec::new();
    for engine in engines {
        script::force_engine(Some(engine));
        for (path, spec) in skill::examples() {
            let name = path
                .trim_start_matches("examples/")
                .trim_end_matches(".json");
            // An example the bench runs on one engine only (its expectations say which, and why) is replayed there.
            if !engines_of(name).iter().any(|e| e == engine) {
                eprintln!("{engine} {name}: skipped here, {}", engines_note(name));
                continue;
            }
            // Under the crate's own target folder: a service refuses project folders with a hidden name part, and
            // some machines put TMPDIR in one.
            let scratch =
                replay_root().join(format!("{engine}-{name}-{}", Uuid::new_v4().simple()));
            fs::create_dir_all(&scratch).expect("scratch folder");
            // The service keeps its own folders under service/; the project folder is its sibling.
            let service = service_in(&scratch.join("service"));
            problems.extend(replay(&service, name, &spec, &scratch, engine));
            let _ = fs::remove_dir_all(&scratch);
        }
    }
    script::force_engine(None);
    script::force_enabled(None);
    assert!(problems.is_empty(), "{problems:#?}");
}
