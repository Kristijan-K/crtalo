//! The Crtalo skill for coding agents, which lives in skills/crtalo. `crtalo install` writes one shared
//! copy and links it into each agent's skills folder (see agents.rs), and the headless server serves
//! the same files to any MCP client as resources at crtalo://skill/<path>, so both routes give the same text.
use serde_json::{Value, json};

/// The URI prefix of the skill's resources.
pub const PREFIX: &str = "crtalo://skill/";

/// One file of the skill: its path inside the folder and its text.
pub struct File {
    pub path: &'static str,
    pub text: &'static str,
}

/// Every file of skills/crtalo. A test fails when a file is added to the folder and not listed here.
pub const FILES: &[File] = &[
    File {
        path: "SKILL.md",
        text: include_str!("../../skills/crtalo/SKILL.md"),
    },
    File {
        path: "hand-drawing.md",
        text: include_str!("../../skills/crtalo/hand-drawing.md"),
    },
    File {
        path: "diagrams.md",
        text: include_str!("../../skills/crtalo/diagrams.md"),
    },
    File {
        path: "architecture.md",
        text: include_str!("../../skills/crtalo/architecture.md"),
    },
    File {
        path: "timeline.md",
        text: include_str!("../../skills/crtalo/timeline.md"),
    },
    File {
        path: "charts.md",
        text: include_str!("../../skills/crtalo/charts.md"),
    },
    File {
        path: "annotate.md",
        text: include_str!("../../skills/crtalo/annotate.md"),
    },
    File {
        path: "export-and-replay.md",
        text: include_str!("../../skills/crtalo/export-and-replay.md"),
    },
    File {
        path: "scripting.md",
        text: include_str!("../../skills/crtalo/scripting.md"),
    },
    File {
        path: "functions.md",
        text: include_str!("../../skills/crtalo/functions.md"),
    },
    File {
        path: "tools.md",
        text: include_str!("../../skills/crtalo/tools.md"),
    },
    File {
        path: "composition.md",
        text: include_str!("../../skills/crtalo/composition.md"),
    },
    File {
        path: "typography.md",
        text: include_str!("../../skills/crtalo/typography.md"),
    },
    File {
        path: "layout.md",
        text: include_str!("../../skills/crtalo/layout.md"),
    },
    File {
        path: "presentations.md",
        text: include_str!("../../skills/crtalo/presentations.md"),
    },
    File {
        path: "automation.md",
        text: include_str!("../../skills/crtalo/automation.md"),
    },
    File {
        path: "quality-review.md",
        text: include_str!("../../skills/crtalo/quality-review.md"),
    },
    File {
        path: "live-editing.md",
        text: include_str!("../../skills/crtalo/live-editing.md"),
    },
    File {
        path: "performance.md",
        text: include_str!("../../skills/crtalo/performance.md"),
    },
    File {
        path: "examples/README.md",
        text: include_str!("../../skills/crtalo/examples/README.md"),
    },
    File {
        path: "examples/annotate-screenshot.json",
        text: include_str!("../../skills/crtalo/examples/annotate-screenshot.json"),
    },
    File {
        path: "examples/checkout-plan.json",
        text: include_str!("../../skills/crtalo/examples/checkout-plan.json"),
    },
    File {
        path: "examples/cloud-architecture.json",
        text: include_str!("../../skills/crtalo/examples/cloud-architecture.json"),
    },
    File {
        path: "examples/auto-layout-diagram.json",
        text: include_str!("../../skills/crtalo/examples/auto-layout-diagram.json"),
    },
    File {
        path: "examples/fox-sleeping.json",
        text: include_str!("../../skills/crtalo/examples/fox-sleeping.json"),
    },
    File {
        path: "examples/import-diagrams.json",
        text: include_str!("../../skills/crtalo/examples/import-diagrams.json"),
    },
    File {
        path: "examples/inspector-repair.json",
        text: include_str!("../../skills/crtalo/examples/inspector-repair.json"),
    },
    File {
        path: "examples/login-sequence.json",
        text: include_str!("../../skills/crtalo/examples/login-sequence.json"),
    },
    File {
        path: "examples/login-wireframe.json",
        text: include_str!("../../skills/crtalo/examples/login-wireframe.json"),
    },
    File {
        path: "examples/orders-erd.json",
        text: include_str!("../../skills/crtalo/examples/orders-erd.json"),
    },
    File {
        path: "examples/teapot-still-life.json",
        text: include_str!("../../skills/crtalo/examples/teapot-still-life.json"),
    },
    File {
        path: "examples/sales-chart.json",
        text: include_str!("../../skills/crtalo/examples/sales-chart.json"),
    },
    File {
        path: "examples/feature-tour-scenes.json",
        text: include_str!("../../skills/crtalo/examples/feature-tour-scenes.json"),
    },
    File {
        path: "examples/presentation-five-slides.json",
        text: include_str!("../../skills/crtalo/examples/presentation-five-slides.json"),
    },
    File {
        path: "examples/dashboard-linked-charts.json",
        text: include_str!("../../skills/crtalo/examples/dashboard-linked-charts.json"),
    },
    File {
        path: "examples/timeline-milestones.json",
        text: include_str!("../../skills/crtalo/examples/timeline-milestones.json"),
    },
    File {
        path: "examples/script-restyle-existing.json",
        text: include_str!("../../skills/crtalo/examples/script-restyle-existing.json"),
    },
    File {
        path: "examples/screenshot-pins-callouts.json",
        text: include_str!("../../skills/crtalo/examples/screenshot-pins-callouts.json"),
    },
    File {
        path: "examples/large-document-bulk-edit.json",
        text: include_str!("../../skills/crtalo/examples/large-document-bulk-edit.json"),
    },
    File {
        path: "examples/script-rollback-recovery.json",
        text: include_str!("../../skills/crtalo/examples/script-rollback-recovery.json"),
    },
    File {
        path: "examples/component-library.json",
        text: include_str!("../../skills/crtalo/examples/component-library.json"),
    },
];

/// The file at this path inside the skill folder.
pub fn file(path: &str) -> Option<&'static File> {
    FILES.iter().find(|file| file.path == path)
}

/// The MIME type of a skill file.
pub fn mime(path: &str) -> &'static str {
    if path.ends_with(".json") {
        "application/json"
    } else {
        "text/markdown"
    }
}

/// The resources/list entries for the skill files.
pub fn resources() -> Vec<Value> {
    FILES
        .iter()
        .map(|file| {
            json!({
                "uri": format!("{PREFIX}{}", file.path),
                "name": format!("crtalo-skill/{}", file.path),
                "title": format!("Crtalo skill: {}", file.path),
                "mimeType": mime(file.path),
                "description": "Part of the Crtalo skill for coding agents, the same text as skills/crtalo.",
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas_api::testing::{Recorder, png};
    use crate::canvas_api::{Draft, Mode, Profile, call as run, instructions, tools};
    use crate::scene::Document;
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use std::path::{Path, PathBuf};

    fn folder() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("skills/crtalo")
    }

    /// One headless tool's definition on the explicit full surface, which the skill's examples are
    /// checked against (the script-only default lists just `script`). Scripting is forced on for
    /// this thread so the script definition is listed whatever the environment says.
    fn headless_tool(name: &str) -> Option<Value> {
        let _surface =
            crate::canvas_api::registry::pin_surface(crate::canvas_api::registry::Surface::Full);
        crate::canvas_api::script::force_enabled(Some(true));
        let found = tools(Profile::Headless)
            .into_iter()
            .find(|tool| tool["name"] == name);
        crate::canvas_api::script::force_enabled(None);
        found
    }

    /// Every file under a folder, as paths relative to it with / separators.
    fn list_files(dir: &Path, prefix: &str, out: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).expect("skill folder") {
            let entry = entry.expect("folder entry");
            let name = entry.file_name().to_string_lossy().into_owned();
            let relative = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            if entry.file_type().expect("file type").is_dir() {
                list_files(&entry.path(), &relative, out);
            } else {
                out.push(relative);
            }
        }
    }

    fn examples() -> Vec<(&'static str, Value)> {
        FILES
            .iter()
            .filter(|file| file.path.starts_with("examples/") && file.path.ends_with(".json"))
            .map(|file| {
                let spec = serde_json::from_str(file.text)
                    .unwrap_or_else(|e| panic!("{} is not JSON: {e}", file.path));
                (file.path, spec)
            })
            .collect()
    }

    fn kind_matches(value: &Value, kind: &str) -> bool {
        match kind {
            "string" => value.is_string(),
            "number" => value.is_number(),
            "integer" => value.is_i64() || value.is_u64(),
            "boolean" => value.is_boolean(),
            "array" => value.is_array(),
            "object" => value.is_object(),
            "null" => value.is_null(),
            _ => false,
        }
    }

    /// Checks a value against the part of JSON Schema the tool schemas use: type, enum, properties,
    /// required, items, minItems, maxItems, minimum, maximum and anyOf. Unknown fields are problems.
    fn check(value: &Value, schema: &Value, path: &str, problems: &mut Vec<String>) {
        if let Some(options) = schema.get("anyOf").and_then(Value::as_array) {
            let matched = options.iter().any(|option| {
                let mut trial = Vec::new();
                check(value, option, path, &mut trial);
                trial.is_empty()
            });
            if !matched {
                problems.push(format!("{path}: matches none of the allowed forms"));
            }
            return;
        }
        if let Some(kind) = schema.get("type") {
            let kinds: Vec<&str> = match kind {
                Value::String(one) => vec![one.as_str()],
                Value::Array(many) => many.iter().filter_map(Value::as_str).collect(),
                _ => Vec::new(),
            };
            if !kinds.iter().any(|kind| kind_matches(value, kind)) {
                problems.push(format!("{path}: expected {kinds:?}, got {value}"));
                return;
            }
        }
        if let Some(allowed) = schema.get("enum").and_then(Value::as_array)
            && !allowed.contains(value)
        {
            problems.push(format!("{path}: {value} is not one of {allowed:?}"));
        }
        if let Some(number) = value.as_f64() {
            if let Some(min) = schema.get("minimum").and_then(Value::as_f64)
                && number < min
            {
                problems.push(format!("{path}: {number} is below {min}"));
            }
            if let Some(max) = schema.get("maximum").and_then(Value::as_f64)
                && number > max
            {
                problems.push(format!("{path}: {number} is above {max}"));
            }
        }
        if let Some(items) = value.as_array() {
            if let Some(min) = schema.get("minItems").and_then(Value::as_u64)
                && (items.len() as u64) < min
            {
                problems.push(format!("{path}: needs at least {min} items"));
            }
            if let Some(max) = schema.get("maxItems").and_then(Value::as_u64)
                && (items.len() as u64) > max
            {
                problems.push(format!("{path}: allows at most {max} items"));
            }
            if let Some(item_schema) = schema.get("items") {
                for (i, item) in items.iter().enumerate() {
                    check(item, item_schema, &format!("{path}[{i}]"), problems);
                }
            }
        }
        if let Some(object) = value.as_object() {
            if let Some(properties) = schema.get("properties").and_then(Value::as_object) {
                for (key, item) in object {
                    match properties.get(key) {
                        Some(item_schema) => {
                            check(item, item_schema, &format!("{path}.{key}"), problems)
                        }
                        None => problems.push(format!("{path}: unknown field {key}")),
                    }
                }
            }
            if let Some(required) = schema.get("required").and_then(Value::as_array) {
                for name in required.iter().filter_map(Value::as_str) {
                    if !object.contains_key(name) {
                        problems.push(format!("{path}: {name} is required"));
                    }
                }
            }
        }
    }

    /// Placeholders stand in for values of the right type, so the schema check needs no drawing.
    fn for_schema(value: &Value) -> Value {
        match value {
            Value::String(text) if text == "$revision" => json!(0),
            Value::String(text) if text.starts_with('$') => json!(&text[1..]),
            Value::Array(list) => Value::Array(list.iter().map(for_schema).collect()),
            Value::Object(map) => Value::Object(
                map.iter()
                    .map(|(key, item)| (key.clone(), for_schema(item)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }

    /// Placeholders resolved for an in-process run: the drawing's real revision and a picture.
    fn for_draft(value: &Value, revision: u64, image: &str) -> Value {
        match value {
            Value::String(text) if text == "$revision" => json!(revision),
            Value::String(text) if text == "$image" => json!(image),
            Value::String(text) if text.starts_with('$') => json!("placeholder"),
            Value::Array(list) => Value::Array(
                list.iter()
                    .map(|item| for_draft(item, revision, image))
                    .collect(),
            ),
            Value::Object(map) => Value::Object(
                map.iter()
                    .map(|(key, item)| (key.clone(), for_draft(item, revision, image)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }

    /// Opens a drawing the way canvas_open does, for the drawing tools that run in-process.
    fn open(arguments: &Value) -> Draft {
        let fallback = crate::export::spec::default_canvas_size();
        let size = arguments
            .get("size")
            .and_then(Value::as_array)
            .map_or(fallback, |pair| {
                [
                    pair[0].as_f64().unwrap_or(fallback[0] as f64) as f32,
                    pair[1].as_f64().unwrap_or(fallback[1] as f64) as f32,
                ]
            });
        let mode = arguments
            .get("mode")
            .and_then(Value::as_str)
            .and_then(|name| Mode::ALL.into_iter().find(|mode| mode.name() == name))
            .unwrap_or(Mode::Draw);
        let mut document = Document::default();
        document.meta.title = arguments
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("Untitled drawing")
            .to_owned();
        let mut draft = Draft::new(document, 0, Profile::Headless, mode);
        draft.canvas = [0.0, 0.0, size[0], size[1]];
        draft.brief = arguments
            .get("brief")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        draft.dark = arguments.get("theme").and_then(Value::as_str) == Some("dark");
        draft
    }

    #[test]
    fn the_folder_and_the_served_files_are_the_same() {
        let mut on_disk = Vec::new();
        list_files(&folder(), "", &mut on_disk);
        for path in &on_disk {
            assert!(
                file(path).is_some(),
                "{path} is in skills/crtalo but not in FILES"
            );
        }
        assert_eq!(on_disk.len(), FILES.len());
        for file in FILES {
            assert!(!file.text.trim().is_empty(), "{} is empty", file.path);
        }
    }

    #[test]
    fn skill_md_points_to_every_reference_file() {
        let skill = file("SKILL.md").expect("SKILL.md").text;
        for path in FILES
            .iter()
            .map(|file| file.path)
            .filter(|path| path.ends_with(".md") && *path != "SKILL.md")
        {
            assert!(skill.contains(path), "SKILL.md does not point to {path}");
        }
        assert!(skill.starts_with("---\nname: crtalo\ndescription: "));
    }

    #[test]
    fn tools_md_documents_every_tool_and_argument() {
        let _surface =
            crate::canvas_api::registry::pin_surface(crate::canvas_api::registry::Surface::Full);
        let doc = file("tools.md").expect("tools.md").text;
        // Check the script tool's section too, even though a default server
        // (and a plain `cargo test`) runs with scripting off: force it on
        // for this thread so its arguments are documented either way.
        crate::canvas_api::script::force_enabled(Some(true));
        for tool in tools(Profile::Headless) {
            let name = tool["name"].as_str().expect("tool name");
            let heading = format!("### \u{60}{name}\u{60}");
            let start = doc
                .find(&heading)
                .unwrap_or_else(|| panic!("tools.md has no section {heading}"));
            let rest = &doc[start + heading.len()..];
            let section = &rest[..rest.find("\n### ").unwrap_or(rest.len())];
            let properties = tool["inputSchema"]["properties"]
                .as_object()
                .expect("properties");
            for argument in properties.keys() {
                assert!(
                    section.contains(&format!("\u{60}{argument}\u{60}")),
                    "tools.md section {name} does not document {argument}"
                );
            }
        }
        crate::canvas_api::script::force_enabled(None);
    }

    #[test]
    fn every_example_is_a_valid_call_sequence() {
        let examples = examples();
        assert!(examples.len() >= 8, "{} examples", examples.len());
        for (name, spec) in &examples {
            assert!(
                spec["title"].is_string() && spec["about"].is_string(),
                "{name}: needs title and about"
            );
            let calls = spec["calls"]
                .as_array()
                .unwrap_or_else(|| panic!("{name}: calls"));
            assert!(!calls.is_empty(), "{name}: no calls");
            for (i, call) in calls.iter().enumerate() {
                let object = call
                    .as_object()
                    .unwrap_or_else(|| panic!("{name} call {i}"));
                for key in object.keys() {
                    assert!(
                        matches!(key.as_str(), "note" | "tool" | "arguments"),
                        "{name} call {i}: unknown key {key}"
                    );
                }
                let tool = call["tool"]
                    .as_str()
                    .unwrap_or_else(|| panic!("{name} call {i}: tool"));
                let definition = headless_tool(tool).unwrap_or_else(|| {
                    panic!("{name} call {i}: {tool} is not a tool of the headless server")
                });
                let mut problems = Vec::new();
                check(
                    &for_schema(&call["arguments"]),
                    &definition["inputSchema"],
                    "arguments",
                    &mut problems,
                );
                assert!(
                    problems.is_empty(),
                    "{name} call {i} ({tool}): {problems:#?}"
                );
            }
        }
    }

    /// The drawing tools run in-process on a draft, so each example's edits must succeed here too.
    /// Service-only tools (export, wait, list, create_drawing, get_drawing, open_in_editor) and a
    /// canvas_open that continues a job are checked against the schema only.
    #[test]
    fn every_example_runs_through_the_drawing_tools() {
        let image = format!("data:image/png;base64,{}", STANDARD.encode(png(400, 240)));
        for (name, spec) in examples() {
            let mut draft: Option<Draft> = None;
            let mut host = Recorder::default();
            // Per-call script state for this example, kept the way the
            // headless service keeps a drawing's library, memory and (TS)
            // session between script calls.
            let mut script_library = String::new();
            let mut script_memory = serde_json::Map::new();
            let mut script_session: Option<Vec<u8>> = None;
            let mut script_failures = 0usize;
            let mut script_recovered = false;
            for (i, call) in spec["calls"].as_array().expect("calls").iter().enumerate() {
                let tool = call["tool"].as_str().expect("tool");
                let revision = draft.as_ref().map_or(0, |draft| draft.revision);
                let mut arguments = for_draft(&call["arguments"], revision, &image);
                match tool {
                    "canvas_open" if arguments.get("id").is_none() => {
                        draft = Some(open(&arguments));
                    }
                    "draw" | "fill" | "letter" | "shapes" | "diagram" | "look" | "revise"
                    | "edit_content" | "place" | "pins" | "scenes" | "picture" | "callouts"
                    | "timeline_edit" | "chart_edit" | "layout_align" | "tidy" | "auto_layout"
                    | "components" | "get_state" | "finish" => {
                        let current = draft.as_mut().unwrap_or_else(|| {
                            panic!("{name} call {i}: {tool} before canvas_open")
                        });
                        if let Some(map) = arguments.as_object_mut() {
                            map.remove("id");
                        }
                        let result = run(current, tool, &arguments, &mut host);
                        assert!(!result.error, "{name} call {i} ({tool}): {}", result.value);
                    }
                    "script" => {
                        let current = draft.as_mut().unwrap_or_else(|| {
                            panic!("{name} call {i}: script before canvas_open")
                        });
                        if let Some(map) = arguments.as_object_mut() {
                            map.remove("id");
                            map.remove("revision");
                        }
                        let library_given = arguments
                            .get("library")
                            .and_then(Value::as_str)
                            .map(str::to_owned);
                        let code = arguments
                            .get("code")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned();
                        let keep =
                            arguments.get("on_error").and_then(Value::as_str) != Some("rollback");
                        let reset = arguments
                            .get("reset")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        let has_clear = |name: &str| {
                            arguments
                                .get("clear")
                                .and_then(Value::as_array)
                                .is_some_and(|items| {
                                    items.iter().any(|item| item.as_str() == Some(name))
                                })
                        };
                        let library_now = if has_clear("library") && library_given.is_none() {
                            String::new()
                        } else {
                            library_given
                                .clone()
                                .unwrap_or_else(|| script_library.clone())
                        };
                        let context = crate::canvas_api::script::Context {
                            library: library_now.clone(),
                            memory: script_memory.clone(),
                            session: if reset || library_given.is_some() {
                                None
                            } else {
                                script_session.clone()
                            },
                            reset,
                            library_given: library_given.is_some() || has_clear("library"),
                            clear_memory: has_clear("memory"),
                            clear_library: has_clear("library"),
                            clear_declarations: has_clear("declarations"),
                            service: false,
                            read_only: false,
                            spec: None,
                            key: name.to_owned(),
                            keep,
                        };
                        let outcome =
                            crate::canvas_api::script::run_in(current, &code, &context, &mut host);
                        if outcome.ok {
                            if script_failures > 0 {
                                script_recovered = true;
                            }
                            script_library = library_now;
                            script_memory = outcome.memory.clone();
                            script_session = outcome.session.clone();
                        } else if outcome.kept {
                            // A kept checkpoint is a demonstrated recovery
                            // step, not a test failure: the example must go
                            // on to a successful script call (checked below)
                            // and the bench service tests pin down which
                            // call index fails and how.
                            script_failures += 1;
                            script_library = library_now;
                            script_memory = outcome.memory.clone();
                            script_session = outcome.session.clone();
                        } else {
                            // Rolled back whole: drawing, library and memory
                            // are as they were before the call.
                            script_failures += 1;
                        }
                    }
                    _ => {}
                }
            }
            assert!(
                script_failures == 0 || script_recovered,
                "{name}: a script call failed (kept or rolled back) but no later script call succeeded to recover"
            );
        }
    }

    /// The checker itself must reject bad calls, or the example tests above would prove nothing.
    #[test]
    fn the_schema_check_rejects_unknown_fields_and_bad_values() {
        let draw = headless_tool("draw").expect("draw");
        let mut problems = Vec::new();
        let call = json!({"id": "x", "revision": 0, "text": "hi", "stage": "sketch", "strokes": [{"points": [[1, 1], [2, 2]], "hand": "clean"}]});
        check(&call, &draw["inputSchema"], "arguments", &mut problems);
        let all = problems.join("\n");
        assert!(all.contains("unknown field text"), "{all}");
        assert!(
            all.contains("arguments.stage: \"sketch\" is not one of"),
            "{all}"
        );
        assert!(
            all.contains("arguments.strokes[0]: unknown field hand"),
            "{all}"
        );
        let mut problems = Vec::new();
        check(
            &json!({"id": "x", "revision": "0"}),
            &draw["inputSchema"],
            "arguments",
            &mut problems,
        );
        assert!(
            problems
                .iter()
                .any(|p| p.contains("arguments.revision: expected")),
            "{problems:?}"
        );
        assert!(
            problems.iter().any(|p| p.contains("strokes is required")),
            "{problems:?}"
        );
    }

    #[test]
    fn resources_list_and_read_every_file() {
        let listed = resources();
        assert_eq!(listed.len(), FILES.len());
        for file in FILES {
            let uri = format!("{PREFIX}{}", file.path);
            assert!(
                listed.iter().any(|entry| entry["uri"] == uri.as_str()),
                "{uri} is not listed"
            );
            assert_eq!(
                mime(file.path),
                if file.path.ends_with(".json") {
                    "application/json"
                } else {
                    "text/markdown"
                }
            );
        }
        assert!(file("../Cargo.toml").is_none());
    }

    #[test]
    fn instructions_send_clients_to_the_skill_and_the_guide() {
        let text = instructions(Profile::Headless);
        for word in [
            "crtalo skill",
            "crtalo://skill/SKILL.md",
            "crtalo://guide/drawing",
            "diagram",
            "lane",
        ] {
            assert!(text.contains(word), "instructions do not mention {word}");
        }
        // The script-only instructions carry the forms of every call, so they are longer than the
        // old direct-tool text; the budget keeps them to one screen of guidance.
        assert!(text.len() < 2_000, "{} bytes", text.len());
    }
}
