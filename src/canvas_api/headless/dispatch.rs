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
use super::script_jobs;
use super::script_tx::script_call;
use crate::canvas_api::{self, live, script};
use serde_json::{Value, json};
/// Runs one tool. `client` names the agent making the call (see `agents::holder_label`): a chat
/// that draws in a window is labelled with it.
///
/// Routing is the registry's: the entry for `name` says whether the call is a
/// drawing call, a session action, the script tool, the reference tool, or
/// served by `service.rs` itself. A tool the compact profile does not offer
/// is refused here, by name, rather than reaching a handler the client was
/// never shown.
pub(crate) fn tool_as(s: &Service, name: &str, args: &Value, client: &str) -> Option<Value> {
    // On the script-only surface every name but `script` is refused by name, cached lists included.
    if let Some(message) = canvas_api::registry::direct_refusal(name) {
        return Some(failure(message));
    }
    let entry = canvas_api::registry::find(name)?;
    if !canvas_api::registry::advertised(entry, canvas_api::Profile::Headless) {
        return None;
    }
    if canvas_api::registry::compact_effective(canvas_api::Profile::Headless) && !entry.compact {
        return Some(result(Err(failure(format!(
            "{name} is not offered in the compact MCP profile; call it through script as canvas.{name}(...)"
        )))));
    }
    Some(match entry.headless {
        canvas_api::registry::HeadlessRoute::Session(kind) => {
            result(session(s, kind, args, client))
        }
        canvas_api::registry::HeadlessRoute::Draft => result(drawing_call(s, name, args)),
        canvas_api::registry::HeadlessRoute::Script => {
            if script::enabled() {
                result(script_call(s, args, client))
            } else {
                // Fails closed with the reason: the script tool stays listed, and no direct tool is offered instead.
                result(Err(failure(SCRIPT_OFF)))
            }
        }
        canvas_api::registry::HeadlessRoute::Reference => result(tool_reference(args)),
        // Served by service.rs itself, or not a headless tool at all.
        canvas_api::registry::HeadlessRoute::Service
        | canvas_api::registry::HeadlessRoute::None => return None,
    })
}

/// The answer of a script call while scripting is off in this process (CRTALO_SCRIPT is an off value).
pub(crate) const SCRIPT_OFF: &str = "Scripting is turned off on this computer: CRTALO_SCRIPT is set to an off value (0, false, off or no). Nothing was run or changed. Unset CRTALO_SCRIPT, or set it to 1, and restart the service to run JavaScript drawing programs.";

/// One session action of the service (a catalogue, job, export or preview action). The MCP
/// `tool_as` route and the `crtalo.<name>` script functions both answer through here.
pub(super) fn session(
    s: &Service,
    kind: canvas_api::registry::SessionKind,
    args: &Value,
    client: &str,
) -> Result<Value, Value> {
    use canvas_api::registry::SessionKind;
    match kind {
        SessionKind::Open => open(s, args, client),
        SessionKind::List => list(s, args),
        SessionKind::Stamps => stamps(args, crate::stamps::dir()),
        SessionKind::Wait => wait(s, args),
        SessionKind::OpenInEditor => open_editor(s, args),
        SessionKind::Export => export(s, args),
        SessionKind::ImportCopy => import_copy(s, args),
        SessionKind::ApplyPreview => preview::apply_preview_call(s, args),
        SessionKind::Workspace => super::workspace::direct(s, args),
    }
}

/// The `tool_reference` discovery tool: the registry's full reference,
/// optionally narrowed to the tools named.
fn tool_reference(args: &Value) -> Result<Value, Value> {
    let mut problems = canvas_api::Problems::default();
    let call = canvas_api::args::Object::read(
        args,
        "",
        &[("name", &[]), ("names", &[]), ("format", &[])],
        &mut problems,
    );
    let mut names = call.strings("names", 100, &mut problems);
    if let Some(one) = call.text("name", 128, &mut problems) {
        names.push(one);
    }
    let markdown = call
        .one_of(
            "format",
            &["json", "markdown"],
            |f| Some(f == "markdown"),
            &[],
            &mut problems,
        )
        .unwrap_or(false);
    if let Err(problems) = problems.check() {
        return Err(canvas_api::ToolResult::from(problems).to_mcp());
    }
    let name_refs: Vec<&str> = names.iter().map(String::as_str).collect();
    match canvas_api::registry::reference(&name_refs, markdown) {
        Ok(answer) => Ok(canvas_api::ToolResult::ok(answer).to_mcp()),
        Err(error) => Err(failure(error)),
    }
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

pub(super) fn drawing_call(s: &Service, name: &str, args: &Value) -> Result<Value, Value> {
    let (id, mut rest) = split_id(args)?;
    // A drawing whose background script is running takes reads only (script_jobs.rs); this also refuses
    // a preview, which would otherwise be computed against a revision about to change.
    script_jobs::refuse_while_running(s, &id, name)?;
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
            // Read-only components ops (list, get, export_library) are refused by
            // name in drawing_preview; every other components op is a mutating
            // edit like the tools below and previews (and applies) normally.
            if !preview::EDITING_TOOLS.contains(&name) {
                return Err(failure(format!(
                    "preview:true is only supported for editing tools (draw, fill, letter, shapes, revise, place, pins, scenes, callouts, layout_align, tidy, diagram, picture, edit_content, timeline_edit, chart_edit, components and script); {name} changes nothing to save, so call it normally"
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
        // The window generated this get_state's capabilities from its own
        // process; this gateway is the other scripting gate and the server
        // that advertised tools/list to the client, so overlay both halves
        // here. The window's engine/runtime scripting facts stay untouched.
        let answer = if name == "get_state" {
            canvas_api::registry::overlay_live_gateway_answer(answer, script::enabled())
        } else {
            answer
        };
        return Ok(answer);
    }
    if canvas_api::registry::find(name).is_some_and(|e| e.revision.headless_revision())
        && rest.get("revision").is_none_or(Value::is_null)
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
    if let Some(message) = script_jobs::busy_for(&job, &id, name) {
        return Err(failure(message));
    }
    // finish checks the checklist the drawing saved with canvas.spec.set.
    if name == "finish" {
        draft.spec = super::script_tx::read_spec(&dir).map_err(failure)?;
    }
    let revision = draft.revision;
    let before_doc = draft.document.clone();
    let mut host = drawing_host(&dir, &draft.assets);
    host.files = true;
    let mut answer = canvas_api::call(&mut draft, name, &rest, &mut host);
    if !answer.error {
        if revision != draft.revision {
            // A leased area is not written by a direct edit (docs/next/script-workspaces.md section 3.2).
            if let Some(message) =
                super::workspace::direct_refusal(&dir, &before_doc, &draft.document)
            {
                return Err(failure(message));
            }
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
