//! Edit previews and apply: a dry run of one headless edit (a drawing tool call or a
//! script run) that saves nothing, and the token-bound apply that commits exactly
//! that run. See docs/features/preview.md.
//!
//! A preview executes for real against a loaded draft, but everything it would
//! write is held back: the drawing file and its record are untouched, the script
//! sidecars (library, memory, session) stay as they were, no review or preview
//! image is written, and images it places go to a private staging folder instead
//! of the drawing's asset cache. The reply carries the added, modified and
//! deleted ids, the run's warnings, before/after renders, and a random commit
//! token bound to the drawing, its revision, the exact editable file and the
//! sidecar checkpoint it ran against.
//!
//! Applying exchanges that token, under the drawing's locks, for the stored
//! result: the script is never re-run. A stale revision, a changed editable
//! file, sidecar drift, a window lease, expiry, eviction or a token already used
//! all refuse, and a refused stale or drifted token is discarded. For a script
//! preview the sidecars commit through the same journaled transaction as a
//! normal script run, so a crash between the drawing and its sidecars recovers
//! to the checkpoint matching the saved revision. Records live beside the
//! drawing in the service's private job folder, capped per drawing and by age.

use super::super::Service;
use super::dispatch::split_id;
use super::persistence::{
    asset_dir, checksum, claim_for_writing, commit, dir, document_path, drawing_host,
    embedded_cache, failure, is_digest, load, write_preview, write_review,
};
use super::script_tx::{
    SCRIPT_JOURNAL, ScriptCheckpoint, ScriptJournal, recover_script_journal, save_sidecars,
    script_context,
};
use crate::canvas_api::{Draft, Host, Mode, Picture, Profile, ToolResult};
use crate::scene::{Document, Element, Stage};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

/// The editing tools 'preview: true' may dry-run at the headless dispatch. Read-only
/// tools and 'finish' change nothing to save, so a preview of them is refused rather
/// than silently ignored.
pub(super) const EDITING_TOOLS: &[&str] = &[
    "draw",
    "fill",
    "letter",
    "shapes",
    "revise",
    "place",
    "pins",
    "scenes",
    "callouts",
    "layout_align",
    "tidy",
    "diagram",
    "picture",
    "edit_content",
    "timeline_edit",
    "chart_edit",
    "diagram_edit",
    "uml_edit",
    "sequence_edit",
    // Mutating ops only: the read-only components ops (list, get, export_library)
    // refuse preview:true in drawing_preview, like other read-only tools.
    "components",
];

/// The read-only components ops: they change nothing to save, so preview:true
/// on them is refused by name rather than minted a token.
pub(super) const COMPONENTS_READ_ONLY_OPS: &[&str] = &["list", "get", "export_library"];

/// Why a preview of this call must be refused by name, if it must: a read-only
/// components op previewed directly. None for every other call.
pub(super) fn refusal(name: &str, args: &Value) -> Option<String> {
    if name == "components"
        && let Some(op) = args.get("op").and_then(Value::as_str)
        && COMPONENTS_READ_ONLY_OPS.contains(&op)
    {
        return Some(format!(
            "preview:true is not supported for the read-only components op {op:?}: it changes nothing to save, so call it normally (list, get and export_library are read-only; mutating ops such as define_token, create and insert accept preview:true)"
        ));
    }
    None
}

const PREVIEWS: &str = "previews";
const STAGING: &str = "preview-staging";
/// How long a preview token stays applyable.
const TTL_SECS: u64 = 15 * 60;
/// The most previews one drawing keeps; creating another evicts the oldest.
const MAX_PREVIEWS: usize = 4;
/// A stored preview is a document plus its sidecars; reads obey the same bound as journals.
const MAX_RECORD_BYTES: u64 = 192 << 20;

#[derive(Serialize, Deserialize)]
pub(super) struct PreviewRecord {
    version: u32,
    drawing_id: String,
    token_hash: String,
    source: String,
    tool: String,
    engine: Option<String>,
    before_revision: u64,
    after_revision: u64,
    before_artifact_sha256: String,
    before_sidecar: ScriptCheckpoint,
    /// The library, memory and checklist before the preview (`state_hash`): what apply must still find. The session is
    /// not in it, since every run re-saves it (see `before_generation`).
    before_state_hash: String,
    /// The sidecar generation before the preview. A moved generation means another run saved the drawing's script state
    /// since, so apply keeps the drawing's newer session (script_tx.rs `read_generation`).
    #[serde(default)]
    before_generation: u64,
    after_sidecar: ScriptCheckpoint,
    document: Document,
    canvas: [f32; 4],
    mode: String,
    dark: bool,
    brief: String,
    looks: u32,
    strokes_since_look: u32,
    stage: Option<Stage>,
    added: Vec<String>,
    modified: Vec<String>,
    deleted: Vec<String>,
    /// A concise masters/tokens/named-styles change summary, when a run changed
    /// any: metadata-only edits (define_token, create, define_style, ...) move
    /// no element ids, so the element diff alone would read as "nothing".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    library_changes: Option<Value>,
    warnings: Vec<Value>,
    sidecar_changed: bool,
    last_picture_b64: Option<String>,
    staging: Option<String>,
    created_at_ms: u64,
    pub(super) expires_at: u64,
}

/// What one previewed run would commit, ready to be stored under a token.
pub(super) struct Pending {
    pub(super) source: &'static str,
    pub(super) tool: String,
    pub(super) engine: Option<String>,
    pub(super) before_revision: u64,
    pub(super) after_revision: u64,
    pub(super) before_artifact_sha256: String,
    pub(super) before: ScriptCheckpoint,
    pub(super) after: ScriptCheckpoint,
    pub(super) before_generation: u64,
    pub(super) warnings: Vec<Value>,
    pub(super) last_picture: Option<Picture>,
    pub(super) staging: Option<String>,
}

/// One preview's token and the folder its placed images are staged in.
pub(super) struct Begun {
    pub(super) token: String,
    pub(super) hash: String,
    pub(super) staging: PathBuf,
}

pub(super) fn new_token() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

pub(super) fn token_hash(token: &str) -> String {
    checksum(token.as_bytes())
}

fn valid_token(token: &str) -> bool {
    token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit())
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub(super) fn staging_path(dir: &Path, hash: &str) -> PathBuf {
    dir.join(STAGING).join(hash)
}

/// Starts a preview: a fresh token and its staging folder. The folder is made only
/// when a tool places an image into it.
pub(super) fn begin(dir: &Path) -> Begun {
    let token = new_token();
    let hash = token_hash(&token);
    let staging = staging_path(dir, &hash);
    Begun {
        token,
        hash,
        staging,
    }
}

/// Removes a staging folder (a discarded, expired or failed preview's images).
pub(super) fn cleanup_staging(dir: &Path, hash: &str) {
    if is_digest(hash) {
        let _ = fs::remove_dir_all(staging_path(dir, hash));
    }
}

/// The 'preview' argument of a call: absent or false is a normal edit.
pub(super) fn flag(args: &Value) -> Result<bool, String> {
    match args.get("preview") {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(on)) => Ok(*on),
        Some(_) => Err("preview must be true or false".into()),
    }
}

pub(super) fn checkpoint_hash(checkpoint: &ScriptCheckpoint) -> String {
    checksum(&serde_json::to_vec(checkpoint).unwrap_or_default())
}

/// The library, memory and checklist of a checkpoint, without its session: what a preview depends on. A run re-saves
/// its session every time (psychoscript's counters change its bytes), so the session is not part of a preview's
/// dependencies; a session another run saved since is kept newer at apply instead (`session_kept_newer`).
pub(super) fn state_hash(checkpoint: &ScriptCheckpoint) -> String {
    checksum(
        &serde_json::to_vec(&json!({
            "library": checkpoint.library,
            "memory": checkpoint.memory,
            "spec": checkpoint.spec,
        }))
        .unwrap_or_default(),
    )
}

/// Added, modified and deleted element ids between two documents, in document order.
pub(super) fn diff_ids(
    before: &Document,
    after: &Document,
) -> (Vec<String>, Vec<String>, Vec<String>) {
    let old: HashMap<&str, &Element> = before.elements.iter().map(|e| (e.id.as_str(), e)).collect();
    let kept: HashMap<&str, &Element> = after.elements.iter().map(|e| (e.id.as_str(), e)).collect();
    let mut added = Vec::new();
    let mut modified = Vec::new();
    for e in &after.elements {
        match old.get(e.id.as_str()) {
            None => added.push(e.id.clone()),
            Some(was) if *was != e => modified.push(e.id.clone()),
            Some(_) => {}
        }
    }
    let deleted = before
        .elements
        .iter()
        .filter(|e| !kept.contains_key(e.id.as_str()))
        .map(|e| e.id.clone())
        .collect();
    (added, modified, deleted)
}

/// How many names of one kind a preview summary lists; past this the list is
/// truncated, so an import of a whole library cannot flood the reply.
const LIBRARY_SUMMARY_CAP: usize = 20;

/// The masters, tokens and named styles a run added, changed or deleted between
/// two documents, by name — masters and styles by id (a rename is a change to
/// the same entry), tokens by name (a rename reads as a deletion plus an
/// addition). None when the base library did not change, so ordinary previews
/// carry no extra field.
pub(super) fn library_summary(before: &Document, after: &Document) -> Option<Value> {
    fn diff<T: PartialEq>(
        old: &[T],
        new: &[T],
        key: impl Fn(&T) -> &str,
        name: impl Fn(&T) -> &str,
    ) -> (Vec<String>, Vec<String>, Vec<String>) {
        let mut added = Vec::new();
        let mut modified = Vec::new();
        for item in new {
            match old.iter().find(|was| key(was) == key(item)) {
                None => added.push(name(item).to_owned()),
                Some(was) if *was != *item => modified.push(name(item).to_owned()),
                Some(_) => {}
            }
        }
        let deleted = old
            .iter()
            .filter(|was| !new.iter().any(|item| key(item) == key(was)))
            .map(|was| name(was).to_owned())
            .collect();
        (added, modified, deleted)
    }
    fn capped(mut names: Vec<String>) -> Vec<String> {
        names.truncate(LIBRARY_SUMMARY_CAP);
        names
    }
    let (masters_added, masters_modified, masters_deleted) = diff(
        &before.components,
        &after.components,
        |m| &m.id,
        |m| &m.name,
    );
    let (tokens_added, tokens_modified, tokens_deleted) =
        diff(&before.tokens, &after.tokens, |t| &t.name, |t| &t.name);
    let (styles_added, styles_modified, styles_deleted) = diff(
        &before.named_styles,
        &after.named_styles,
        |s| &s.id,
        |s| &s.name,
    );
    let any = [
        &masters_added,
        &masters_modified,
        &masters_deleted,
        &tokens_added,
        &tokens_modified,
        &tokens_deleted,
        &styles_added,
        &styles_modified,
        &styles_deleted,
    ]
    .iter()
    .any(|list| !list.is_empty());
    if !any {
        return None;
    }
    Some(json!({
        "masters_added": capped(masters_added),
        "masters_modified": capped(masters_modified),
        "masters_deleted": capped(masters_deleted),
        "tokens_added": capped(tokens_added),
        "tokens_modified": capped(tokens_modified),
        "tokens_deleted": capped(tokens_deleted),
        "styles_added": capped(styles_added),
        "styles_modified": capped(styles_modified),
        "styles_deleted": capped(styles_deleted),
    }))
}

/// The warnings a tool result carries, as a flat list.
pub(super) fn warnings_of(value: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    match value.get("warnings") {
        Some(Value::Array(list)) => out.extend(list.iter().cloned()),
        Some(Value::Null) | None => {}
        Some(other) => out.push(other.clone()),
    }
    if let Some(warning) = value.get("warning").filter(|w| !w.is_null()) {
        out.push(warning.clone());
    }
    out
}

/// Renders one draft on a throwaway clone, so a preview picture never counts as a look.
pub(super) fn try_render(draft: &Draft, host: &mut dyn Host) -> Result<Picture, String> {
    let mut clone = draft.clone();
    let result = crate::canvas_api::call(&mut clone, "look", &json!({}), host);
    if result.error {
        let message = result.value["error"].as_str().map(str::to_owned);
        return Err(message.unwrap_or_else(|| "the preview picture could not be rendered".into()));
    }
    result
        .pictures
        .into_iter()
        .next()
        .ok_or_else(|| "the renderer returned no picture".to_string())
}

/// Builds the stored record of a previewed run from its draft.
pub(super) fn build(
    draft: &Draft,
    before_doc: &Document,
    drawing_id: &str,
    token_hash: &str,
    pending: Pending,
) -> PreviewRecord {
    let (added, modified, deleted) = diff_ids(before_doc, &draft.document);
    let before_state_hash = state_hash(&pending.before);
    let sidecar_changed = checkpoint_hash(&pending.before) != checkpoint_hash(&pending.after);
    let now = now_unix();
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    PreviewRecord {
        version: 1,
        drawing_id: drawing_id.to_owned(),
        token_hash: token_hash.to_owned(),
        source: pending.source.to_owned(),
        tool: pending.tool,
        engine: pending.engine,
        before_revision: pending.before_revision,
        after_revision: pending.after_revision,
        before_artifact_sha256: pending.before_artifact_sha256,
        before_sidecar: pending.before,
        before_state_hash,
        before_generation: pending.before_generation,
        after_sidecar: pending.after,
        document: draft.stage(),
        canvas: draft.canvas,
        mode: draft.mode.name().into(),
        dark: draft.dark,
        brief: draft.brief.clone(),
        looks: draft.looks,
        strokes_since_look: draft.strokes_since_look,
        stage: draft.stage,
        added,
        modified,
        deleted,
        library_changes: library_summary(before_doc, &draft.document),
        warnings: pending.warnings,
        sidecar_changed,
        last_picture_b64: pending
            .last_picture
            .filter(|p| p.mime == "image/png")
            .map(|p| STANDARD.encode(&p.bytes)),
        staging: pending.staging,
        created_at_ms: now_ms,
        expires_at: now + TTL_SECS,
    }
}

/// Adds the preview fields to a tool reply's JSON value. The reply's 'revision' stays
/// the drawing's current one (nothing was saved); 'after_revision' is the revision the
/// apply would commit. A non-object reply is wrapped under 'result'.
#[allow(clippy::too_many_arguments)]
pub(super) fn decorate(
    value: &mut Value,
    token: Option<&str>,
    expires_at: Option<u64>,
    before_revision: u64,
    after_revision: u64,
    added: &[String],
    modified: &[String],
    deleted: &[String],
    warnings: &[Value],
    before_image: bool,
    after_image: bool,
    image_error: Option<String>,
    library_changes: Option<&Value>,
) {
    let mut changed: Vec<String> = added.to_vec();
    changed.extend(modified.iter().cloned());
    let token_value = token.map_or(Value::Null, |t| json!(t));
    let mut fields = json!({
        "preview": true,
        "preview_token": token_value.clone(),
        "commit_id": token_value,
        "apply_tool": "apply_preview",
        "before_revision": before_revision,
        "after_revision": after_revision,
        "preview_revision": after_revision,
        "revision": before_revision,
        "added": added,
        "modified": modified,
        "deleted": deleted,
        "changed": changed,
        "before_image": before_image,
        "after_image": after_image,
    });
    if let Some(expires) = expires_at {
        fields["expires_at"] = json!(expires);
    } else {
        fields["nothing_to_apply"] = json!(true);
    }
    if let Some(error) = image_error {
        fields["preview_image_error"] = json!(error);
    }
    // A metadata-only library change moves no element ids; name it anyway, or
    // the reply reads as an empty diff for a token that would change masters,
    // tokens or named styles when applied.
    if let Some(changes) = library_changes {
        fields["library_changes"] = changes.clone();
    }
    if !matches!(value.as_object(), Some(map) if map.contains_key("warnings")) {
        fields["warnings"] = json!(warnings);
    }
    match (value.as_object_mut(), fields.as_object()) {
        (Some(map), Some(extra)) => {
            for (key, field) in extra {
                map.insert(key.clone(), field.clone());
            }
        }
        _ => {
            let mut wrapped = json!({"result": std::mem::take(value)});
            if let Some(extra) = fields.as_object() {
                let target = wrapped.as_object_mut().expect("wrapped object");
                for (key, field) in extra {
                    target.insert(key.clone(), field.clone());
                }
            }
            *value = wrapped;
        }
    }
}

fn previews_dir(dir: &Path) -> PathBuf {
    dir.join(PREVIEWS)
}

fn record_path(dir: &Path, hash: &str) -> PathBuf {
    previews_dir(dir).join(format!("{hash}.json"))
}

fn read_record_file(path: &Path) -> Result<Option<PreviewRecord>, String> {
    let Some(bytes) = crate::persistence::read_regular_bounded(path, MAX_RECORD_BYTES)? else {
        return Ok(None);
    };
    let record: PreviewRecord =
        serde_json::from_slice(&bytes).map_err(|e| format!("Invalid preview record: {e}"))?;
    Ok(Some(record))
}

fn load_record(dir: &Path, hash: &str) -> Result<Option<PreviewRecord>, String> {
    if !is_digest(hash) {
        return Err("Invalid preview token".into());
    }
    // A drawing that was never previewed has no previews folder; that is simply
    // "no such preview", not an unreadable record.
    if !previews_dir(dir).is_dir() {
        return Ok(None);
    }
    let Some(record) = read_record_file(&record_path(dir, hash))? else {
        return Ok(None);
    };
    if record.token_hash != hash || record.version != 1 {
        return Err("The preview record does not match its token; it was not applied".into());
    }
    Ok(Some(record))
}

/// Deletes a preview record and its staging folder. The caller holds the drawing lock.
fn discard_files(dir: &Path, hash: &str) -> Result<(), String> {
    if !is_digest(hash) {
        return Err("Invalid preview token".into());
    }
    match fs::remove_file(record_path(dir, hash)) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("Cannot delete the preview record: {e}")),
    }
    cleanup_staging(dir, hash);
    crate::persistence::sync_recovery_directory(dir)
}

/// Drops expired and unreadable previews, then the oldest ones past the per-drawing cap.
/// The caller holds the drawing lock.
fn prune(dir: &Path, now: u64) -> Result<(), String> {
    let folder = previews_dir(dir);
    let entries = match fs::read_dir(&folder) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.to_string()),
    };
    let mut live: Vec<(u64, String)> = Vec::new();
    for (index, entry) in entries.enumerate() {
        if index >= 10_000 {
            return Err("Too many previews to prune safely".into());
        }
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(hash) = name.strip_suffix(".json").map(str::to_owned) else {
            continue;
        };
        if !is_digest(&hash) {
            continue;
        }
        let usable = read_record_file(&entry.path())
            .ok()
            .flatten()
            .filter(|r| r.token_hash == hash && r.expires_at > now)
            .map(|r| r.created_at_ms);
        match usable {
            Some(created) => live.push((created, hash)),
            None => discard_files(dir, &hash)?,
        }
    }
    live.sort();
    while live.len() >= MAX_PREVIEWS {
        let (_, hash) = live.remove(0);
        discard_files(dir, &hash)?;
    }
    Ok(())
}

/// Stores a preview under its token, expiring and evicting older ones first.
/// The caller holds the drawing lock.
pub(super) fn store(dir: &Path, token: &str, record: &PreviewRecord) -> Result<(), String> {
    let hash = token_hash(token);
    if hash != record.token_hash || !valid_token(token) {
        return Err("The preview token does not match its record; nothing was stored".into());
    }
    prune(dir, now_unix())?;
    crate::canvas_api::render::private_directory(&previews_dir(dir))?;
    let bytes = serde_json::to_vec(record).map_err(|e| e.to_string())?;
    crate::persistence::atomic_write(&record_path(dir, &hash), &bytes)?;
    crate::persistence::sync_recovery_directory(dir)
}

fn not_found() -> Value {
    failure(
        "No preview with that token for this drawing: it is unknown, expired, discarded, already applied, or belongs to another drawing",
    )
}

fn draft_from_record(record: &PreviewRecord, assets: Vec<PathBuf>) -> Draft {
    let mode = Mode::ALL
        .into_iter()
        .find(|m| m.name() == record.mode)
        .unwrap_or(Mode::Draw);
    let mut draft = Draft::new(
        record.document.clone(),
        record.after_revision,
        Profile::Headless,
        mode,
    );
    draft.canvas = record.canvas;
    draft.dark = record.dark;
    draft.paper = draft.document.meta.paper.clone();
    draft.brief = record.brief.clone();
    draft.looks = record.looks;
    draft.strokes_since_look = record.strokes_since_look;
    draft.stage = record.stage;
    draft.assets = assets;
    draft
}

/// The 'apply_preview' tool: commit one stored preview exactly, or discard it. Runs no
/// tool and no script; the stored draft and sidecars are what was previewed.
pub(super) fn apply_preview_call(s: &Service, args: &Value) -> Result<Value, Value> {
    let (id, rest) = split_id(args)?;
    let token = rest
        .get("preview_token")
        .or_else(|| rest.get("token"))
        .or_else(|| rest.get("commit_id"))
        .or_else(|| rest.get("apply_preview"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| failure("preview_token is required: the commit id a preview returned"))?
        .to_owned();
    if !valid_token(&token) {
        return Err(failure("preview_token is malformed; nothing was applied"));
    }
    let discard = match rest.get("discard") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(on)) => *on,
        Some(_) => return Err(failure("discard must be true or false")),
    };
    let hash = token_hash(&token);
    let window = s
        .live
        .lock()
        .map_err(|_| failure("Live canvas unavailable"))?
        .get(&id)
        .cloned();
    if window.is_some() {
        return Err(failure(
            "apply_preview works on headless drawings; this one is open in a window, so make the edit there with the normal tools",
        ));
    }
    let lock = s.drawing_lock(&id).map_err(failure)?;
    let _guard = lock.lock().map_err(|_| failure("Drawing unavailable"))?;
    let dir = dir(s, &id).map_err(failure)?;
    if discard {
        let record = load_record(&dir, &hash).map_err(failure)?;
        let Some(record) = record else {
            return Err(not_found());
        };
        discard_files(&dir, &hash).map_err(failure)?;
        return Ok(ToolResult::ok(json!({
            "id": id,
            "discarded": true,
            "preview_token": token,
            "commit_id": token,
            "before_revision": record.before_revision,
            "after_revision": record.after_revision,
        }))
        .to_mcp());
    }
    let _file_lock = crate::persistence::lock_document(&document_path(&dir)).map_err(failure)?;
    let record = load_record(&dir, &hash).map_err(failure)?;
    let Some(record) = record else {
        return Err(not_found());
    };
    if record.drawing_id != id {
        return Err(failure(
            "That preview belongs to another drawing; nothing was applied",
        ));
    }
    if record.expires_at <= now_unix() {
        let _ = discard_files(&dir, &hash);
        return Err(failure(
            "That preview has expired and was discarded; nothing was applied. Preview it again.",
        ));
    }
    let (current, mut job, dir, before_bytes) = load(s, &id).map_err(|e| e.to_mcp())?;
    if current.revision != record.before_revision {
        let _ = discard_files(&dir, &hash);
        return Err(failure(format!(
            "That preview is stale: the drawing is at revision {}, but the preview was made at {}; nothing was applied and the preview was discarded. Look again and preview the edit anew.",
            current.revision, record.before_revision
        )));
    }
    if checksum(&before_bytes) != record.before_artifact_sha256 {
        let _ = discard_files(&dir, &hash);
        return Err(failure(
            "The editable file changed since that preview; nothing was applied and the preview was discarded. Resolve the conflict, look again, and preview anew.",
        ));
    }
    let saved = script_context(&dir).map_err(failure)?;
    if state_hash(&ScriptCheckpoint::from_context(&saved)) != record.before_state_hash {
        let _ = discard_files(&dir, &hash);
        return Err(failure(
            "The drawing's script library, memory or checklist changed since that preview; nothing was applied and the preview was discarded. Preview the edit anew.",
        ));
    }
    // The session may have moved since (another run saved it): the drawing keeps that newer session, and the
    // preview's own session is not saved, as a resumed run's is not (pause.rs `session_kept_newer`).
    let session_moved =
        super::script_tx::read_generation(&dir).map_err(failure)? != record.before_generation;
    let (before_sidecar, after_sidecar) = if session_moved {
        let current = ScriptCheckpoint::from_context(&saved);
        let mut after = record.after_sidecar.clone();
        after.session = current.session.clone();
        (current, after)
    } else {
        (record.before_sidecar.clone(), record.after_sidecar.clone())
    };
    let sidecars_changed = if session_moved {
        state_hash(&before_sidecar) != state_hash(&after_sidecar)
    } else {
        record.sidecar_changed
    };
    let kept_newer = session_moved
        && saved.session.is_some()
        && record.after_sidecar.session != record.before_sidecar.session;
    let mut assets = vec![embedded_cache(&dir)];
    if let Some(staging) = record.staging.as_deref().filter(|h| is_digest(h)) {
        assets.push(staging_path(&dir, staging));
    }
    assets.push(asset_dir(&dir));
    assets.push(crate::assets::embedded_folder());
    let draft = draft_from_record(&record, assets);
    // A leased area is not written by an applied preview either (docs/next/script-workspaces.md section 3.2).
    // Refused before anything is saved; the token stays, as for the window lease below.
    if let Some(message) =
        super::workspace::direct_refusal(&dir, &current.document, &draft.document)
    {
        return Err(failure(message));
    }
    if record.before_revision != record.after_revision {
        if sidecars_changed {
            // The same journal a script run writes before it saves, so an interruption here
            // recovers to the checkpoint matching the saved drawing revision.
            let journal = ScriptJournal::document(
                record.before_revision,
                record.after_revision,
                before_sidecar.clone(),
                after_sidecar.clone(),
            );
            let bytes = serde_json::to_vec(&journal).map_err(|e| failure(e.to_string()))?;
            crate::persistence::atomic_write(&dir.join(SCRIPT_JOURNAL), &bytes).map_err(failure)?;
        }
        // Refuses a window lease before saving anything; the token stays for a later retry.
        commit(s, &dir, &mut job, &draft, &before_bytes)?;
        if let Err(e) = discard_files(&dir, &hash) {
            return Err(failure(format!(
                "The preview was applied at revision {} but its record could not be cleared: {e}. The token is spent either way; do not apply it again.",
                record.after_revision
            )));
        }
        if sidecars_changed {
            recover_script_journal(&dir, draft.revision).map_err(|e| {
                failure(format!(
                    "The preview was applied at revision {} but its script sidecars are not yet settled: {e}. The journal beside the drawing completes them on the next open.",
                    record.after_revision
                ))
            })?;
        }
    } else {
        // A sidecar-only preview: the drawing file is not written and its revision does not move, so
        // the commit (and its preview and job bookkeeping) is skipped. The sidecars go through their own
        // generation, as a sidecar-only script run's do.
        claim_for_writing(s, &dir, &draft.document.meta.title).map_err(failure)?;
        if sidecars_changed {
            save_sidecars(
                &dir,
                record.before_revision,
                before_sidecar.clone(),
                after_sidecar.clone(),
            )
            .map_err(|e| {
                failure(format!(
                    "The preview was applied at revision {} but its script sidecars are not yet settled: {e}. The journal beside the drawing completes them on the next open.",
                    record.after_revision
                ))
            })?;
        }
        if let Err(e) = discard_files(&dir, &hash) {
            return Err(failure(format!(
                "The preview was applied at revision {} but its record could not be cleared: {e}. The token is spent either way; do not apply it again.",
                record.after_revision
            )));
        }
    }
    if let Some(encoded) = &record.last_picture_b64
        && let Ok(bytes) = STANDARD.decode(encoded)
    {
        write_review(&dir, &draft)?;
        let picture = Picture {
            mime: "image/png",
            bytes,
        };
        write_preview(s, &dir, &id, &mut job, &picture)?;
    }
    let mut applied = json!({
        "id": id,
        "applied_preview": true,
        "preview_token": token,
        "commit_id": token,
        "revision": record.after_revision,
        "before_revision": record.before_revision,
        "source": record.source,
        "tool": record.tool,
        "engine": record.engine,
        "added": record.added,
        "modified": record.modified,
        "deleted": record.deleted,
        "warnings": record.warnings,
        "sidecars_applied": sidecars_changed,
    });
    if let Some(changes) = &record.library_changes {
        applied["library_changes"] = changes.clone();
    }
    if kept_newer && let Some(list) = applied["warnings"].as_array_mut() {
        list.push(json!({
            "tool": "session",
            "warning": {"code": super::pause::SESSION_KEPT_NEWER, "say": super::pause::SESSION_KEPT_NEWER_SAY},
            "when": "current",
        }));
    }
    Ok(ToolResult::ok(applied).to_mcp())
}

/// One headless drawing-tool call as a preview: run it against the loaded draft with
/// images staged privately, store the result under a token, and save nothing. The
/// caller (dispatch) has already refused non-editing tools and live windows.
pub(super) fn drawing_preview(s: &Service, name: &str, args: &Value) -> Result<Value, Value> {
    // Read-only components ops change nothing to save: refuse previewing them
    // by name here too, so no caller can mint a token for a read.
    if let Some(message) = refusal(name, args) {
        return Err(failure(message));
    }
    let (id, mut rest) = split_id(args)?;
    if let Some(map) = rest.as_object_mut() {
        map.remove("preview");
    }
    let window = s
        .live
        .lock()
        .map_err(|_| failure("Live canvas unavailable"))?
        .get(&id)
        .cloned();
    if window.is_some() {
        return Err(failure(
            "preview:true is not supported for a drawing open in a window; close the window or open a headless copy. Live and editor previews are not implemented yet.",
        ));
    }
    if rest.get("revision").is_none_or(Value::is_null) {
        return Err(failure(
            "revision is required for edits; use the revision returned by crtalo.open or the last edit",
        ));
    }
    let lock = s.drawing_lock(&id).map_err(failure)?;
    let _guard = lock.lock().map_err(|_| failure("Drawing unavailable"))?;
    let dir = dir(s, &id).map_err(failure)?;
    let _file_lock = crate::persistence::lock_document(&document_path(&dir)).map_err(failure)?;
    let (mut draft, job, dir, before_bytes) = load(s, &id).map_err(|e| e.to_mcp())?;
    if matches!(job.status.as_str(), "queued" | "running") {
        return Err(failure("The drawing is busy; wait for its job to finish"));
    }
    let before_doc = draft.document.clone();
    let before_revision = draft.revision;
    let before_sidecar = {
        let saved = script_context(&dir).map_err(failure)?;
        ScriptCheckpoint::from_context(&saved)
    };
    let begun = begin(&dir);
    let mut host = drawing_host(&dir, &draft.assets);
    host.files = true;
    host.assets = begun.staging.clone();
    let before_render = try_render(&draft, &mut host);
    let mut answer = crate::canvas_api::call(&mut draft, name, &rest, &mut host);
    if answer.error {
        cleanup_staging(&dir, &begun.hash);
        if let Some(map) = answer.value.as_object_mut() {
            map.insert("preview".into(), json!(true));
            map.insert("revision".into(), json!(before_revision));
        }
        return Ok(answer.to_mcp());
    }
    let warnings = warnings_of(&answer.value);
    let after_render = try_render(&draft, &mut host);
    let document_changed = draft.document != before_doc;
    let (added, modified, deleted) = diff_ids(&before_doc, &draft.document);
    let library_changes = library_summary(&before_doc, &draft.document);
    let mut token: Option<String> = None;
    let mut expires_at: Option<u64> = None;
    if document_changed {
        let before_generation = super::script_tx::read_generation(&dir).map_err(failure)?;
        let pending = Pending {
            source: "drawing",
            tool: name.to_owned(),
            engine: None,
            before_revision,
            after_revision: draft.revision,
            before_artifact_sha256: checksum(&before_bytes),
            warnings: warnings.clone(),
            last_picture: answer.pictures.last().cloned(),
            before: before_sidecar.clone(),
            after: before_sidecar,
            before_generation,
            staging: Some(begun.hash.clone()),
        };
        let record = build(&draft, &before_doc, &id, &begun.hash, pending);
        expires_at = Some(record.expires_at);
        store(&dir, &begun.token, &record).map_err(|e| {
            cleanup_staging(&dir, &begun.hash);
            failure(format!(
                "The preview could not be stored; nothing was saved: {e}"
            ))
        })?;
        token = Some(begun.token.clone());
    } else {
        cleanup_staging(&dir, &begun.hash);
    }
    let mut pictures = Vec::new();
    let mut image_errors = Vec::new();
    match &before_render {
        Ok(picture) => pictures.push(picture.clone()),
        Err(e) => image_errors.push(format!("before picture: {e}")),
    }
    match &after_render {
        Ok(picture) => pictures.push(picture.clone()),
        Err(e) => image_errors.push(format!("after picture: {e}")),
    }
    if !pictures.is_empty() {
        answer.pictures = pictures;
    }
    let after_revision = if document_changed {
        draft.revision
    } else {
        before_revision
    };
    decorate(
        &mut answer.value,
        token.as_deref(),
        expires_at,
        before_revision,
        after_revision,
        &added,
        &modified,
        &deleted,
        &warnings,
        before_render.is_ok(),
        after_render.is_ok(),
        (!image_errors.is_empty()).then(|| image_errors.join("; ")),
        library_changes.as_ref(),
    );
    Ok(answer.to_mcp())
}
