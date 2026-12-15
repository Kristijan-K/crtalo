//! The background-job functions a program calls in a service-level run (docs/next/script-workspaces.md, section 8):
//! `crtalo.jobs.script` starts a background script run of a drawing, `crtalo.jobs.cancel` stops one, and
//! `crtalo.jobs.list` shows the script jobs. They are thin: a job started here is the job `script` with
//! `background: true` starts, through the same `script_call` path, so one implementation, one job record and one
//! `wait` serve both. `crtalo.recipes.run` (service_recipes.rs) starts a saved recipe the same way.
//!
//! Arguments are passed on unchanged. Only `background` is fixed (it is true, because the function always starts a
//! job), so an argument this module does not read reaches `script` exactly as the caller wrote it.

use super::super::{Job, Service, read_job};
use super::script_tx;
use super::workspace;
use crate::canvas_api::script_service;
use serde_json::{Map, Value, json};
use std::fs;
use std::time::SystemTime;

/// The most script jobs `crtalo.jobs.list` answers with, newest first.
const LIST_LIMIT: usize = 20;
/// The most drawing folders one listing reads, as `list` bounds its own scan.
const SCAN_LIMIT: usize = 10_000;

/// The arguments of a service-level call: an object, or a refusal that names the function.
pub(super) fn object<'a>(args: &'a Value, name: &str) -> Result<&'a Map<String, Value>, String> {
    args.as_object()
        .ok_or_else(|| format!("crtalo.{name} takes an object of arguments"))
}

/// `crtalo.jobs.script({id, revision, code | recipe, ...})`: starts the run as a background job and answers
/// `{job, status}`, as `script` with `background: true` answers `running`.
pub(super) fn script(s: &Service, args: &Value, client: &str) -> Result<Value, String> {
    let map = object(args, "jobs.script")?.clone();
    start_background(s, map, "jobs.script", client)
}

/// The arguments a background start hands to `script`: the caller's own, every one unchanged, with `background`
/// set to true. The drawing id is required, and `background` must be true or absent, since the function always
/// starts a job.
pub(super) fn background_args(
    mut map: Map<String, Value>,
    name: &str,
) -> Result<Map<String, Value>, String> {
    if !matches!(map.get("id"), Some(Value::String(_))) {
        return Err(format!(
            "crtalo.{name} needs the drawing id: a background job runs against a drawing"
        ));
    }
    if map
        .get("background")
        .is_some_and(|value| value != &Value::Bool(true))
    {
        return Err(format!(
            "crtalo.{name} always starts a background job: drop background, or run it with script {{background: true}}"
        ));
    }
    map.insert("background".into(), Value::Bool(true));
    Ok(map)
}

/// Starts a background run from the arguments a service function was given, and answers `{job, status}`. A refusal
/// (a stale revision, a busy drawing, no worker) comes back as the message `script` gives it.
pub(super) fn start_background(
    s: &Service,
    map: Map<String, Value>,
    name: &str,
    client: &str,
) -> Result<Value, String> {
    let map = background_args(map, name)?;
    let reply = match script_tx::script_call(s, &Value::Object(map), client) {
        Ok(reply) | Err(reply) => reply,
    };
    let answer = script_service::payload(reply)?;
    Ok(json!({"job": answer["job"], "status": answer["status"]}))
}

/// `crtalo.jobs.cancel(job)` or `crtalo.jobs.cancel({job})`: stops a background run, as `script {cancel}` does. The
/// job id is the drawing's id, or a workspace's id for a run in a workspace; both go through the same router.
pub(super) fn cancel(s: &Service, args: &Value, client: &str) -> Result<Value, String> {
    const TAKES: &str = "crtalo.jobs.cancel takes the job id as jobs.script or jobs.list answered it: the drawing's id, or a workspace's id";
    let job = match args {
        Value::String(job) => job.as_str(),
        Value::Object(map) => map
            .get("job")
            .and_then(Value::as_str)
            .ok_or_else(|| TAKES.to_owned())?,
        _ => return Err(TAKES.to_owned()),
    };
    let reply = match script_tx::script_call(s, &json!({"cancel": job}), client) {
        Ok(reply) | Err(reply) => reply,
    };
    script_service::payload(reply)
}

/// `crtalo.jobs.list({id?})`: the script jobs, newest first, at most 20. A script job is one whose record is a
/// background run in progress or holds a run's answer; a drawing's later save retires that answer, as `wait`
/// shows it. Workspace runs are listed too: their entries name the workspace and carry no `stage`, and they are
/// polled with `crtalo.workspace.status`. With `id`, just that drawing's jobs (or none, when it ran no script).
pub(super) fn list(s: &Service, args: &Value) -> Result<Value, String> {
    let map = object(args, "jobs.list")?;
    if let Some(key) = map.keys().find(|key| key.as_str() != "id") {
        return Err(format!(
            "crtalo.jobs.list: {key} is not an argument; it takes id or nothing"
        ));
    }
    let mut found: Vec<(Option<SystemTime>, Value)> = Vec::new();
    match map.get("id") {
        None | Some(Value::Null) => {
            if let Ok(entries) = fs::read_dir(s.root.as_ref()) {
                for entry in entries.flatten().take(SCAN_LIMIT) {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    found.extend(workspace::job_entries(s, &name));
                    let Ok(job) = read_job(s, &name) else {
                        continue;
                    };
                    if is_script_job(&job) {
                        let modified = fs::metadata(entry.path().join("job.json"))
                            .and_then(|m| m.modified())
                            .ok();
                        found.push((modified, entry_of(&job)));
                    }
                }
            }
        }
        Some(Value::String(id)) => {
            found.extend(workspace::job_entries(s, id));
            if let Ok(job) = read_job(s, id)
                && is_script_job(&job)
            {
                found.push((None, entry_of(&job)));
            }
        }
        Some(_) => return Err("crtalo.jobs.list: id is a drawing id, as text".to_owned()),
    }
    found.sort_by_key(|(modified, _)| std::cmp::Reverse(*modified));
    found.truncate(LIST_LIMIT);
    Ok(json!({"jobs": found.into_iter().map(|(_, value)| value).collect::<Vec<_>>()}))
}

/// Whether a job record is a background script run: one in progress, or one whose run's answer it holds.
fn is_script_job(job: &Job) -> bool {
    (job.status == "running" && job.stage == "script") || job.result.is_some()
}

/// One script job as the listing shows it: its id, state, and the run's `ok` and error when it has ended.
fn entry_of(job: &Job) -> Value {
    let mut value = json!({"job": job.id, "status": job.status, "stage": job.stage});
    if let Some(error) = &job.error {
        value["error"] = json!(error);
    }
    if let Some(ok) = job.result.as_ref().and_then(|result| result.get("ok")) {
        value["ok"] = ok.clone();
    }
    value
}
