//! The validation toolkit: the functions a script calls as `canvas.<name>` to check and correct
//! its own drawing (docs/next/script-workspaces.md sections 4 and 5).
//!
//! Every function is answered by `Progress::run_tool` on the calling thread, where every tool call
//! is answered, so the headless service, the editor and live scoped runs and both script engines
//! share one implementation. The functions keep to what a run may do:
//! - a savepoint lives only in the run that took it, and a restore only undoes what that run did;
//! - a fix is an ordinary tool call, so scope, locks and the working mode still apply; a fix that
//!   would touch an element outside the run's claim is skipped, not forced;
//! - the checklist is part of the draft, so a headless drawing saves it in the script transaction
//!   with the rest of the run, and a rolled-back run drops it;
//! - nothing reads files, and nothing returns a picture except `handoff` (its crops).
//!
//! Every answer is JSON, and the same drawing gives the same answer every time.

use super::draft::diff as diff_documents;
use super::inspect::{self, InspectOptions, Report, Severity};
use super::script::{Progress, normalize_script_tool_args};
use super::script_graph::{graph, texts};
use super::script_spec::{expect_value, rect_value, spec_check, spec_set};
use super::{
    Change, Draft, Host, ImageSource, LookRequest, Mode, Picture, Profile, ToolResult, registry,
    script_pixels,
};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// The most savepoints one run may hold: each keeps the draft as it was, sharing what it can.
pub const MAX_SAVEPOINTS: usize = 64;
/// The most bytes a saved checklist may hold, as JSON.
pub const MAX_SPEC_BYTES: usize = 64 * 1024;
/// The most checks one checklist may hold.
pub const MAX_CHECKS: usize = 200;
/// The most crops one handoff renders as pictures. Four fit the run's picture budget with room to spare.
pub const MAX_HANDOFF_CROPS: usize = 4;
/// The most findings and "tried" entries one handoff keeps; the rest are counted.
pub const MAX_HANDOFF_LIST: usize = 20;
/// The weight of a finding when `score` is given none: blocking 10, warning 3, info 1. A code name in
/// `weights` overrides its severity's weight.
pub const DEFAULT_WEIGHTS: [(&str, f64); 3] = [("blocking", 10.0), ("warning", 3.0), ("info", 1.0)];
/// The key a handoff object carries in the value a program returns.
const HANDOFF_KEY: &str = "__handoff";
/// The longest text a detail or question carries.
pub(super) const DETAIL_CHARS: usize = 160;

/// Source of run tokens: each run that takes a savepoint gets a token no other run has, so an id
/// from another run never names one of this run's savepoints.
static RUN_TOKENS: AtomicU64 = AtomicU64::new(1);

/// The parameters of the functions a program calls with positional arguments, `canvas.validate(tool,
/// args)`. The Rust engine binds them through this table; the TypeScript engine maps its own
/// arguments the same way (script-engine/src/engine.ts).
pub(super) fn positional(name: &str) -> Option<&'static [&'static str]> {
    match name {
        "validate" => Some(&["tool", "args"]),
        "applyFixes" => Some(&["findings", "options"]),
        "spec.set" => Some(&["spec"]),
        _ => None,
    }
}

/// What one run keeps for the toolkit: its savepoints, and the crop pictures of its latest handoff.
#[derive(Default)]
pub(super) struct RunChecks {
    /// This run's token in savepoint ids, drawn at the first savepoint (0 until then).
    token: u64,
    /// Savepoints this run has taken, restored ones included, so an id is never reused in a run.
    seq: u64,
    /// The live savepoints, oldest first.
    saved: Vec<Savepoint>,
    /// The crop pictures of the latest `handoff` call.
    handoff: Vec<Picture>,
}

impl RunChecks {
    /// The crop pictures of the latest handoff, for the answer of a run that returned one.
    pub(super) fn handoff_pictures(&self) -> Vec<Picture> {
        self.handoff.clone()
    }
}

/// One savepoint: the draft as it was, and how far the run's record of its save had got (warnings,
/// previews, the latest look, the host's buffered announcements). A restore rewinds all of it.
#[derive(Clone)]
pub(super) struct Savepoint {
    id: String,
    draft: Draft,
    warnings: usize,
    pictures: usize,
    pictures_dropped: usize,
    last_look: Option<usize>,
    host_mark: (usize, usize),
}

/// Answers one validation-toolkit call. `args` are already normalized (no top-level `id` or
/// `revision`). The call counts toward the run's call budget like any other.
pub(super) fn call(
    progress: &mut Progress,
    draft: &mut Draft,
    host: &mut dyn Host,
    name: &str,
    args: &Value,
) -> Result<Value, String> {
    progress.start()?;
    match name {
        "savepoint" => savepoint(progress, draft, host),
        "restore" => restore(progress, draft, host, args),
        "diff" => diff_since(progress, draft, args),
        "applyFixes" => apply_fixes(progress, draft, host, args),
        "score" => score(draft, args),
        "expect" => expect_value(draft, args),
        "spec.set" => spec_set(draft, args),
        "spec.get" => Ok(draft.spec.clone().unwrap_or(Value::Null)),
        "spec.check" => spec_check(draft),
        "graph" => Ok(graph(draft)),
        "texts" => Ok(texts(draft)),
        "pixels" => script_pixels::pixels(draft, host, args),
        "handoff" => handoff(progress, draft, host, args),
        "validate" => validate(draft, host, args),
        "help" => help(args),
        "documents" => super::documents::call(progress, draft, host, args),
        other if other.starts_with("merge.") => {
            super::merge_calls::call(progress, draft, host, other, args)
        }
        other => Err(format!("{other}: not a canvas function")),
    }
}

// --- savepoints ----------------------------------------------------------------------------------

/// `canvas.savepoint()`: marks the draft. Cheap: the draft shares its document, and a change makes a
/// new one, so the savepoint keeps only the version it saw.
fn savepoint(progress: &mut Progress, draft: &Draft, host: &dyn Host) -> Result<Value, String> {
    let warnings = progress.warnings.len();
    let pictures = progress.pictures.len();
    let pictures_dropped = progress.pictures_dropped;
    let last_look = progress.last_look;
    let checks = &mut progress.checks;
    if checks.saved.len() >= MAX_SAVEPOINTS {
        return Err(format!(
            "savepoint: a run may hold at most {MAX_SAVEPOINTS} savepoints; restore an earlier one, or split the run"
        ));
    }
    if checks.token == 0 {
        checks.token = RUN_TOKENS.fetch_add(1, Ordering::Relaxed);
    }
    checks.seq += 1;
    let id = format!("sp{}-{}", checks.token, checks.seq);
    checks.saved.push(Savepoint {
        id: id.clone(),
        draft: draft.clone(),
        warnings,
        pictures,
        pictures_dropped,
        last_look,
        host_mark: host.mark(),
    });
    Ok(json!(id))
}

/// `canvas.restore(sp)`: puts the draft back to the savepoint. The savepoint stays (it can be
/// restored again); the ones taken after it are dropped. The run goes on from there.
fn restore(
    progress: &mut Progress,
    draft: &mut Draft,
    host: &mut dyn Host,
    args: &Value,
) -> Result<Value, String> {
    let id = savepoint_id(args, "restore")?;
    let at = position(progress, &id, "restore")?;
    let saved = &progress.checks.saved[at];
    let restored = saved.draft.clone();
    let (warnings, pictures, pictures_dropped, last_look, mark) = (
        saved.warnings,
        saved.pictures,
        saved.pictures_dropped,
        saved.last_look,
        saved.host_mark,
    );
    progress.checks.saved.truncate(at + 1);
    *draft = restored;
    progress.warnings.truncate(warnings);
    progress.pictures.truncate(pictures);
    progress.pictures_dropped = pictures_dropped;
    progress.last_look = last_look;
    host.rewind(mark);
    Ok(json!({
        "restored": id,
        "revision": draft.revision,
        "elements": draft.document.elements.len(),
    }))
}

/// `canvas.diff(sp)`: the element ids added, modified and deleted since the savepoint.
fn diff_since(progress: &Progress, draft: &Draft, args: &Value) -> Result<Value, String> {
    let id = savepoint_id(args, "diff")?;
    let at = position(progress, &id, "diff")?;
    let base = &progress.checks.saved[at].draft.document;
    let (deleted, changed) = diff_documents(base, &draft.document);
    let existed: HashSet<&str> = base.elements.iter().map(|e| e.id.as_str()).collect();
    let (added, modified): (Vec<&str>, Vec<&str>) = changed
        .iter()
        .map(|e| e.id.as_str())
        .partition(|id| !existed.contains(id));
    Ok(json!({"added": added, "modified": modified, "deleted": deleted}))
}

/// The savepoint id a call names: the string itself, or `{savepoint: id}`.
fn savepoint_id(args: &Value, name: &str) -> Result<String, String> {
    let text = match args {
        Value::String(text) => Some(text.as_str()),
        Value::Object(map) => map.get("savepoint").and_then(Value::as_str),
        _ => None,
    };
    text.filter(|t| !t.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| format!("{name}: give the savepoint id that canvas.savepoint() returned"))
}

/// The position of a live savepoint of this run. Another run's id, or one a restore dropped, is
/// not found here.
fn position(progress: &Progress, id: &str, name: &str) -> Result<usize, String> {
    progress
        .checks
        .saved
        .iter()
        .position(|saved| saved.id == id)
        .ok_or_else(|| {
            format!("{name}: no savepoint {id} in this run; a savepoint lasts only for the run that took it, and a restore drops the later ones")
        })
}

// --- fixes and scores ----------------------------------------------------------------------------

/// `canvas.applyFixes(findings, {codes})`: applies the fix each finding carries, as ordinary tool
/// calls. A finding without a tool fix is skipped with its advice; a failing fix is an error in the
/// answer and does not stop the others.
fn apply_fixes(
    progress: &mut Progress,
    draft: &mut Draft,
    host: &mut dyn Host,
    args: &Value,
) -> Result<Value, String> {
    let findings = args
        .get("findings")
        .and_then(Value::as_array)
        .ok_or("applyFixes: give the findings list that canvas.inspect returned")?;
    let codes: Option<Vec<&str>> = match args.get("options").and_then(|o| o.get("codes")) {
        None | Some(Value::Null) => None,
        Some(Value::Array(list)) => Some(list.iter().filter_map(Value::as_str).collect()),
        Some(_) => return Err("applyFixes: options.codes must be a list of finding codes".into()),
    };
    let mut applied = 0usize;
    let mut skipped = Vec::new();
    let mut errors = Vec::new();
    for finding in findings {
        let code = finding
            .get("code")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        if codes
            .as_ref()
            .is_some_and(|list| !list.contains(&code.as_str()))
        {
            skipped.push(json!({"code": code, "reason": "not one of the codes asked for"}));
            continue;
        }
        let fix = finding.get("fix").cloned().unwrap_or(Value::Null);
        let Some(tool) = fix.get("tool").and_then(Value::as_str).map(str::to_owned) else {
            let reason = match fix.get("action").and_then(Value::as_str) {
                Some(action) => format!("advice only: {action}"),
                None => "no fix to apply".to_owned(),
            };
            skipped.push(json!({"code": code, "reason": reason}));
            continue;
        };
        if !registry::script_names().contains(&tool.as_str()) && tool != "erase" {
            errors.push(json!({"code": code, "tool": tool, "error": "not a drawing tool a program may call"}));
            continue;
        }
        let mut arguments = fix;
        if let Some(map) = arguments.as_object_mut() {
            map.remove("tool");
        }
        let touched = touched_ids(finding, &arguments);
        if let Some(outside) = touched
            .iter()
            .find(|id| draft.element(id).is_some() && !draft.may_edit(id))
        {
            skipped.push(
                json!({"code": code, "reason": format!("{outside} is outside this run's claim")}),
            );
            continue;
        }
        let arguments = normalize_script_tool_args(&tool, &arguments);
        match progress.run_tool(draft, host, &tool, &arguments) {
            Ok(_) => applied += 1,
            Err(error) => errors.push(json!({"code": code, "tool": tool, "error": error})),
        }
    }
    Ok(json!({"applied": applied, "skipped": skipped, "errors": errors}))
}

/// The element ids a fix may change: the finding's own ids, and any element named by the fix.
fn touched_ids(finding: &Value, arguments: &Value) -> Vec<String> {
    let mut ids: Vec<String> = finding
        .get("ids")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    if let Some(one) = arguments.get("element_id").and_then(Value::as_str) {
        ids.push(one.to_owned());
    }
    if let Some(list) = arguments.get("ids").and_then(Value::as_array) {
        ids.extend(list.iter().filter_map(|v| v.as_str().map(str::to_owned)));
    }
    ids
}

/// `canvas.score({weights, codes?, min_severity?, region?})`: one number for the drawing's findings,
/// lower is better, with counts by code and by severity. A loop compares scores pass by pass.
fn score(draft: &Draft, args: &Value) -> Result<Value, String> {
    let weights = weights_of(args.get("weights"))?;
    let report = report_for(draft, args)?;
    let mut total = 0.0;
    let mut by_code: BTreeMap<String, usize> = BTreeMap::new();
    let mut by_severity: BTreeMap<&str, usize> =
        BTreeMap::from([("blocking", 0), ("warning", 0), ("info", 0)]);
    for finding in &report.findings {
        let (code, severity) = (finding.code.as_str(), finding.severity.as_str());
        *by_code.entry(code.to_owned()).or_default() += 1;
        *by_severity.entry(severity).or_default() += 1;
        total += weight_of(&weights, code, severity);
    }
    let effective: BTreeMap<&str, f64> = weights.iter().map(|(k, v)| (k.as_str(), *v)).collect();
    Ok(json!({
        "score": round2(total),
        "findings": report.findings.len(),
        "by_severity": by_severity,
        "by_code": by_code,
        "weights": effective,
    }))
}

/// The weights a score uses: the defaults, with the given ones replacing them by key (a severity
/// name or a finding code). A weight must be a finite number, not negative.
fn weights_of(value: Option<&Value>) -> Result<Vec<(String, f64)>, String> {
    let mut weights: Vec<(String, f64)> = DEFAULT_WEIGHTS
        .iter()
        .map(|(key, weight)| (key.to_string(), *weight))
        .collect();
    match value {
        None | Some(Value::Null) => {}
        Some(Value::Object(map)) => {
            for (key, given) in map {
                let weight = given
                    .as_f64()
                    .filter(|w| w.is_finite() && *w >= 0.0)
                    .ok_or_else(|| {
                        format!("score: the weight of {key} must be a number, not negative")
                    })?;
                match weights.iter_mut().find(|(k, _)| k == key) {
                    Some(entry) => entry.1 = weight,
                    None => weights.push((key.clone(), weight)),
                }
            }
        }
        Some(_) => {
            return Err(
                "score: weights must be an object such as {blocking: 10, warning: 2}".into(),
            );
        }
    }
    Ok(weights)
}

/// A finding's weight: its code's if the weights name the code, else its severity's, else nothing.
fn weight_of(weights: &[(String, f64)], code: &str, severity: &str) -> f64 {
    let find = |key: &str| weights.iter().find(|(k, _)| k == key).map(|(_, w)| *w);
    find(code).or_else(|| find(severity)).unwrap_or(0.0)
}

/// The inspection the functions that need findings run: the whole drawing, narrowed by the optional
/// `codes`, `min_severity` and `region` the caller gives.
fn report_for(draft: &Draft, args: &Value) -> Result<Report, String> {
    Ok(inspect::inspect_draft(draft, &options_from(draft, args)?))
}

/// The inspect options a call's arguments name, over the draft's own look.
fn options_from(draft: &Draft, args: &Value) -> Result<InspectOptions, String> {
    let codes = match args.get("codes") {
        None | Some(Value::Null) => None,
        Some(Value::Array(list)) => Some(
            list.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
        ),
        Some(_) => return Err("codes must be a list of finding codes".into()),
    };
    let min_severity = match args.get("min_severity").and_then(Value::as_str) {
        None => None,
        Some(text) => Some(Severity::parse(text).ok_or_else(|| {
            format!("min_severity must be info, warning or blocking, not {text:?}")
        })?),
    };
    let region = match args.get("region") {
        None | Some(Value::Null) => None,
        Some(value) => Some(rect_value(value).ok_or("region must be [x, y, w, h]")?),
    };
    Ok(InspectOptions {
        codes,
        min_severity,
        region,
        ..draft_options(draft)
    })
}

/// The inspect options of the draft as its own inspect tool sees it.
pub(super) fn draft_options(draft: &Draft) -> InspectOptions {
    InspectOptions {
        dark: draft.dark,
        paper: draft.paper.clone(),
        export_width: None,
        export_height: None,
        codes: None,
        min_severity: None,
        only_ids: None,
        region: None,
        off_page: draft.mode != Mode::Tidy,
    }
}

// --- validation ----------------------------------------------------------------------------------

/// `canvas.validate(tool, args)`: dry-runs one drawing tool's arguments on a copy of the draft, with a
/// host that refuses to store anything. Changes nothing; says what the call would report.
fn validate(draft: &Draft, host: &mut dyn Host, args: &Value) -> Result<Value, String> {
    let tool = args.get("tool").and_then(Value::as_str).ok_or(
        "validate: give the tool name and its arguments, as canvas.validate('shapes', {...})",
    )?;
    if !registry::script_names().contains(&tool) {
        return Err(format!(
            "validate: {tool} is not a drawing tool a program may call (erase has no dry run)"
        ));
    }
    // finish is terminal and its checks (the spec gate, claims) run only for real; generate_image
    // would call the image model on the copy. Neither has a dry run.
    if matches!(tool, "finish" | "generate_image") {
        return Err(format!(
            "validate: {tool} has no dry run; call it and read its answer (it refuses what it cannot do)"
        ));
    }
    let arguments = match args.get("args") {
        None | Some(Value::Null) => json!({}),
        Some(object @ Value::Object(_)) => object.clone(),
        Some(_) => return Err("validate: the arguments must be an object".into()),
    };
    let arguments = normalize_script_tool_args(tool, &arguments);
    let mut copy = draft.clone();
    let mut dry = DryHost { inner: host };
    let result: ToolResult = super::call(&mut copy, tool, &arguments, &mut dry);
    let problems = result
        .value
        .get("problems")
        .filter(|list| list.as_array().is_some_and(|l| !l.is_empty()))
        .cloned()
        .unwrap_or_else(|| json!([]));
    let warnings = result
        .value
        .get("warnings")
        .cloned()
        .unwrap_or_else(|| json!([]));
    let mut out = json!({"ok": !result.error, "problems": problems, "warnings": warnings});
    if result.error {
        out["error"] = json!(
            result
                .value
                .get("error")
                .and_then(Value::as_str)
                .map_or_else(|| result.value.to_string(), str::to_owned)
        );
    }
    Ok(out)
}

/// The host of a dry run: it reads and renders as the real host does, and refuses to store anything.
struct DryHost<'a> {
    inner: &'a mut dyn Host,
}

impl Host for DryHost<'_> {
    fn look(&mut self, request: &LookRequest) -> Result<Vec<u8>, String> {
        self.inner.look(request)
    }

    fn read_image(&mut self, source: &ImageSource) -> Result<Vec<u8>, String> {
        self.inner.read_image(source)
    }

    fn place_image(&mut self, _bytes: &[u8], _extension: &str) -> Result<String, String> {
        Err("validate changes nothing: an image is not stored by a dry run".into())
    }

    fn strokes_added(&mut self, _change: &Change) {}

    fn stamp_folder(&self) -> Option<PathBuf> {
        self.inner.stamp_folder()
    }

    fn generate_image(
        &mut self,
        _request: &super::GenerateImageRequest,
    ) -> Result<Vec<u8>, String> {
        Err("validate changes nothing: an image is not generated by a dry run".into())
    }
}

/// `canvas.help()` / `crtalo.help()` lists the functions; `help(name)` gives one's arguments and an example.
pub(crate) fn help(args: &Value) -> Result<Value, String> {
    let name = match args {
        Value::String(text) => Some(text.as_str()),
        Value::Object(map) => map
            .get("tool")
            .or_else(|| map.get("name"))
            .and_then(Value::as_str),
        _ => None,
    }
    .filter(|t| !t.is_empty());
    match name {
        None => Ok(Value::Array(listing())),
        Some(name) => describe(name),
    }
}

fn listing() -> Vec<Value> {
    let mut out = Vec::new();
    for name in registry::script_names() {
        out.push(json!({"name": name, "kind": "tool", "summary": tool_summary(name)}));
    }
    for name in registry::SCRIPT_EXTRAS {
        out.push(json!({"name": name, "kind": "shorthand", "summary": shorthand_summary(name)}));
    }
    for function in registry::SCRIPT_FUNCTIONS {
        out.push(json!({"name": function.name, "kind": "function", "summary": function.summary}));
    }
    for function in registry::SERVICE_FUNCTIONS {
        out.push(json!({
            "name": format!("crtalo.{}", function.js),
            "kind": "service",
            "effect": service_effect(function),
            "summary": service_summary(function),
        }));
    }
    out
}

/// One line for a service function. The functions that answer through the `script` tool (background jobs and
/// recipes) have their own line: the tool's first sentence would describe the whole script tool instead.
pub(crate) fn service_summary(function: &registry::ServiceFn) -> String {
    let own = match function.js {
        "merge.analyze" => {
            "Says what a merge of two drawings would be (three-way, two-way, matched or unrelated) and how many changes apply and conflict; starts nothing."
        }
        "share.create" => {
            "Creates (or, by default, reuses the one active) persistent Live Share link for a saved drawing and answers it once: the native crtalo:// link and, when browser access was asked for, the web URL. Default access is view_only; can_edit only when access:'can_edit' is given explicitly, and never changed on a reused link. web:true turns on the always-view-only browser link; tunnel:true additionally publishes it through the service's configured tunnel provider (explicit opt-in). Answers link_id, drawing_id, access, web status, expiry and participants, plus link and web_url (null until a tunnel is ready)."
        }
        "share.list" => {
            "The persistent Live Share links of one drawing (by its id): status, access, web state and who is connected. Never carries a link, a web URL or any secret."
        }
        "share.link" => {
            "Retrieves the links of one existing Live Share link of a drawing: the native crtalo:// link and the web URL when it is concrete (a ready tunnel's https origin, a configured origin, or the loopback listener). With wait_ms it polls until a requested tunnel reports ready, then answers the web URL; until then web_url is null and web_status says why."
        }
        "share.pause" => {
            "Pauses one Live Share link of a drawing (by link id, or the drawing's one active link): guests are refused until share.resume. The native link and any browser access stay configured."
        }
        "share.resume" => {
            "Resumes a paused Live Share link of a drawing (by link id, or the drawing's one paused link)."
        }
        "share.revoke" => {
            "Revokes one Live Share link of a drawing (by link id, or its only link), deleting its record: the native link and the browser URL stop working at once. Other links of other drawings are untouched."
        }
        "share.disable_web" => {
            "Turns browser access off for one Live Share link of a drawing (by link id, or its one web-enabled link): the web URL stops working and its secret is forgotten; the native link is unaffected."
        }
        "jobs.script" => {
            "Starts a background script run of a drawing and answers {job, status}; the arguments go to script unchanged."
        }
        "jobs.cancel" => "Stops a background script run, as script {cancel} does.",
        "jobs.list" => "The script jobs, newest first; {id} for one drawing.",
        "recipes.save" => {
            "Keeps a validated script recipe: its program, its parameters, and a test drawing it must pass."
        }
        "recipes.list" => "The saved script recipes, by name.",
        "style" => {
            "The Markdown of one style: crtalo.style() for the default style the person chose (the built-in one unless they set another), or crtalo.style({slug}). Read it before drawing when the request names a style or the default look applies; the request wins where it differs."
        }
        "styles.list" => {
            "The styles, default first and then the person's by name, each with its summary, whether it is compiled or stale, and whether it is the default; the answer also names the default's slug."
        }
        "styles.set_default" => {
            "Makes a style the default that Ask AI and agents read when no style is named, kept in the styles folder's settings.json. Answers {default, name}. Only when the person asks to make a style their default. Refuses unknown slugs, and 'default' puts the built-in style back."
        }
        "styles.compile" => {
            "Compiles a person's style board into its style.md (the rules pass, and the AI pass when a service agent is set). Refuses default."
        }
        "styles.create" => {
            "Makes a style from the starter board, or from a copy of `from` ('default' or another style's slug), and opens its board as a drawing to draw on. Answers the drawing's id and revision, with the slug, the board path and the next step. Export the board as PNG and show it; compile after the person approves."
        }
        "styles.open" => {
            "Opens an existing style's board as a drawing to edit, with the same answer as crtalo.styles.create. Refuses default: crtalo.styles.create({name, from: 'default'}) makes a copy."
        }
        "templates.list" => {
            "Lists saved templates sorted by name, each with slug, name, summary, and elements."
        }
        "templates.create" => {
            "Creates a user template (blank or copied from `from`) and opens its board as a drawing to draw on. Answers id, revision, slug, name, board, canvas, and next."
        }
        "templates.open" => {
            "Opens an existing template's board as a drawing to edit, with the same answer as crtalo.templates.create."
        }
        "templates.delete" => {
            "Deletes a template folder. Refuses any template currently held by an active job or editor."
        }
        "packs" => {
            "Installed shape packs: each pack's id, name, version, licence, whether it is enabled and its shape count, plus any broken user packs with the reason."
        }
        "documents.inspect" => {
            "Admits a file from the service's import folder for a drawing and starts its probe on a worker. Answers the ticket, its state and expiry; poll it with crtalo.documents.status."
        }
        "documents.status" => {
            "A document import ticket's state; once probed, a page of its units (1-based ordinals, up to 100) with capabilities and issues; once ready, its plan id."
        }
        "documents.prepare" => {
            "Freezes the conversion of the selected units (1-based source ordinals) of a probed import for canvas.documents. Runs on a worker; poll status until ready for the plan id."
        }
        "documents.discard" => {
            "Releases a document import ticket and its plans. Idempotent; answers {discarded: true} even for an unknown ticket."
        }
        "recipes.get" => "One saved script recipe: its parameters and its program.",
        "recipes.delete" => "Deletes one saved script recipe.",
        "recipes.run" => "Starts a saved script recipe as a background job on a drawing.",
        "ask" => {
            "Pauses a drawing, workspace or background run until a model answers: the answer is what the await returns, and nothing is saved. The waiting answer carries the question and the crop pictures; continue it with script {resume: run, answer}, or drop it with script {cancel: run}."
        }
        "runs.list" => "The paused runs still waiting, all of them or one drawing's with {id}.",
        "help" => {
            "Lists the tool functions, toolkit functions and service functions, or with a name gives its arguments and an example. Works in drawing and service-level runs."
        }
        "progress" => {
            "Records a background job's latest progress: {note, look}; with look:true it saves a PNG snapshot of the current draft for crtalo.job and crtalo.wait. Non-background runs answer ok as a no-op."
        }
        _ => return tool_summary(function.tool),
    };
    own.to_owned()
}

/// `read` or `outside`: what a service function does beyond the drawing (see registry::Effect).
fn service_effect(function: &registry::ServiceFn) -> &'static str {
    match function.effect {
        registry::Effect::ReadOnly => "read",
        registry::Effect::Outside => "outside",
    }
}

fn describe(name: &str) -> Result<Value, String> {
    if let Some(function) = registry::SCRIPT_FUNCTIONS.iter().find(|f| f.name == name) {
        return Ok(json!({
            "name": function.name,
            "kind": "function",
            "summary": function.summary,
            "example": function.example,
        }));
    }
    if registry::script_names().contains(&name) {
        let tool = registry::reference(&[name], false)
            .ok()
            .and_then(|r| r["tools"].get(0).cloned())
            .unwrap_or(Value::Null);
        let arguments = tool.get("inputSchema").cloned().unwrap_or(Value::Null);
        return Ok(json!({
            "name": name,
            "kind": "tool",
            "summary": tool_summary(name),
            "description": tool.get("description").cloned().unwrap_or(Value::Null),
            "arguments": arguments,
            "example": example_for(name, &arguments),
        }));
    }
    if registry::SCRIPT_EXTRAS.contains(&name) {
        return Ok(json!({"name": name, "kind": "shorthand", "summary": shorthand_summary(name)}));
    }
    if let Some(function) = registry::service_fn(name.strip_prefix("crtalo.").unwrap_or(name)) {
        let name = format!("crtalo.{}", function.js);
        let name = name.as_str();
        // A service function is described from the tool it answers, so its arguments are that tool's.
        let schema = registry::find(function.tool).map(|entry| (entry.schema)(Profile::Headless));
        let description = schema.as_ref().map(|t| t.description).unwrap_or("");
        let arguments = schema
            .as_ref()
            .map(|t| t.schema.clone())
            .unwrap_or(Value::Null);
        return Ok(json!({
            "name": name,
            "kind": "service",
            "effect": service_effect(function),
            "summary": service_summary(function),
            "description": description,
            "arguments": arguments,
            "example": example_for_callee(name, &arguments),
        }));
    }
    if name.starts_with("crtalo.") {
        return Err(format!(
            "help: no crtalo function named {name}; crtalo.help() lists them"
        ));
    }
    Err(format!(
        "help: no canvas function named {name}; canvas.help() or crtalo.help() lists them"
    ))
}

/// The first sentence of a tool's description, for the listing.
fn tool_summary(name: &str) -> String {
    registry::find(name)
        .map(|entry| (entry.schema)(Profile::Headless).description)
        .map(|text| clip(text.split(". ").next().unwrap_or(text), DETAIL_CHARS))
        .unwrap_or_default()
}

fn shorthand_summary(name: &str) -> &'static str {
    match name {
        "erase" => "Deletes elements by ids or groups, or every element inside a rectangle.",
        "state" => "The drawing's state (get_state).",
        "element" => "One element by id, or null.",
        "ids" => "Every element id.",
        "query" => "Elements matching filters such as kind, group, text or region.",
        _ => "",
    }
}

/// A JavaScript call with each required argument filled by a placeholder of its type.
fn example_for(name: &str, arguments: &Value) -> String {
    example_for_callee(&format!("canvas.{name}"), arguments)
}

/// The same example for any callee, `canvas.<name>` or `crtalo.<name>`.
fn example_for_callee(callee: &str, arguments: &Value) -> String {
    let required: Vec<&str> = arguments
        .get("required")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if required.is_empty() {
        return format!("{callee}({{}})");
    }
    let fields: Vec<String> = required
        .iter()
        .map(|key| {
            let property = arguments
                .get("properties")
                .and_then(|p| p.get(*key))
                .unwrap_or(&Value::Null);
            format!("{key}: {}", placeholder(property))
        })
        .collect();
    format!("{callee}({{ {} }})", fields.join(", "))
}

fn placeholder(schema: &Value) -> &'static str {
    match schema.get("type").and_then(Value::as_str) {
        Some("string") => "'...'",
        Some("integer" | "number") => "0",
        Some("boolean") => "true",
        Some("array") => "[]",
        Some("object") => "{}",
        _ => "null",
    }
}

// --- handoff -------------------------------------------------------------------------------------

/// `canvas.handoff({question, crops, findings, tried})`: the object a program returns to end its run
/// as `needs_decision`. Each crop is rendered now, as `look` would render it, and the answer shows
/// those pictures only. The run's edits before it are kept (the run ends well).
fn handoff(
    progress: &mut Progress,
    draft: &mut Draft,
    host: &mut dyn Host,
    args: &Value,
) -> Result<Value, String> {
    let question = args
        .get("question")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .ok_or("handoff: give the question the model must answer, as question")?;
    let question = clip(question, 1_000);
    let crops = handoff_crops(args)?;
    let omitted = crops.len().saturating_sub(MAX_HANDOFF_CROPS);
    let mut pictures = Vec::new();
    let mut errors = Vec::new();
    for crop in crops.iter().take(MAX_HANDOFF_CROPS) {
        let before = progress.pictures.len() + progress.pictures_dropped;
        match progress.tool(draft, host, "look", &json!({"crop": crop})) {
            Ok(_) => {
                // A look adds its picture last; it counts only if one was added.
                if progress.pictures.len() + progress.pictures_dropped > before
                    && let Some(picture) = progress.pictures.last()
                {
                    pictures.push(picture.clone());
                }
            }
            Err(error) => errors.push(json!(error)),
        }
    }
    progress.checks.handoff = pictures.clone();
    let (findings, findings_omitted) = bounded_list(args.get("findings"));
    let (tried, tried_omitted) = bounded_list(args.get("tried"));
    let mut object = json!({
        "question": question,
        "findings": findings,
        "tried": tried,
        "crops": pictures.len(),
        "crops_omitted": omitted,
        "crop_errors": errors,
    });
    if findings_omitted + tried_omitted > 0 {
        object["omitted"] = json!({"findings": findings_omitted, "tried": tried_omitted});
    }
    let mut out = Map::new();
    out.insert(HANDOFF_KEY.to_owned(), object);
    Ok(Value::Object(out))
}

/// The crops a handoff names: a list of crop values, or one [x, y, w, h] rectangle.
pub(super) fn handoff_crops(args: &Value) -> Result<Vec<Value>, String> {
    let list = match args.get("crops") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(items)) if items.len() == 4 && items.iter().all(Value::is_number) => {
            vec![Value::Array(items.clone())]
        }
        Some(Value::Array(items)) => items.clone(),
        Some(other) => vec![other.clone()],
    };
    list.into_iter()
        .map(|crop| {
            let rect = matches!(&crop, Value::Array(items) if items.len() == 4 && items.iter().all(Value::is_number));
            if rect || matches!(crop, Value::String(_) | Value::Object(_)) {
                Ok(crop)
            } else {
                Err("a crop is [x, y, w, h], {x, y, w, h}, or a keyword such as drawing or page".to_owned())
            }
        })
        .collect()
}

/// A list kept to `MAX_HANDOFF_LIST` entries, with how many were left out.
pub(super) fn bounded_list(value: Option<&Value>) -> (Value, usize) {
    match value {
        Some(Value::Array(list)) if list.len() > MAX_HANDOFF_LIST => (
            Value::Array(list[..MAX_HANDOFF_LIST].to_vec()),
            list.len() - MAX_HANDOFF_LIST,
        ),
        Some(Value::Array(list)) => (Value::Array(list.clone()), 0),
        Some(other) if !other.is_null() => (json!([other]), 0),
        _ => (json!([]), 0),
    }
}

/// The handoff object a program's return value carries, when it returned one.
pub(super) fn handoff_of(value: &Value) -> Option<Value> {
    value.get(HANDOFF_KEY).cloned()
}

// --- small helpers -------------------------------------------------------------------------------

pub(super) fn clip(text: &str, chars: usize) -> String {
    if text.chars().count() <= chars {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(chars).collect();
    out.push('…');
    out
}

fn round2(n: f64) -> f64 {
    (n * 100.0).round() / 100.0
}

#[cfg(test)]
#[path = "script_checks_tests.rs"]
mod tests;
