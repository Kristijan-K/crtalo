//! Tool dispatch: the one tool_as entry the service routes through, and the shared
//! path for tools that act on one drawing. The routing table stays here so a new tool
//! is a one-arm change; drawing work itself lives in the sibling modules.

use super::super::Service;
use super::export_orch::export;
use super::lifecycle::{import_copy, list, open, open_editor, stamps, wait};
use super::persistence::{
    commit, dir, document_path, drawing_host, failure, load, result, write_preview, write_review,
};
use super::preview;
use super::script_tx::script_call;
use crate::canvas_api::{self, live, script};
use serde_json::{Value, json};
/// Runs one tool. `client` names the agent making the call (see `agents::holder_label`): a chat
/// that draws in a window is labelled with it.
pub(crate) fn tool_as(s: &Service, name: &str, args: &Value, client: &str) -> Option<Value> {
    Some(match name {
        "canvas_open" => result(open(s, args, client)),
        "list" => result(list(s, args)),
        "stamps" => result(stamps(args, crate::stamps::dir())),
        "wait" => result(wait(s, args)),
        "open_in_editor" => result(open_editor(s, args)),
        "export" => result(export(s, args)),
        "import_copy" => result(import_copy(s, args)),
        "script" if script::enabled() => result(script_call(s, args)),
        "apply_preview" => result(preview::apply_preview_call(s, args)),
        "draw" | "fill" | "letter" | "shapes" | "look" | "revise" | "place" | "pins" | "scenes"
        | "callouts" | "finish" | "get_state" | "inspect" | "layout_align" | "tidy"
        | "auto_layout" | "diagram" | "picture" | "edit_content" | "timeline_edit"
        | "chart_edit" | "components" => result(drawing_call(s, name, args)),
        _ => return None,
    })
}

/// The tool entry for callers that do not say which agent they are (tests).
#[cfg(test)]
pub(crate) fn tool(s: &Service, name: &str, args: &Value) -> Option<Value> {
    tool_as(s, name, args, &crate::agents::holder_label(None, None))
}

pub(super) fn split_id(args: &Value) -> Result<(String, Value), Value> {
    let mut map = args
        .as_object()
        .cloned()
        .ok_or_else(|| failure("arguments must be an object"))?;
    let id = map
        .remove("id")
        .and_then(|v| v.as_str().map(str::to_owned))
        .ok_or_else(|| failure("id is required"))?;
    Ok((id, Value::Object(map)))
}

fn drawing_call(s: &Service, name: &str, args: &Value) -> Result<Value, Value> {
    let (id, mut rest) = split_id(args)?;
    // A preview never reaches a live window or the tool parsers: it is refused for
    // non-editing tools here, refused for live drawings in preview::drawing_preview,
    // and otherwise dry-run by that module. 'preview: false' is a normal call.
    // auto_layout is exempt from all of that: its preview:true is native plan-only
    // semantics (positions/routes, no mutation, no revision) that predate token
    // previews, in every mode. It is neither intercepted here nor stripped, so the
    // tool itself plans (or, with preview:false, applies) wherever it runs.
    if name != "auto_layout" {
        let is_preview = preview::flag(&rest).map_err(failure)?;
        if is_preview {
            if !preview::EDITING_TOOLS.contains(&name) {
                return Err(failure(format!(
                    "preview:true is only supported for editing tools (draw, fill, letter, shapes, revise, place, pins, scenes, callouts, layout_align, tidy, diagram, picture, edit_content, timeline_edit, chart_edit and script); {name} changes nothing to save, so call it normally"
                )));
            }
            return preview::drawing_preview(s, name, args);
        }
        if let Some(map) = rest.as_object_mut() {
            map.remove("preview");
        }
    }
    let window = s
        .live
        .lock()
        .map_err(|_| failure("Live canvas unavailable"))?
        .get(&id)
        .cloned();
    if let Some(window) = window {
        let answer = match live::call(&window, &id, name, &rest) {
            Ok(answer) => answer,
            Err(error) => {
                if let Ok(mut windows) = s.live.lock() {
                    windows.remove(&id);
                }
                return Err(failure(error));
            }
        };
        let finished = answer
            .pointer("/content/0/text")
            .and_then(Value::as_str)
            .and_then(|s| serde_json::from_str::<Value>(s).ok())
            .is_some_and(|v| v["finished"] == true);
        if name == "finish"
            && finished
            && let Ok(mut windows) = s.live.lock()
        {
            windows.remove(&id);
        }
        return Ok(answer);
    }
    if matches!(
        name,
        "draw"
            | "fill"
            | "letter"
            | "shapes"
            | "revise"
            | "place"
            | "pins"
            | "scenes"
            | "callouts"
            | "layout_align"
            | "tidy"
            | "auto_layout"
            | "diagram"
            | "picture"
            | "edit_content"
            | "timeline_edit"
            | "chart_edit"
            | "components"
    ) && rest.get("revision").is_none_or(Value::is_null)
    {
        return Err(failure(
            "revision is required for edits; use the revision returned by canvas_open or the last edit",
        ));
    }
    let lock = s.drawing_lock(&id).map_err(failure)?;
    let _guard = lock.lock().map_err(|_| failure("Drawing unavailable"))?;
    let dir = dir(s, &id).map_err(failure)?;
    let _file_lock = crate::persistence::lock_document(&document_path(&dir)).map_err(failure)?;
    let (mut draft, mut job, dir, before) = load(s, &id).map_err(|e| e.to_mcp())?;
    if matches!(job.status.as_str(), "queued" | "running") {
        return Err(failure("The drawing is busy; wait for its job to finish"));
    }
    let revision = draft.revision;
    let mut host = drawing_host(&dir, &draft.assets);
    host.files = true;
    let mut answer = canvas_api::call(&mut draft, name, &rest, &mut host);
    if !answer.error {
        if revision != draft.revision {
            commit(s, &dir, &mut job, &draft, &before)?;
        }
        if name == "look" {
            write_review(&dir, &draft)?;
        }
        if let Some(picture) = answer.pictures.first()
            && picture.mime == "image/png"
        {
            write_preview(s, &dir, &id, &mut job, picture)?;
        }
        if let Some(map) = answer.value.as_object_mut() {
            map.insert("revision".into(), json!(draft.revision));
        }
    }
    Ok(answer.to_mcp())
}
