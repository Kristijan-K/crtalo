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
        path: "styles.md",
        text: include_str!("../../skills/crtalo/styles.md"),
    },
    File {
        path: "templates.md",
        text: include_str!("../../skills/crtalo/templates.md"),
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
        path: "uml.md",
        text: include_str!("../../skills/crtalo/uml.md"),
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
        path: "function-reference.md",
        text: include_str!("../../skills/crtalo/function-reference.md"),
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
        path: "examples/effects-and-flows.json",
        text: include_str!("../../skills/crtalo/examples/effects-and-flows.json"),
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
    File {
        path: "examples/workspace-commit.json",
        text: include_str!("../../skills/crtalo/examples/workspace-commit.json"),
    },
    File {
        path: "examples/savepoint-search.json",
        text: include_str!("../../skills/crtalo/examples/savepoint-search.json"),
    },
    File {
        path: "examples/auto-repair-loop.json",
        text: include_str!("../../skills/crtalo/examples/auto-repair-loop.json"),
    },
    File {
        path: "examples/checklist-finish.json",
        text: include_str!("../../skills/crtalo/examples/checklist-finish.json"),
    },
    File {
        path: "examples/handoff-decision.json",
        text: include_str!("../../skills/crtalo/examples/handoff-decision.json"),
    },
    File {
        path: "examples/paused-run.json",
        text: include_str!("../../skills/crtalo/examples/paused-run.json"),
    },
    File {
        path: "examples/background-loop-job.json",
        text: include_str!("../../skills/crtalo/examples/background-loop-job.json"),
    },
    File {
        path: "examples/two-workspaces.json",
        text: include_str!("../../skills/crtalo/examples/two-workspaces.json"),
    },
    File {
        path: "examples/stamp-colours.json",
        text: include_str!("../../skills/crtalo/examples/stamp-colours.json"),
    },
];

/// The file at this path inside the skill folder. `tools.md` is the old name of
/// `function-reference.md`; it still resolves so existing skill readers keep working, and the answer
/// always names the canonical path.
pub fn file(path: &str) -> Option<&'static File> {
    let path = if path == "tools.md" {
        "function-reference.md"
    } else {
        path
    };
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
/// The shipped example files, parsed. Each is a script-only call sequence.
pub(crate) fn examples() -> Vec<(&'static str, Value)> {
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

#[cfg(test)]
/// A call's `code` as one program: examples write it as a list of lines, which are joined with newlines.
pub(crate) fn program_of(arguments: &Value) -> String {
    match arguments.get("code") {
        Some(Value::Array(lines)) => lines
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("\n"),
        Some(Value::String(text)) => text.clone(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas_api::{Profile, instructions};
    use std::path::{Path, PathBuf};

    fn folder() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("skills/crtalo")
    }

    /// One headless tool's definition, with scripting forced on for this thread so the script definition is
    /// listed whatever the environment says. The examples are checked against the script tool's schema.
    fn headless_tool(name: &str) -> Option<Value> {
        crate::canvas_api::script::force_enabled(Some(true));
        let found = crate::canvas_api::registry::catalogue(Profile::Headless)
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

    /// Placeholder tokens a program or argument may name: $drawing, $revision, $job, $folder, $image,
    /// $workspace, $workspace_N and $run (the waiting run's id, from the answer of a paused run). A token that
    /// uses one of those stems but is not one of them (a typo such as $drawings) is a problem; any other $name is
    /// JavaScript or a token reference (the component API's $brand).
    fn placeholder_problems(text: &str) -> Vec<String> {
        let mut problems = Vec::new();
        for (at, _) in text.match_indices('$') {
            let name: String = text[at + 1..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            let stem_known = [
                "drawing",
                "revision",
                "job",
                "folder",
                "image",
                "workspace",
                "run",
            ]
            .iter()
            .any(|stem| name.starts_with(stem));
            let known = [
                "drawing",
                "revision",
                "job",
                "folder",
                "image",
                "workspace",
                "run",
            ]
            .contains(&name.as_str())
                || name
                    .strip_prefix("workspace_")
                    .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
            if stem_known && !known {
                problems.push(format!("unknown placeholder ${name}"));
            }
        }
        problems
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
    fn function_reference_documents_every_tool_and_argument_by_called_name() {
        let doc = file("function-reference.md")
            .expect("function-reference.md")
            .text;
        // Check the script tool's section too, even though a default server
        // (and a plain `cargo test`) runs with scripting off: force it on
        // for this thread so its arguments are documented either way.
        crate::canvas_api::script::force_enabled(Some(true));
        let sections: Vec<(&str, &str)> = doc
            .split("\n### ")
            .skip(1)
            .map(|part| {
                let (heading, body) = part.split_once('\n').unwrap_or((part, ""));
                (heading, body)
            })
            .collect();
        // The Contents line lists exactly the functions the sections are headed by, in order.
        fn inline_code(text: &str) -> Vec<String> {
            text.split('`')
                .skip(1)
                .step_by(2)
                .map(str::to_owned)
                .collect()
        }
        let contents = doc
            .lines()
            .find(|line| line.starts_with("Contents:"))
            .expect("Contents line");
        let listed = inline_code(
            contents
                .split_once("[Functions](#functions):")
                .expect("Functions in Contents")
                .1,
        );
        let headed: Vec<String> = sections
            .iter()
            .flat_map(|(heading, _)| inline_code(heading))
            .collect();
        assert_eq!(
            listed, headed,
            "Contents does not match the section headings"
        );
        for tool in crate::canvas_api::registry::catalogue(Profile::Headless) {
            let name = tool["name"].as_str().expect("tool name");
            let entry = crate::canvas_api::registry::find(name).expect("registered tool");
            // The heading must name every JavaScript function the registry binds to this operation,
            // not its internal tool name.
            let calls: Vec<String> = if name == crate::canvas_api::registry::SCRIPT_TOOL {
                vec!["script".into()]
            } else {
                let mut calls = Vec::new();
                if entry.script == crate::canvas_api::registry::ScriptBinding::Tool {
                    calls.push(format!("canvas.{name}"));
                }
                for function in crate::canvas_api::registry::SERVICE_FUNCTIONS
                    .iter()
                    .filter(|function| function.tool == name)
                {
                    calls.push(format!("crtalo.{}", function.js));
                }
                assert!(!calls.is_empty(), "{name}: no script name to look for");
                calls
            };
            let (heading, section) = sections
                .iter()
                .find(|(heading, _)| {
                    calls
                        .iter()
                        .all(|call| heading.contains(&format!("`{call}`")))
                })
                .unwrap_or_else(|| {
                    panic!("function-reference.md has no section headed by {calls:?}")
                });
            let properties = tool["inputSchema"]["properties"]
                .as_object()
                .expect("properties");
            for argument in properties.keys() {
                assert!(
                    section.contains(&format!("`{argument}`")),
                    "function-reference.md section {heading} does not document {argument}"
                );
            }
        }
        // Also verify every script-only SERVICE_FUNCTIONS entry (tool == "script")
        // and every SCRIPT_FUNCTIONS entry is headed in function-reference.md.
        for function in crate::canvas_api::registry::SERVICE_FUNCTIONS
            .iter()
            .filter(|function| function.tool == crate::canvas_api::registry::SCRIPT_TOOL)
        {
            let call = format!("`crtalo.{}`", function.js);
            assert!(
                sections.iter().any(|(heading, _)| heading.contains(&call)),
                "function-reference.md has no section headed by {call}"
            );
        }
        for function in crate::canvas_api::registry::SCRIPT_FUNCTIONS {
            let call = format!("`canvas.{}`", function.name);
            assert!(
                sections.iter().any(|(heading, _)| heading.contains(&call)),
                "function-reference.md has no section headed by {call}"
            );
        }
        crate::canvas_api::script::force_enabled(None);
    }

    /// Every shipped example is a script-only call sequence: each call is a `script` call whose arguments
    /// are valid for the script tool's schema, whose program names only real placeholders, and the first
    /// drawing-creating program passes the project folder. The replay (example_replay_tests) runs them.
    #[test]
    fn every_example_is_a_script_only_call_sequence() {
        let examples = examples();
        assert!(examples.len() >= 28, "{} examples", examples.len());
        let schema = headless_tool("script").expect("the script tool");
        for (name, spec) in &examples {
            assert!(
                spec["title"].is_string() && spec["about"].is_string(),
                "{name}: needs title and about"
            );
            let calls = spec["calls"]
                .as_array()
                .unwrap_or_else(|| panic!("{name}: calls"));
            assert!(!calls.is_empty(), "{name}: no calls");
            let mut creating = 0;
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
                assert_eq!(
                    call["tool"], "script",
                    "{name} call {i}: shipped examples are script-only"
                );
                let mut arguments = call["arguments"].clone();
                let program = program_of(&arguments);
                let control =
                    arguments.get("resume").is_some() || arguments.get("cancel").is_some();
                if control {
                    // A resume or cancel call carries no program: it names its run and, for a resume, the answer.
                    for key in arguments.as_object().into_iter().flat_map(|map| map.keys()) {
                        assert!(
                            matches!(key.as_str(), "resume" | "cancel" | "answer"),
                            "{name} call {i}: a resume or cancel call names only resume, answer or cancel, not {key}"
                        );
                    }
                } else {
                    assert!(!program.trim().is_empty(), "{name} call {i}: empty code");
                }
                let mut problems = Vec::new();
                if !control && let Some(map) = arguments.as_object_mut() {
                    map.insert("code".into(), json!(program));
                }
                check(
                    &for_schema(&arguments),
                    &schema["inputSchema"],
                    "arguments",
                    &mut problems,
                );
                assert!(problems.is_empty(), "{name} call {i}: {problems:#?}");
                let mut bad = placeholder_problems(&program);
                for value in arguments
                    .as_object()
                    .into_iter()
                    .flat_map(|map| map.values())
                {
                    if let Some(text) = value.as_str() {
                        bad.extend(placeholder_problems(text));
                    }
                }
                assert!(bad.is_empty(), "{name} call {i}: {bad:?}");
                let creates =
                    program.contains("crtalo.open(") || program.contains("crtalo.create_drawing(");
                if creates && arguments.get("id").is_none() {
                    creating += 1;
                    if creating == 1 {
                        assert!(
                            program.contains("'$folder'") || program.contains("\"$folder\""),
                            "{name} call {i}: the creating program must pass folder: '$folder'"
                        );
                    }
                }
            }
            assert!(creating >= 1, "{name}: no creating program");
        }
    }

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
    fn the_placeholder_check_names_only_typos_of_the_real_placeholders() {
        assert!(
            placeholder_problems(
                "crtalo.open({folder: '$folder'}) $workspace_12 $drawing $revision"
            )
            .is_empty()
        );
        assert!(placeholder_problems("token '$brand' and ${x}").is_empty());
        assert_eq!(
            placeholder_problems("id: '$drawings'"),
            vec!["unknown placeholder $drawings".to_owned()]
        );
        assert_eq!(
            placeholder_problems("$workspace_x"),
            vec!["unknown placeholder $workspace_x".to_owned()]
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
