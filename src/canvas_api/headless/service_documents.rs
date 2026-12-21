//! The document import functions of the headless service (docs/next/smart-import.md section 10):
//! `crtalo.documents.inspect`, `status`, `prepare` and `discard`. They are service-level calls: they admit a
//! file from the import folder, probe and convert it on worker threads, and keep the frozen plan a drawing run
//! imports with `canvas.documents`. None of them changes a drawing, and none runs inside a drawing run (the
//! registry marks them as outside effects).
//!
//! Admission. The path must be absolute, lie inside the service's import folder, and reach its file through
//! no link (`copy_import::locate_within`). The file is fingerprinted at admission; prepare re-checks the
//! fingerprint and refuses a changed file rather than following it.
use super::super::{Service, valid_id};
use super::document_stage::{check_prepared, check_probed};
use super::document_tickets::{
    self as tickets, Fingerprint, IDLE, Plan, State, new_token, owner, store_for,
};
use super::persistence;
use crate::canvas_api::copy_import;
use crate::canvas_api::doc_backend::{self, DocumentBackend, PrepareOptions, Probed};
use serde_json::{Map, Value, json};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

/// Most units a status call answers at once.
const PAGE_MAX: u64 = 100;
/// Most issues a status call answers at once; the total is always given.
const ISSUES_SHOWN: usize = 100;

const INSPECT_USAGE: &str = "crtalo.documents.inspect takes {id, path}: crtalo.documents.inspect({id: '<drawing>', path: '<absolute file in the import folder>'})";
const STATUS_USAGE: &str = "crtalo.documents.status takes {ticket, offset?, limit?}: crtalo.documents.status({ticket: '<ticket>'})";
const PREPARE_USAGE: &str = "crtalo.documents.prepare takes {ticket, selection, options?}: crtalo.documents.prepare({ticket: '<ticket>', selection: [1, 3], options: {conversion: 'editable', scenes: true}})";
const DISCARD_USAGE: &str =
    "crtalo.documents.discard takes {ticket}: crtalo.documents.discard({ticket: '<ticket>'})";
const OPTIONS_USAGE: &str = "options takes {conversion: 'editable' or 'image', scenes: true or false, notes: true or false}";
const IMPORT_OFF: &str = "import_disabled: Document import reads only from the service's import folder, and that is off. Start the service with --import-root <folder>, or use File → Import document… in the editor.";

/// `crtalo.documents.inspect({ id, path })`: admits the file for drawing `id` and starts its probe. Answers
/// the ticket and its state (`probing`); the units come from `crtalo.documents.status`.
pub(super) fn inspect(s: &Service, args: &Value) -> Result<Value, String> {
    let map = args.as_object().ok_or(INSPECT_USAGE)?;
    only(
        map,
        &["id", "path"],
        "crtalo.documents.inspect",
        INSPECT_USAGE,
    )?;
    let id = text(map, "id").ok_or(INSPECT_USAGE)?;
    let path = text(map, "path").ok_or(INSPECT_USAGE)?;
    if !valid_id(id) {
        return Err("id is a drawing id: crtalo.list shows them".into());
    }
    let root = s.import_root.as_deref().ok_or(IMPORT_OFF)?;
    let file = copy_import::locate_within(root, path)?;
    let meta = fs::metadata(&file).map_err(|_| "That file cannot be read".to_string())?;
    if !meta.is_file() {
        return Err("path must be a regular file, not a folder or a special file".into());
    }
    if meta.len() > doc_backend::MAX_SOURCE_BYTES {
        return Err(format!(
            "source_too_large: the file is {} bytes; one document may be up to {} MiB",
            meta.len(),
            doc_backend::MAX_SOURCE_BYTES / (1024 * 1024)
        ));
    }
    // The destination must exist. Its job is read under its own lock, as the templates functions do.
    {
        let lock = s.drawing_lock(id)?;
        let _guard = lock.lock().map_err(|_| "Drawing unavailable".to_owned())?;
        persistence::load(s, id).map_err(|e| e.to_string())?;
    }
    let shared = store_for(&s.root);
    let (ticket, backend) = {
        let mut store = shared.lock().unwrap_or_else(|e| e.into_inner());
        if !store.backend().available() {
            return Err(doc_backend::UNAVAILABLE.into());
        }
        let ticket = store.admit(
            &owner(),
            id,
            file.clone(),
            Fingerprint::of(&meta),
            SystemTime::now(),
        )?;
        (ticket, store.backend())
    };
    spawn_probe(shared.clone(), backend, ticket.clone(), file.clone())?;
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ok(json!({
        "ticket": ticket,
        "state": "probing",
        "name": name,
        "drawing": id,
        "expires_at": unix(SystemTime::now() + IDLE),
        "next": "Read the units with crtalo.documents.status({ticket}) until the state is probed.",
    }))
}

/// `crtalo.documents.status({ ticket, offset?, limit? })`: the ticket's state; once probed, a page of its
/// units (1-based ordinals, at most 100 per call), its capabilities and issues; once ready, the plan id.
pub(super) fn status(s: &Service, args: &Value) -> Result<Value, String> {
    let map = args.as_object().ok_or(STATUS_USAGE)?;
    only(
        map,
        &["ticket", "offset", "limit"],
        "crtalo.documents.status",
        STATUS_USAGE,
    )?;
    let ticket = text(map, "ticket").ok_or(STATUS_USAGE)?;
    let offset = match map.get("offset") {
        None | Some(Value::Null) => 0,
        Some(v) => v.as_u64().ok_or("offset is a whole number from 0")?,
    };
    let limit = match map.get("limit") {
        None | Some(Value::Null) => PAGE_MAX,
        Some(v) => v
            .as_u64()
            .filter(|n| (1..=PAGE_MAX).contains(n))
            .ok_or("limit is a whole number from 1 to 100")?,
    };
    let shared = store_for(&s.root);
    let mut store = shared.lock().unwrap_or_else(|e| e.into_inner());
    let found = store.touch(&owner(), ticket, SystemTime::now())?;
    let mut out = json!({
        "ticket": ticket,
        "state": found.state.name(),
        "name": found.name,
        "drawing": found.drawing,
        "expires_at": unix(found.used + IDLE),
    });
    match &found.state {
        State::Probing => {}
        State::Probed(probed) => add_units(&mut out, probed, offset, limit),
        State::Preparing { selection, options } => {
            out["selection"] = json!(selection);
            out["options"] = options_json(options);
        }
        State::Ready(plan) => out["plan"] = json!(plan),
        State::Failed(message) => out["error"] = json!(message),
    }
    Ok(out)
}

/// `crtalo.documents.prepare({ ticket, selection, options? })`: freezes the conversion of the selected units
/// (1-based ordinals; any order, answered in source order). Runs on a worker and answers `preparing`; status
/// gives the plan id when it is ready. A changed source file is refused, not followed.
pub(super) fn prepare(s: &Service, args: &Value) -> Result<Value, String> {
    let map = args.as_object().ok_or(PREPARE_USAGE)?;
    only(
        map,
        &["ticket", "selection", "options"],
        "crtalo.documents.prepare",
        PREPARE_USAGE,
    )?;
    let ticket = text(map, "ticket").ok_or(PREPARE_USAGE)?;
    let listed = map
        .get("selection")
        .and_then(Value::as_array)
        .ok_or(PREPARE_USAGE)?;
    let mut selection: Vec<u32> = Vec::with_capacity(listed.len());
    for v in listed {
        let n = v
            .as_u64()
            .filter(|n| *n >= 1 && *n <= u64::from(u32::MAX))
            .ok_or("selection is a list of 1-based unit ordinals from crtalo.documents.status")?;
        selection.push(n as u32);
    }
    // Source order wins over the order the caller listed.
    selection.sort_unstable();
    selection.dedup();
    if selection.is_empty() {
        return Err("selection is empty: name at least one unit ordinal".into());
    }
    if selection.len() > doc_backend::MAX_SELECTED_UNITS {
        return Err(format!(
            "budget_exceeded: {} units are selected; one import takes at most {}. Select fewer, or import in parts.",
            selection.len(),
            doc_backend::MAX_SELECTED_UNITS
        ));
    }
    let root = s.import_root.as_deref().ok_or(IMPORT_OFF)?;
    let shared = store_for(&s.root);
    let probed_format = {
        let mut store = shared.lock().unwrap_or_else(|e| e.into_inner());
        store
            .touch(&owner(), ticket, SystemTime::now())
            .ok()
            .and_then(|found| match &found.state {
                State::Probed(probed) => Some(probed.format.clone()),
                _ => None,
            })
            .unwrap_or_default()
    };
    let options = parse_options(map.get("options"), &probed_format)?;
    let (probed, source, print, drawing, backend) = {
        let mut store = shared.lock().unwrap_or_else(|e| e.into_inner());
        let backend = store.backend();
        let found = store.touch(&owner(), ticket, SystemTime::now())?;
        let probed = match &found.state {
            State::Probed(probed) => probed.clone(),
            State::Probing => return Err("state_busy: the probe is still running. Poll crtalo.documents.status, then prepare.".into()),
            State::Preparing { .. } | State::Ready(_) => {
                return Err("state_busy: this import is already prepared or preparing. Discard it to start again.".into());
            }
            State::Failed(message) => return Err(format!("state_failed: {message}. Discard it and inspect again.")),
        };
        let count = probed.units.len();
        if let Some(bad) = selection.iter().find(|n| **n as usize > count) {
            return Err(format!(
                "unit {bad} is out of range: this source has {count} units (1 to {count})"
            ));
        }
        (
            probed,
            found.source.clone(),
            found.print.clone(),
            found.drawing.clone(),
            backend,
        )
    };
    // The file must still be the one admitted, at the same place inside the import folder.
    let file = copy_import::locate_within(root, &source.to_string_lossy())?;
    let meta = fs::metadata(&file).map_err(|_| "That file cannot be read any more".to_string())?;
    if Fingerprint::of(&meta) != print {
        let message = "source_changed: the file changed since it was inspected. Discard this import and inspect the file again.";
        shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .settle(ticket, State::Failed(message.into()));
        return Err(message.into());
    }
    shared.lock().unwrap_or_else(|e| e.into_inner()).settle(
        ticket,
        State::Preparing {
            selection: selection.clone(),
            options: options.clone(),
        },
    );
    spawn_prepare(
        shared.clone(),
        backend,
        ticket.to_owned(),
        file,
        probed,
        drawing,
        selection.clone(),
        options.clone(),
    )?;
    Ok(json!({
        "ticket": ticket,
        "state": "preparing",
        "selection": selection,
        "options": options_json(&options),
        "next": "Poll crtalo.documents.status({ticket}) until the state is ready; its plan id goes to canvas.documents.",
    }))
}

/// `crtalo.documents.discard({ ticket })`: releases the ticket and its plans. Idempotent; another owner's
/// ticket is left alone and answered the same way.
pub(super) fn discard(s: &Service, args: &Value) -> Result<Value, String> {
    let map = args.as_object().ok_or(DISCARD_USAGE)?;
    only(map, &["ticket"], "crtalo.documents.discard", DISCARD_USAGE)?;
    let ticket = text(map, "ticket").ok_or(DISCARD_USAGE)?;
    store_for(&s.root)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .discard(&owner(), ticket);
    Ok(json!({"discarded": true}))
}

/// Runs the probe on a worker. A discarded ticket drops the answer; a failed probe is kept as the state.
fn spawn_probe(
    shared: Arc<Mutex<tickets::Store>>,
    backend: Arc<dyn DocumentBackend>,
    ticket: String,
    file: PathBuf,
) -> Result<(), String> {
    let worker_store = shared.clone();
    let worker_ticket = ticket.clone();
    let spawned = std::thread::Builder::new()
        .name("crtalo-document-probe".into())
        .spawn(move || {
            let answer = backend
                .probe(&file)
                .and_then(|p| check_probed(&p).map(|()| p));
            let mut store = worker_store.lock().unwrap_or_else(|e| e.into_inner());
            if !store.live(&worker_ticket) {
                return;
            }
            store.settle(
                &worker_ticket,
                match answer {
                    Ok(p) => State::Probed(Arc::new(p)),
                    Err(message) => State::Failed(message),
                },
            );
        });
    if let Err(e) = spawned {
        shared.lock().unwrap_or_else(|e| e.into_inner()).settle(
            &ticket,
            State::Failed(format!("The probe could not start: {e}")),
        );
    }
    Ok(())
}

/// Runs the conversion on a worker and freezes its answer as a plan. A discarded ticket drops the answer.
#[allow(clippy::too_many_arguments)]
fn spawn_prepare(
    shared: Arc<Mutex<tickets::Store>>,
    backend: Arc<dyn DocumentBackend>,
    ticket: String,
    file: PathBuf,
    probed: Arc<Probed>,
    drawing: String,
    selection: Vec<u32>,
    options: PrepareOptions,
) -> Result<(), String> {
    let worker_store = shared.clone();
    let worker_ticket = ticket.clone();
    let spawned = std::thread::Builder::new()
        .name("crtalo-document-prepare".into())
        .spawn(move || {
            let answer = backend
                .prepare(&file, &probed, &selection, &options)
                .and_then(|data| check_prepared(&data).map(|()| data));
            let mut store = worker_store.lock().unwrap_or_else(|e| e.into_inner());
            if !store.live(&worker_ticket) {
                return;
            }
            let ticket = worker_ticket;
            match answer {
                Ok(data) => store.store_plan(
                    &ticket,
                    Plan {
                        id: new_token(),
                        ticket: ticket.clone(),
                        owner: owner(),
                        drawing,
                        data: Arc::new(data),
                    },
                ),
                Err(message) => store.settle(&ticket, State::Failed(message)),
            }
        });
    if let Err(e) = spawned {
        shared.lock().unwrap_or_else(|e| e.into_inner()).settle(
            &ticket,
            State::Failed(format!("The conversion could not start: {e}")),
        );
    }
    Ok(())
}

/// The probed units in one page, with the capabilities and the first issues.
fn add_units(out: &mut Value, probed: &Probed, offset: u64, limit: u64) {
    let page: Vec<Value> = probed
        .units
        .iter()
        .skip(offset as usize)
        .take(limit as usize)
        .map(|u| {
            json!({
                "ordinal": u.ordinal,
                "key": u.key,
                "label": u.label,
                "kind": u.kind,
                "hidden": u.hidden,
                "size_pt": u.size_pt,
                "objects": u.objects,
            })
        })
        .collect();
    out["format"] = json!(probed.format);
    out["capabilities"] = probed.capabilities.clone();
    out["unit_count"] = json!(probed.units.len());
    out["offset"] = json!(offset);
    out["limit"] = json!(limit);
    out["units"] = json!(page);
    out["issues_total"] = json!(probed.issues.len());
    out["issues"] = json!(
        probed
            .issues
            .iter()
            .take(ISSUES_SHOWN)
            .cloned()
            .collect::<Vec<_>>()
    );
}

fn sections_by_default(format: &str) -> bool {
    matches!(
        format,
        "xlsx" | "docx" | "ods" | "html" | "json" | "ipynb"
    )
}

fn parse_options(value: Option<&Value>, format: &str) -> Result<PrepareOptions, String> {
    let mut out = PrepareOptions {
        conversion: "editable".into(),
        scenes: !sections_by_default(format),
        // Preserve the MCP contract tested by service_documents_tests (notes default off unless opted in).
        notes: false,
    };
    let Some(value) = value.filter(|v| !v.is_null()) else {
        return Ok(out);
    };
    let map = value.as_object().ok_or(OPTIONS_USAGE)?;
    only(
        map,
        &["conversion", "scenes", "notes"],
        "options",
        OPTIONS_USAGE,
    )?;
    if let Some(v) = map.get("conversion") {
        match v.as_str() {
            Some(c @ ("editable" | "image")) => out.conversion = c.to_owned(),
            _ => {
                return Err(
                    "conversion is 'editable' (native elements) or 'image' (one picture per unit)"
                        .into(),
                );
            }
        }
    }
    if let Some(v) = map.get("scenes") {
        out.scenes = v.as_bool().ok_or("scenes is true or false")?;
    }
    if let Some(v) = map.get("notes") {
        out.notes = v.as_bool().ok_or("notes is true or false")?;
    }
    Ok(out)
}

fn options_json(options: &PrepareOptions) -> Value {
    json!({"conversion": options.conversion, "scenes": options.scenes, "notes": options.notes})
}

fn only(map: &Map<String, Value>, allowed: &[&str], who: &str, usage: &str) -> Result<(), String> {
    match map.keys().find(|key| !allowed.contains(&key.as_str())) {
        Some(key) => Err(format!("{who} does not take {key}: {usage}")),
        None => Ok(()),
    }
}

fn text<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    map.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

fn unix(at: SystemTime) -> u64 {
    at.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}
