//! Persistent editable drawings for the independent headless MCP service.
use super::{Job, Service, private_dir, read_job, valid_id, write_job};
use crate::canvas_api::{
    self, Draft, ExportFormat, ExportRequest, Host, ImageSource, LookRequest, Mode, Profile,
    ToolResult,
    args::{Object, Problems},
    colour, geometry, live, look, render,
};
use crate::scene::{Document, Stage};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::Ordering,
    time::{Duration, Instant},
};
use uuid::Uuid;

#[derive(Serialize, Deserialize)]
struct Stored {
    document: Document,
    revision: u64,
    canvas: [f32; 4],
    mode: String,
    dark: bool,
    brief: String,
    looks: u32,
    strokes_since_look: u32,
    stage: Option<Stage>,
    /// Exact bytes of the editable file paired with this record. Missing in older records.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    artifact_sha256: Option<String>,
}

impl Stored {
    fn draft(self, assets: PathBuf) -> Draft {
        let mode = Mode::ALL
            .into_iter()
            .find(|m| m.name() == self.mode)
            .unwrap_or(Mode::Draw);
        let mut d = Draft::new(self.document, self.revision, Profile::Headless, mode);
        d.canvas = self.canvas;
        d.dark = self.dark;
        d.paper = d.document.meta.paper.clone();
        d.brief = self.brief;
        d.looks = self.looks;
        d.strokes_since_look = self.strokes_since_look;
        d.stage = self.stage;
        d.assets.push(assets);
        d.assets.push(crate::assets::embedded_folder());
        d
    }
    fn from_draft(d: &Draft) -> Self {
        Self {
            document: d.document.clone(),
            revision: d.revision,
            canvas: d.canvas,
            mode: d.mode.name().into(),
            dark: d.dark,
            brief: d.brief.clone(),
            looks: d.looks,
            strokes_since_look: d.strokes_since_look,
            stage: d.stage,
            artifact_sha256: None,
        }
    }
}

fn dir(s: &Service, id: &str) -> Result<PathBuf, String> {
    if !valid_id(id) {
        return Err("Unknown drawing".into());
    }
    let path = s.root.join(id);
    let metadata = fs::symlink_metadata(&path).map_err(|_| "Unknown drawing")?;
    if !metadata.file_type().is_dir() {
        return Err("Unknown drawing".into());
    }
    let canonical = fs::canonicalize(path).map_err(|_| "Unknown drawing")?;
    if !canonical.starts_with(s.root.as_ref()) {
        return Err("Unknown drawing".into());
    }
    Ok(canonical)
}
fn asset_dir(dir: &Path) -> PathBuf {
    crate::assets::folder_for(&dir.join("drawing.rune-canvas.json"))
}
fn checksum(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn read_stored(dir: &Path) -> Result<Option<Stored>, String> {
    let path = dir.join("canvas.json");
    match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Cannot read drawing record: {e}")),
        Ok(m) if !m.file_type().is_file() || m.len() > 64_000_000 => {
            return Err(
                "Invalid or oversized drawing record; both files have been preserved".into(),
            );
        }
        Ok(_) => {}
    }
    let data = fs::read(&path).map_err(|e| e.to_string())?;
    if data.len() > 64_000_000 {
        return Err("Drawing record is too large; both files have been preserved".into());
    }
    let stored: Stored = serde_json::from_slice(&data)
        .map_err(|_| "Invalid drawing record; both files have been preserved")?;
    stored.document.validate()?;
    Ok(Some(stored))
}

fn conflict(id: &str, revision: u64, reason: &str) -> String {
    format!(
        "Drawing conflict at recorded revision {revision}: {reason}. The editable file and canvas.json have not been overwritten. Use open_in_editor and Save As to preserve the file; also keep canvas.json, drawing.assets and any drawing-before-save-* files as backups. After the owner confirms the file should replace the recorded version, call canvas_open with id {id}, accept_external:true and revision:{revision}. This validates the file, backs up the old record and advances the revision; it does not merge changes."
    )
}

#[derive(Serialize, Deserialize)]
struct Review {
    revision: u64,
    looks: u32,
    strokes_since_look: u32,
}

/// Caller holds the document lock. A mismatch is never silently reconciled.
fn load(s: &Service, id: &str) -> Result<(Draft, Job, PathBuf, Vec<u8>), String> {
    let dir = dir(s, id)?;
    let job = read_job(s, id)?;
    let path = dir.join("drawing.rune-canvas.json");
    let (stored, bytes) = if let Some(mut stored) = read_stored(&dir).map_err(|e| format!("{e}. Open the editable file in the editor and Save As; keep the entire job folder for recovery."))? {
        let bytes = crate::persistence::read_bytes(&path)
            .map_err(|e| conflict(id, stored.revision, &e))?
            .ok_or_else(|| conflict(id, stored.revision, "the editable file is missing"))?;
        let actual = checksum(&bytes);
        let matches = match &stored.artifact_sha256 {
            Some(hash) => *hash == actual,
            // Legacy records did not keep a digest. Reconstruct exactly what their save wrote;
            // if it cannot be reconstructed, refuse rather than guessing which copy is newer.
            None => {
                let mut document = crate::persistence::embedded(
                    &stored.document,
                    &[asset_dir(&dir), crate::assets::embedded_folder()],
                )
                .map_err(|e| conflict(id, stored.revision, &e))?;
                let expected = serde_json::to_vec_pretty(&document).map_err(|e| e.to_string())?;
                if checksum(&expected) == actual {
                    true
                } else if document.embed_assets && document.version != stored.document.version {
                    // Before embedded format v3, the same writer retained the in-memory version.
                    // Both candidates are fully reconstructed, never an unchecked file match.
                    document.version = stored.document.version;
                    let old = serde_json::to_vec_pretty(&document).map_err(|e| e.to_string())?;
                    checksum(&old) == actual
                } else {
                    false
                }
            }
        };
        if !matches {
            return Err(conflict(
                id,
                stored.revision,
                "the editable file differs from its record or a save was interrupted",
            ));
        }
        // Check the legacy bytes first, then apply the same load migration to both copies.
        crate::scene::retire_default_fills(&mut stored.document);
        // A valid but damaged or independently edited record must not be trusted merely because
        // its stored digest still names the file. Compare the actual document as well.
        let mut file_doc = crate::persistence::read_document(&bytes)
            .map_err(|e| conflict(id, stored.revision, &format!("invalid editable file: {e}")))?;
        file_doc.embedded_assets.clear();
        if file_doc != stored.document {
            return Err(conflict(
                id,
                stored.revision,
                "the document and revision record disagree",
            ));
        }
        (stored, bytes)
    } else {
        if job.document.is_none() {
            return Err("The drawing is not ready yet".into());
        }
        // A legacy job has no trusted digest. Refuse damaged or missing assets rather than
        // loading it permissively and later rewriting a stripped or incomplete document.
        let (document, bytes) = crate::persistence::load_for_recovery(&path)?;
        // Old create_drawing jobs have no record. Tie their first revision to the exact file,
        // so an external edit between a read and the first mutation makes that revision stale.
        let digest = Sha256::digest(&bytes);
        let revision = u64::from_be_bytes(digest[..8].try_into().unwrap()) & ((1u64 << 52) - 1);
        (
            Stored {
                document,
                revision,
                canvas: [0.0, 0.0, 1200.0, 800.0],
                mode: "draw".into(),
                dark: false,
                brief: String::new(),
                looks: 0,
                strokes_since_look: 0,
                stage: None,
                artifact_sha256: None,
            },
            bytes,
        )
    };
    stored.document.validate()?;
    let mut draft = stored.draft(asset_dir(&dir));
    let review_path = dir.join("review.json");
    if fs::metadata(&review_path).is_ok_and(|m| m.is_file() && m.len() <= 1024)
        && let Ok(data) = fs::read(review_path)
        && data.len() <= 1024
        && let Ok(review) = serde_json::from_slice::<Review>(&data)
        && review.revision == draft.revision
    {
        draft.looks = review.looks;
        draft.strokes_since_look = review.strokes_since_look;
    }
    Ok((draft, job, dir, bytes))
}

/// Preserve the exact old file until the new file and record are both durable. In particular,
/// canvas.json does not itself contain embedded image bytes. A hard link is constant-space and
/// survives our atomic replacement; OpenDraw writers cooperate through the document lock.
fn preserve_before_save(path: &Path, before: &[u8]) -> Result<PathBuf, String> {
    if !fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_file()) {
        return Err("The editable file is not a regular file; nothing was overwritten".into());
    }
    let dir = path.parent().ok_or("Missing drawing directory")?;
    let backup = dir.join(format!(
        "drawing-before-save-{}.rune-canvas.json",
        Uuid::new_v4().simple()
    ));
    if fs::hard_link(path, &backup).is_err() {
        // Some filesystems do not support hard links. Copy the already-checked bytes instead;
        // create_new ensures even a name collision cannot replace someone else's file.
        render::write_private(&backup, before).map_err(|e| {
            format!("Cannot preserve the previous drawing; nothing was overwritten: {e}")
        })?;
    }
    crate::persistence::sync_recovery_directory(dir)
        .map_err(|e| format!("Cannot sync previous drawing at {}: {e}", backup.display()))?;
    if crate::persistence::read_bytes(path)?.as_deref() != Some(before) {
        return Err(format!(
            "The editable file changed during this call; it was not overwritten. The previous-file backup is {}",
            backup.display()
        ));
    }
    Ok(backup)
}

/// Caller holds the document lock. The file is committed first, then its revision record. An
/// interruption between the two leaves a detectable conflict and the previous exact file.
fn save(draft: &Draft, dir: &Path, before: Option<&[u8]>) -> Result<(), String> {
    let path = dir.join("drawing.rune-canvas.json");
    let document = crate::persistence::embedded(&draft.document, &draft.assets)?;
    let bytes = crate::persistence::checked_bytes(&path, &document)?;
    let mut stored = Stored::from_draft(draft);
    stored.artifact_sha256 = Some(checksum(&bytes));
    let record = serde_json::to_vec(&stored).map_err(|e| e.to_string())?;
    let backup = if let Some(before) = before {
        if crate::persistence::read_bytes(&path)?.as_deref() != Some(before) {
            return Err("The editable file changed during this call; nothing was overwritten. Retry after resolving the conflict.".into());
        }
        let backup = preserve_before_save(&path, before)?;
        crate::persistence::atomic_write(&path, &bytes).map_err(|e| {
            format!(
                "Cannot save the editable file: {e}. The previous file is at {}",
                backup.display()
            )
        })?;
        Some(backup)
    } else {
        if crate::persistence::create_new(&path, &document)?.is_none() {
            return Err("The editable file already exists; nothing was overwritten".into());
        }
        None
    };
    let commit = crate::persistence::atomic_write(&dir.join("canvas.json"), &record)
        .and_then(|()| crate::persistence::sync_recovery_directory(dir));
    if let Err(e) = commit {
        let where_old = backup.as_ref().map_or_else(String::new, |p| {
            format!(" The exact previous file is at {}.", p.display())
        });
        return Err(format!(
            "The editable file may be saved but its revision record could not be committed: {e}.{where_old} Resolve the conflict before continuing."
        ));
    }
    if let Some(backup) = backup
        && let Err(e) = fs::remove_file(&backup)
    {
        eprintln!(
            "OpenDraw: previous-file backup remains at {}: {e}",
            backup.display()
        );
    }
    Ok(())
}
fn failure(e: impl Into<String>) -> Value {
    ToolResult::error(e).to_mcp()
}
fn checked(problems: Problems) -> Result<(), Value> {
    problems.check().map_err(|p| ToolResult::from(p).to_mcp())
}
fn result(r: Result<Value, Value>) -> Value {
    r.unwrap_or_else(|e| e)
}

/// Explicitly adopt the editable file, never replacing it. The prior record is retained so the
/// choice is recoverable; callers must supply the revision from the conflict and owner consent.
fn accept_external(s: &Service, id: &str, expected: u64) -> Result<Value, String> {
    let dir = dir(s, id)?;
    let mut job = read_job(s, id)?;
    if matches!(job.status.as_str(), "queued" | "running") {
        return Err("The drawing is busy; wait for its job to finish".into());
    }
    let mut stored = read_stored(&dir)?.ok_or("There is no recorded revision to reconcile")?;
    if stored.revision != expected {
        return Err(format!(
            "The recorded revision is {}, not {expected}; inspect the conflict again",
            stored.revision
        ));
    }
    let path = dir.join("drawing.rune-canvas.json");
    let (document, bytes) = crate::persistence::load_for_recovery(&path)?;
    let revision = stored
        .revision
        .checked_add(1)
        .ok_or("Revision limit reached")?;
    let old_record = fs::read(dir.join("canvas.json")).map_err(|e| e.to_string())?;
    let backup = dir.join(format!(
        "canvas-before-external-{}.json",
        Uuid::new_v4().simple()
    ));
    render::write_private(&backup, &old_record)?;
    // Keep an ordinary reopenable copy too, including the previous version's images. A record
    // backup alone is not a document and could otherwise strand image references.
    let mut previous = stored.document.clone();
    previous.embed_assets = true;
    let previous = crate::persistence::embedded(
        &previous,
        &[asset_dir(&dir), crate::assets::embedded_folder()],
    )
    .map_err(|e| format!("Cannot back up the recorded drawing and its images: {e}. The editable file is unchanged; the old record is at {}", backup.display()))?;
    let document_backup = dir.join(format!(
        "drawing-before-external-{}.rune-canvas.json",
        Uuid::new_v4().simple()
    ));
    if crate::persistence::create_new(&document_backup, &previous)?.is_none() {
        return Err("The recovery document already exists; neither version was replaced".into());
    }
    crate::persistence::sync_recovery_directory(&dir)?;
    if crate::persistence::read_bytes(&path)?.as_deref() != Some(bytes.as_slice()) {
        return Err(format!(
            "The editable file changed during recovery; it was not overwritten. The record backup is {}",
            backup.display()
        ));
    }
    stored.document = document;
    stored.revision = revision;
    stored.artifact_sha256 = Some(checksum(&bytes));
    stored.looks = 0;
    stored.strokes_since_look = 0;
    stored.stage = None;
    job.png = None;
    job.png_path = None;
    job.mp4 = None;
    job.mp4_path = None;
    job.gif = None;
    job.gif_path = None;
    job.status = "succeeded".into();
    job.stage = "ready".into();
    job.error = None;
    write_job(s, &job)?;
    let record = serde_json::to_vec(&stored).map_err(|e| e.to_string())?;
    crate::persistence::atomic_write(&dir.join("canvas.json"), &record)?;
    Ok(
        json!({"id":id,"revision":revision,"title":stored.document.meta.title,"document_path":path,"canvas":geometry::report(stored.canvas),"accepted_external":true,"previous_record_backup":backup,"previous_document_backup":document_backup}),
    )
}

pub(super) fn tool(s: &Service, name: &str, args: &Value) -> Option<Value> {
    Some(match name {
        "canvas_open" => result(open(s, args)),
        "list" => result(list(s, args)),
        "stamps" => result(stamps(args, crate::stamps::dir())),
        "wait" => result(wait(s, args)),
        "open_in_editor" => result(open_editor(s, args)),
        "export" => result(export(s, args)),
        "draw" | "fill" | "letter" | "shapes" | "look" | "revise" | "place" | "pins"
        | "callouts" | "finish" | "get_state" | "layout_align" | "diagram" => {
            result(drawing_call(s, name, args))
        }
        _ => return None,
    })
}

fn open(s: &Service, args: &Value) -> Result<Value, Value> {
    let mut p = Problems::default();
    let a = Object::read(
        args,
        "",
        &[
            ("id", &[]),
            ("title", &[]),
            ("brief", &[]),
            ("size", &[]),
            ("paper", &[]),
            ("theme", &[]),
            ("mode", &[]),
            ("live", &[]),
            ("window", &[]),
            ("accept_external", &[]),
            ("revision", &[]),
        ],
        &mut p,
    );
    let id = a.text("id", 128, &mut p);
    let title = a
        .text("title", 500, &mut p)
        .unwrap_or_else(|| "Untitled drawing".into());
    let brief = a.text("brief", 20_000, &mut p).unwrap_or_default();
    let size = a
        .pair("size", 50.0..=20_000.0, &mut p)
        .unwrap_or([1200.0, 800.0]);
    let paper = a.text("paper", 100, &mut p);
    let paper = paper.and_then(|v| match colour::parse(&v) {
        Some(v) if v != "auto" && v != "transparent" => Some(v),
        _ => {
            p.add("paper", "expected a paper colour such as #ffffff");
            None
        }
    });
    let theme = a
        .one_of(
            "theme",
            &["light", "dark"],
            |v| match v {
                "light" => Some(false),
                "dark" => Some(true),
                _ => None,
            },
            &[],
            &mut p,
        )
        .unwrap_or(false);
    let mode = a
        .one_of(
            "mode",
            &["draw", "annotate", "diagram", "tidy"],
            |v| Mode::ALL.into_iter().find(|m| m.name() == v),
            &[],
            &mut p,
        )
        .unwrap_or(Mode::Draw);
    let is_live = a.flag("live", &mut p).unwrap_or(false);
    let window = a.text("window", 128, &mut p);
    let accept = a.flag("accept_external", &mut p).unwrap_or(false);
    let expected = a.integer("revision", 0..=u64::MAX - 1, &mut p);
    if id.is_some() && is_live {
        p.add("id", "choose a saved id or live:true, not both");
    }
    if accept && (id.is_none() || is_live || expected.is_none()) {
        p.add(
            "accept_external",
            "requires a saved id and the recorded revision from the conflict",
        );
    }
    if !accept && expected.is_some() {
        p.add("revision", "only used with accept_external:true");
    }
    checked(p)?;
    if is_live {
        let windows = live::windows(&live::directory());
        let selected = match window {
            Some(w) => windows.into_iter().find(|r| r.window == w),
            None if windows.len() == 1 => windows.into_iter().next(),
            None if windows.len() > 1 => {
                return Err(failure(
                    "Several windows allow drawing; specify window from list",
                ));
            }
            None => None,
        }
        .ok_or_else(|| failure("No window currently allows drawing from chats"))?;
        let opened =
            live::open(&selected, "OpenDraw headless", &brief, mode.name()).map_err(failure)?;
        let live_id = opened["id"]
            .as_str()
            .ok_or_else(|| failure("Invalid live window response"))?
            .to_owned();
        s.live
            .lock()
            .map_err(|_| failure("Live canvas unavailable"))?
            .insert(live_id, selected);
        return Ok(ToolResult::ok(opened).to_mcp());
    }
    let _guard = s
        .canvas_lock
        .lock()
        .map_err(|_| failure("Drawing unavailable"))?;
    if let Some(id) = id {
        let dir = dir(s, &id).map_err(failure)?;
        let _file_lock = crate::persistence::lock_document(&dir.join("drawing.rune-canvas.json"))
            .map_err(failure)?;
        if accept {
            return Ok(ToolResult::ok(
                accept_external(s, &id, expected.unwrap()).map_err(failure)?,
            )
            .to_mcp());
        }
        let (draft, job, dir, _) = load(s, &id).map_err(failure)?;
        if matches!(job.status.as_str(), "queued" | "running") {
            return Err(failure("The drawing is still being prepared"));
        }
        return Ok(ToolResult::ok(json!({"id":id,"revision":draft.revision,"title":draft.document.meta.title,"document_path":dir.join("drawing.rune-canvas.json"),"canvas":geometry::report(draft.canvas)})).to_mcp());
    }
    let id = Uuid::new_v4().simple().to_string();
    let dir = s.root.join(&id);
    private_dir(&dir).map_err(failure)?;
    let mut doc = Document::default();
    doc.meta.title = title;
    doc.meta.paper = paper;
    let mut draft = Draft::new(doc, 0, Profile::Headless, mode);
    draft.canvas = [0.0, 0.0, size[0], size[1]];
    draft.dark = theme;
    draft.paper = draft.document.meta.paper.clone();
    draft.brief = brief;
    draft.assets.push(asset_dir(&dir));
    let _file_lock = crate::persistence::lock_document(&dir.join("drawing.rune-canvas.json"))
        .map_err(failure)?;
    save(&draft, &dir, None).map_err(failure)?;
    let path = dir.join("drawing.rune-canvas.json");
    let job = Job {
        id: id.clone(),
        owner_pid: std::process::id(),
        owner_start: super::process_start(std::process::id()).unwrap_or(0),
        status: "succeeded".into(),
        stage: "ready".into(),
        error: None,
        document: Some(format!("/v1/jobs/{id}/files/drawing.rune-canvas.json")),
        png: None,
        mp4: None,
        gif: None,
        gif_path: None,
        document_path: Some(path.to_string_lossy().into_owned()),
        png_path: None,
        mp4_path: None,
    };
    write_job(s, &job).map_err(failure)?;
    Ok(ToolResult::ok(json!({"id":id,"revision":0,"title":draft.document.meta.title,"canvas":draft.canvas,"document_path":path})).to_mcp())
}

fn split_id(args: &Value) -> Result<(String, Value), Value> {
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
    let (id, rest) = split_id(args)?;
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
            | "callouts"
            | "layout_align"
            | "diagram"
    ) && rest.get("revision").is_none_or(Value::is_null)
    {
        return Err(failure(
            "revision is required for edits; use the revision returned by canvas_open or the last edit",
        ));
    }
    let _guard = s
        .canvas_lock
        .lock()
        .map_err(|_| failure("Drawing unavailable"))?;
    let dir = dir(s, &id).map_err(failure)?;
    let _file_lock = crate::persistence::lock_document(&dir.join("drawing.rune-canvas.json"))
        .map_err(failure)?;
    let (mut draft, mut job, dir, before) = load(s, &id).map_err(failure)?;
    if matches!(job.status.as_str(), "queued" | "running") {
        return Err(failure("The drawing is busy; wait for its job to finish"));
    }
    let revision = draft.revision;
    let mut host = render::LocalHost::new(dir.clone(), asset_dir(&dir), &draft.assets);
    host.files = true;
    let mut answer = canvas_api::call(&mut draft, name, &rest, &mut host);
    if !answer.error {
        if revision != draft.revision {
            job.png = None;
            job.png_path = None;
            job.mp4 = None;
            job.mp4_path = None;
            job.gif = None;
            job.gif_path = None;
            job.status = "succeeded".into();
            job.stage = "ready".into();
            job.error = None;
            write_job(s, &job).map_err(failure)?;
            save(&draft, &dir, Some(&before)).map_err(failure)?;
        }
        if name == "look" {
            let review = Review {
                revision: draft.revision,
                looks: draft.looks,
                strokes_since_look: draft.strokes_since_look,
            };
            let bytes = serde_json::to_vec(&review).map_err(|e| failure(e.to_string()))?;
            crate::persistence::atomic_write(&dir.join("review.json"), &bytes).map_err(failure)?;
        }
        if let Some(picture) = answer.pictures.first()
            && picture.mime == "image/png"
        {
            let path = dir.join("preview.png");
            render::replace_private(&path, &picture.bytes).map_err(failure)?;
            job.png = Some(format!("/v1/jobs/{id}/files/preview.png"));
            job.png_path = Some(path.to_string_lossy().into_owned());
            write_job(s, &job).map_err(failure)?;
        }
        if let Some(map) = answer.value.as_object_mut() {
            map.insert("revision".into(), json!(draft.revision));
        }
    }
    Ok(answer.to_mcp())
}

fn list(s: &Service, args: &Value) -> Result<Value, Value> {
    let mut p = Problems::default();
    let a = Object::read(args, "", &[("query", &[]), ("limit", &[])], &mut p);
    let query = a
        .text("query", 500, &mut p)
        .unwrap_or_default()
        .to_lowercase();
    let limit = a.integer("limit", 1..=200, &mut p).unwrap_or(50) as usize;
    checked(p)?;
    let mut drawings = Vec::new();
    if let Ok(entries) = fs::read_dir(s.root.as_ref()) {
        for entry in entries.flatten().take(10_000) {
            let id = entry.file_name().to_string_lossy().into_owned();
            if !valid_id(&id) {
                continue;
            }
            let Ok(dir) = dir(s, &id) else { continue };
            let Ok(_file_lock) =
                crate::persistence::lock_document(&dir.join("drawing.rune-canvas.json"))
            else {
                continue;
            };
            let modified = fs::metadata(dir.join("drawing.rune-canvas.json"))
                .and_then(|m| m.modified())
                .ok();
            match load(s, &id) {
                Ok((draft, job, _, _))
                    if query.is_empty()
                        || draft.document.meta.title.to_lowercase().contains(&query) =>
                {
                    drawings.push((modified, json!({"id":id,"title":draft.document.meta.title,"revision":draft.revision,"status":job.status})));
                }
                Err(error) if error.starts_with("Drawing conflict") => {
                    if let Ok(Some(stored)) = read_stored(&dir)
                        && (query.is_empty()
                            || stored.document.meta.title.to_lowercase().contains(&query))
                    {
                        drawings.push((modified, json!({"id":id,"title":stored.document.meta.title,"revision":stored.revision,"status":"conflict","error":error})));
                    }
                }
                _ => {}
            }
        }
    }
    drawings.sort_by_key(|a| std::cmp::Reverse(a.0));
    let drawings: Vec<Value> = drawings.into_iter().take(limit).map(|(_, v)| v).collect();
    let windows: Vec<Value> = live::windows(&live::directory())
        .into_iter()
        .map(|w| json!({"window":w.window,"title":w.title}))
        .collect();
    Ok(ToolResult::ok(json!({"drawings":drawings,"windows":windows})).to_mcp())
}

/// The saved stamps belong to this computer, not to one drawing, so they are listed without an id.
fn stamps(args: &Value, folder: Option<PathBuf>) -> Result<Value, Value> {
    let mut p = Problems::default();
    if args.as_object().is_some_and(|map| !map.is_empty()) {
        p.add("arguments", "this tool takes no arguments");
    }
    checked(p)?;
    Ok(canvas_api::stamp_listing(folder).to_mcp())
}

fn wait(s: &Service, args: &Value) -> Result<Value, Value> {
    let mut p = Problems::default();
    let a = Object::read(
        args,
        "",
        &[("id", &[]), ("seconds", &[]), ("preview", &[])],
        &mut p,
    );
    let id = a.text("id", 128, &mut p).unwrap_or_default();
    let seconds = a.number("seconds", 0.0..=60.0, &mut p).unwrap_or(20.0);
    let preview = a.flag("preview", &mut p).unwrap_or(true);
    if id.is_empty() {
        p.add("id", "required");
    }
    checked(p)?;
    let start = Instant::now();
    let job = loop {
        let job = read_job(s, &id).map_err(failure)?;
        if !matches!(job.status.as_str(), "queued" | "running")
            || start.elapsed() >= Duration::from_secs_f32(seconds)
        {
            break job;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let mut answer =
        ToolResult::ok(serde_json::to_value(&job).map_err(|e| failure(e.to_string()))?);
    if preview
        && job.png.is_some()
        && let Ok(bytes) = fs::read(s.root.join(&id).join("preview.png"))
        && bytes.len() <= look::MAX_IMAGE_BYTES
    {
        answer.pictures.push(canvas_api::Picture {
            mime: "image/png",
            bytes,
        });
    }
    Ok(answer.to_mcp())
}

fn open_editor(s: &Service, args: &Value) -> Result<Value, Value> {
    let mut p = Problems::default();
    let a = Object::read(args, "", &[("id", &[])], &mut p);
    let id = a.text("id", 128, &mut p).unwrap_or_default();
    if id.is_empty() {
        p.add("id", "required");
    }
    checked(p)?;
    let dir = dir(s, &id).map_err(failure)?;
    let path = fs::canonicalize(dir.join("drawing.rune-canvas.json"))
        .map_err(|_| failure("Drawing is not ready"))?;
    if !path.starts_with(s.root.as_ref()) || !path.is_file() {
        return Err(failure(
            "Drawing must be a regular file inside the jobs directory",
        ));
    }
    let child = Command::new(std::env::current_exe().map_err(|e| failure(e.to_string()))?)
        .arg("--file")
        .arg(&path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| failure(format!("Cannot open editor: {e}")))?;
    Ok(ToolResult::ok(json!({"opened":true,"pid":child.id(),"path":path})).to_mcp())
}

struct ServiceHost {
    local: render::LocalHost,
    dir: PathBuf,
    /// The crop the export was asked for; it names the file.
    crop: String,
}

/// A new file in the drawing's folder for one export, named by crop and format with a counter,
/// so an earlier export is never overwritten.
fn export_file(dir: &Path, crop: &str, extension: &str) -> PathBuf {
    let mut label: String = crop
        .chars()
        .filter_map(|c| match c {
            'a'..='z' | '0'..='9' => Some(c),
            'A'..='Z' => Some(c.to_ascii_lowercase()),
            '-' | '_' | ' ' => Some('-'),
            _ => None,
        })
        .take(32)
        .collect();
    if label.is_empty() {
        label = "drawing".into();
    }
    let mut n = 1;
    loop {
        let path = dir.join(format!("export-{label}-{n:03}.{extension}"));
        if !path.exists() {
            return path;
        }
        n += 1;
    }
}
impl Host for ServiceHost {
    fn look(&mut self, r: &LookRequest) -> Result<Vec<u8>, String> {
        self.local.look(r)
    }
    fn read_image(&mut self, source: &ImageSource) -> Result<Vec<u8>, String> {
        self.local.read_image(source)
    }
    fn place_image(&mut self, bytes: &[u8], ext: &str) -> Result<String, String> {
        self.local.place_image(bytes, ext)
    }
    fn strokes_added(&mut self, change: &canvas_api::Change) {
        self.local.strokes_added(change);
    }
    fn export(&mut self, document: &Document, request: &ExportRequest) -> Result<Value, String> {
        let assets = [asset_dir(&self.dir)];
        let mine = crate::app::hand::saved();
        let shot = render::Shot {
            document,
            assets: &assets,
            frame: request.frame,
            dark: request.dark,
            paper: request.paper.as_deref(),
            plain: true,
            grid: false,
            only: &[],
            mine: mine.as_ref(),
        };
        if request.chrome {
            return self.export_window(&shot, request);
        }
        let (extension, output) = match request.format {
            ExportFormat::Png => ("png", None),
            ExportFormat::Svg => ("svg", Some(ExportFormat::Svg)),
            ExportFormat::Pdf => ("pdf", Some(ExportFormat::Pdf)),
            ExportFormat::Mp4 => ("mp4", Some(ExportFormat::Mp4)),
            ExportFormat::Gif => ("gif", Some(ExportFormat::Gif)),
        };
        let path = export_file(&self.dir, &self.crop, extension);
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        match output {
            None => render::replace_private(&path, &render::picture(&shot, &self.dir)?)?,
            Some(ExportFormat::Svg) => render::svg(&shot, &path, &self.dir)?,
            Some(ExportFormat::Pdf) => render::pdf(&shot, &path, &self.dir)?,
            Some(ExportFormat::Mp4) => {
                render::video(&shot, request.seconds, request.show_tip, &path, &self.dir)?
            }
            Some(ExportFormat::Gif) => {
                render::gif(&shot, request.seconds, request.show_tip, &path, &self.dir)?
            }
            Some(ExportFormat::Png) => unreachable!(),
        }
        Ok(json!({"path":path,"file":name,"format":extension,"frame":request.frame.describe()}))
    }
}

impl ServiceHost {
    /// The same export as a picture or video of the whole app window, with toolbar and panels.
    fn export_window(&self, shot: &render::Shot, request: &ExportRequest) -> Result<Value, String> {
        use render::chrome;
        let (extension, name_ext) = match request.format {
            ExportFormat::Png => ("png", "png"),
            ExportFormat::Mp4 => ("mp4", "mp4"),
            ExportFormat::Gif => ("gif", "gif"),
            ExportFormat::Svg | ExportFormat::Pdf => {
                return Err("chrome is for png, mp4 and gif".into());
            }
        };
        let path = export_file(&self.dir, &self.crop, name_ext);
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        match request.format {
            ExportFormat::Png => {
                render::replace_private(&path, &chrome::picture(shot, &request.script, &self.dir)?)?
            }
            ExportFormat::Mp4 => chrome::video(
                shot,
                request.seconds,
                request.show_tip,
                &request.script,
                &path,
                &self.dir,
            )?,
            _ => {
                let video = self
                    .dir
                    .join(format!("window-{}.mp4", uuid::Uuid::new_v4().simple()));
                let part = video.with_extension("gif");
                let made = chrome::video(
                    shot,
                    request.seconds,
                    request.show_tip,
                    &request.script,
                    &video,
                    &self.dir,
                )
                .and_then(|()| render::mp4_to_gif(&video, &part, &path));
                let _ = std::fs::remove_file(&video);
                let _ = std::fs::remove_file(&part);
                made?;
            }
        }
        Ok(
            json!({"path":path,"file":name,"format":extension,"chrome":true,"frame":request.frame.describe()}),
        )
    }
}

fn replay_target(
    document: &Document,
    target: geometry::Rect,
    show_tip: bool,
    ids: Option<&[String]>,
) -> geometry::Rect {
    let hand = crate::app::hand::saved();
    let bounds = crate::replay::painted_bounds(
        document,
        hand.as_ref(),
        |e| ids.is_none_or(|ids| ids.contains(&e.id)),
        show_tip,
    );
    bounds.map_or(target, |[x, y, right, bottom]| {
        geometry::union(target, look::padded([x, y, right - x, bottom - y]))
    })
}

fn export(s: &Service, args: &Value) -> Result<Value, Value> {
    let mut p = Problems::default();
    let a = Object::read(
        args,
        "",
        &[
            ("id", &[]),
            ("format", &[]),
            ("crop", &[]),
            ("scale", &[]),
            ("theme", &[]),
            ("paper", &[]),
            ("seconds", &[]),
            ("show_tip", &[]),
            ("chrome", &[]),
            ("ui_script", &[]),
        ],
        &mut p,
    );
    let id = a.text("id", 128, &mut p).unwrap_or_default();
    let format = a.one_of(
        "format",
        &["png", "svg", "pdf", "mp4", "gif"],
        |v| match v {
            "png" => Some(ExportFormat::Png),
            "svg" => Some(ExportFormat::Svg),
            "pdf" => Some(ExportFormat::Pdf),
            "mp4" => Some(ExportFormat::Mp4),
            "gif" => Some(ExportFormat::Gif),
            _ => None,
        },
        &[],
        &mut p,
    );
    let crop = a
        .text("crop", 128, &mut p)
        .unwrap_or_else(|| "drawing".into());
    let scale = a.number("scale", 0.05..=8.0, &mut p);
    let theme = a.one_of(
        "theme",
        &["light", "dark"],
        |v| match v {
            "light" => Some(false),
            "dark" => Some(true),
            _ => None,
        },
        &[],
        &mut p,
    );
    let paper = a.text("paper", 100, &mut p).and_then(|v| {
        if v == "none" {
            Some(v)
        } else {
            match colour::parse(&v) {
                Some(c) if c != "auto" && c != "transparent" => Some(c),
                _ => {
                    p.add("paper", "expected a colour or none");
                    None
                }
            }
        }
    });
    let seconds = a.number("seconds", 2.0..=60.0, &mut p).unwrap_or(8.0) as f64;
    let show_tip = a.flag("show_tip", &mut p).unwrap_or(false);
    let chrome = a.flag("chrome", &mut p).unwrap_or(false);
    let raw_script = args.get("ui_script").filter(|v| !v.is_null());
    if raw_script.is_some() && !chrome {
        p.add(
            "ui_script",
            "needs chrome: true, which draws the app window",
        );
    }
    if chrome && format == Some(ExportFormat::Svg) {
        p.add(
            "chrome",
            "is for png, mp4 and gif; svg is the drawing alone",
        );
    }
    if id.is_empty() {
        p.add("id", "required");
    }
    if format.is_none() {
        p.add("format", "required: png, svg, pdf, mp4 or gif");
    }
    checked(p)?;
    let _guard = s
        .canvas_lock
        .lock()
        .map_err(|_| failure("Drawing unavailable"))?;
    let dir = dir(s, &id).map_err(failure)?;
    let _file_lock = crate::persistence::lock_document(&dir.join("drawing.rune-canvas.json"))
        .map_err(failure)?;
    let (draft, mut job, dir, _) = load(s, &id).map_err(failure)?;
    if matches!(job.status.as_str(), "queued" | "running") {
        return Err(failure("The drawing is busy; wait first"));
    }
    let mut selected = None;
    let target = match crop.as_str() {
        "page" | "canvas" => draft.canvas,
        "drawing" | "all" => {
            look::padded(look::ink_bounds(&draft.document).unwrap_or(draft.canvas))
        }
        _ => {
            let mut problems = Problems::default();
            let ids = draft.resolve(std::slice::from_ref(&crop), "crop", &mut problems);
            checked(problems)?;
            let target = look::padded(
                look::ink_selection(&draft.document, |e| ids.contains(&e.id))
                    .unwrap_or(draft.canvas),
            );
            selected = Some(ids);
            target
        }
    };
    let target = if matches!(format, Some(ExportFormat::Mp4 | ExportFormat::Gif))
        && crop != "page"
        && crop != "canvas"
    {
        replay_target(&draft.document, target, show_tip, selected.as_deref())
    } else {
        target
    };
    let frame = if chrome {
        render::chrome::frame(&draft.document, render::chrome::WINDOW)
    } else {
        look::frame(target, scale, 1600)
    };
    // Elements named in the script are placed in the window this frame draws.
    let script = match raw_script {
        Some(value) => {
            let place = render::chrome::place_in_window(&draft.document, &frame);
            render::chrome::script(value, &place).map_err(|why| {
                let mut p = Problems::default();
                p.add("ui_script", why);
                checked(p)
                    .err()
                    .unwrap_or_else(|| failure("ui_script is not valid"))
            })?
        }
        None => Vec::new(),
    };
    let request = ExportRequest {
        format: format.unwrap(),
        frame,
        dark: theme.unwrap_or(draft.dark),
        paper: paper.or(draft.paper.clone()),
        seconds,
        show_tip,
        chrome,
        script,
    };
    let host = || ServiceHost {
        local: render::LocalHost::new(dir.clone(), asset_dir(&dir), &draft.assets),
        dir: dir.clone(),
        crop: crop.clone(),
    };
    if matches!(
        request.format,
        ExportFormat::Png | ExportFormat::Svg | ExportFormat::Pdf
    ) {
        let output = host().export(&draft.document, &request).map_err(failure)?;
        if request.format == ExportFormat::Png {
            let file = output["file"].as_str().unwrap_or_default().to_string();
            job.png = Some(format!("/v1/jobs/{id}/files/{file}"));
            job.png_path = output["path"].as_str().map(str::to_string);
            write_job(s, &job).map_err(failure)?;
        }
        return Ok(ToolResult::ok(
            json!({"id":id,"revision":draft.revision,"status":"succeeded","export":output}),
        )
        .to_mcp());
    }
    s.active
        .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
            (n < super::MAX_JOBS).then_some(n + 1)
        })
        .map_err(|_| failure("Too many active jobs; retry later"))?;
    job.status = "running".into();
    job.stage = "exporting".into();
    job.error = None;
    if let Err(e) = write_job(s, &job) {
        s.active.fetch_sub(1, Ordering::SeqCst);
        return Err(failure(e));
    }
    let state = s.clone();
    let id2 = id.clone();
    std::thread::spawn(move || {
        let mut host = ServiceHost {
            local: render::LocalHost::new(dir.clone(), asset_dir(&dir), &draft.assets),
            dir: dir.clone(),
            crop,
        };
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            host.export(&draft.document, &request)
        }))
        .unwrap_or_else(|_| Err("Export worker crashed".into()));
        if let Ok(_guard) = state.canvas_lock.lock()
            && let Ok(mut job) = read_job(&state, &id2)
        {
            match outcome {
                Ok(output) => {
                    job.status = "succeeded".into();
                    job.stage = "complete".into();
                    let file = output["file"].as_str().unwrap_or_default().to_string();
                    let path = output["path"].as_str().map(str::to_string);
                    if request.format == ExportFormat::Mp4 {
                        job.mp4 = Some(format!("/v1/jobs/{id2}/files/{file}"));
                        job.mp4_path = path;
                    } else if request.format == ExportFormat::Gif {
                        job.gif = Some(format!("/v1/jobs/{id2}/files/{file}"));
                        job.gif_path = path;
                    }
                }
                Err(e) => {
                    job.status = "failed".into();
                    job.stage = "failed".into();
                    job.error = Some(e);
                }
            }
            let _ = write_job(&state, &job);
        }
        state.active.fetch_sub(1, Ordering::SeqCst);
    });
    Ok(ToolResult::ok(
        json!({"id":id,"status":"running","stage":"exporting","say":"Call wait for the export."}),
    )
    .to_mcp())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier, Mutex, atomic::AtomicUsize};

    struct JobFixture {
        root: PathBuf,
        service: Service,
        id: String,
        path: PathBuf,
    }

    impl JobFixture {
        fn new() -> Self {
            let root =
                std::env::temp_dir().join(format!("opendraw-p0-{}", Uuid::new_v4().simple()));
            private_dir(&root).unwrap();
            let root = fs::canonicalize(root).unwrap();
            let service = Service {
                token: Arc::new(String::new()),
                root: Arc::new(root.clone()),
                active: Arc::new(AtomicUsize::new(0)),
                prompt_lock: Arc::new(Mutex::new(())),
                prompt_client: Arc::new(Mutex::new(None)),
                canvas_lock: Arc::new(Mutex::new(())),
                live: Arc::new(Mutex::new(std::collections::HashMap::new())),
            };
            let opened = run(&service, "canvas_open", json!({"title":"Original"})).unwrap();
            let id = opened["id"].as_str().unwrap().to_string();
            let path = PathBuf::from(opened["document_path"].as_str().unwrap());
            Self {
                root,
                service,
                id,
                path,
            }
        }
        fn record(&self) -> PathBuf {
            self.path.parent().unwrap().join("canvas.json")
        }
        fn call(&self, name: &str, mut args: Value) -> Result<Value, Value> {
            args["id"] = json!(self.id);
            run(&self.service, name, args)
        }
        fn shape(&self, revision: u64, id: &str) -> Result<Value, Value> {
            self.call("shapes", json!({"revision":revision,"shapes":[{"id":id,"kind":"rect","at":[5,5],"box":[80,50]}]}))
        }
    }

    impl Drop for JobFixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.root).unwrap();
        }
    }

    fn run(service: &Service, name: &str, args: Value) -> Result<Value, Value> {
        let response = tool(service, name, &args).unwrap();
        let value = serde_json::from_str(response["content"][0]["text"].as_str().unwrap()).unwrap();
        if response["isError"] == true {
            Err(value)
        } else {
            Ok(value)
        }
    }

    fn editor_save(path: &Path, document: Document, original: Vec<u8>) -> Result<(), String> {
        let wake = Arc::new(Mutex::new(None));
        let worker =
            crate::persistence::Persistence::start(path.to_path_buf(), Some(original), wake);
        worker.save(document, 1);
        worker.flush()
    }

    #[test]
    fn editor_save_cannot_be_overwritten_by_reads_open_edits_or_recovery() {
        let f = JobFixture::new();
        assert_eq!(f.shape(0, "headless").unwrap()["revision"], 1);
        let before_record = fs::read(f.record()).unwrap();
        let (mut editor, original) = crate::persistence::load(&f.path).unwrap();
        let mut shape = crate::scene::Element::new("rect", 20.0, 30.0);
        shape.id = "editor-change".into();
        editor.elements.push(shape);
        editor_save(&f.path, editor, original.unwrap()).unwrap();
        let edited = fs::read(&f.path).unwrap();

        for (name, args) in [
            ("get_state", json!({})),
            ("canvas_open", json!({})),
            ("finish", json!({})),
            (
                "shapes",
                json!({"revision":1,"shapes":[{"kind":"rect","at":[0,0],"box":[50,50]}]}),
            ),
            ("export", json!({"format":"svg"})),
        ] {
            let error = f.call(name, args).unwrap_err();
            assert!(
                error.to_string().contains("Drawing conflict"),
                "{name}: {error}"
            );
            assert_eq!(
                fs::read(&f.path).unwrap(),
                edited,
                "{name} overwrote the editor"
            );
            assert_eq!(fs::read(f.record()).unwrap(), before_record);
        }
        let listed = run(&f.service, "list", json!({"query":"Original"})).unwrap();
        assert_eq!(listed["drawings"][0]["status"], "conflict");
        assert!(
            f.call("canvas_open", json!({"accept_external":true,"revision":0}))
                .is_err()
        );
        assert_eq!(fs::read(&f.path).unwrap(), edited);
        let accepted = f
            .call("canvas_open", json!({"accept_external":true,"revision":1}))
            .unwrap();
        assert_eq!(accepted["revision"], 2);
        assert_eq!(
            fs::read(accepted["previous_record_backup"].as_str().unwrap()).unwrap(),
            before_record
        );
        let previous: Document = serde_json::from_slice(
            &fs::read(accepted["previous_document_backup"].as_str().unwrap()).unwrap(),
        )
        .unwrap();
        assert!(previous.elements.iter().any(|e| e.id == "headless"));
        assert!(!previous.elements.iter().any(|e| e.id == "editor-change"));
        assert_eq!(
            fs::read(&f.path).unwrap(),
            edited,
            "recovery must not rewrite the editor file"
        );
        assert!(
            f.call("get_state", json!({}))
                .unwrap()
                .to_string()
                .contains("editor-change")
        );
        assert!(f.shape(1, "stale").is_err());
        assert_eq!(f.shape(2, "after-recovery").unwrap()["revision"], 3);
        let (doc, _) = crate::persistence::load(&f.path).unwrap();
        for id in ["headless", "editor-change", "after-recovery"] {
            assert!(doc.elements.iter().any(|e| e.id == id), "{id} was lost");
        }
    }

    #[test]
    fn reads_do_not_rewrite_either_drawing_or_revision_record() {
        let f = JobFixture::new();
        f.shape(0, "box").unwrap();
        assert!(
            fs::read_dir(f.path.parent().unwrap())
                .unwrap()
                .filter_map(Result::ok)
                .all(|entry| !entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("drawing-before-save-"))
        );
        let file = fs::read(&f.path).unwrap();
        let record = fs::read(f.record()).unwrap();
        for name in ["get_state", "finish", "canvas_open"] {
            f.call(name, json!({})).unwrap();
            assert_eq!(fs::read(&f.path).unwrap(), file);
            assert_eq!(fs::read(f.record()).unwrap(), record);
        }
    }

    #[test]
    fn invalid_missing_and_interrupted_files_are_preserved_and_cannot_be_adopted() {
        let f = JobFixture::new();
        f.shape(0, "first").unwrap();
        let old_record = fs::read(f.record()).unwrap();
        // Simulates a crash after the first rename: the new drawing exists, the old record does not match.
        let (mut doc, _) = crate::persistence::load(&f.path).unwrap();
        doc.meta.title = "Interrupted save".into();
        crate::persistence::write_private(&f.path, &doc).unwrap();
        let interrupted = fs::read(&f.path).unwrap();
        assert!(f.call("canvas_open", json!({})).is_err());
        assert_eq!(fs::read(&f.path).unwrap(), interrupted);
        assert_eq!(fs::read(f.record()).unwrap(), old_record);

        fs::write(&f.path, b"{invalid").unwrap();
        assert!(f.call("get_state", json!({})).is_err());
        assert!(
            f.call("canvas_open", json!({"accept_external":true,"revision":1}))
                .is_err()
        );
        assert_eq!(fs::read(&f.path).unwrap(), b"{invalid");
        assert_eq!(fs::read(f.record()).unwrap(), old_record);
        fs::remove_file(&f.path).unwrap();
        assert!(f.call("get_state", json!({})).is_err());
        assert!(
            f.call("canvas_open", json!({"accept_external":true,"revision":1}))
                .is_err()
        );
        assert!(!f.path.exists());
        assert_eq!(fs::read(f.record()).unwrap(), old_record);
    }

    #[test]
    fn invalid_revision_record_never_falls_back_to_replacing_the_file() {
        let f = JobFixture::new();
        f.shape(0, "first").unwrap();
        let drawing = fs::read(&f.path).unwrap();
        fs::write(f.record(), b"{broken record").unwrap();
        for (name, args) in [
            ("get_state", json!({})),
            ("canvas_open", json!({})),
            ("canvas_open", json!({"accept_external":true,"revision":1})),
            (
                "shapes",
                json!({"revision":1,"shapes":[{"kind":"rect","at":[0,0],"box":[50,50]}]}),
            ),
        ] {
            assert!(f.call(name, args).is_err());
            assert_eq!(fs::read(&f.path).unwrap(), drawing);
            assert_eq!(fs::read(f.record()).unwrap(), b"{broken record");
        }
    }

    #[test]
    fn interrupted_record_write_preserves_the_exact_file_and_embedded_assets() {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        let f = JobFixture::new();
        let image = format!("interrupted-image-{}", Uuid::new_v4());
        let name = crate::assets::name_for(image.as_bytes(), "png");
        let mut document = Document::default();
        document.embed_assets = true;
        let mut picture = crate::scene::Element::new("image", 10.0, 10.0);
        picture.id = "prior-picture".into();
        picture.image = Some(crate::scene::ImageData {
            asset: name.clone(),
            natural: [2.0, 2.0],
            ..Default::default()
        });
        document.elements.push(picture);
        let mut artifact = document.clone();
        artifact.version = crate::scene::EMBEDDED_VERSION;
        artifact
            .embedded_assets
            .insert(name.clone(), STANDARD.encode(image));
        let original = serde_json::to_vec_pretty(&artifact).unwrap();
        fs::write(&f.path, &original).unwrap();
        let mut stored = read_stored(f.path.parent().unwrap()).unwrap().unwrap();
        stored.document = document;
        stored.revision = 7;
        stored.artifact_sha256 = Some(checksum(&original));
        let old_record = serde_json::to_vec(&stored).unwrap();
        fs::write(f.record(), &old_record).unwrap();
        let (mut draft, _, dir, before) = load(&f.service, &f.id).unwrap();
        draft.document.elements.clear();
        draft.revision = 8;
        // Make the second rename fail after the new editable file is written.
        let prior_record = dir.join("prior-record.json");
        fs::rename(f.record(), &prior_record).unwrap();
        fs::create_dir(f.record()).unwrap();
        let error = save(&draft, &dir, Some(&before)).unwrap_err();
        assert!(error.contains("previous file"), "{error}");
        assert_eq!(fs::read(prior_record).unwrap(), old_record);
        let backups: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("drawing-before-save-")
            })
            .collect();
        assert_eq!(backups.len(), 1);
        let backup = fs::read(backups[0].path()).unwrap();
        assert_eq!(backup, original);
        let restored: Document = serde_json::from_slice(&backup).unwrap();
        assert!(restored.embedded_assets.contains_key(&name));
        assert_ne!(fs::read(&f.path).unwrap(), original);
    }

    #[test]
    fn recovery_and_edits_reject_missing_or_corrupted_assets_before_writing() {
        let f = JobFixture::new();
        let record = fs::read(f.record()).unwrap();
        let (mut doc, _) = crate::persistence::load(&f.path).unwrap();
        let bytes = b"an image by content hash";
        let name = crate::assets::name_for(bytes, "png");
        let mut picture = crate::scene::Element::new("image", 10.0, 10.0);
        picture.id = "picture".into();
        picture.image = Some(crate::scene::ImageData {
            asset: name.clone(),
            natural: [2.0, 2.0],
            ..Default::default()
        });
        doc.elements.push(picture);
        fs::write(&f.path, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
        let mut external = fs::read(&f.path).unwrap();
        assert!(
            f.call("canvas_open", json!({"accept_external":true,"revision":0}))
                .is_err()
        );
        assert_eq!(fs::read(&f.path).unwrap(), external);
        assert_eq!(fs::read(f.record()).unwrap(), record);
        let folder = asset_dir(f.path.parent().unwrap());
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join(&name), bytes).unwrap();
        assert_eq!(
            f.call("canvas_open", json!({"accept_external":true,"revision":0}))
                .unwrap()["revision"],
            1
        );
        doc.meta.title = "Second external edit".into();
        fs::write(&f.path, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
        external = fs::read(&f.path).unwrap();
        let accepted = f
            .call("canvas_open", json!({"accept_external":true,"revision":1}))
            .unwrap();
        assert_eq!(accepted["revision"], 2);
        let previous: Document = serde_json::from_slice(
            &fs::read(accepted["previous_document_backup"].as_str().unwrap()).unwrap(),
        )
        .unwrap();
        assert!(previous.embed_assets);
        assert!(previous.embedded_assets.contains_key(&name));
        fs::write(folder.join(&name), b"corrupt").unwrap();
        let old_record = fs::read(f.record()).unwrap();
        assert!(f.shape(2, "must-not-save").is_err());
        assert_eq!(fs::read(&f.path).unwrap(), external);
        assert_eq!(fs::read(f.record()).unwrap(), old_record);
        assert_eq!(fs::read(folder.join(name)).unwrap(), b"corrupt");

        // Bad embedded content must not be silently skipped during adoption.
        doc.embed_assets = true;
        doc.embedded_assets
            .insert(crate::assets::name_for(bytes, "png"), "not-base64".into());
        fs::write(&f.path, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
        let invalid = fs::read(&f.path).unwrap();
        assert!(
            f.call("canvas_open", json!({"accept_external":true,"revision":2}))
                .is_err()
        );
        assert_eq!(fs::read(&f.path).unwrap(), invalid);
        assert_eq!(fs::read(f.record()).unwrap(), old_record);
    }

    #[test]
    fn legacy_job_without_record_uses_file_bound_revision() {
        let f = JobFixture::new();
        fs::remove_file(f.record()).unwrap();
        let revision = f.call("get_state", json!({})).unwrap()["revision"]
            .as_u64()
            .unwrap();
        let (mut doc, original) = crate::persistence::load(&f.path).unwrap();
        doc.meta.title = "Changed legacy".into();
        editor_save(&f.path, doc, original.unwrap()).unwrap();
        let external = fs::read(&f.path).unwrap();
        assert!(f.shape(revision, "stale").is_err());
        assert_eq!(fs::read(&f.path).unwrap(), external);
        let new_rev = f.call("canvas_open", json!({})).unwrap()["revision"]
            .as_u64()
            .unwrap();
        assert_ne!(revision, new_rev);
        assert_eq!(f.shape(new_rev, "fresh").unwrap()["revision"], new_rev + 1);
        assert_eq!(
            crate::persistence::load(&f.path).unwrap().0.meta.title,
            "Changed legacy"
        );
    }

    #[test]
    fn legacy_job_with_invalid_embedded_assets_cannot_be_rewritten() {
        let f = JobFixture::new();
        fs::remove_file(f.record()).unwrap();
        let mut document = Document::default();
        document.embed_assets = true;
        document.embedded_assets.insert(
            crate::assets::name_for(b"image", "png"),
            "not-base64".into(),
        );
        let bytes = serde_json::to_vec_pretty(&document).unwrap();
        fs::write(&f.path, &bytes).unwrap();
        assert!(f.call("get_state", json!({})).is_err());
        assert!(f.shape(0, "not-written").is_err());
        assert_eq!(fs::read(&f.path).unwrap(), bytes);
        assert!(!f.record().exists());
    }

    #[test]
    fn legacy_record_accepts_both_v2_and_v3_embedded_files_without_rewriting() {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        let f = JobFixture::new();
        let image = format!("legacy-image-{}", Uuid::new_v4());
        let name = crate::assets::name_for(image.as_bytes(), "png");
        let folder = asset_dir(f.path.parent().unwrap());
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join(&name), image.as_bytes()).unwrap();
        let mut document = Document::default();
        document.embed_assets = true;
        let mut picture = crate::scene::Element::new("image", 10.0, 10.0);
        picture.id = "legacy-picture".into();
        picture.image = Some(crate::scene::ImageData {
            asset: name.clone(),
            natural: [2.0, 2.0],
            ..Default::default()
        });
        document.elements.push(picture);
        let mut stored = read_stored(f.path.parent().unwrap()).unwrap().unwrap();
        stored.document = document.clone();
        stored.revision = 7;
        stored.artifact_sha256 = None;
        let record = serde_json::to_vec(&stored).unwrap();
        fs::write(f.record(), &record).unwrap();
        let mut artifact = document;
        artifact
            .embedded_assets
            .insert(name, STANDARD.encode(image));
        for version in [crate::scene::VERSION, crate::scene::EMBEDDED_VERSION] {
            artifact.version = version;
            let bytes = serde_json::to_vec_pretty(&artifact).unwrap();
            fs::write(&f.path, &bytes).unwrap();
            assert_eq!(f.call("get_state", json!({})).unwrap()["revision"], 7);
            assert_eq!(fs::read(&f.path).unwrap(), bytes);
            assert_eq!(fs::read(f.record()).unwrap(), record);
        }
    }

    #[test]
    fn editor_and_independent_headless_writers_do_not_both_commit_same_base() {
        for _ in 0..8 {
            let f = JobFixture::new();
            let (mut editor, original) = crate::persistence::load(&f.path).unwrap();
            let mut element = crate::scene::Element::new("rect", 20.0, 20.0);
            element.id = "editor".into();
            editor.elements.push(element);
            let original = original.unwrap();
            let barrier = Arc::new(Barrier::new(3));
            let path = f.path.clone();
            let b = barrier.clone();
            let a = std::thread::spawn(move || {
                b.wait();
                editor_save(&path, editor, original)
            });
            // A second service has no shared in-process canvas_lock.
            let mut other = f.service.clone();
            other.canvas_lock = Arc::new(Mutex::new(()));
            let id = f.id.clone();
            let b = barrier.clone();
            let c = std::thread::spawn(move || {
                b.wait();
                run(
                    &other,
                    "shapes",
                    json!({"id":id,"revision":0,"shapes":[{"id":"headless","kind":"rect","at":[0,0],"box":[50,50]}]}),
                )
            });
            barrier.wait();
            let editor_result = a.join().unwrap();
            let headless_result = c.join().unwrap();
            assert_ne!(
                editor_result.is_ok(),
                headless_result.is_ok(),
                "editor {editor_result:?}, headless {headless_result:?}"
            );
            let (doc, _) = crate::persistence::load(&f.path).unwrap();
            assert_eq!(
                doc.elements.iter().any(|e| e.id == "editor"),
                editor_result.is_ok()
            );
            assert_eq!(
                doc.elements.iter().any(|e| e.id == "headless"),
                headless_result.is_ok()
            );
        }
    }

    #[test]
    fn independent_headless_services_serialize_revision_checks() {
        for _ in 0..8 {
            let f = JobFixture::new();
            let barrier = Arc::new(Barrier::new(3));
            let threads: Vec<_> = ["first", "second"].into_iter().map(|name| {
                let mut other = f.service.clone();
                other.canvas_lock = Arc::new(Mutex::new(()));
                let id = f.id.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    run(&other, "shapes", json!({"id":id,"revision":0,"shapes":[{"id":name,"kind":"rect","at":[0,0],"box":[50,50]}]}))
                })
            }).collect();
            barrier.wait();
            let results: Vec<_> = threads.into_iter().map(|t| t.join().unwrap()).collect();
            assert_eq!(
                results.iter().filter(|r| r.is_ok()).count(),
                1,
                "{results:?}"
            );
            assert_eq!(f.call("get_state", json!({})).unwrap()["revision"], 1);
            assert_eq!(
                crate::persistence::load(&f.path).unwrap().0.elements.len(),
                1
            );
        }
    }

    #[test]
    fn live_commit_stays_in_editor_if_headless_saves_first() {
        let f = JobFixture::new();
        let (doc, original) = crate::persistence::load(&f.path).unwrap();
        let mut store = crate::scene::Store::new(doc).unwrap();
        let mut live = crate::scene::Element::new("rect", 20.0, 20.0);
        live.id = "live".into();
        let patch = crate::scene::Patch {
            base_revision: store.revision,
            operation_id: "live-test".into(),
            summary: "live commit".into(),
            delete_ids: vec![],
            upsert_elements: vec![live],
        };
        assert!(
            crate::canvas_api::Scope::everything()
                .commit(&mut store, &patch)
                .unwrap()
        );
        f.shape(0, "headless").unwrap();
        let on_disk = fs::read(&f.path).unwrap();
        assert!(editor_save(&f.path, store.document.clone(), original.unwrap()).is_err());
        assert!(store.document.elements.iter().any(|e| e.id == "live"));
        assert_eq!(fs::read(&f.path).unwrap(), on_disk);
        let saved = crate::persistence::load(&f.path).unwrap().0;
        assert!(saved.elements.iter().any(|e| e.id == "headless"));
        assert!(!saved.elements.iter().any(|e| e.id == "live"));
    }

    #[test]
    fn replay_drawing_crop_keeps_the_tool_and_its_shadow() {
        let mut d = Document::default();
        let mut e = crate::scene::Element::new("freehand", 0.0, 0.0);
        (e.x, e.y, e.w, e.h) = (100.0, 100.0, 100.0, 0.0);
        e.points = vec![[0.0, 0.0], [100.0, 0.0]];
        d.elements.push(e);
        let target = look::padded(look::ink_bounds(&d).unwrap());
        let shown = look::frame(replay_target(&d, target, true, None), None, 1600).world;
        for time in [0.05, 0.2, 0.4, 0.6, 0.8] {
            let moment = crate::replay::moment(&d, time, Some(1.0), true);
            let [x, y, right, bottom] = crate::geometry::content_bounds(&moment, |_| true).unwrap();
            let ink = [x, y, right - x, bottom - y];
            assert!(
                geometry::inside(ink, shown, 1.0),
                "at {time}: {ink:?} outside {shown:?}"
            );
        }
    }

    #[test]
    fn replay_crop_covers_intermediate_ink_and_travel_between_distant_strokes() {
        use crate::scene::{Brush, Hand};
        let mut d = Document::default();
        for (i, x) in [0.0, 3_000.0].into_iter().enumerate() {
            let mut e = crate::scene::Element::new("freehand", 0.0, 0.0);
            e.id = format!("stroke-{i}");
            (e.x, e.y, e.w, e.h) = (x, i as f32 * 2_000.0, 200.0, 0.0);
            e.points = vec![[0.0, 0.0], [200.0, 0.0]];
            e.hand = Some(Hand::Loose);
            e.brush = Some(Brush::Brush);
            e.style.stroke_width = 60.0;
            d.elements.push(e);
        }
        for show_tip in [false, true] {
            let target = look::padded(look::ink_bounds(&d).unwrap());
            let shown = look::frame(replay_target(&d, target, show_tip, None), None, 1600).world;
            for step in 0..100 {
                let time = step as f32 * 0.12;
                let moment = crate::replay::moment(&d, time, Some(12.0), show_tip);
                if let Some([x, y, right, bottom]) =
                    crate::geometry::content_bounds(&moment, |_| true)
                {
                    let ink = [x, y, right - x, bottom - y];
                    assert!(
                        geometry::inside(ink, shown, 1.0),
                        "tip {show_tip}, time {time}: {ink:?} outside {shown:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn replay_crop_covers_the_clipped_marker_fill_pieces() {
        // A fill-tool region replays as marker pieces clipped to its outline, not as its boundary.
        use crate::scene::{Brush, FillStyle, Hand};
        let mut d = Document::default();
        let mut e = crate::scene::Element::new("freehand", 0.0, 0.0);
        e.id = "region".into();
        (e.x, e.y, e.w, e.h) = (100.0, 100.0, 300.0, 200.0);
        e.points = vec![
            [0.0, 0.0],
            [300.0, 0.0],
            [300.0, 200.0],
            [0.0, 200.0],
            [0.0, 0.0],
        ];
        e.closed = true;
        e.hand = Some(Hand::Sketch);
        e.brush = Some(Brush::Marker);
        e.style.stroke = "transparent".into();
        e.style.stroke_width = 12.0;
        e.style.fill = "#ef7f27".into();
        e.style.fill_style = FillStyle::Marker;
        d.elements.push(e);
        let target = look::padded(look::ink_bounds(&d).unwrap());
        let mut pieces = 0;
        for show_tip in [false, true] {
            let shown = look::frame(replay_target(&d, target, show_tip, None), None, 1600).world;
            for step in 0..60 {
                let time = step as f32 * 0.1;
                let moment = crate::replay::moment(&d, time, Some(6.0), show_tip);
                pieces += moment
                    .elements
                    .iter()
                    .filter(|e| e.id.starts_with("opendraw-replay-"))
                    .count();
                if let Some([x, y, right, bottom]) =
                    crate::geometry::content_bounds(&moment, |_| true)
                {
                    let ink = [x, y, right - x, bottom - y];
                    assert!(
                        geometry::inside(ink, shown, 1.0),
                        "tip {show_tip}, time {time}: {ink:?} outside {shown:?}"
                    );
                }
            }
        }
        assert!(pieces > 0, "the marker fill never replayed");
    }

    #[test]
    fn stamps_lists_the_library_and_takes_no_drawing_id() {
        let root = std::env::temp_dir().join(format!(
            "opendraw-headless-stamps-{}",
            Uuid::new_v4().simple()
        ));
        let library = root.join("library");
        let source = crate::assets::Assets::at(root.join("source"));
        let mut e = crate::scene::Element::new("rect", 0.0, 0.0);
        (e.x, e.y, e.w, e.h) = (0.0, 0.0, 80.0, 40.0);
        crate::stamps::save(&library, "Crate box", vec![e], &source).unwrap();
        let text = |answer: Value| {
            answer
                .pointer("/content/0/text")
                .and_then(Value::as_str)
                .unwrap()
                .to_owned()
        };
        let listed: Value =
            serde_json::from_str(&text(stamps(&json!({}), Some(library.clone())).unwrap()))
                .unwrap();
        assert_eq!(listed["stamps"][0]["name"], "Crate box");
        // The size is the painted one, so the outline's width is included.
        let size = listed["stamps"][0]["size"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect::<Vec<_>>();
        assert!(
            (size[0] - 80.0).abs() <= 4.0 && (size[1] - 40.0).abs() <= 4.0,
            "{size:?}"
        );
        let none: Value = serde_json::from_str(&text(stamps(&json!({}), None).unwrap())).unwrap();
        assert_eq!(none["stamps"], json!([]));
        let refused = stamps(
            &json!({"id": "0123456789abcdef0123456789abcdef"}),
            Some(library),
        )
        .unwrap_err();
        assert!(
            refused.to_string().contains("takes no arguments"),
            "{refused}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    fn scratch(name: &str) -> PathBuf {
        // Hidden folders are refused, so the scratch folder must not be under one even when
        // TMPDIR points into ~/.cache.
        let base = std::env::temp_dir();
        let base = if base.components().any(|c| matches!(c, std::path::Component::Normal(n) if n.to_string_lossy().starts_with('.'))) {
            PathBuf::from("/tmp")
        } else {
            base
        };
        let root = base.join(format!("opendraw-export-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn each_export_gets_its_own_file() {
        let dir = scratch("own-file");
        let first = export_file(&dir, "drawing", "png");
        fs::write(&first, b"one").unwrap();
        let page = export_file(&dir, "page", "png");
        fs::write(&page, b"two").unwrap();
        let second = export_file(&dir, "drawing", "png");
        assert_ne!(first, second);
        assert_ne!(first, page);
        assert!(first.extension().is_some_and(|e| e == "png"));
        assert!(
            first
                .file_name()
                .unwrap()
                .to_string_lossy()
                .contains("drawing")
        );
        assert!(page.file_name().unwrap().to_string_lossy().contains("page"));
        assert_eq!(first.parent(), Some(dir.as_path()));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_names_cannot_escape_the_folder() {
        let dir = scratch("names");
        let path = export_file(&dir, "../../x y", "svg");
        assert_eq!(path.parent(), Some(dir.as_path()));
        assert!(
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .ends_with(".svg")
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
