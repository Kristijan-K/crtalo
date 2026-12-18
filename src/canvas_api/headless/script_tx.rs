//! Script transactions: one program, one save. The journal written before a save ties
//! a script's sidecars (library, memory, session, checklist) to the drawing revision they
//! belong to, or, for a run that changed no element, to the sidecar generation it commits
//! (`save_sidecars`), so recovery after a crash never mixes the old drawing with the new
//! sidecars and a sidecar-only run never moves the revision.
//! The caller holds the drawing lock for the whole run.

use super::super::{Job, Service};
use super::dispatch::split_id;
use super::persistence::{
    checksum, claim_for_writing, commit, dir, document_path, drawing_host, failure, load,
    write_preview, write_review,
};
use super::service_calls;
use crate::canvas_api::{
    Draft, Host, Picture, ToolResult, live, script, script_args, script_limits,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{fs, path::Path};
/// The refusal for a drawing id that names no drawing: how to open one, and how to find the ones there are.
fn unknown_drawing(id: &str, error: String) -> Value {
    if error != "Unknown drawing" {
        return failure(error);
    }
    failure(format!(
        "Unknown drawing '{id}'. To open or create a drawing, call script without id: {{code: \"return crtalo.open({{...}})\"}}; then use the id it returns. To find the drawings that exist, call script without id: {{code: \"return crtalo.list()\"}}."
    ))
}

/// The `script` tool. Its arguments route it: `cancel` stops a background run; no drawing `id` is a
/// service-level run (service_calls.rs); an `id` is a drawing run, which is one program, one transaction
/// and one save, or with `background: true` a background job (script_jobs.rs). Off unless CRTALO_SCRIPT is
/// on (docs/next/script-tool.md).
pub(super) fn script_call(s: &Service, args: &Value, client: &str) -> Result<Value, Value> {
    // A placeholder for an optional field is absent here, once, so every route below sees the same arguments
    // (script_args.rs).
    let normalised = script_args::normalise(args);
    let args = &normalised;
    // `script {resume: run, answer}` continues a run that paused at crtalo.ask; it names no drawing and no program
    // (pause.rs).
    if args.get("resume").is_some_and(|value| !value.is_null()) {
        return super::pause::resume_call(s, args, client);
    }
    // `script {cancel: job}` stops a background run; it names no drawing and runs no program.
    if args.get("cancel").is_some_and(|value| !value.is_null()) {
        if args
            .get("cancel")
            .and_then(Value::as_str)
            .is_some_and(crate::canvas_api::script_pause::is_run)
        {
            return super::pause::cancel(s, args);
        }
        if args
            .get("cancel")
            .and_then(Value::as_str)
            .is_some_and(super::workspace::is_workspace)
        {
            return super::workspace::cancel(args);
        }
        return super::script_jobs::cancel(args);
    }
    // A run in a workspace (docs/next/script-workspaces.md section 3): its own draft, never the drawing's file.
    // A saved recipe expands here as it does for a drawing run below, so recipe and workspace combine.
    if args.get("workspace").is_some_and(|value| !value.is_null()) {
        let args = super::service_recipes::expand(args.clone())?;
        return super::workspace::script_call(s, &args, client);
    }
    // No drawing id: a service-level run, with no drawing transaction. Its timeout_ms applies too.
    if args.get("id").is_none_or(Value::is_null) {
        return super::service_calls::run(s, args, client);
    }
    let (id, rest) = split_id(args)?;
    // A saved script recipe runs as its program, with its parameters declared (service_recipes.rs).
    let mut rest = super::service_recipes::expand(rest)?;
    let background = super::script_jobs::requested(&rest)?;
    let window = s
        .live
        .lock()
        .map_err(|_| failure("Live canvas unavailable"))?
        .get(&id)
        .cloned();
    if let Some(window) = window {
        if background.is_some() {
            return Err(failure(
                "background runs need a headless drawing; this one is open in a window, so run it there or close the window",
            ));
        }
        // The window's own limit rules apply to its runs (script_limits::scoped_timeout_ms), and are
        // checked here too, so a refused limit never reaches the window.
        if let Err(message) = script_limits::scoped_timeout_ms(rest.get("timeout_ms")) {
            return Err(failure(message));
        }
        // Scoped live script (docs/features/scoped.md): a drawing open in a window runs
        // through the window's own scoped runner, which rechecks that scripting is
        // enabled in its process, the revision, claim scope and locks, and refuses file
        // and generation access; its in-memory per-draft session never touches this
        // drawing's script sidecars. Previews are the exception: preview:true and
        // apply_preview stay headless-only and are refused here, never delegated, so a
        // dry run can never quietly become a real run in the window.
        if matches!(
            rest.get("apply_preview")
                .or_else(|| rest.get("preview_token")),
            Some(Value::String(_))
        ) {
            return Err(failure(
                "apply_preview works on headless drawings; this one is open in a window, so make the edit there with the normal tools",
            ));
        }
        match super::preview::flag(&rest) {
            Ok(true) => {
                return Err(failure(
                    "preview:true is not supported for a drawing open in a window; close the window or open a headless copy. Live and editor previews are not implemented yet.",
                ));
            }
            Ok(false) => {
                if let Some(map) = rest.as_object_mut() {
                    map.remove("preview");
                }
            }
            Err(e) => return Err(failure(e)),
        }
        return match live::call(&window, &id, "script", &rest) {
            Ok(answer) => Ok(answer),
            Err(error) => {
                if let Ok(mut windows) = s.live.lock() {
                    windows.remove(&id);
                }
                Err(failure(error))
            }
        };
    }
    // An id that names no drawing (and no open window) is refused here, with the way to open or find one.
    if let Err(error) = dir(s, &id) {
        return Err(unknown_drawing(&id, error));
    }
    // Applying a preview through the script tool (the one tool every client has, so
    // apply_preview is a program call too): the token binds the revision, and nothing runs again.
    if let Some(token) = rest
        .get("apply_preview")
        .or_else(|| rest.get("preview_token"))
        .and_then(Value::as_str)
    {
        if background.is_some() {
            return Err(failure(
                "apply_preview runs no code, so it cannot be a background job; apply the token alone",
            ));
        }
        let has_program = matches!(rest.get("code"), Some(Value::String(text)) if !text.trim().is_empty())
            || matches!(rest.get("library"), Some(Value::String(text)) if !text.is_empty())
            || matches!(rest.get("clear"), Some(Value::Array(items)) if !items.is_empty());
        if has_program {
            return Err(failure(
                "apply_preview cannot be combined with code or library; apply the token alone, or run a program alone",
            ));
        }
        let mut apply_args = json!({"id": id, "preview_token": token});
        if let Some(discard) = rest.get("discard") {
            apply_args["discard"] = discard.clone();
        }
        return super::preview::apply_preview_call(s, &apply_args);
    }
    let preview = match super::preview::flag(&rest) {
        Ok(on) => on,
        Err(e) => return Err(failure(e)),
    };
    if preview && background.is_some() {
        return Err(failure(
            "preview:true is not a background job: a preview saves nothing to wait for. Run it without background, or background the real run",
        ));
    }
    if rest.get("revision").is_none_or(Value::is_null) {
        return Err(failure(
            "revision is required for edits; use the revision returned by crtalo.open or the last edit",
        ));
    }
    // A fresh session drops the top-level declarations kept from earlier runs.
    // A failing run keeps what it did before the error unless it asks to be all or nothing.
    // "pause" waits at an uncaught error, like an ask (pause.rs).
    let mut error_pause = false;
    let keep = match rest.get("on_error") {
        None | Some(Value::Null) => true,
        Some(Value::String(mode)) if mode == "keep" => true,
        Some(Value::String(mode)) if mode == "rollback" => false,
        Some(Value::String(mode)) if mode == "pause" => {
            error_pause = true;
            true
        }
        Some(_) => return Err(failure("on_error must be keep, rollback or pause")),
    };
    // A preview never saves, so a kept partial run would have no defined result to
    // apply: preview requires rollback (the default in preview).
    if preview
        && matches!(
            rest.get("on_error").and_then(Value::as_str),
            Some("keep" | "pause")
        )
    {
        return Err(failure(
            "preview requires on_error: \"rollback\"; a preview never saves, so a kept partial run has nothing to apply",
        ));
    }
    let keep = keep && !preview;
    // A background run takes its limit from max_seconds (requested above); an interactive one from timeout_ms.
    let timeout_ms = script_limits::timeout_ms(rest.get("timeout_ms")).map_err(failure)?;
    let reset = match rest.get("reset") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(on)) => *on,
        Some(_) => return Err(failure("reset must be true or false")),
    };
    // Granular clears, saved with this run's checkpoint: "memory" empties the saved memory,
    // "library" drops the saved library, "declarations" starts a fresh session (as reset).
    // A rolled-back failure leaves all three untouched, like the drawing itself. A preview
    // run stages them in its token instead (applied sidecars ride the checkpoint).
    let mut clear: Vec<String> = Vec::new();
    match rest.get("clear") {
        None | Some(Value::Null) => {}
        Some(Value::Array(items)) => {
            for item in items {
                match item.as_str() {
                    Some(name @ ("memory" | "library" | "declarations")) => {
                        if !clear.iter().any(|held| held == name) {
                            clear.push(name.to_owned());
                        }
                    }
                    Some(other) => {
                        return Err(failure(format!(
                            "clear: \"{other}\" is not one of memory, library, declarations"
                        )));
                    }
                    None => return Err(failure("clear must be a list of strings")),
                }
            }
        }
        Some(_) => return Err(failure("clear must be a list such as [\"memory\"]")),
    }
    let clear_library = clear.iter().any(|c| c == "library");
    // A library given here replaces the drawing's; clear: ["library"] drops it. With a library, code may be left out.
    let library = match rest.get("library") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) if text.chars().count() <= script::MAX_LIBRARY => {
            Some(text.clone())
        }
        Some(Value::String(_)) => {
            return Err(failure(format!(
                "library is longer than {} characters",
                script::MAX_LIBRARY
            )));
        }
        Some(_) => return Err(failure("library must be a string of JavaScript")),
    };
    let code = match rest.get("code") {
        Some(Value::String(code)) => code.as_str(),
        None | Some(Value::Null) if library.is_some() || !clear.is_empty() => "",
        _ => {
            return Err(failure(
                "code is required: the JavaScript program to run, as a string",
            ));
        }
    };
    if code.chars().count() > script::MAX_SOURCE {
        return Err(failure(format!(
            "code is longer than {} characters",
            script::MAX_SOURCE
        )));
    }
    if clear_library && library.as_deref().is_some_and(|text| !text.is_empty()) {
        return Err(failure(
            "library and clear: [\"library\"] conflict: give one or the other",
        ));
    }
    // Per-drawing lock (plus the document file lock below) serializes this drawing;
    // the TS worker pool serializes a key on top, so other drawings still run in parallel.
    let lock = s.drawing_lock(&id).map_err(failure)?;
    let _guard = lock.lock().map_err(|_| failure("Drawing unavailable"))?;
    let dir = dir(s, &id).map_err(failure)?;
    let _file_lock = crate::persistence::lock_document(&document_path(&dir)).map_err(failure)?;
    let (mut draft, mut job, dir, before) = load(s, &id).map_err(|e| e.to_mcp())?;
    // A background script run holds the drawing while it runs: a program on it reads the last saved revision
    // (read-only, as a stale revision reads), and any change, preview or new background run is refused by naming
    // the job. Any other queued or running job still refuses every program.
    let busy_job = super::script_jobs::is_script_run(&job).then(|| id.clone());
    if matches!(job.status.as_str(), "queued" | "running") && busy_job.is_none() {
        return Err(failure("The drawing is busy; wait for its job to finish"));
    }
    let expected = rest["revision"].clone();
    // A stale revision does not stop reading: the program runs read-only, so its reads (canvas.state,
    // look, inspect, query) answer from the current drawing, and any change it makes is refused. Nothing
    // it runs is saved. A preview is a change, so it is refused.
    let read_only = busy_job.is_some()
        || expected
            .as_u64()
            .or_else(|| expected.as_str().and_then(|v| v.parse::<u64>().ok()))
            != Some(draft.revision);
    if preview && let Some(job) = &busy_job {
        return Err(failure(super::script_jobs::busy_message(job)));
    }
    if read_only && preview {
        return Err(failure(format!(
            "The drawing is at revision {}, not {expected}: it changed since you last saw it, and a preview is a change. Read it again with script (no change), then repeat the call with the new revision.",
            draft.revision
        )));
    }
    let revision = draft.revision;
    // A background run leaves the drawing unlocked while it runs, and saves through the same path below.
    if let Some(seconds) = background {
        if let Some(job) = &busy_job {
            return Err(failure(super::script_jobs::busy_message(job)));
        }
        // A stale revision reads only; a background run changes the drawing, so it needs the current one.
        if read_only {
            return Err(failure(format!(
                "The drawing is at revision {}, not {expected}: a background run changes the drawing, so it needs the current revision. Read it again, then start the job with that revision.",
                draft.revision
            )));
        }
        if error_pause && !super::pause::has_room(&dir) {
            return Err(failure(
                "on_error pause needs a run that can pause, but this drawing already holds the most paused runs (8) or its workspace slots are full: cancel a waiting run first.",
            ));
        }
        let launch = super::script_jobs::Launch {
            code: code.to_owned(),
            library: library.clone(),
            clear: clear.clone(),
            reset,
            keep,
            error_pause,
            seconds,
            base: revision,
        };
        return super::script_jobs::start(s, &id, launch, draft, job, dir, client);
    }
    // The pre-run snapshot is shared, not copied: tools stage a fresh document on
    // accept, so this Arc keeps naming the exact pre-run document (and pointer
    // equality against it later is exactly "nothing changed").
    let before_doc = draft.document.clone();
    let mut host = drawing_host(&dir, &draft.assets);
    host.files = true;
    let saved = script_context(&dir).map_err(failure)?;
    // The run starts from the drawing's saved checklist; what it leaves is saved with the run.
    draft.spec = saved.spec.clone();
    // A preview stages the images it places privately and runs the TS engine under a
    // preview-scoped session key, so neither the drawing's asset cache nor its live
    // engine session is touched; the saved session bytes still seed the run.
    let begun = preview.then(|| super::preview::begin(&dir));
    if let Some(begun) = &begun {
        host.assets = begun.staging.clone();
    }
    let before_render = preview.then(|| super::preview::try_render(&draft, &mut host));
    let mut context = run_context(&id, &saved, &library, reset, &clear, keep);
    context.key = begun.as_ref().map_or_else(
        || id.clone(),
        |begun| format!("{id}:preview:{}", begun.hash),
    );
    context.read_only = read_only;
    context.busy_job = busy_job.clone();
    // crtalo.ask may pause a saved run that can be resumed: not a preview, a stale revision, or a drawing that
    // already holds the most paused runs (pause.rs).
    context.pausable = !preview && !read_only && super::pause::has_room(&dir);
    if error_pause && !context.pausable {
        return Err(failure(
            "on_error pause needs a run that can pause, but this run cannot: a stale revision, a preview, a service-level run, or a drawing that already holds the most paused runs (8) refuses it. Read the drawing again or cancel a waiting run, then run it without on_error: \"pause\".",
        ));
    }
    context.error_pause = error_pause;
    // A failed run has put the draft back, unless it kept what it did (on_error "keep"); then that is saved.
    // The service functions answer through the same host (their drawing-run refusals apply here).
    let budget = script::Budget {
        timeout_ms,
        cancel: None,
    };
    let outcome = {
        let mut calls = service_calls::WithServices::for_drawing(&mut host, s, client, &id);
        script::run_budgeted(&mut draft, code, &context, &mut calls, &budget, None)
    };
    // A run that asked the model waits: its draft is held (uncommitted) until it is resumed, and nothing is saved.
    if outcome.paused.is_some() {
        let pause = super::pause::DrawingPause {
            base: before_doc.clone(),
            revision,
            draft: &draft,
            saved: &saved,
            library: &library,
            clear: &clear,
            keep,
            error_pause,
            timeout_ms,
        };
        return super::pause::park_drawing(s, &id, &dir, pause, &outcome)
            .map(|answer| answer.to_mcp());
    }
    if read_only {
        // A read-only run (a stale revision) saves nothing: no sidecars, no journal, no revision. Its
        // answer names the current revision, so the program can be repeated with it to change anything.
        let mut answer = script::tool_result(&outcome, draft.revision);
        answer.value["read_only"] = json!(true);
        answer.value["saved"] = json!(false);
        match &busy_job {
            Some(job) => {
                answer.value["busy_job"] = json!(job);
                answer.value["say"] = json!(format!(
                    "Background script job {job} is running on this drawing, so this program only read the last saved revision ({}): nothing was saved. Poll it with wait, cancel it with script {{\"cancel\": \"{job}\"}}, or make the change after it finishes.",
                    draft.revision
                ));
            }
            None => {
                answer.value["say"] = json!(format!(
                    "The drawing is at revision {}, not {expected}, so this program only read it: nothing was saved. Repeat it with revision {} to change anything.",
                    draft.revision, draft.revision
                ));
            }
        }
        return Ok(answer.to_mcp());
    }
    if preview {
        return preview_outcome(
            &dir,
            &id,
            &before,
            &saved,
            &library,
            &mut draft,
            &mut host,
            &outcome,
            revision,
            &before_doc,
            begun.as_ref(),
            before_render,
            &clear,
        );
    }
    // A leased area (or a shared definition, while any area is leased) is not written by a direct run.
    if let Some(message) = super::workspace::direct_refusal(&dir, &before_doc, &draft.document) {
        return Err(failure(message));
    }
    let attempt = Attempt {
        id: &id,
        dir: &dir,
        before: &before,
        saved: &saved,
        library: &library,
        clear: &clear,
        revision,
    };
    let answer = save_run(s, &attempt, &mut job, &mut draft, &outcome)?;
    Ok(answer.to_mcp())
}

/// What a run was made against, for the one save it ends with.
pub(super) struct Attempt<'a> {
    pub(super) id: &'a str,
    pub(super) dir: &'a Path,
    /// The drawing file's bytes before the run, the baseline the commit preserves.
    pub(super) before: &'a [u8],
    /// The library, memory and session the run started from.
    pub(super) saved: &'a script::Context,
    /// A library the call gave (replacing the saved one), if any.
    pub(super) library: &'a Option<String>,
    /// The granular clears the call asked for.
    pub(super) clear: &'a [String],
    /// The drawing revision the run started at.
    pub(super) revision: u64,
}

/// The one save of a finished run, interactive or background: the drawing, its sidecars and the
/// journal that ties them together, the review and preview picture, and the answer. A failed run that
/// kept nothing saves nothing. The caller holds the drawing and document locks.
pub(super) fn save_run(
    s: &Service,
    at: &Attempt,
    job: &mut Job,
    draft: &mut Draft,
    outcome: &script::ScriptOutcome,
) -> Result<ToolResult, Value> {
    let (id, dir, before, saved, library, clear, revision) = (
        at.id,
        at.dir,
        at.before,
        at.saved,
        at.library,
        at.clear,
        at.revision,
    );
    let clear_library = clear.iter().any(|c| c == "library");
    if outcome.ok || outcome.kept {
        // Write the intent before changing either the drawing or its sidecars.
        // Recovery uses the checked drawing revision to choose the old or new
        // checkpoint, so a failed write or service restart cannot mix them.
        let next = script::Context {
            library: if clear_library {
                String::new()
            } else {
                library.clone().unwrap_or_else(|| saved.library.clone())
            },
            memory: outcome.memory.clone(),
            // A Rust run cannot update a TS session: discard it rather than
            // later restoring declarations from before the Rust run.
            session: outcome.session.clone(),
            spec: draft.spec.clone(),
            ..script::Context::default()
        };
        if next
            .session
            .as_ref()
            .is_some_and(|s| s.len() as u64 > SESSION_LIMIT)
        {
            return Err(failure(
                "The script session exceeds the 64 MiB limit; nothing was saved",
            ));
        }
        let before_checkpoint = ScriptCheckpoint::from_context(saved);
        let after_checkpoint = ScriptCheckpoint::from_context(&next);
        // The draft's revision moves only when an accepted change altered an element, a scene, a page, the
        // library or an asset (draft.rs `accept`). Such a run saves its drawing as one revision, with its
        // sidecars in the same journal. A run that changed only sidecars (library, memory, session, checklist)
        // keeps the revision: its sidecars go through their own generation (`save_sidecars`), so a read
        // (which always re-saves the TypeScript session) does not make another agent's revision stale.
        if draft.revision != revision {
            let journal = ScriptJournal::document(
                revision,
                draft.revision,
                before_checkpoint,
                after_checkpoint,
            );
            let bytes = serde_json::to_vec(&journal).map_err(|e| failure(e.to_string()))?;
            crate::persistence::atomic_write(&dir.join(SCRIPT_JOURNAL), &bytes).map_err(failure)?;
            commit(s, dir, job, draft, before)?;
            recover_script_journal(dir, draft.revision).map_err(failure)?;
        } else if super::preview::checkpoint_hash(&before_checkpoint)
            != super::preview::checkpoint_hash(&after_checkpoint)
        {
            claim_for_writing(s, dir, &draft.document.meta.title).map_err(failure)?;
            save_sidecars(dir, revision, before_checkpoint, after_checkpoint).map_err(failure)?;
        }
        if !outcome.pictures.is_empty() {
            write_review(dir, draft)?;
        }
        if let Some(picture) = outcome.pictures.last()
            && picture.mime == "image/png"
        {
            write_preview(s, dir, id, job, picture)?;
        }
    }
    let mut answer = script::tool_result(outcome, draft.revision);
    answer.value["engine"] = json!(outcome.engine);
    if let Some(note) = &outcome.note {
        answer.value["note"] = json!(note);
    }
    if outcome.session.is_some() {
        answer.value["session"] = json!(true);
    }
    if !clear.is_empty() {
        answer.value["clear"] = json!(clear);
        answer.value["clear_persisted"] = json!(outcome.ok || outcome.kept);
    }
    if outcome.ok {
        let kept = if clear_library {
            String::new()
        } else {
            library.clone().unwrap_or_else(|| saved.library.clone())
        };
        if !kept.is_empty() {
            answer.value["library_lines"] = json!(kept.lines().count());
        }
        if !outcome.memory.is_empty() {
            let keys: Vec<&String> = outcome.memory.keys().take(100).collect();
            answer.value["memory_keys"] = json!(keys);
        }
    }
    Ok(answer)
}

/// The context a run gets: the drawing's saved library, memory and session, with the call's library,
/// reset and clears applied. The key names the session; the preview path changes it.
pub(super) fn run_context(
    id: &str,
    saved: &script::Context,
    library: &Option<String>,
    reset: bool,
    clear: &[String],
    keep: bool,
) -> script::Context {
    let clear_library = clear.iter().any(|c| c == "library");
    script::Context {
        library: library.clone().unwrap_or_else(|| saved.library.clone()),
        memory: saved.memory.clone(),
        session: saved.session.clone(),
        reset,
        library_given: library.is_some() || clear_library,
        clear_memory: clear.iter().any(|c| c == "memory"),
        clear_library,
        clear_declarations: clear.iter().any(|c| c == "declarations"),
        key: id.to_owned(),
        keep,
        // The checklist the drawing saved; the run replaces it through draft.spec, and save_run keeps it.
        spec: saved.spec.clone(),
        service: false,
        read_only: false,
        busy_job: None,
        pausable: false,
        resume: None,
        error_pause: false,
    }
}

/// The preview half of a script run: the outcome is reported and stored under a token,
/// and nothing is committed — no drawing file, journal, sidecar, review or preview
/// image changes. A failed (rolled back) run stores nothing.
#[allow(clippy::too_many_arguments)]
fn preview_outcome(
    dir: &Path,
    id: &str,
    before: &[u8],
    saved: &script::Context,
    library: &Option<String>,
    draft: &mut Draft,
    host: &mut dyn Host,
    outcome: &script::ScriptOutcome,
    revision: u64,
    before_doc: &std::sync::Arc<crate::scene::Document>,
    begun: Option<&super::preview::Begun>,
    before_render: Option<Result<Picture, String>>,
    clear: &[String],
) -> Result<Value, Value> {
    let Some(begun) = begun else {
        return Err(failure("preview was not begun"));
    };
    if !outcome.ok {
        super::preview::cleanup_staging(dir, &begun.hash);
        let mut answer = script::tool_result(outcome, revision);
        answer.value["engine"] = json!(outcome.engine);
        if let Some(note) = &outcome.note {
            answer.value["note"] = json!(note);
        }
        if !clear.is_empty() {
            answer.value["clear"] = json!(clear);
            answer.value["clear_persisted"] = json!(false);
        }
        super::preview::decorate(
            &mut answer.value,
            None,
            None,
            revision,
            revision,
            &[],
            &[],
            &[],
            &outcome.warnings,
            false,
            false,
            Some("the script failed and rolled back; there is nothing to apply".to_string()),
            // A rolled-back run changed nothing to apply.
            None,
        );
        return Ok(answer.to_mcp());
    }
    let clear_library = clear.iter().any(|c| c == "library");
    let next = script::Context {
        library: if clear_library {
            String::new()
        } else {
            library.clone().unwrap_or_else(|| saved.library.clone())
        },
        memory: outcome.memory.clone(),
        session: outcome.session.clone(),
        spec: draft.spec.clone(),
        ..script::Context::default()
    };
    if next
        .session
        .as_ref()
        .is_some_and(|s| s.len() as u64 > SESSION_LIMIT)
    {
        super::preview::cleanup_staging(dir, &begun.hash);
        return Err(failure(
            "The script session exceeds the 64 MiB limit; nothing was saved",
        ));
    }
    let before_checkpoint = ScriptCheckpoint::from_context(saved);
    let after_checkpoint = ScriptCheckpoint::from_context(&next);
    let before_generation = match read_generation(dir) {
        Ok(generation) => generation,
        Err(e) => {
            super::preview::cleanup_staging(dir, &begun.hash);
            return Err(failure(e));
        }
    };
    let sidecar_changed = super::preview::checkpoint_hash(&before_checkpoint)
        != super::preview::checkpoint_hash(&after_checkpoint);
    let document_changed = !std::sync::Arc::ptr_eq(&draft.document, before_doc);
    // Only a document change moves the revision (see save_run); a sidecar-only preview applies at the same one.
    let after_revision = draft.revision;
    let (added, modified, deleted) = super::preview::diff_ids(before_doc, &draft.document);
    // A script's components calls may change only the library (masters, tokens,
    // named styles): name that too, or the preview reads as an empty diff.
    let library_changes = super::preview::library_summary(before_doc, &draft.document);
    let after_render = super::preview::try_render(draft, host);
    let mut token: Option<String> = None;
    let mut expires_at: Option<u64> = None;
    if document_changed || sidecar_changed {
        let pending = super::preview::Pending {
            source: "script",
            tool: "script".to_string(),
            engine: Some(outcome.engine.to_string()),
            before_revision: revision,
            after_revision,
            before_artifact_sha256: checksum(before),
            warnings: outcome.warnings.clone(),
            last_picture: outcome.pictures.last().cloned(),
            before: before_checkpoint,
            after: after_checkpoint,
            before_generation,
            staging: Some(begun.hash.clone()),
        };
        let record = super::preview::build(draft, before_doc, id, &begun.hash, pending);
        expires_at = Some(record.expires_at);
        super::preview::store(dir, &begun.token, &record).map_err(|e| {
            super::preview::cleanup_staging(dir, &begun.hash);
            failure(format!(
                "The preview could not be stored; nothing was saved: {e}"
            ))
        })?;
        token = Some(begun.token.clone());
    } else {
        super::preview::cleanup_staging(dir, &begun.hash);
    }
    let mut answer = script::tool_result(outcome, revision);
    let mut pictures = Vec::new();
    let mut image_errors = Vec::new();
    let mut before_image = false;
    match &before_render {
        Some(Ok(picture)) => {
            pictures.push(picture.clone());
            before_image = true;
        }
        Some(Err(e)) => image_errors.push(format!("before picture: {e}")),
        None => {}
    }
    match &after_render {
        Ok(picture) => pictures.push(picture.clone()),
        Err(e) => image_errors.push(format!("after picture: {e}")),
    }
    let after_image = after_render.is_ok();
    if !pictures.is_empty() {
        answer.pictures = pictures;
    }
    answer.value["engine"] = json!(outcome.engine);
    if let Some(note) = &outcome.note {
        answer.value["note"] = json!(note);
    }
    if outcome.session.is_some() {
        answer.value["session"] = json!(true);
    }
    let kept_library = if clear_library {
        String::new()
    } else {
        library.clone().unwrap_or_else(|| saved.library.clone())
    };
    if !kept_library.is_empty() {
        answer.value["library_lines"] = json!(kept_library.lines().count());
    }
    if !outcome.memory.is_empty() {
        let keys: Vec<&String> = outcome.memory.keys().take(100).collect();
        answer.value["memory_keys"] = json!(keys);
    }
    if !clear.is_empty() {
        answer.value["clear"] = json!(clear);
        // Nothing is saved by a preview; the clear rides the token's checkpoint and
        // persists only when that preview is applied.
        answer.value["clear_persisted"] = json!(false);
    }
    super::preview::decorate(
        &mut answer.value,
        token.as_deref(),
        expires_at,
        revision,
        after_revision,
        &added,
        &modified,
        &deleted,
        &outcome.warnings,
        before_image,
        after_image,
        (!image_errors.is_empty()).then(|| image_errors.join("; ")),
        library_changes.as_ref(),
    );
    Ok(answer.to_mcp())
}

/// Where a drawing keeps its script library and memory, beside its record.
pub(super) const SCRIPT_LIBRARY: &str = "script-library.js";
pub(super) const SCRIPT_MEMORY: &str = "script-memory.json";
/// The TypeScript engine's session, raw bytes; written on success or a kept checkpoint.
pub(super) const SCRIPT_SESSION: &str = "script-session.bin";
/// The checklist `canvas.spec.set` saved, as JSON; absent when there is none.
pub(super) const SCRIPT_SPEC: &str = "script-spec.json";
pub(super) const SCRIPT_JOURNAL: &str = "script-transaction.json";
/// The most a session may be when it is read back.
const SESSION_LIMIT: u64 = 64 << 20;

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct ScriptCheckpoint {
    pub(super) library: String,
    pub(super) memory: serde_json::Map<String, Value>,
    pub(super) session: Option<String>,
    /// The saved checklist. Absent (and so not in older records or hashes) when there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) spec: Option<Value>,
}

impl ScriptCheckpoint {
    pub(super) fn from_context(context: &script::Context) -> Self {
        Self {
            library: context.library.clone(),
            memory: context.memory.clone(),
            session: context.session.as_ref().map(|bytes| STANDARD.encode(bytes)),
            spec: context.spec.clone(),
        }
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct ScriptJournal {
    pub(super) before_revision: u64,
    pub(super) after_revision: u64,
    /// The sidecar generation before and after the run. Only a run that changed no element uses them
    /// (`before_revision == after_revision`); then the generation file is the commit point. Zero and
    /// unused for a document change, and absent (zero) in journals older builds wrote.
    #[serde(default)]
    pub(super) before_generation: u64,
    #[serde(default)]
    pub(super) after_generation: u64,
    pub(super) before: ScriptCheckpoint,
    pub(super) after: ScriptCheckpoint,
}

impl ScriptJournal {
    /// The journal of a run that changed the document: the drawing file commits `before_revision` to
    /// `after_revision`, and recovery picks the checkpoint that matches the revision it finds.
    pub(super) fn document(
        before_revision: u64,
        after_revision: u64,
        before: ScriptCheckpoint,
        after: ScriptCheckpoint,
    ) -> Self {
        Self {
            before_revision,
            after_revision,
            before_generation: 0,
            after_generation: 0,
            before,
            after,
        }
    }
}

/// The sidecar generation: a decimal counter that a run changing only sidecars moves (`save_sidecars`).
/// Absent means generation zero, so drawings saved before it existed need no migration.
pub(super) const SCRIPT_GENERATION: &str = "script-generation";

/// The sidecar generation a drawing's script state was last committed at.
pub(super) fn read_generation(dir: &Path) -> Result<u64, String> {
    let path = dir.join(SCRIPT_GENERATION);
    match crate::persistence::read_regular_bounded(&path, 32)? {
        None => Ok(0),
        Some(bytes) => std::str::from_utf8(&bytes)
            .ok()
            .and_then(|text| text.trim().parse::<u64>().ok())
            .ok_or_else(|| format!("Invalid script generation in {}", path.display())),
    }
}

/// Saves the sidecars of a run that changed no element, at the drawing revision it ran against. The
/// journal names the sidecar generation before and after; the generation file, written after the
/// journal, is the commit point; the sidecars follow it. A crash at any step is finished or undone by
/// `recover_script_journal`, exactly as a document change's sidecars are. The caller holds the drawing
/// and document locks and has claimed the drawing for writing.
pub(super) fn save_sidecars(
    dir: &Path,
    revision: u64,
    before: ScriptCheckpoint,
    after: ScriptCheckpoint,
) -> Result<(), String> {
    let before_generation = read_generation(dir)?;
    let after_generation = before_generation
        .checked_add(1)
        .ok_or("The script generation is exhausted; nothing was saved")?;
    let journal = ScriptJournal {
        before_revision: revision,
        after_revision: revision,
        before_generation,
        after_generation,
        before,
        after,
    };
    let bytes = serde_json::to_vec(&journal).map_err(|e| e.to_string())?;
    crate::persistence::atomic_write(&dir.join(SCRIPT_JOURNAL), &bytes)?;
    crate::persistence::atomic_write(
        &dir.join(SCRIPT_GENERATION),
        after_generation.to_string().as_bytes(),
    )?;
    recover_script_journal(dir, revision)
}

/// Recover a transaction idempotently; keep the journal if any write fails.
pub(super) fn recover_script_journal(dir: &Path, revision: u64) -> Result<(), String> {
    let path = dir.join(SCRIPT_JOURNAL);
    let Some(bytes) = crate::persistence::read_regular_bounded(&path, 192 << 20)? else {
        return Ok(());
    };
    let journal: ScriptJournal = serde_json::from_slice(&bytes).map_err(|e| {
        format!(
            "Invalid script transaction; preserve {}: {e}",
            path.display()
        )
    })?;
    let chosen = if journal.before_revision != journal.after_revision {
        // A document change: the drawing file's revision says whether it committed.
        if revision == journal.after_revision {
            &journal.after
        } else if revision == journal.before_revision {
            &journal.before
        } else {
            return Err(format!(
                "Script transaction does not match drawing revision {revision}; preserve {} for recovery",
                path.display()
            ));
        }
    } else {
        // A sidecar-only change: the drawing is still at its revision, and the generation file says
        // whether the run's generation was committed.
        if revision != journal.before_revision {
            return Err(format!(
                "Script transaction does not match drawing revision {revision}; preserve {} for recovery",
                path.display()
            ));
        }
        let generation = read_generation(dir)?;
        if generation == journal.after_generation {
            &journal.after
        } else if generation == journal.before_generation {
            &journal.before
        } else {
            return Err(format!(
                "Script transaction does not match script generation {generation}; preserve {} for recovery",
                path.display()
            ));
        }
    };
    let session = chosen
        .session
        .as_ref()
        .map(|text| {
            STANDARD
                .decode(text)
                .map_err(|e| format!("Invalid script session in transaction: {e}"))
        })
        .transpose()?;
    if session
        .as_ref()
        .is_some_and(|s| s.len() as u64 > SESSION_LIMIT)
    {
        return Err("Script session in transaction exceeds the limit".into());
    }
    let memory = serde_json::to_vec(&chosen.memory).map_err(|e| e.to_string())?;
    let spec = chosen
        .spec
        .as_ref()
        .map(|spec| serde_json::to_vec(spec).map_err(|e| e.to_string()))
        .transpose()?;
    fn write_or_remove(path: &Path, value: Option<&[u8]>) -> Result<(), String> {
        match value {
            Some(bytes) => crate::persistence::atomic_write(path, bytes),
            None => match fs::remove_file(path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(format!("Cannot remove {}: {e}", path.display())),
            },
        }
    }
    write_or_remove(
        &dir.join(SCRIPT_LIBRARY),
        (!chosen.library.is_empty()).then_some(chosen.library.as_bytes()),
    )?;
    write_or_remove(&dir.join(SCRIPT_MEMORY), Some(&memory))?;
    write_or_remove(&dir.join(SCRIPT_SESSION), session.as_deref())?;
    write_or_remove(&dir.join(SCRIPT_SPEC), spec.as_deref())?;
    fs::remove_file(&path)
        .map_err(|e| format!("Cannot clear script transaction {}: {e}", path.display()))?;
    crate::persistence::sync_recovery_directory(dir)?;
    Ok(())
}

/// The checklist a drawing saved with `canvas.spec.set`, or None when it has none.
pub(super) fn read_spec(dir: &Path) -> Result<Option<Value>, String> {
    match crate::persistence::read_regular_bounded(&dir.join(SCRIPT_SPEC), 1 << 20)? {
        None => Ok(None),
        Some(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|e| format!("Invalid script checklist: {e}")),
    }
}

/// The library and memory a drawing kept from earlier scripts; empty when none.
pub(super) fn script_context(dir: &Path) -> Result<script::Context, String> {
    let read = |name: &str| crate::persistence::read_regular_bounded(&dir.join(name), 1 << 20);
    Ok(script::Context {
        library: read(SCRIPT_LIBRARY)?
            .map(String::from_utf8)
            .transpose()
            .map_err(|e| format!("Invalid script library: {e}"))?
            .unwrap_or_default(),
        memory: read(SCRIPT_MEMORY)?
            .map(|b| serde_json::from_slice(&b))
            .transpose()
            .map_err(|e| format!("Invalid script memory: {e}"))?
            .unwrap_or_default(),
        session: crate::persistence::read_regular_bounded(
            &dir.join(SCRIPT_SESSION),
            SESSION_LIMIT,
        )?,
        spec: read_spec(dir)?,
        ..script::Context::default()
    })
}
