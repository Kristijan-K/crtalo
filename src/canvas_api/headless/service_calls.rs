//! The `crtalo.<name>(args)` functions of the headless service, and the service-level run.
//!
//! A service-level run is a `script` call with no drawing id: one program, with `crtalo` and `layout`
//! only, no drawing transaction and no drawing lock. Its answer is the program's value, logs and
//! engine_info, with no revision. Each service-level run starts fresh: nothing it declares is kept.
//!
//! A drawing run wraps its host in [`WithServices`], which answers the same functions through the
//! service. Refusals by effect (an outside change inside a drawing run) are decided before a function
//! reaches this module (`script::Progress::service`), so the handlers here only do the work.
use super::super::Service;
use super::dispatch::{drawing_call, session};
use super::persistence::{failure, result};
use super::{
    document_stage, service_documents, service_jobs, service_recipes, service_share,
    service_styles, service_templates,
};
use crate::canvas_api::doc_backend::PreparedImport;
use crate::canvas_api::registry::SessionKind;
use crate::canvas_api::script_service;
use crate::canvas_api::{
    Change, Draft, ExportRequest, GenerateImageRequest, Host, ImageSource, LookRequest, Mode,
    Profile, geometry::Rect, script,
};
use crate::scene::Document;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;

/// The key a service-level run's engine session is kept under. It holds no drawing.
const SERVICE_KEY: &str = "service";

/// A host with no drawing: a service-level run has no canvas to draw on.
pub(super) struct NoDrawing;

const NO_DRAWING: &str = "There is no drawing in a service-level run: give the drawing id to draw, or call crtalo.* functions";

impl Host for NoDrawing {
    fn look(&mut self, _request: &LookRequest) -> Result<Vec<u8>, String> {
        Err(NO_DRAWING.into())
    }
    fn read_image(&mut self, _source: &ImageSource) -> Result<Vec<u8>, String> {
        Err(NO_DRAWING.into())
    }
    fn place_image(&mut self, _bytes: &[u8], _extension: &str) -> Result<String, String> {
        Err(NO_DRAWING.into())
    }
    fn strokes_added(&mut self, _change: &Change) {}
}

/// A host that answers the service functions through the headless service, in front of the host a
/// run already has. Drawing calls go to `inner` unchanged.
pub(super) struct WithServices<'a, H: Host> {
    inner: &'a mut H,
    service: &'a Service,
    client: &'a str,
    /// The drawing this run edits, when it is a drawing run (`canvas.documents` resolves plans for it).
    drawing: Option<&'a str>,
    /// Outside-effect service calls that succeeded in this run (`{name, result}`), in order. A service-level
    /// run that fails after one of these reports it instead of claiming everything rolled back.
    effects: Vec<Value>,
    /// Images returned by service calls (`wait`/`job` progress or crop pictures) for the run's answer.
    pictures: Vec<crate::canvas_api::Picture>,
    /// Whether this run is a background drawing job (only it records `crtalo.progress`).
    background: bool,
    /// The latest `crtalo.progress` step number of this background job.
    progress_step: u64,
}

impl<'a, H: Host> WithServices<'a, H> {
    pub(super) fn new(inner: &'a mut H, service: &'a Service, client: &'a str) -> Self {
        Self {
            inner,
            service,
            client,
            drawing: None,
            effects: Vec::new(),
            pictures: Vec::new(),
            background: false,
            progress_step: 0,
        }
    }

    /// The host of a drawing run on drawing `drawing`: the same functions, and `canvas.documents` can resolve
    /// the plans that were prepared for this drawing.
    pub(super) fn for_drawing(
        inner: &'a mut H,
        service: &'a Service,
        client: &'a str,
        drawing: &'a str,
    ) -> Self {
        Self {
            inner,
            service,
            client,
            drawing: Some(drawing),
            effects: Vec::new(),
            pictures: Vec::new(),
            background: false,
            progress_step: 0,
        }
    }

    /// The host of a background drawing job: as `for_drawing`, and `crtalo.progress` records its steps on the
    /// drawing's job record.
    pub(super) fn for_background(
        inner: &'a mut H,
        service: &'a Service,
        client: &'a str,
        drawing: &'a str,
    ) -> Self {
        Self {
            background: true,
            ..Self::for_drawing(inner, service, client, drawing)
        }
    }

    /// The outside-effect calls this run made.
    pub(super) fn effects(&self) -> &[Value] {
        &self.effects
    }

    /// The images service calls returned during this run.
    pub(super) fn pictures(&self) -> &[crate::canvas_api::Picture] {
        &self.pictures
    }
}

impl<H: Host> Host for WithServices<'_, H> {
    fn look(&mut self, request: &LookRequest) -> Result<Vec<u8>, String> {
        self.inner.look(request)
    }
    fn export(&mut self, document: &Document, request: &ExportRequest) -> Result<Value, String> {
        self.inner.export(document, request)
    }
    fn read_image(&mut self, source: &ImageSource) -> Result<Vec<u8>, String> {
        self.inner.read_image(source)
    }
    fn place_image(&mut self, bytes: &[u8], extension: &str) -> Result<String, String> {
        self.inner.place_image(bytes, extension)
    }
    fn strokes_added(&mut self, change: &Change) {
        self.inner.strokes_added(change);
    }
    fn looked(&mut self, world: Rect) {
        self.inner.looked(world);
    }
    fn stamp_folder(&self) -> Option<PathBuf> {
        self.inner.stamp_folder()
    }
    fn generate_image(&mut self, request: &GenerateImageRequest) -> Result<Vec<u8>, String> {
        self.inner.generate_image(request)
    }
    fn service(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        let (result, pictures) = answer(self.service, name, args, self.client, self.drawing);
        self.pictures.extend(pictures);
        if let Ok(value) = &result
            && crate::canvas_api::registry::service_fn(name).is_some_and(|function| {
                function.effect == crate::canvas_api::registry::Effect::Outside
            })
        {
            self.effects
                .push(json!({"name": name, "result": value.clone()}));
        }
        result
    }
    fn background_progress(&self) -> bool {
        self.background
    }
    fn progress(
        &mut self,
        args: &Value,
        revision: u64,
        picture: Option<&[u8]>,
    ) -> Result<Value, String> {
        if !self.background {
            return Ok(json!({"ok": true, "progress": false}));
        }
        let Some(id) = self.drawing else {
            return Ok(json!({"ok": true, "progress": false}));
        };
        let note = args.get("note").and_then(Value::as_str).unwrap_or("");
        let look = args.get("look").and_then(Value::as_bool).unwrap_or(false);
        self.progress_step += 1;
        let step = self.progress_step;
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let mut progress = json!({
            "step": step,
            "note": note,
            "at": at,
            "revision": revision,
            "look": look,
        });
        if let Some(bytes) = picture {
            let path = self.service.root.as_ref().join(id).join("progress.png");
            crate::persistence::atomic_write(&path, bytes)?;
            progress["image"] = json!("progress.png");
        }
        let mut job = super::super::read_job(self.service, id)?;
        job.progress = Some(progress.clone());
        super::super::write_job(self.service, &job)?;
        let mut answer = progress;
        answer["ok"] = json!(true);
        answer["progress"] = json!(true);
        Ok(answer)
    }
    fn import_root(&self) -> Option<PathBuf> {
        self.service
            .import_root
            .as_deref()
            .map(|root| root.to_path_buf())
    }
    fn merge_source(
        &mut self,
        id: &str,
    ) -> Result<crate::canvas_api::merge_calls::MergeSource, String> {
        super::merge::load_source(self.service, id)
    }
    fn document_plan(&mut self, plan: &str) -> Result<Arc<PreparedImport>, String> {
        match self.drawing {
            Some(drawing) => document_stage::resolve(self.service, plan, drawing),
            None => Err(
                "canvas.documents needs a drawing run: this run has no drawing to import into."
                    .into(),
            ),
        }
    }
}

/// A plain value answer (no image content).
fn plain(
    result: Result<Value, String>,
) -> (Result<Value, String>, Vec<crate::canvas_api::Picture>) {
    (result, Vec::new())
}

/// Turns an MCP tool reply into the program's value and the images it carried.
fn reply_parts(reply: Value) -> (Result<Value, String>, Vec<crate::canvas_api::Picture>) {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let mut pictures = Vec::new();
    if let Some(items) = reply["content"].as_array() {
        for item in items {
            if item["type"] == "image"
                && let Some(data) = item["data"].as_str()
                && let Ok(bytes) = STANDARD.decode(data)
            {
                pictures.push(crate::canvas_api::Picture {
                    mime: "image/png",
                    bytes,
                });
            }
        }
    }
    (script_service::payload(reply), pictures)
}

/// One `crtalo.<name>` call, answered by the service: the tool's own handler, its MCP answer turned
/// into the value the program gets (script_service::payload) and any images it carried.
fn answer(
    s: &Service,
    name: &str,
    args: &Value,
    client: &str,
    drawing: Option<&str>,
) -> (Result<Value, String>, Vec<crate::canvas_api::Picture>) {
    match name {
        "open" => plain(open(s, args, client)),
        "list" => reply_parts(result(session(s, SessionKind::List, args, client))),
        "import_copy" => reply_parts(result(session(s, SessionKind::ImportCopy, args, client))),
        "create_drawing" => reply_parts(crate::service::create_drawing(s, args)),
        "job" => reply_parts(crate::service::job_status(s, args)),
        "wait" => reply_parts(result(session(s, SessionKind::Wait, args, client))),
        "export" => reply_parts(result(session(s, SessionKind::Export, args, client))),
        "voices" => reply_parts(result(session(s, SessionKind::Voices, args, client))),
        "narration_plan" => {
            reply_parts(result(session(s, SessionKind::NarrationPlan, args, client)))
        }
        "open_in_editor" => {
            reply_parts(result(session(s, SessionKind::OpenInEditor, args, client)))
        }
        "preview.apply" => reply_parts(result(session(s, SessionKind::ApplyPreview, args, client))),
        "preview.discard" => {
            let Some(map) = args.as_object() else {
                return plain(Err(
                    "crtalo.preview.discard takes {id, preview_token}".into()
                ));
            };
            let mut discard = map.clone();
            discard.insert("discard".into(), json!(true));
            reply_parts(result(session(
                s,
                SessionKind::ApplyPreview,
                &Value::Object(discard),
                client,
            )))
        }
        "stamps" => reply_parts(result(session(s, SessionKind::Stamps, args, client))),
        "stamp_add" => reply_parts(result(drawing_call(s, "stamp_add", args))),
        "workspace.begin" => reply_parts(result(super::workspace::call(s, "begin", args))),
        "workspace.commit" => reply_parts(result(super::workspace::call(s, "commit", args))),
        "workspace.discard" => reply_parts(result(super::workspace::call(s, "discard", args))),
        "workspace.list" => reply_parts(result(super::workspace::call(s, "list", args))),
        "workspace.status" => reply_parts(result(super::workspace::call(s, "status", args))),
        "merge.analyze" => plain(super::merge::analyze(s, args)),
        "share.create" | "share.list" | "share.link" | "share.pause" | "share.resume"
        | "share.revoke" | "share.disable_web" => {
            plain(service_share::call(s, name, args, drawing))
        }
        "help" => plain(crate::canvas_api::script_checks::help(args)),
        "progress" => plain(Ok(json!({"ok": true, "progress": false}))),
        "skill" => plain(script_service::skill(args)),
        "style" => plain(script_service::style(args)),
        "styles.list" => plain(script_service::styles_list(args)),
        "styles.compile" => plain(service_styles::compile(s, args)),
        "styles.create" => plain(service_styles::create(s, args, client)),
        "styles.open" => plain(service_styles::open(s, args, client)),
        "styles.set_default" => plain(service_styles::set_default(args)),
        "templates.list" => plain(script_service::templates_list(args)),
        "packs" => plain(script_service::packs(args)),
        "templates.create" => plain(service_templates::create(s, args, client)),
        "templates.open" => plain(service_templates::open(s, args, client)),
        "templates.delete" => plain(service_templates::delete(s, args)),
        "documents.inspect" => plain(service_documents::inspect(s, args)),
        "documents.status" => plain(service_documents::status(s, args)),
        "documents.prepare" => plain(service_documents::prepare(s, args)),
        "documents.discard" => plain(service_documents::discard(s, args)),
        "jobs.script" => plain(service_jobs::script(s, args, client)),
        "jobs.cancel" => plain(service_jobs::cancel(s, args, client)),
        "jobs.list" => plain(service_jobs::list(s, args)),
        "recipes.save" => plain(service_recipes::save(s, args, client)),
        "recipes.list" => plain(service_recipes::list(args)),
        "recipes.get" => plain(service_recipes::get(args)),
        "recipes.delete" => plain(service_recipes::delete(args)),
        "recipes.run" => plain(service_recipes::run(s, args, client)),
        "runs.list" => plain(super::pause::list(s, args)),
        // Both engines answer `ask` in the run itself (script_ts.rs, script_rust_pause.rs): nothing sends it here.
        "ask" => plain(Err(
            "crtalo.ask is answered by the script run that calls it, not by a service call.".into(),
        )),
        other => plain(Err(format!("crtalo.{other} is not a Crtalo function"))),
    }
}

/// `crtalo.open({..., style})`: opens the drawing as any open does, and answers the style it names too. The style is
/// checked before anything opens, so an unknown one is refused with the list and nothing is made. Nothing is stored
/// on the drawing: the answer says how the program reads the style, and the agent reads it with crtalo.style.
fn open(s: &Service, args: &Value, client: &str) -> Result<Value, String> {
    if let Some(template) = args.get("template").filter(|value| !value.is_null()) {
        return service_templates::open_from_template(s, args, template, client);
    }
    let Some(style) = args.get("style").filter(|value| !value.is_null()) else {
        return script_service::payload(result(session(s, SessionKind::Open, args, client)));
    };
    let slug = style
        .as_str()
        .or_else(|| style.get("slug").and_then(Value::as_str))
        .ok_or("style is the slug of a style, as text: crtalo.open({..., style: 'default'})")?;
    let name = crate::styles::name_of(slug)?;
    let mut rest = args.as_object().cloned().unwrap_or_default();
    rest.remove("style");
    let mut answer = script_service::payload(result(session(
        s,
        SessionKind::Open,
        &Value::Object(rest),
        client,
    )))?;
    if let Some(map) = answer.as_object_mut() {
        map.insert(
            "style".into(),
            json!({"slug": slug, "name": name, "read": format!("crtalo.style('{slug}')")}),
        );
    }
    Ok(answer)
}

/// A service-level run: the `script` tool with no drawing id. It takes `code` and `timeout_ms` only; a
/// program that needs a drawing gives its id, or reaches the drawing through crtalo.* functions. A
/// background job is a drawing's (its record is the drawing's), so it is refused here.
pub(super) fn run(s: &Service, args: &Value, client: &str) -> Result<Value, Value> {
    let Some(map) = args.as_object() else {
        return Err(failure("arguments must be an object"));
    };
    for key in map.keys() {
        match key.as_str() {
            "code" | "timeout_ms" => {}
            "background" | "max_seconds" => {
                return Err(failure(format!(
                    "{key} needs a drawing id: a background job is the drawing's job, so it is started with id. A service-level run answers when its program ends; poll a job you started with crtalo.wait({{id}}) from here."
                )));
            }
            _ => {
                return Err(failure(format!(
                    "{key} needs a drawing: a script without id is a service-level run, which takes code and timeout_ms only. Give the drawing id to run against a drawing; inside the program, crtalo.* functions reach the service."
                )));
            }
        }
    }
    // The same limit an interactive drawing run gets (script_limits::timeout_ms), checked before the run.
    let timeout_ms =
        crate::canvas_api::script_limits::timeout_ms(map.get("timeout_ms")).map_err(failure)?;
    let code = match map.get("code") {
        Some(Value::String(code)) => code.as_str(),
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
    let context = script::Context {
        key: SERVICE_KEY.into(),
        reset: true,
        service: true,
        ..script::Context::default()
    };
    // A placeholder draft: a service-level program has no canvas, so nothing can change it.
    let mut draft = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
    let mut none = NoDrawing;
    let mut host = WithServices::new(&mut none, s, client);
    let budget = script::Budget {
        timeout_ms,
        cancel: None,
    };
    let outcome = script::run_budgeted(&mut draft, code, &context, &mut host, &budget, None);
    let effects = host.effects().to_vec();
    let pictures = host.pictures().to_vec();
    let mut answer = script::tool_result(&outcome, 0);
    if let Some(map) = answer.value.as_object_mut() {
        map.remove("revision");
        map.insert("effects".into(), json!(effects));
        if !outcome.ok && !effects.is_empty() {
            map.insert("rolled_back".into(), json!(false));
            let names: Vec<String> = effects
                .iter()
                .map(|e| e["name"].as_str().unwrap_or("?").to_owned())
                .collect();
            map.insert(
                "say".into(),
                json!(format!(
                    "The program failed, but these outside-effect calls already happened and cannot be rolled back: {}. Reuse their results (drawing ids, paths) instead of calling them again; do not repeat {}.",
                    names.join(", "),
                    names.join(", ")
                )),
            );
        }
    }
    if !pictures.is_empty() {
        answer.pictures.extend(pictures);
    }
    Ok(answer.to_mcp())
}
