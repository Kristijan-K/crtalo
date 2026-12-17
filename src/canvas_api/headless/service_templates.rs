//! Templates in the headless service: `crtalo.templates.create`, `crtalo.templates.open`,
//! `crtalo.templates.delete`, and `crtalo.open({ ..., template })`. The global store is in
//! `crate::templates`; this module checks arguments, opens template boards as headless drawings
//! (via `project::Location` with `template`), and instantiates new drawings from templates.

use super::super::{Service, read_job, valid_id};
use super::dispatch::session;
use super::lifecycle;
use super::persistence::{self, result};
use crate::canvas_api::project;
use crate::canvas_api::registry::SessionKind;
use crate::canvas_api::script_service;
use crate::templates;
use serde_json::{Value, json};
use std::fs;

const NEXT: &str = "Draw the template canvas with canvas.* in drawing runs and preview with canvas.look or crtalo.export({id, format:'png'}). Edits save straight to the template board — no compile step.";

const CREATE_USAGE: &str = "crtalo.templates.create takes {name, from?, from_id?, summary?}: crtalo.templates.create({name: 'Architecture Brief'})";
const OPEN_USAGE: &str =
    "crtalo.templates.open takes {slug}: crtalo.templates.open({slug: 'architecture-brief'})";
const DELETE_USAGE: &str =
    "crtalo.templates.delete takes {slug}: crtalo.templates.delete({slug: 'architecture-brief'})";

/// `crtalo.templates.create({ name, from?, from_id?, summary? })`: creates a user template
/// folder and opens its board as a headless drawing in draw mode.
pub(super) fn create(s: &Service, args: &Value, client: &str) -> Result<Value, String> {
    let map = args.as_object().ok_or(CREATE_USAGE)?;
    if let Some(key) = map
        .keys()
        .find(|key| !matches!(key.as_str(), "name" | "from" | "from_id" | "summary"))
    {
        return Err(format!(
            "crtalo.templates.create does not take {key}: it takes {{name, from, from_id, summary}}"
        ));
    }
    let name = map
        .get("name")
        .and_then(Value::as_str)
        .ok_or(CREATE_USAGE)?;
    let from = optional_text(map.get("from"), "from")?;
    let from_id = optional_text(map.get("from_id"), "from_id")?;
    let summary = optional_text(map.get("summary"), "summary")?;
    if from.is_some() && from_id.is_some() {
        return Err("crtalo.templates.create takes either from or from_id, not both".into());
    }
    let (slug, _board) = if let Some(source_id) = from_id {
        let lock = s.drawing_lock(source_id)?;
        let _guard = lock.lock().map_err(|_| "Drawing unavailable".to_owned())?;
        let (draft, _job, _dir, _before) =
            persistence::load(s, source_id).map_err(|e| e.to_string())?;
        let mut doc = crate::persistence::embedded(&draft.document, &draft.assets)?;
        doc.embed_assets = true;
        drop(_guard);
        templates::create_from_document(name, doc, summary)?
    } else {
        templates::create(name, from, summary)?
    };
    open_board(s, &slug, client)
}

/// `crtalo.templates.open({ slug })`: opens an existing user template board for editing.
/// Refuses built-in templates.
pub(super) fn open(s: &Service, args: &Value, client: &str) -> Result<Value, String> {
    let slug = args
        .as_object()
        .filter(|map| map.keys().all(|key| key == "slug"))
        .and_then(|map| map.get("slug"))
        .and_then(Value::as_str)
        .ok_or(OPEN_USAGE)?;
    if templates::is_builtin(slug) {
        return Err(format!(
            "Built-in template '{slug}' can't be edited; crtalo.templates.create({{name, from: '{slug}'}}) makes a copy."
        ));
    }
    open_board(s, slug, client)
}

/// `crtalo.templates.delete({ slug })`: deletes a user template folder, refusing built-ins and
/// any template currently held by an active job, lock, or editor lease.
pub(super) fn delete(s: &Service, args: &Value) -> Result<Value, String> {
    let slug = args
        .as_object()
        .filter(|map| map.keys().all(|key| key == "slug"))
        .and_then(|map| map.get("slug"))
        .and_then(Value::as_str)
        .ok_or(DELETE_USAGE)?;
    if templates::is_builtin(slug) {
        return Err("Built-in templates cannot be deleted".into());
    }
    let name = templates::name_of(slug)?;
    if template_in_use(s, slug) {
        return Err(format!(
            "Template '{slug}' is currently in use by an active job or editor; wait for it to finish before deleting"
        ));
    }
    templates::delete(slug)?;
    Ok(json!({"deleted": slug, "name": name}))
}

/// Opens a template's board as a headless drawing: claims/finds its job under `catalogue_lock`,
/// then opens by id so the answer and lock are the drawing's own.
fn open_board(s: &Service, slug: &str, client: &str) -> Result<Value, String> {
    templates::board_path(slug)?;
    templates::make_exports(slug)?;
    let name = templates::name_of(slug)?;
    let wanted = project::Location {
        folder: templates::folder_of(slug),
        name: slug.to_owned(),
        style: None,
        template: Some(slug.to_owned()),
    };
    let id = {
        let _catalogue = s
            .catalogue_lock
            .lock()
            .map_err(|_| "Drawing unavailable".to_owned())?;
        lifecycle::job_with_location(s, &wanted)
            .map_or_else(|| lifecycle::adopt_location(s, &wanted), Ok)?
    };
    let mut answer = script_service::payload(result(session(
        s,
        SessionKind::Open,
        &json!({"id": id}),
        client,
    )))?;
    if let Some(map) = answer.as_object_mut() {
        map.insert("slug".into(), json!(slug));
        map.insert("name".into(), json!(name));
        map.insert("board".into(), json!(templates::board_file(slug)));
        map.insert("next".into(), json!(NEXT));
    }
    Ok(answer)
}

/// `crtalo.open({ ..., template })`: opens a new drawing pre-populated with a copy of the
/// template's canvas, materialising any embedded assets into the new drawing's cache.
/// Composes with `style` when both are provided.
pub(super) fn open_from_template(
    s: &Service,
    args: &Value,
    template: &Value,
    client: &str,
) -> Result<Value, String> {
    let tmpl_slug = template
        .as_str()
        .or_else(|| template.get("slug").and_then(Value::as_str))
        .ok_or("template is the slug of a template, as text: crtalo.open({..., template: 'flowchart'})")?;
    if args.get("id").is_some_and(|v| !v.is_null()) {
        return Err("template can only be used when opening a new drawing, not with id".into());
    }
    if args.get("file").is_some_and(|v| !v.is_null()) {
        return Err("template can only be used when opening a new drawing, not with file".into());
    }
    if args.get("live").and_then(Value::as_bool) == Some(true) {
        return Err("template cannot be used with live:true".into());
    }

    let (tmpl_doc, tmpl_name, legacy_assets) = templates::load_document(tmpl_slug)?;

    let style_info = match args.get("style").filter(|v| !v.is_null()) {
        Some(style) => {
            let slug = style
                .as_str()
                .or_else(|| style.get("slug").and_then(Value::as_str))
                .ok_or("style is the slug of a style, as text: crtalo.open({..., style: 'default'})")?;
            let name = crate::styles::name_of(slug)?;
            Some((slug.to_owned(), name))
        }
        None => None,
    };

    let mut rest = args.as_object().cloned().unwrap_or_default();
    rest.remove("template");
    rest.remove("style");
    let mut answer = script_service::payload(result(session(
        s,
        SessionKind::Open,
        &Value::Object(rest),
        client,
    )))?;

    let new_id = answer
        .get("id")
        .and_then(Value::as_str)
        .ok_or("Opened drawing returned no id")?
        .to_owned();

    let explicit_paper = args.get("paper").is_some_and(|v| !v.is_null());
    {
        let lock = s.drawing_lock(&new_id)?;
        let _guard = lock.lock().map_err(|_| "Drawing unavailable".to_owned())?;
        let dir = persistence::dir(s, &new_id)?;
        let _file_lock = crate::persistence::lock_document(&persistence::document_path(&dir))?;
        let (mut draft, mut job, dir, before) =
            persistence::load(s, &new_id).map_err(|e| e.to_string())?;

        let cache = persistence::embedded_cache(&dir);
        let into = crate::assets::Assets::at(cache);
        templates::materialise_document_assets(&tmpl_doc, legacy_assets.as_deref(), &into)?;

        let title = draft.document.meta.title.clone();
        let paper = if explicit_paper {
            draft.document.meta.paper.clone()
        } else {
            tmpl_doc.meta.paper.clone()
        };
        let mut doc = tmpl_doc;
        doc.meta.title = title;
        doc.meta.paper = paper.clone();
        doc.meta.stamp = None;
        doc.meta.lineage = None;
        doc.embed_assets = true;
        doc.embedded_assets.clear();
        *draft.document_mut() = doc;
        draft.paper = paper;

        persistence::commit(s, &dir, &mut job, &draft, &before)
            .map_err(|v| script_service::payload(v).err().unwrap_or_else(|| "Failed to save template copy".into()))?;
    }

    if let Some(map) = answer.as_object_mut() {
        map.insert(
            "template".into(),
            json!({"slug": tmpl_slug, "name": tmpl_name}),
        );
        if let Some((slug, name)) = style_info {
            map.insert(
                "style".into(),
                json!({"slug": slug, "name": name, "read": format!("crtalo.style('{slug}')")}),
            );
        }
    }
    Ok(answer)
}

fn optional_text<'a>(value: Option<&'a Value>, field: &str) -> Result<Option<&'a str>, String> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(_) => Err(format!("{field} must be text")),
    }
}

fn template_in_use(s: &Service, slug: &str) -> bool {
    if let Ok(board) = templates::board_path(slug)
        && s.leases.current(&board).is_some()
    {
        return true;
    }
    let Ok(entries) = fs::read_dir(s.root.as_ref()) else {
        return false;
    };
    for entry in entries.flatten().take(10_000) {
        let id = entry.file_name().to_string_lossy().into_owned();
        if !valid_id(&id) {
            continue;
        }
        let job_dir = entry.path();
        let Ok(Some(loc)) = project::read(&job_dir) else {
            continue;
        };
        if loc.template.as_deref() != Some(slug) {
            continue;
        }
        if let Ok(job) = read_job(s, &id)
            && matches!(job.status.as_str(), "queued" | "running")
        {
            return true;
        }
        if let Ok(lock) = s.drawing_lock(&id)
            && lock.try_lock().is_err()
        {
            return true;
        }
    }
    false
}
