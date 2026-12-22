//! The `crtalo.<name>(args)` service functions a program calls, shared by every host.
//!
//! The table is `registry::SERVICE_FUNCTIONS`; this module holds what every host applies to it:
//! the refusal rule (a function with outside effects does not run inside a drawing run, because a
//! drawing rollback could not undo it), the conversion of a tool's MCP-shaped answer into the value
//! a program gets, and the reader for the skill's reference files, which the editor agent may use.
//! The handlers that need the headless service live with the service (`headless/service_calls.rs`).
//! The editor and live hosts (`scoped_script.rs`) answer `skill`, `style`, `styles.list`,
//! `templates.list`, `packs`, `help`, and `progress`.
use super::ToolResult;
use super::registry::{self, Effect};
use serde_json::{Value, json};

/// Why a service function may not run in this run, or None when it may. A service-level run
/// (no drawing) may call every function; a drawing run may call the read-only ones.
pub(crate) fn refusal(name: &str, service_run: bool) -> Option<String> {
    let Some(function) = registry::service_fn(name) else {
        return Some(format!(
            "crtalo.{name} is not a Crtalo function. The functions are: {}",
            registry::service_names().join(", ")
        ));
    };
    if service_run || function.effect == Effect::ReadOnly {
        return None;
    }
    Some(format!(
        "crtalo.{name} changes something outside the drawing, and a drawing run's rollback cannot undo that, so it is refused inside this drawing's script. Run it in its own script call without id (a service-level run, with code only), then continue the drawing with the id it names."
    ))
}

/// The value a program gets from one MCP-shaped answer: the JSON of its text, or the text when that
/// is not JSON. An error answer throws its message (its `error` field when it has one). Pictures are
/// not returned to a program; a look is a canvas.look call inside a drawing run.
pub(crate) fn payload(reply: Value) -> Result<Value, String> {
    let text = reply["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let parsed = serde_json::from_str::<Value>(&text).unwrap_or_else(|_| json!(text));
    if reply["isError"] == true {
        let mut message = match parsed.get("error").and_then(Value::as_str) {
            Some(message) => message.to_owned(),
            None => text,
        };
        // A refused plan or call lists each problem; a program needs them to fix the call, so they
        // go into the message as the canvas bindings already print them (`path: problem; ...`).
        let details: Vec<String> = parsed
            .get("problems")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|p| {
                Some(format!(
                    "{}: {}",
                    p["path"].as_str()?,
                    p["problem"].as_str()?
                ))
            })
            .collect();
        if !details.is_empty() {
            message = format!("{message} {}", details.join("; "));
        }
        return Err(message);
    }
    Ok(parsed)
}

#[cfg(test)]
mod payload_tests {
    use super::payload;
    use serde_json::json;

    #[test]
    fn a_refused_call_throws_its_problems_as_well_as_its_summary() {
        let refused = json!({"isError": true, "content": [{"type": "text", "text": json!({
            "error": "2 problems; nothing was changed. Fix all of them and send the call again.",
            "problems": [
                {"path": "plan.elements[1].style.stroke_colr", "problem": "unknown field; did you mean `stroke`?"},
                {"path": "plan.title", "problem": "required"}
            ]
        }).to_string()}]});
        let message = payload(refused).unwrap_err();
        assert!(
            message.starts_with("2 problems; nothing was changed."),
            "{message}"
        );
        assert!(
            message.contains("plan.elements[1].style.stroke_colr: unknown field"),
            "{message}"
        );
        assert!(message.contains("plan.title: required"), "{message}");
        let plain = json!({"isError": true, "content": [{"type": "text", "text": json!({"error": "no drawing"}).to_string()}]});
        assert_eq!(payload(plain).unwrap_err(), "no drawing");
    }
}

/// `crtalo.style()`, `crtalo.style(slug)` or `crtalo.style({slug})`: one style's Markdown. With no argument it is the
/// default style the person chose (the built-in one unless they set another). A read, so every run may call it.
pub(crate) fn style(args: &Value) -> Result<Value, String> {
    const USAGE: &str = "crtalo.style takes a slug or nothing: crtalo.style() for the default style, crtalo.style('blueprint') or crtalo.style({slug})";
    let default = crate::styles::default_slug();
    let slug = match args {
        Value::Null => default.as_str(),
        Value::String(slug) => slug.as_str(),
        Value::Object(map) if map.keys().all(|key| key == "slug") => match map.get("slug") {
            None => default.as_str(),
            Some(slug) => slug.as_str().ok_or(USAGE)?,
        },
        _ => return Err(USAGE.into()),
    };
    let style = crate::styles::read(slug)?;
    Ok(json!({
        "slug": style.slug,
        "name": style.name,
        "builtin": style.builtin,
        "markdown": style.markdown,
        "is_default": slug == default,
    }))
}

/// `crtalo.styles.list()`: the styles, default first, and the slug of the default style. Takes no arguments.
pub(crate) fn styles_list(args: &Value) -> Result<Value, String> {
    let none = args.is_null() || args.as_object().is_some_and(serde_json::Map::is_empty);
    if !none {
        return Err("crtalo.styles.list takes no arguments".into());
    }
    Ok(json!({"styles": crate::styles::list(), "default": crate::styles::default_slug()}))
}

/// `crtalo.templates.list()`: built-in starters first, then user templates sorted by name. Takes no arguments.
pub(crate) fn templates_list(args: &Value) -> Result<Value, String> {
    let none = args.is_null() || args.as_object().is_some_and(serde_json::Map::is_empty);
    if !none {
        return Err("crtalo.templates.list takes no arguments".into());
    }
    Ok(json!({"templates": crate::templates::list()}))
}

/// `crtalo.packs()`: installed shape packs with their licence, enabled state and shape counts.
/// Local files only; nothing is downloaded. Takes no arguments.
pub(crate) fn packs(args: &Value) -> Result<Value, String> {
    let none = args.is_null() || args.as_object().is_some_and(serde_json::Map::is_empty);
    if !none {
        return Err("crtalo.packs takes no arguments".into());
    }
    Ok(super::stencils::packs_json(&crate::packs::Registry::load()))
}

/// `crtalo.skill(file)` or `crtalo.skill({file})`: one reference file of the crtalo skill.
pub(crate) fn skill(args: &Value) -> Result<Value, String> {
    let arguments = match args {
        Value::String(file) => json!({"file": file}),
        other => other.clone(),
    };
    match super::work_mode::read_skill(&arguments) {
        Ok(result) if result.error => Err(message_of(&result)),
        Ok(result) => Ok(result.value),
        Err(problems) => Err(message_of(&ToolResult::from(problems))),
    }
}

fn message_of(result: &ToolResult) -> String {
    result
        .value
        .get("error")
        .and_then(Value::as_str)
        .map_or_else(|| result.value.to_string(), str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drawing_run_refuses_only_the_functions_with_outside_effects() {
        for name in [
            "open",
            "export",
            "stamp_add",
            "preview.apply",
            "preview.discard",
            "styles.create",
            "styles.open",
            "styles.set_default",
            "templates.create",
            "templates.open",
            "templates.delete",
            "documents.inspect",
            "documents.prepare",
            "documents.discard",
            "share.create",
            "share.link",
            "share.pause",
            "share.resume",
            "share.revoke",
            "share.disable_web",
        ] {
            let message = refusal(name, false).unwrap_or_else(|| panic!("{name} allowed"));
            assert!(message.contains("own script call without id"), "{message}");
        }
        for name in [
            "list",
            "job",
            "wait",
            "stamps",
            "skill",
            "style",
            "styles.list",
            "templates.list",
            "packs",
            "documents.status",
            "share.list",
        ] {
            assert!(refusal(name, false).is_none(), "{name}");
        }
        for name in ["open", "export", "stamp_add", "list"] {
            assert!(refusal(name, true).is_none(), "{name} in a service run");
        }
        let unknown = refusal("nope", true).unwrap();
        assert!(unknown.contains("not a Crtalo function"), "{unknown}");
    }

    #[test]
    fn a_tool_answer_becomes_the_value_or_the_message_a_program_throws() {
        let ok = ToolResult::ok(json!({"id": "d1", "revision": 2})).to_mcp();
        assert_eq!(payload(ok).unwrap(), json!({"id": "d1", "revision": 2}));
        let text = ToolResult::ok(json!("plain")).to_mcp();
        assert_eq!(payload(text).unwrap(), json!("plain"));
        let failed = ToolResult::error("Unknown job").to_mcp();
        assert_eq!(payload(failed).unwrap_err(), "Unknown job");
    }

    #[test]
    fn skill_takes_a_file_name_or_an_object_and_refuses_anything_else() {
        let by_name = skill(&json!("hand-drawing.md")).unwrap();
        assert!(by_name["text"].as_str().unwrap().len() > 100);
        assert_eq!(skill(&json!({"file": "hand-drawing.md"})).unwrap(), by_name);
        let missing = skill(&json!("missing.md")).unwrap_err();
        assert!(missing.contains("Available"), "{missing}");
    }
}
