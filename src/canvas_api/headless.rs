//! Persistent editable drawings for the independent headless MCP service.
use super::{Job, Service, private_dir, read_job, valid_id, write_job};
use crate::canvas_api::{
    self, Draft, ExportFormat, ExportRequest, Host, ImageSource, LookRequest, Mode, Profile,
    ToolResult,
    args::{Object, Problems},
    colour, geometry, live, look, plan, project, render, script,
};
use crate::export::spec;
use crate::scene::{Document, Stage};
use base64::{Engine as _, engine::general_purpose::STANDARD};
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
    /// Digest of the self-contained baseline saved independently of editor caches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    baseline_sha256: Option<String>,
}

impl Stored {
    fn draft(self, assets: PathBuf, cache: PathBuf) -> Draft {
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
        d.assets.push(cache);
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
            baseline_sha256: None,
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
    // A drawing kept in a project is checked again on every use, not only when it is made.
    match project::read(&canonical) {
        Err(e) => return Err(format!("The drawing's project location is unreadable: {e}")),
        Ok(Some(location)) => project::verify(&location)?,
        Ok(None) => {}
    }
    Ok(canonical)
}
/// The legacy sidecar folder beside the editable file (`<name>.assets`). Only read: older drawings
/// keep their images there until their next save embeds them. Nothing new is ever written to it, so a
/// project folder never gains one.
fn asset_dir(dir: &Path) -> PathBuf {
    crate::assets::folder_for(&document_path(dir))
}
/// The location a job folder records, if it has one. Only a folder that passed `dir` reaches here.
fn location(dir: &Path) -> Option<project::Location> {
    project::read(dir).ok().flatten()
}
/// The editable file: in the project when the job has a location, else in the job folder.
fn document_path(dir: &Path) -> PathBuf {
    location(dir).map_or_else(|| dir.join("drawing.rune-canvas.json"), |l| l.document())
}
/// Where a job's exports go: the project's export folder, else the job folder.
fn export_dir(dir: &Path) -> PathBuf {
    location(dir).map_or_else(|| dir.to_path_buf(), |l| l.exports())
}
/// The host a drawing's own calls render with. New images go to the job's private cache, never
/// beside a project's file. A project drawing's folder of drawings is readable for `place`, so an
/// export can be placed back on its drawing.
fn drawing_host(dir: &Path, assets: &[PathBuf]) -> render::LocalHost {
    let mut host = render::LocalHost::new(dir.to_path_buf(), embedded_cache(dir), assets);
    host.project = location(dir).map(|l| l.drawings());
    host
}
fn embedded_cache(dir: &Path) -> PathBuf {
    dir.join(".headless-embedded-assets")
}
fn checksum(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn read_stored(dir: &Path) -> Result<Option<Stored>, String> {
    let path = dir.join("canvas.json");
    let Some(data) = crate::persistence::read_regular_bounded(&path, 64_000_000)? else {
        return Ok(None);
    };
    let stored: Stored = serde_json::from_slice(&data)
        .map_err(|_| "Invalid drawing record; both files have been preserved")?;
    stored.document.validate()?;
    Ok(Some(stored))
}

#[derive(Debug)]
enum LoadError {
    General(String),
    Conflict {
        id: String,
        revision: u64,
        digest: Option<String>,
        reason: String,
    },
}

impl From<String> for LoadError {
    fn from(value: String) -> Self {
        Self::General(value)
    }
}
impl From<&str> for LoadError {
    fn from(value: &str) -> Self {
        Self::General(value.into())
    }
}
impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::General(message) => f.write_str(message),
            Self::Conflict {
                id,
                revision,
                digest,
                reason,
            } => write!(
                f,
                "Drawing conflict at recorded revision {revision}: {reason}. The editable file and record have not been overwritten. Preserve the job folder and review the current file. After the owner confirms that exact file, call canvas_open with id {id}, accept_external:true, revision:{revision}, and external_digest from this conflict ({}). This does not merge changes.",
                digest
                    .as_deref()
                    .unwrap_or("unavailable; repair or save a copy first")
            ),
        }
    }
}
impl LoadError {
    fn to_mcp(&self) -> Value {
        let mut result = ToolResult::error(self.to_string());
        if let Self::Conflict {
            id,
            revision,
            digest,
            ..
        } = self
        {
            result.value["id"] = json!(id);
            result.value["recorded_revision"] = json!(revision);
            result.value["external_digest"] = json!(digest);
        }
        result.to_mcp()
    }
}
fn conflict(id: &str, revision: u64, reason: &str, bytes: Option<&[u8]>) -> LoadError {
    LoadError::Conflict {
        id: id.into(),
        revision,
        digest: bytes.map(checksum),
        reason: reason.into(),
    }
}

fn legacy_revision(bytes: &[u8]) -> u64 {
    let digest = Sha256::digest(bytes);
    u64::from_be_bytes(digest[..8].try_into().unwrap()) & ((1u64 << 52) - 1)
}

fn is_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn baseline_path(dir: &Path, revision: u64, artifact_hash: &str) -> Result<PathBuf, String> {
    if !is_digest(artifact_hash) {
        return Err("Invalid baseline identifier".into());
    }
    Ok(dir.join(format!(
        "baseline-{revision}-{artifact_hash}.rune-canvas.json"
    )))
}

/// A durable standalone copy of the recorded scene and *all* its images. The immutable name
/// includes the artifact digest, so a failed approval of A never blocks a subsequent review of B.
fn write_baseline(
    dir: &Path,
    revision: u64,
    artifact_hash: &str,
    document: &Document,
    folders: &[PathBuf],
) -> Result<(PathBuf, String), String> {
    let path = baseline_path(dir, revision, artifact_hash)?;
    let mut baseline = document.clone();
    baseline.embed_assets = true;
    let baseline = crate::persistence::embedded(&baseline, folders)?;
    let expected = crate::persistence::checked_bytes(&path, &baseline)?;
    match crate::persistence::read_headless_bytes(&path)? {
        Some(existing) if existing == expected => {}
        Some(_) => return Err("An existing baseline differs; nothing was overwritten".into()),
        None => match crate::persistence::create_new(&path, &baseline)? {
            Some(written) if written == expected => {}
            Some(_) => {
                return Err(
                    "Baseline serialization changed; the existing files were preserved".into(),
                );
            }
            None => {
                let existing = crate::persistence::read_headless_bytes(&path)?
                    .ok_or("The baseline disappeared; nothing was overwritten")?;
                if existing != expected {
                    return Err("An existing baseline differs; nothing was overwritten".into());
                }
            }
        },
    }
    crate::persistence::sync_recovery_directory(dir)?;
    Ok((path, checksum(&expected)))
}

/// Find and validate the recorded baseline. Pre-upgrade records had no baseline digest; if one
/// was migrated while the editable file still matched, it is accepted only after checking the
/// whole scene. A v2/v3 migration can leave more than one name for the same recorded scene, so
/// every candidate is checked and an unambiguous content match is used rather than guessing.
fn read_baseline(dir: &Path, stored: &Stored) -> Result<(PathBuf, Vec<u8>), String> {
    let mut candidates = if let Some(hash) = &stored.artifact_sha256 {
        vec![baseline_path(dir, stored.revision, hash)?]
    } else {
        let prefix = format!("baseline-{}-", stored.revision);
        let mut candidates = Vec::new();
        for (index, entry) in fs::read_dir(dir).map_err(|e| e.to_string())?.enumerate() {
            if index >= 10_000 {
                return Err("Too many job files to identify a baseline safely".into());
            }
            let entry = entry.map_err(|e| e.to_string())?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some(digest) = name
                .strip_prefix(&prefix)
                .and_then(|s| s.strip_suffix(".rune-canvas.json"))
                && is_digest(digest)
            {
                candidates.push(entry.path());
            }
        }
        if candidates.is_empty() {
            return Err(
                "The pre-upgrade baseline is missing; keep the job folder and recover manually"
                    .into(),
            );
        }
        candidates.sort();
        candidates
    };
    let mut found = Vec::new();
    let mut first_error = None;
    for path in candidates.drain(..) {
        match read_baseline_file(dir, &path, stored) {
            Ok(value) => found.push(value),
            Err(error) => {
                first_error.get_or_insert(error);
            }
        }
    }
    match found.len() {
        1 => Ok(found.remove(0)),
        0 => Err(first_error.unwrap_or_else(|| {
            "The pre-upgrade baseline is missing or ambiguous; keep the job folder and recover manually".into()
        })),
        _ => {
            // Every returned candidate was checked against the recorded scene. Multiple names
            // arise only from v2/v3 migration copies; choose deterministically, never by mtime.
            found.sort_by(|a, b| a.0.cmp(&b.0));
            Ok(found.remove(0))
        }
    }
}

/// The feature tags a document's content needs. Saves write them into the file, so a record that
/// describes the same content must name them too. Derived from the content, never from a file.
fn with_required_features(document: &mut Document) {
    let required = crate::scene::required_features(document);
    document.requires.extend(required);
}

/// Brings a recorded document to the form its file is written in, before it is compared with a
/// file. Records written before the tags were stored still load, and a real edit still differs.
fn normalise_recorded(document: &mut Document) {
    with_required_features(document);
    crate::scene::retire_default_fills(document);
}

fn read_baseline_file(
    dir: &Path,
    path: &Path,
    stored: &Stored,
) -> Result<(PathBuf, Vec<u8>), String> {
    let bytes = crate::persistence::read_headless_bytes(path)?.ok_or(
        "The self-contained baseline is missing; keep the job folder and recover manually",
    )?;
    if stored
        .baseline_sha256
        .as_ref()
        .is_some_and(|expected| checksum(&bytes) != *expected)
    {
        return Err("The self-contained baseline was changed; keep it and recover manually".into());
    }
    let mut document =
        crate::persistence::checked_external_bytes(path, &bytes, &embedded_cache(dir))?;
    if !document.embed_assets {
        return Err("The recorded baseline does not embed its images".into());
    }
    document.embed_assets = stored.document.embed_assets;
    let mut recorded = stored.document.clone();
    normalise_recorded(&mut recorded);
    if document != recorded {
        return Err("The baseline does not match the recorded drawing; recover manually".into());
    }
    Ok((path.to_path_buf(), bytes))
}

fn pending_backups(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut backups = Vec::new();
    for (index, entry) in fs::read_dir(dir).map_err(|e| e.to_string())?.enumerate() {
        if index >= 10_000 {
            return Err("Too many job files to check for interrupted saves".into());
        }
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(id) = name
            .strip_prefix("drawing-before-save-")
            .and_then(|s| s.strip_suffix(".rune-canvas.json"))
            && id.len() == 32
            && id.bytes().all(|b| b.is_ascii_hexdigit())
        {
            backups.push(entry.path());
        }
    }
    Ok(backups)
}

#[derive(Serialize, Deserialize)]
struct Review {
    revision: u64,
    looks: u32,
    strokes_since_look: u32,
}

/// Caller holds the document lock. A mismatch is never silently reconciled.
fn load(s: &Service, id: &str) -> Result<(Draft, Job, PathBuf, Vec<u8>), LoadError> {
    let dir = dir(s, id)?;
    let job = read_job(s, id)?;
    let path = document_path(&dir);
    let (stored, bytes) = if let Some(mut stored) = read_stored(&dir).map_err(|e| format!("{e}. Open the editable file in the editor and Save As; keep the entire job folder for recovery."))? {
        // The file carries the feature tags its content needs. A record written before they were
        // stored names none, so add them before anything is reconstructed or compared.
        with_required_features(&mut stored.document);
        let bytes = crate::persistence::read_headless_bytes(&path)
            .map_err(|e| conflict(id, stored.revision, &e, None))?
            .ok_or_else(|| conflict(id, stored.revision, "the editable file is missing", None))?;
        let actual = checksum(&bytes);
        // A legacy record has no digest. Parse and materialise the actual file before
        // reconstructing its bytes: the shared image cache may already be pruned, but the file
        // itself still carries the images its record references.
        let legacy_file = if stored.artifact_sha256.is_none() {
            Some(
                crate::persistence::checked_external_bytes(
                    &path,
                    &bytes,
                    &embedded_cache(&dir),
                )
                .map_err(|e| {
                    conflict(
                        id,
                        stored.revision,
                        &format!("invalid editable file: {e}"),
                        Some(&bytes),
                    )
                })?,
            )
        } else {
            None
        };
        let matches = match &stored.artifact_sha256 {
            Some(hash) => *hash == actual,
            // Legacy records did not keep a digest. Reconstruct exactly what their save wrote;
            // if it cannot be reconstructed, refuse rather than guessing which copy is newer.
            None => {
                let mut document = crate::persistence::embedded(
                    &stored.document,
                    &[
                        embedded_cache(&dir),
                        asset_dir(&dir),
                        crate::assets::embedded_folder(),
                    ],
                )
                .map_err(|e| conflict(id, stored.revision, &e, Some(&bytes)))?;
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
                Some(&bytes),
            ));
        }
        // Check the legacy bytes first, then apply the same load migration to both copies.
        normalise_recorded(&mut stored.document);
        // A valid but damaged or independently edited record must not be trusted merely because
        // its stored digest still names the file. Compare the actual document as well.
        let file_doc = match legacy_file {
            Some(document) => document,
            None => crate::persistence::checked_external_bytes(
                &path,
                &bytes,
                &embedded_cache(&dir),
            )
            .map_err(|e| {
                conflict(
                    id,
                    stored.revision,
                    &format!("invalid editable file: {e}"),
                    Some(&bytes),
                )
            })?,
        };
        if file_doc != stored.document {
            return Err(conflict(
                id,
                stored.revision,
                "the document and revision record disagree",
                Some(&bytes),
            ));
        }
        let folders = [embedded_cache(&dir), asset_dir(&dir), crate::assets::embedded_folder()];
        if stored.baseline_sha256.is_some() {
            read_baseline(&dir, &stored).map_err(|e| conflict(id, stored.revision, &e, Some(&bytes)))?;
        } else {
            // Migrate old records while their editable file still matches, without rewriting either.
            write_baseline(&dir, stored.revision, &actual, &file_doc, &folders)
                .map_err(|e| conflict(id, stored.revision, &e, Some(&bytes)))?;
        }
        (stored, bytes)
    } else {
        if job.document.is_none() {
            return Err("The drawing is not ready yet".into());
        }
        // A legacy job has no trusted digest. Refuse damaged or missing assets rather than
        // loading it permissively and later rewriting a stripped or incomplete document.
        let bytes = crate::persistence::read_headless_bytes(&path)?
            .ok_or("The editable drawing is missing")?;
        let revision = legacy_revision(&bytes);
        let pending = pending_backups(&dir)?;
        if !pending.is_empty() {
            return Err(conflict(id, revision, "a recordless legacy save was interrupted; preserve and review drawing-before-save-* backups before deciding", Some(&bytes)));
        }
        let document = crate::persistence::checked_external_bytes(&path, &bytes, &embedded_cache(&dir))?;
        // Old create_drawing jobs have no record. Tie their first revision to the exact file,
        // so an external edit between a read and the first mutation makes that revision stale.
        let folders = [embedded_cache(&dir), asset_dir(&dir), crate::assets::embedded_folder()];
        write_baseline(&dir, revision, &checksum(&bytes), &document, &folders)?;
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
                baseline_sha256: None,
            },
            bytes,
        )
    };
    stored.document.validate()?;
    // Complete or undo an interrupted script-sidecar write only after the drawing
    // and its record have been checked. The document lock is held by callers.
    recover_script_journal(&dir, stored.revision)?;
    let mut draft = stored.draft(asset_dir(&dir), embedded_cache(&dir));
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
/// survives our atomic replacement; Crtalo writers cooperate through the document lock.
fn preserve_before_save(path: &Path, dir: &Path, before: &[u8]) -> Result<PathBuf, String> {
    if !fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_file()) {
        return Err("The editable file is not a regular file; nothing was overwritten".into());
    }
    // The backup lives in the job folder, never beside a project's editable file.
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
    if crate::persistence::read_headless_bytes(path)?.as_deref() != Some(before) {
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
    let path = document_path(dir);
    let previous = read_stored(dir).ok().flatten();
    // Every drawing this service saves is one self-contained file: its images are embedded in it.
    // A drawing saved before this rule is written in the new form by its next save. The file and
    // the record name the same form, and a reload reads the embedded file back as this version.
    let mut current = draft.document.clone();
    current.embed_assets = true;
    current.version = crate::scene::VERSION;
    let document = crate::persistence::embedded(&current, &draft.assets)?;
    let bytes = crate::persistence::checked_bytes(&path, &document)?;
    let mut stored = Stored::from_draft(draft);
    stored.document = current.clone();
    // The file just written carries the tags this content needs; the record must say the same.
    with_required_features(&mut stored.document);
    let artifact_hash = checksum(&bytes);
    let (_, baseline_hash) =
        write_baseline(dir, draft.revision, &artifact_hash, &current, &draft.assets)?;
    stored.artifact_sha256 = Some(artifact_hash);
    stored.baseline_sha256 = Some(baseline_hash);
    let record = serde_json::to_vec(&stored).map_err(|e| e.to_string())?;
    let backup = if let Some(before) = before {
        if crate::persistence::read_headless_bytes(&path)?.as_deref() != Some(before) {
            return Err("The editable file changed during this call; nothing was overwritten. Retry after resolving the conflict.".into());
        }
        let backup = preserve_before_save(&path, dir, before)?;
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
            "Crtalo: previous-file backup remains at {}: {e}",
            backup.display()
        );
    }
    if let Some(previous) = previous {
        remove_old_baseline(dir, &previous, stored.revision);
    }
    Ok(())
}

/// Only remove a file whose content is bound by the previously committed record. Never delete an
/// unexpected, pre-upgrade, or externally changed file. A crash before here simply leaves a copy.
fn remove_old_baseline(dir: &Path, previous: &Stored, new_revision: u64) {
    if previous.revision == new_revision {
        return;
    }
    let (Some(artifact), Some(expected)) = (&previous.artifact_sha256, &previous.baseline_sha256)
    else {
        return;
    };
    let Ok(path) = baseline_path(dir, previous.revision, artifact) else {
        return;
    };
    if crate::persistence::read_headless_bytes(&path)
        .ok()
        .flatten()
        .is_some_and(|bytes| checksum(&bytes) == *expected)
    {
        let _ = fs::remove_file(path);
    }
}
/// Before a write: refused while a Crtalo window holds the drawing; otherwise this service leaves
/// its own record, so the window can see that an AI chat has been editing it. See file_lease.rs.
fn claim_for_writing(s: &Service, dir: &Path, label: &str) -> Result<(), String> {
    let path = document_path(dir);
    if let Some(record) = s.leases.current(&path)
        && record.holder == crate::file_lease::Holder::Window
        && record.pid != std::process::id()
    {
        return Err(format!(
            "This drawing is open in a Crtalo window ({}). Use canvas_open with live:true to draw in that window, or close it there first.",
            record.label
        ));
    }
    s.leases
        .record_activity(&path, crate::file_lease::Holder::Headless, label)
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
fn accept_external(
    s: &Service,
    id: &str,
    expected: u64,
    approved_digest: &str,
) -> Result<Value, LoadError> {
    let dir = dir(s, id)?;
    claim_for_writing(s, &dir, "")?;
    let mut job = read_job(s, id)?;
    if matches!(job.status.as_str(), "queued" | "running") {
        return Err("The drawing is busy; wait for its job to finish".into());
    }
    let path = document_path(&dir);
    let bytes =
        crate::persistence::read_headless_bytes(&path)?.ok_or("The editable file is missing")?;
    let actual_digest = checksum(&bytes);
    let previous = read_stored(&dir)?;
    let pending = if previous.is_none() {
        pending_backups(&dir)?
    } else {
        Vec::new()
    };
    if previous.is_none() && pending.is_empty() {
        return Err("There is no interrupted recordless save to reconcile".into());
    }
    let old_revision = previous
        .as_ref()
        .map_or_else(|| legacy_revision(&bytes), |s| s.revision);
    if expected != old_revision || approved_digest != actual_digest {
        return Err(conflict(
            id,
            old_revision,
            "the revision or editable file changed since review; obtain fresh owner approval",
            Some(&bytes),
        ));
    }
    let revision = old_revision
        .checked_add(1)
        .ok_or("Revision limit reached")?;
    let document =
        crate::persistence::checked_external_bytes(&path, &bytes, &embedded_cache(&dir))?;
    let folders = [
        embedded_cache(&dir),
        asset_dir(&dir),
        crate::assets::embedded_folder(),
    ];

    let (record_backup, document_backup) = if let Some(old) = &previous {
        let (_, baseline) = match read_baseline(&dir, old) {
            Ok(value) => value,
            Err(error) if old.baseline_sha256.is_none() => {
                // Records predating baseline snapshots may still be recoverable from their
                // content-addressed images. Never adopt when that reconstruction is incomplete.
                let mut copy = old.document.clone();
                copy.embed_assets = true;
                let copy = crate::persistence::embedded(&copy, &folders)
                    .map_err(|e| format!("Cannot recover the pre-upgrade baseline ({error}): {e}. Preserve the job folder"))?;
                let bytes = crate::persistence::checked_bytes(&path, &copy)?;
                (PathBuf::new(), bytes)
            }
            Err(error) => {
                return Err(format!("Cannot preserve the recorded baseline: {error}").into());
            }
        };
        let old_record =
            crate::persistence::read_regular_bounded(&dir.join("canvas.json"), 64_000_000)?
                .ok_or("The drawing record disappeared")?;
        let backup = dir.join(format!(
            "canvas-before-external-{}.json",
            Uuid::new_v4().simple()
        ));
        render::write_private(&backup, &old_record)?;
        let document_backup = dir.join(format!(
            "drawing-before-external-{}.rune-canvas.json",
            Uuid::new_v4().simple()
        ));
        render::write_private(&document_backup, &baseline)?;
        crate::persistence::sync_recovery_directory(&dir)?;
        (Some(backup), Some(document_backup))
    } else {
        (None, None)
    };

    let (_, baseline_sha256) = write_baseline(&dir, revision, &actual_digest, &document, &folders)?;
    let current = crate::persistence::read_headless_bytes(&path)?
        .ok_or("The editable file disappeared during recovery")?;
    if current != bytes {
        return Err(conflict(
            id,
            old_revision,
            "the editable file changed during recovery; obtain fresh owner approval",
            Some(&current),
        ));
    }
    let stored = previous
        .as_ref()
        .map(|old| Stored {
            document: document.clone(),
            revision,
            canvas: old.canvas,
            mode: old.mode.clone(),
            dark: old.dark,
            brief: old.brief.clone(),
            looks: 0,
            strokes_since_look: 0,
            stage: None,
            artifact_sha256: Some(actual_digest.clone()),
            baseline_sha256: Some(baseline_sha256.clone()),
        })
        .unwrap_or(Stored {
            document: document.clone(),
            revision,
            canvas: [0.0, 0.0, 1200.0, 800.0],
            mode: "draw".into(),
            dark: false,
            brief: String::new(),
            looks: 0,
            strokes_since_look: 0,
            stage: None,
            artifact_sha256: Some(actual_digest),
            baseline_sha256: Some(baseline_sha256),
        });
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
    crate::persistence::sync_recovery_directory(&dir)?;
    if let Some(old) = &previous {
        remove_old_baseline(&dir, old, revision);
    }
    Ok(
        json!({"id":id,"revision":revision,"title":stored.document.meta.title,"document_path":path,"canvas":geometry::report(stored.canvas),"accepted_external":true,"previous_record_backup":record_backup,"previous_document_backup":document_backup,"interrupted_backups":pending}),
    )
}

/// Runs one tool. `client` names the agent making the call (see `agents::holder_label`): a chat
/// that draws in a window is labelled with it.
pub(super) fn tool_as(s: &Service, name: &str, args: &Value, client: &str) -> Option<Value> {
    Some(match name {
        "canvas_open" => result(open(s, args, client)),
        "list" => result(list(s, args)),
        "stamps" => result(stamps(args, crate::stamps::dir())),
        "wait" => result(wait(s, args)),
        "open_in_editor" => result(open_editor(s, args)),
        "export" => result(export(s, args)),
        "import_copy" => result(import_copy(s, args)),
        "script" if script::enabled() => result(script_call(s, args)),
        "draw" | "fill" | "letter" | "shapes" | "look" | "revise" | "place" | "pins" | "scenes"
        | "callouts" | "finish" | "get_state" | "layout_align" | "tidy" | "diagram" | "picture"
        | "edit_content" | "timeline_edit" | "chart_edit" => result(drawing_call(s, name, args)),
        _ => return None,
    })
}

/// The tool entry for callers that do not say which agent they are (tests).
#[cfg(test)]
pub(super) fn tool(s: &Service, name: &str, args: &Value) -> Option<Value> {
    tool_as(s, name, args, &crate::agents::holder_label(None, None))
}

/// Crtalo's own folders and the job root: a project folder may not be inside any of them.
pub(super) fn private_folders(s: &Service) -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = crate::paths::private_folders(
        &crate::paths::PathEnv::current(),
        crate::paths::Platform::current(),
        &crate::paths::current(),
    )
    .into_iter()
    .map(|folder| fs::canonicalize(&folder).unwrap_or(folder))
    .collect();
    folders.push(s.root.as_ref().clone());
    folders
}

/// The id of the job that records this project file, or of a new job made for it. A new job has
/// no canvas record, so load makes its first baseline and never rewrites the file.
fn adopt(s: &Service, folder: &str, file: &str) -> Result<String, String> {
    let folder = project::check_folder(folder, &private_folders(s))?;
    let no_such = || format!("No such drawing in {}/.crtalo/drawings", folder.display());
    let drawings = folder.join(".crtalo").join("drawings");
    if !fs::symlink_metadata(&drawings).is_ok_and(|m| m.file_type().is_dir()) {
        return Err(no_such());
    }
    let name = file
        .strip_suffix(".rune-canvas.json")
        .unwrap_or(file)
        .to_owned();
    if !project::valid_name(&name) {
        return Err(format!(
            "{file} cannot be opened: rename it to use only lowercase letters, digits and '-', at most 64 characters"
        ));
    }
    let wanted = project::Location {
        folder: folder.clone(),
        name,
    };
    project::verify(&wanted)?;
    let document = wanted.document();
    match fs::symlink_metadata(&document) {
        Ok(metadata) if metadata.file_type().is_file() => {}
        Ok(_) => return Err(format!("{file} is not a regular file; nothing was changed")),
        Err(_) => return Err(no_such()),
    }
    for entry in fs::read_dir(s.root.as_ref())
        .map_err(|e| e.to_string())?
        .flatten()
        .take(10_000)
    {
        let id = entry.file_name().to_string_lossy().into_owned();
        if !valid_id(&id) {
            continue;
        }
        let Ok(job_dir) = dir(s, &id) else { continue };
        if project::read(&job_dir).ok().flatten().as_ref() == Some(&wanted) {
            return Ok(id);
        }
    }
    let id = Uuid::new_v4().simple().to_string();
    let job_dir = s.root.join(&id);
    private_dir(&job_dir)?;
    project::write(&job_dir, &wanted)?;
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
        document_path: Some(document.to_string_lossy().into_owned()),
        png_path: None,
        mp4_path: None,
    };
    write_job(s, &job)?;
    Ok(id)
}

const PRIVATE_WARNING: &str = "Saved in Crtalo's private folder. Pass folder (your working directory) to keep drawings and exports in <folder>/.crtalo/drawings.";

fn open(s: &Service, args: &Value, client: &str) -> Result<Value, Value> {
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
            ("scope", &[]),
            ("wait", &[]),
            ("window", &[]),
            ("accept_external", &[]),
            ("revision", &[]),
            ("external_digest", &[]),
            ("folder", &[]),
            ("file", &[]),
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
    let scope = a
        .get("scope")
        .and_then(|value| live::parse_scope(value, "scope", &mut p));
    let wait = a.flag("wait", &mut p).unwrap_or(false);
    let window = a.text("window", 128, &mut p);
    let accept = a.flag("accept_external", &mut p).unwrap_or(false);
    let expected = a.integer("revision", 0..=u64::MAX - 1, &mut p);
    let external_digest = a.text("external_digest", 64, &mut p);
    let folder = a.text("folder", 4096, &mut p);
    let file = a.text("file", 255, &mut p);
    if folder.is_some() && id.is_some() {
        p.add(
            "folder",
            "folder is only used for a new drawing (or with file); the drawing already has its place",
        );
    }
    if folder.is_some() && is_live {
        p.add("folder", "not used with live:true");
    }
    if file.is_some() && folder.is_none() {
        p.add("file", "requires folder");
    }
    if file.is_some() && (id.is_some() || is_live) {
        p.add(
            "file",
            "only used with folder for a new drawing; it cannot go with id or live:true",
        );
    }
    if let Some(name) = &file
        && !project::valid_file(name)
    {
        p.add(
            "file",
            "expected a plain file name ending .rune-canvas.json, with no folders and no leading dot",
        );
    }
    if id.is_some() && is_live {
        p.add("id", "choose a saved id or live:true, not both");
    }
    if !is_live && a.has("scope") {
        p.add("scope", "only used with live:true");
    }
    if !is_live && a.has("wait") {
        p.add("wait", "only used with live:true");
    }
    if accept
        && (id.is_none()
            || is_live
            || expected.is_none()
            || external_digest.as_deref().is_none_or(|d| !is_digest(d)))
    {
        p.add(
            "accept_external",
            "requires a saved id, recorded revision and exact external_digest from the reviewed conflict",
        );
    }
    if !accept && expected.is_some() {
        p.add("revision", "only used with accept_external:true");
    }
    if !accept && external_digest.is_some() {
        p.add("external_digest", "only used with accept_external:true");
    }
    checked(p)?;
    if is_live {
        let windows = live::windows(&s.live_directory);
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
        let opened = live::open(&selected, client, &brief, mode.name(), scope.as_ref(), wait)
            .map_err(failure)?;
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
    // A project file is adopted by the job that records it, or by a new job for it.
    let id = match (id, file.as_deref()) {
        (None, Some(name)) => {
            Some(adopt(s, folder.as_deref().unwrap_or_default(), name).map_err(failure)?)
        }
        (id, _) => id,
    };
    if let Some(id) = id {
        let dir = dir(s, &id).map_err(failure)?;
        let _file_lock =
            crate::persistence::lock_document(&document_path(&dir)).map_err(failure)?;
        if accept {
            return Ok(ToolResult::ok(
                accept_external(
                    s,
                    &id,
                    expected.unwrap(),
                    external_digest.as_deref().unwrap(),
                )
                .map_err(|e| e.to_mcp())?,
            )
            .to_mcp());
        }
        let (mut draft, job, dir, before) = load(s, &id).map_err(|e| e.to_mcp())?;
        if matches!(job.status.as_str(), "queued" | "running") {
            return Err(failure("The drawing is still being prepared"));
        }
        // A mode given on reopen is the drawing's mode from now on, as it is for a new drawing.
        // Without one the saved mode stands. Only the record changes; the revision does not.
        let mode_changed = a.has("mode") && draft.mode != mode;
        // A size given on reopen resizes the page from its top left, as it would have been made;
        // what is already drawn does not move.
        let page = [draft.canvas[0], draft.canvas[1], size[0], size[1]];
        let resized = a.has("size") && draft.canvas != page;
        // A paper given on reopen is the drawing's paper from now on, as size and mode are.
        let repapered = a.has("paper") && paper.is_some() && draft.document.meta.paper != paper;
        if mode_changed || resized || repapered {
            claim_for_writing(s, &dir, &draft.document.meta.title).map_err(failure)?;
            if mode_changed {
                draft.mode = mode;
            }
            if repapered {
                draft.document.meta.paper = paper.clone();
                draft.paper = paper.clone();
            }
            draft.canvas = page;
            save(&draft, &dir, Some(&before)).map_err(failure)?;
        }
        let mut reply = json!({"id":id,"revision":draft.revision,"title":draft.document.meta.title,"mode":draft.mode.name(),"document_path":document_path(&dir),"canvas":geometry::report(draft.canvas)});
        if let Some(location) = location(&dir) {
            reply["folder"] = json!(location.folder);
        }
        if resized {
            reply["resized"] = json!(true);
        }
        return Ok(ToolResult::ok(reply).to_mcp());
    }
    let id = Uuid::new_v4().simple().to_string();
    // A project drawing names its file from the title before anything is written.
    let project_location = match folder.as_deref() {
        Some(requested) => {
            let folder = project::check_folder(requested, &private_folders(s)).map_err(failure)?;
            project::prepare(&folder).map_err(failure)?;
            let drawings = project::Location {
                folder: folder.clone(),
                name: String::new(),
            }
            .drawings();
            let name = project::claim_name(&drawings, &title);
            Some(project::Location { folder, name })
        }
        None => None,
    };
    let dir = s.root.join(&id);
    private_dir(&dir).map_err(failure)?;
    if let Some(location) = &project_location {
        project::write(&dir, location).map_err(failure)?;
    }
    let mut doc = Document {
        embed_assets: true,
        ..Document::default()
    };
    doc.meta.title = title;
    doc.meta.paper = paper;
    let mut draft = Draft::new(doc, 0, Profile::Headless, mode);
    draft.canvas = [0.0, 0.0, size[0], size[1]];
    draft.dark = theme;
    draft.paper = draft.document.meta.paper.clone();
    draft.brief = brief;
    draft.assets.push(embedded_cache(&dir));
    let _file_lock = crate::persistence::lock_document(&document_path(&dir)).map_err(failure)?;
    save(&draft, &dir, None).map_err(failure)?;
    let path = document_path(&dir);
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
    let mut reply = json!({"id":id,"revision":0,"title":draft.document.meta.title,"canvas":draft.canvas,"document_path":path});
    match &project_location {
        Some(location) => reply["folder"] = json!(location.folder),
        None => reply["warnings"] = json!([PRIVATE_WARNING]),
    }
    Ok(ToolResult::ok(reply).to_mcp())
}

/// Makes a new drawing from a COPY of a drawing file in the import folder the operator allowed
/// (see canvas_api/copy_import.rs). The original is read and never changed; the copy is a job of
/// its own, with no link to the original, so later edits never reach the file.
fn import_copy(s: &Service, args: &Value) -> Result<Value, Value> {
    let mut p = Problems::default();
    let a = Object::read(args, "", &[("path", &[])], &mut p);
    let requested = a.text("path", 4096, &mut p);
    checked(p)?;
    let Some(requested) = requested else {
        return Err(failure("path is required"));
    };
    let Some(root) = s.import_root.as_ref() else {
        return Err(failure(
            "Importing a copy is off. Start the service with --import-root <folder> to allow one folder.",
        ));
    };
    let _guard = s
        .canvas_lock
        .lock()
        .map_err(|_| failure("Drawing unavailable"))?;
    let source = canvas_api::copy_import::locate(root, &requested).map_err(failure)?;
    let bytes = canvas_api::copy_import::read_file(&source).map_err(failure)?;
    let folder = crate::assets::folder_for(&source);
    let plan = canvas_api::copy_import::plan(&bytes, &folder).map_err(failure)?;
    let id = Uuid::new_v4().simple().to_string();
    let dir = s.root.join(&id);
    private_dir(&dir).map_err(failure)?;
    match write_copy(s, &id, &dir, plan) {
        Ok(value) => Ok(ToolResult::ok(value).to_mcp()),
        Err(e) => {
            // This folder was made for this copy alone, so removing it touches nothing else.
            let _ = fs::remove_dir_all(&dir);
            Err(failure(e))
        }
    }
}

/// Stores the checked images and writes the copy as a finished job in its own folder.
fn write_copy(
    s: &Service,
    id: &str,
    dir: &Path,
    plan: canvas_api::copy_import::Plan,
) -> Result<Value, String> {
    let folder = embedded_cache(dir);
    for (name, bytes) in &plan.images {
        crate::assets::keep_embedded(&folder, name, bytes)?;
    }
    let images = plan.images.len();
    // A copy is self-contained from the start: its images are embedded in the file it writes.
    let mut document = plan.document;
    document.embed_assets = true;
    let mut draft = Draft::new(document, 0, Profile::Headless, Mode::Draw);
    draft.canvas = [0.0, 0.0, 1200.0, 800.0];
    draft.paper = draft.document.meta.paper.clone();
    draft.assets.push(folder);
    save(&draft, dir, None)?;
    let path = document_path(dir);
    let job = Job {
        id: id.to_owned(),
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
    write_job(s, &job)?;
    Ok(
        json!({"id":id,"revision":0,"title":draft.document.meta.title,"canvas":geometry::report(draft.canvas),"document_path":path,"source":"copy","elements":draft.document.elements.len(),"images":images}),
    )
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
/// Saves a changed draft and marks its job succeeded, the one save path for edits. Caller holds the document lock.
fn commit(
    s: &Service,
    dir: &Path,
    job: &mut Job,
    draft: &Draft,
    before: &[u8],
) -> Result<(), Value> {
    claim_for_writing(s, dir, &draft.document.meta.title).map_err(failure)?;
    job.png = None;
    job.png_path = None;
    job.mp4 = None;
    job.mp4_path = None;
    job.gif = None;
    job.gif_path = None;
    job.status = "succeeded".into();
    job.stage = "ready".into();
    job.error = None;
    write_job(s, job).map_err(failure)?;
    save(draft, dir, Some(before)).map_err(failure)?;
    Ok(())
}

/// Records the review a look leaves beside the drawing.
fn write_review(dir: &Path, draft: &Draft) -> Result<(), Value> {
    let review = Review {
        revision: draft.revision,
        looks: draft.looks,
        strokes_since_look: draft.strokes_since_look,
    };
    let bytes = serde_json::to_vec(&review).map_err(|e| failure(e.to_string()))?;
    crate::persistence::atomic_write(&dir.join("review.json"), &bytes).map_err(failure)?;
    Ok(())
}

/// Keeps a PNG picture as the drawing's preview and points its job at it.
fn write_preview(
    s: &Service,
    dir: &Path,
    id: &str,
    job: &mut Job,
    picture: &crate::canvas_api::Picture,
) -> Result<(), Value> {
    let path = dir.join("preview.png");
    render::replace_private(&path, &picture.bytes).map_err(failure)?;
    job.png = Some(format!("/v1/jobs/{id}/files/preview.png"));
    job.png_path = Some(path.to_string_lossy().into_owned());
    write_job(s, job).map_err(failure)?;
    Ok(())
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
            | "scenes"
            | "callouts"
            | "layout_align"
            | "tidy"
            | "diagram"
            | "picture"
            | "edit_content"
            | "timeline_edit"
            | "chart_edit"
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

/// The `script` tool: one program, one transaction, one save. Off unless CRTALO_SCRIPT is on (docs/next/script-tool.md).
fn script_call(s: &Service, args: &Value) -> Result<Value, Value> {
    let (id, rest) = split_id(args)?;
    let window = s
        .live
        .lock()
        .map_err(|_| failure("Live canvas unavailable"))?
        .get(&id)
        .cloned();
    if window.is_some() {
        return Err(failure(
            "script works on headless drawings; this one is open in a window, so use the normal tools",
        ));
    }
    if rest.get("revision").is_none_or(Value::is_null) {
        return Err(failure(
            "revision is required for edits; use the revision returned by canvas_open or the last edit",
        ));
    }
    // A fresh session drops the top-level declarations kept from earlier runs.
    // A failing run keeps what it did before the error unless it asks to be all or nothing.
    let keep = match rest.get("on_error") {
        None | Some(Value::Null) => true,
        Some(Value::String(mode)) if mode == "keep" => true,
        Some(Value::String(mode)) if mode == "rollback" => false,
        Some(_) => return Err(failure("on_error must be keep or rollback")),
    };
    let reset = match rest.get("reset") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(on)) => *on,
        Some(_) => return Err(failure("reset must be true or false")),
    };
    // Granular clears, saved with this run's checkpoint: "memory" empties the saved memory,
    // "library" drops the saved library, "declarations" starts a fresh session (as reset).
    // A rolled-back failure leaves all three untouched, like the drawing itself.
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
    let clear_memory = clear.iter().any(|c| c == "memory");
    let clear_library = clear.iter().any(|c| c == "library");
    let clear_declarations = clear.iter().any(|c| c == "declarations");
    // A library given here replaces the drawing's; "" clears it. With a library, code may be left out.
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
    // Code may be left out when a library is given or when the call only clears saved state.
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
    // No global canvas lock here: the per-document file lock below serializes this drawing
    // against every other call on it (they take the same lock), while scripts on other
    // drawings run in parallel on the TS worker pool. Same-key serialization on top of
    // that is the engine pool's per-key lock.
    let dir = dir(s, &id).map_err(failure)?;
    let _file_lock = crate::persistence::lock_document(&document_path(&dir)).map_err(failure)?;
    let (mut draft, mut job, dir, before) = load(s, &id).map_err(|e| e.to_mcp())?;
    if matches!(job.status.as_str(), "queued" | "running") {
        return Err(failure("The drawing is busy; wait for its job to finish"));
    }
    let expected = rest["revision"].clone();
    if expected
        .as_u64()
        .or_else(|| expected.as_str().and_then(|v| v.parse::<u64>().ok()))
        != Some(draft.revision)
    {
        return Err(failure(format!(
            "The drawing is at revision {}, not {expected}: it changed since you last saw it. Look again, then repeat the call with the new revision.",
            draft.revision
        )));
    }
    let revision = draft.revision;
    let mut host = drawing_host(&dir, &draft.assets);
    host.files = true;
    let saved = script_context(&dir).map_err(failure)?;
    // The context carries the saved state as loaded; the clear flags tell the engine to
    // start from the cleared piece. The journal's before checkpoint stays the loaded
    // state, so a rollback or a crash restores exactly what was there before this call.
    let context = script::Context {
        library: library.clone().unwrap_or_else(|| saved.library.clone()),
        memory: saved.memory.clone(),
        session: saved.session.clone(),
        reset,
        library_given: library.is_some() || clear_library,
        key: id.clone(),
        keep,
        clear_memory,
        clear_library,
        clear_declarations,
    };
    // A failed run has put the draft back, unless it kept what it did (on_error "keep"); then that is saved.
    let outcome = script::run_in(&mut draft, code, &context, &mut host);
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
        let journal = ScriptJournal {
            before_revision: revision,
            after_revision: draft.revision,
            before: ScriptCheckpoint::from_context(&saved),
            after: ScriptCheckpoint::from_context(&next),
        };
        let bytes = serde_json::to_vec(&journal).map_err(|e| failure(e.to_string()))?;
        crate::persistence::atomic_write(&dir.join(SCRIPT_JOURNAL), &bytes).map_err(failure)?;
        if revision != draft.revision {
            commit(s, &dir, &mut job, &draft, &before)?;
        }
        recover_script_journal(&dir, draft.revision).map_err(failure)?;
        if !outcome.pictures.is_empty() {
            write_review(&dir, &draft)?;
        }
        if let Some(picture) = outcome.pictures.last()
            && picture.mime == "image/png"
        {
            write_preview(s, &dir, &id, &mut job, picture)?;
        }
    }
    let mut answer = script::tool_result(&outcome, draft.revision);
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
            library.unwrap_or(saved.library)
        };
        if !kept.is_empty() {
            answer.value["library_lines"] = json!(kept.lines().count());
        }
        if !outcome.memory.is_empty() {
            let keys: Vec<&String> = outcome.memory.keys().take(100).collect();
            answer.value["memory_keys"] = json!(keys);
        }
    }
    Ok(answer.to_mcp())
}

/// Where a drawing keeps its script library and memory, beside its record.
const SCRIPT_LIBRARY: &str = "script-library.js";
const SCRIPT_MEMORY: &str = "script-memory.json";
/// The TypeScript engine's session, raw bytes; written on success or a kept checkpoint.
const SCRIPT_SESSION: &str = "script-session.bin";
const SCRIPT_JOURNAL: &str = "script-transaction.json";
/// The most a session may be when it is read back.
const SESSION_LIMIT: u64 = 64 << 20;

#[derive(Serialize, Deserialize)]
struct ScriptCheckpoint {
    library: String,
    memory: serde_json::Map<String, Value>,
    session: Option<String>,
}

impl ScriptCheckpoint {
    fn from_context(context: &script::Context) -> Self {
        Self {
            library: context.library.clone(),
            memory: context.memory.clone(),
            session: context.session.as_ref().map(|bytes| STANDARD.encode(bytes)),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct ScriptJournal {
    before_revision: u64,
    after_revision: u64,
    before: ScriptCheckpoint,
    after: ScriptCheckpoint,
}

/// Recover a transaction idempotently; keep the journal if any write fails.
fn recover_script_journal(dir: &Path, revision: u64) -> Result<(), String> {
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
    let chosen = if revision == journal.after_revision {
        &journal.after
    } else if revision == journal.before_revision {
        &journal.before
    } else {
        return Err(format!(
            "Script transaction does not match drawing revision {revision}; preserve {} for recovery",
            path.display()
        ));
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
    fs::remove_file(&path)
        .map_err(|e| format!("Cannot clear script transaction {}: {e}", path.display()))?;
    crate::persistence::sync_recovery_directory(dir)?;
    Ok(())
}

/// The library and memory a drawing kept from earlier scripts; empty when none.
fn script_context(dir: &Path) -> Result<script::Context, String> {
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
        ..script::Context::default()
    })
}

fn list(s: &Service, args: &Value) -> Result<Value, Value> {
    let mut p = Problems::default();
    let a = Object::read(
        args,
        "",
        &[("query", &[]), ("limit", &[]), ("folder", &[])],
        &mut p,
    );
    let query = a
        .text("query", 500, &mut p)
        .unwrap_or_default()
        .to_lowercase();
    let limit = a.integer("limit", 1..=200, &mut p).unwrap_or(50) as usize;
    let folder = a.text("folder", 4096, &mut p);
    checked(p)?;
    let folder = match folder {
        Some(requested) => {
            Some(project::check_folder(&requested, &private_folders(s)).map_err(failure)?)
        }
        None => None,
    };
    // Files in the folder that no job records yet; offered so that they can be opened.
    let mut recorded = std::collections::HashSet::new();
    let mut drawings = Vec::new();
    if let Ok(entries) = fs::read_dir(s.root.as_ref()) {
        for entry in entries.flatten().take(10_000) {
            let id = entry.file_name().to_string_lossy().into_owned();
            if !valid_id(&id) {
                continue;
            }
            let Ok(dir) = dir(s, &id) else { continue };
            let place = location(&dir);
            if let Some(wanted) = &folder {
                match &place {
                    Some(location) if location.folder == *wanted => {
                        recorded.insert(format!("{}.rune-canvas.json", location.name));
                    }
                    _ => continue,
                }
            }
            let Ok(_file_lock) = crate::persistence::lock_document(&document_path(&dir)) else {
                continue;
            };
            let modified = fs::metadata(document_path(&dir))
                .and_then(|m| m.modified())
                .ok();
            match load(s, &id) {
                Ok((draft, job, _, _))
                    if query.is_empty()
                        || draft.document.meta.title.to_lowercase().contains(&query) =>
                {
                    drawings.push((modified, placed(json!({"id":id,"title":draft.document.meta.title,"revision":draft.revision,"status":job.status}), &dir)));
                }
                Err(error @ LoadError::Conflict { .. }) => {
                    if let Ok(Some(stored)) = read_stored(&dir)
                        && (query.is_empty()
                            || stored.document.meta.title.to_lowercase().contains(&query))
                    {
                        drawings.push((modified, placed(json!({"id":id,"title":stored.document.meta.title,"revision":stored.revision,"status":"conflict","error":error.to_string()}), &dir)));
                    }
                }
                _ => {}
            }
        }
    }
    drawings.sort_by_key(|a| std::cmp::Reverse(a.0));
    let mut drawings: Vec<Value> = drawings.into_iter().take(limit).map(|(_, v)| v).collect();
    if let Some(folder) = &folder {
        drawings.extend(unopened_files(folder, &recorded));
    }
    let windows: Vec<Value> = live::windows(&s.live_directory)
        .into_iter()
        .map(|w| json!({"window":w.window,"title":w.title}))
        .collect();
    Ok(ToolResult::ok(json!({"drawings":drawings,"windows":windows})).to_mcp())
}

/// Adds the folder and document path of a drawing kept in a project; others are unchanged.
fn placed(mut entry: Value, dir: &Path) -> Value {
    if let Some(location) = location(dir) {
        entry["folder"] = json!(location.folder);
        entry["document_path"] = json!(location.document());
    }
    entry
}

/// The drawing files in a project's drawings folder that no job records, up to 1000 of them.
fn unopened_files(folder: &Path, recorded: &std::collections::HashSet<String>) -> Vec<Value> {
    let drawings = folder.join(".crtalo").join("drawings");
    if !fs::symlink_metadata(&drawings).is_ok_and(|m| m.file_type().is_dir()) {
        return Vec::new();
    }
    let mut files = Vec::new();
    for entry in fs::read_dir(&drawings)
        .into_iter()
        .flatten()
        .flatten()
        .take(10_000)
    {
        let file = entry.file_name().to_string_lossy().into_owned();
        if !project::valid_file(&file)
            || recorded.contains(&file)
            || !entry.file_type().is_ok_and(|t| t.is_file())
        {
            continue;
        }
        files.push(
            json!({"file":file,"status":"not opened","hint":"canvas_open with folder and file"}),
        );
        if files.len() == 1000 {
            break;
        }
    }
    files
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
    // After a PNG export the preview is that file; before one, the last look.
    let exported = job.png_path.as_deref().map(PathBuf::from).filter(|p| {
        p.extension().is_some_and(|e| e == "png")
            && p.file_name().is_some_and(|n| n != "preview.png")
    });
    let read = |path: &Path| {
        crate::persistence::read_regular_bounded(path, look::MAX_IMAGE_BYTES as u64)
            .ok()
            .flatten()
    };
    let bytes = exported
        .as_deref()
        .and_then(read)
        .or_else(|| read(&s.root.join(&id).join("preview.png")));
    if preview
        && job.png.is_some()
        && let Some(bytes) = bytes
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
    let _guard = s
        .canvas_lock
        .lock()
        .map_err(|_| failure("Drawing unavailable"))?;
    let dir = dir(s, &id).map_err(failure)?;
    let path = document_path(&dir);
    let _file_lock = crate::persistence::lock_document(&path).map_err(failure)?;
    crate::persistence::read_headless_bytes(&path)
        .map_err(failure)?
        .ok_or_else(|| failure("Drawing is not ready"))?;
    // A matching old drawing gains its baseline before an editor is launched. A conflict is
    // deliberately still openable, so its owner can inspect it and save a separate copy.
    let _ = load(s, &id);
    let child = Command::new(crate::process::this_program().map_err(|e| failure(e.to_string()))?)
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
    /// Where exports go: the project's export folder, or the job folder.
    exports: PathBuf,
    /// The project location of the drawing, when it has one.
    location: Option<project::Location>,
    /// The crop the export was asked for; it names the file.
    crop: String,
    /// The content scope, which names the file when it is not everything.
    scope: String,
    /// The ids the scope draws; empty when the scope is everything.
    only: Vec<String>,
}

impl ServiceHost {
    /// The new file for one export: in the project's export folder when the drawing has a location,
    /// else in the job folder. Never an existing file.
    fn export_path(&self, label: &str, extension: &str) -> PathBuf {
        match &self.location {
            Some(location) => project::export_file(&self.exports, &location.name, label, extension),
            None => export_file(&self.dir, label, extension),
        }
    }
    fn image_folders(&self) -> Vec<PathBuf> {
        let mut folders = self.local.readable.clone();
        folders.push(asset_dir(&self.dir));
        folders
    }
}

/// A replay longer than this is noted when its length came from its pace rather than from
/// `seconds`: a long paced video is easy to start without meaning to.
const LONG_REPLAY_SECONDS: f64 = 60.0;

/// The note for a video whose length was worked out from its pace (speed, or a slideshow's slides)
/// and runs past LONG_REPLAY_SECONDS. None for stills, for a length the caller asked for, and for
/// a short replay.
fn long_replay_note(
    format: Option<ExportFormat>,
    seconds_explicit: bool,
    seconds: f64,
    speed: Option<f32>,
) -> Option<String> {
    if !format.is_some_and(ExportFormat::is_video)
        || seconds_explicit
        || seconds <= LONG_REPLAY_SECONDS
    {
        return None;
    }
    Some(match speed {
        Some(speed) => format!(
            "At speed {speed} this replay lasts {seconds:.0} s; pass seconds for a fixed length."
        ),
        None => format!("This replay lasts {seconds:.0} s; pass seconds for a fixed length."),
    })
}

/// What an export's file name says about it: its crop, and its scope when the scope is not the
/// whole drawing. Every format, video included, is named this way.
fn export_label(crop: &str, scope: &str) -> String {
    if scope == "everything" {
        crop.to_owned()
    } else {
        format!("{crop}-{scope}")
    }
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
        let assets = self.image_folders();
        let mine = crate::app::hand::saved();
        let shot = render::Shot {
            document,
            assets: &assets,
            frame: request.frame,
            dark: request.dark,
            paper: request.paper.as_deref(),
            plain: true,
            grid: false,
            only: &self.only,
            mine: mine.as_ref(),
        };
        let extension = request.format.extension();
        let label = export_label(&self.crop, &self.scope);
        let path = self.export_path(&label, extension);
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        render::export(&shot, request, &path, &self.dir)?;
        let mut answer = json!({
            "path":path,
            "file":name,
            "format":extension,
            "frame":request.frame.describe(),
        });
        if let Some(relative) = self.location.as_ref().and_then(|l| l.relative(&path)) {
            answer["relative_path"] = json!(relative);
        }
        if request.chrome {
            answer["chrome"] = json!(true);
        }
        answer["scope"] = json!(self.scope);
        answer["camera"] = json!(if request.motion.scenes {
            "scenes"
        } else {
            "fixed"
        });
        answer["scenes"] = json!(crate::scenes::scenes(document).len());
        if request.pages.is_scenes() {
            let pages = crate::export::pages::plan(document, request.page_size, request.page_scale);
            answer["pages"] = json!(pages.map_or(0, |pages| pages.len()));
        }
        Ok(answer)
    }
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
            ("scope", &[]),
            ("scale", &[]),
            ("width", &[]),
            ("height", &[]),
            ("theme", &[]),
            ("paper", &[]),
            ("seconds", &[]),
            ("speed", &[]),
            ("show_tip", &[]),
            ("chrome", &[]),
            ("ui_script", &[]),
            ("camera", &[]),
            ("captions", &[]),
            ("rest", &[]),
            ("scene_hold", &[]),
            ("pages", &[]),
            ("style", &[]),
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
    let scope = a
        .text("scope", 128, &mut p)
        .unwrap_or_else(|| "everything".into());
    let scale = a.number("scale", 0.05..=8.0, &mut p);
    let width = a
        .number(
            "width",
            spec::MIN_SIDE as f32..=spec::MAX_SIDE as f32,
            &mut p,
        )
        .and_then(|n| {
            if n.fract() == 0.0 {
                Some(n as u32)
            } else {
                p.add("width", "must be a whole number of pixels");
                None
            }
        });
    let height = a
        .number(
            "height",
            spec::MIN_SIDE as f32..=spec::MAX_SIDE as f32,
            &mut p,
        )
        .and_then(|n| {
            if n.fract() == 0.0 {
                Some(n as u32)
            } else {
                p.add("height", "must be a whole number of pixels");
                None
            }
        });
    // One side alone keeps the picture's shape: the other is worked out once the target is known.
    let one_side = match (width, height) {
        (Some(w), None) => Some((Some(w), None)),
        (None, Some(h)) => Some((None, Some(h))),
        _ => None,
    };
    let mut size = match (width, height) {
        (Some(width), Some(height)) => Some([width, height]),
        (None, None) | (Some(_), None) | (None, Some(_)) => None,
    };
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
    let seconds_given = a.number("seconds", 0.5..=spec::MAX_SCENE_SECONDS as f32, &mut p);
    let seconds_explicit = args.get("seconds").is_some_and(|value| !value.is_null());
    let speed = a.number(
        "speed",
        crate::scenes::MIN_SPEED..=crate::scenes::MAX_SPEED,
        &mut p,
    );
    let style = a
        .one_of(
            "style",
            &["draw", "slides"],
            |word| match word {
                "draw" => Some(crate::scene_plan::Style::Draw),
                "slides" => Some(crate::scene_plan::Style::Slides),
                _ => None,
            },
            &[],
            &mut p,
        )
        .unwrap_or_default();
    let slides = style == crate::scene_plan::Style::Slides;
    let hold_range = if slides {
        crate::scenes::MIN_SHOW_FOR..=crate::scenes::MAX_SHOW_FOR
    } else {
        0.0..=crate::scenes::MAX_HOLD
    };
    let scene_hold = a.number("scene_hold", hold_range, &mut p);
    // With a hold but no length or speed, a drawing plays at natural pace so the hold is the only
    // change. A slideshow's length is the sum of its slides, so it is worked out from the plan.
    let speed = speed.or_else(|| {
        (!slides && scene_hold.is_some() && !seconds_explicit && seconds_given.is_none())
            .then_some(1.0)
    });
    let seconds = seconds_given.unwrap_or(8.0) as f64;
    let show_tip = a.flag("show_tip", &mut p).unwrap_or(false);
    let chrome = a.flag("chrome", &mut p).unwrap_or(false);
    let mut camera = a
        .one_of(
            "camera",
            &spec::Camera::NAMES,
            spec::Camera::parse,
            &[],
            &mut p,
        )
        .unwrap_or_default();
    let captions = a.flag("captions", &mut p).unwrap_or(false);
    let rest = a
        .one_of("rest", &spec::REST_NAMES, spec::rest, &[], &mut p)
        .unwrap_or(crate::scene_plan::Rest::Overview);
    let pages_mode = a
        .one_of(
            "pages",
            &spec::Pages::NAMES,
            spec::Pages::parse,
            &[],
            &mut p,
        )
        .unwrap_or_default();
    let raw_script = args.get("ui_script").filter(|v| !v.is_null());
    if raw_script.is_some() && !chrome {
        p.add(
            "ui_script",
            "needs chrome: true, which draws the app window",
        );
    }
    if id.is_empty() {
        p.add("id", "required");
    }
    if format.is_none() {
        p.add("format", "required: png, svg, pdf, mp4 or gif");
    }
    // A PDF is one picture per page, not a replay: its rest has nothing to apply to.
    if format == Some(ExportFormat::Pdf) && args.get("rest").is_some_and(|v| !v.is_null()) {
        p.add(
            "rest",
            "rest applies to MP4 and GIF replays that follow scenes; a PDF is not a replay",
        );
    }
    checked(p)?;
    let _guard = s
        .canvas_lock
        .lock()
        .map_err(|_| failure("Drawing unavailable"))?;
    let dir = dir(s, &id).map_err(failure)?;
    let _file_lock = crate::persistence::lock_document(&document_path(&dir)).map_err(failure)?;
    let (draft, mut job, dir, _) = load(s, &id).map_err(|e| e.to_mcp())?;
    if matches!(job.status.as_str(), "queued" | "running") {
        return Err(failure("The drawing is busy; wait first"));
    }
    // Scenes and frames are known only now, and a longer replay needs them.
    let scene_list = crate::scenes::scenes(&draft.document);
    let has_scenes = !scene_list.is_empty();
    let mut late = Problems::default();
    let scope = match scope.as_str() {
        "everything" | "all" => spec::ExportScope::Everything,
        // A page per scene already is the scenes: asking for both means the deck.
        "scenes" if pages_mode.is_scenes() => spec::ExportScope::Everything,
        "scenes" => spec::ExportScope::Scenes,
        "outside" => spec::ExportScope::Outside,
        id if scene_list.iter().any(|scene| scene.id == id) => {
            spec::ExportScope::Scene(id.to_string())
        }
        _ => {
            late.add(
                "scope",
                "expected everything, scenes, outside, or the id of a scene",
            );
            spec::ExportScope::Everything
        }
    };
    if scope != spec::ExportScope::Everything && scene_list.is_empty() {
        late.add(
            "scope",
            "the drawing has no scenes; use scope \"everything\"",
        );
    }
    let mut only = plan::scope_ids(&draft.document, &scope).unwrap_or_default();
    if scope != spec::ExportScope::Everything && only.is_empty() {
        late.add(
            "scope",
            match &scope {
                spec::ExportScope::Scenes => "the scenes hold no elements to export".into(),
                spec::ExportScope::Scene(id) => {
                    format!("scene {id:?} holds no elements to export")
                }
                spec::ExportScope::Outside => "no element is outside every scene".into(),
                spec::ExportScope::Everything => unreachable!(),
            },
        );
    }
    let (content, selected) = match crop.as_str() {
        "page" | "canvas" => (spec::Crop::Page, None),
        "drawing" | "all" => (spec::Crop::Drawing, None),
        _ => {
            let mut problems = Problems::default();
            let ids = draft.resolve(std::slice::from_ref(&crop), "crop", &mut problems);
            checked(problems)?;
            (spec::Crop::Selection, Some(ids))
        }
    };
    if chrome && content != spec::Crop::Drawing {
        late.add(
            "crop",
            "the app window shows the whole drawing; use crop \"drawing\"",
        );
    }
    if chrome && scope != spec::ExportScope::Everything {
        late.add(
            "scope",
            "the app window shows the whole drawing; use scope \"everything\"",
        );
    }
    if pages_mode.is_scenes() {
        if scope != spec::ExportScope::Everything {
            late.add(
                "scope",
                "one page per scene shows each scene whole; for a slide deck send only pages \"scenes\" (scope \"scenes\" works too), or use pages \"one\" with this scope",
            );
        }
        if content != spec::Crop::Drawing {
            late.add(
                "crop",
                "each page is one scene's rectangle, so crop does not apply; leave crop out with pages \"scenes\"",
            );
        }
    }
    checked(late)?;
    // One scene or the world outside them has no scene camera to follow: stay on its frame.
    let requested_camera = camera;
    if matches!(
        scope,
        spec::ExportScope::Scene(_) | spec::ExportScope::Outside
    ) {
        camera = spec::Camera::Fixed;
    }
    let scenes_used =
        format.is_some_and(ExportFormat::is_video) && camera.follows_scenes(has_scenes);
    let motion = spec::Motion {
        scenes: scenes_used,
        captions,
        rest,
        scene_hold: scene_hold.filter(|_| scenes_used),
        style,
    };
    // A scene camera needs its (invisible) scene elements inside the filtered shot.
    if !only.is_empty() && scenes_used {
        only.extend(scene_list.iter().map(|scene| scene.id.clone()));
    }
    let scope_name = match &scope {
        spec::ExportScope::Everything => "everything".to_string(),
        spec::ExportScope::Scenes => "scenes".to_string(),
        spec::ExportScope::Outside => "outside".to_string(),
        spec::ExportScope::Scene(id) => id.clone(),
    };
    let mut notes: Vec<String> = Vec::new();
    if scenes_used && crop != "drawing" && args.get("crop").is_some() {
        notes.push("The camera follows the scenes, so crop does not frame the replay; it only sets the drawing's size.".into());
    }
    if camera != requested_camera
        && matches!(
            scope,
            spec::ExportScope::Scene(_) | spec::ExportScope::Outside
        )
    {
        notes.push("The content scope is one area, so the camera stays fixed on it.".into());
    }
    if pages_mode.is_scenes()
        && let Some(note) =
            crate::export::pages::unplaced_note(crate::export::pages::unplaced(&draft.document))
    {
        notes.push(note);
    }
    // A scene has no ink: its crop is its rectangle, exactly, and takes no video padding.
    let scene = crate::canvas_api::scenes::frame_of(&draft.document, &crop);
    let mut target = match scene {
        Some(rect) => rect,
        None => plan::scope_target(
            &draft.document,
            &scope,
            content,
            selected.as_deref().unwrap_or(&[]),
            draft.canvas,
        ),
    };
    if format.is_some_and(ExportFormat::is_video) && scene.is_none() {
        let hand = crate::app::hand::saved();
        target = plan::scope_video_target(
            &draft.document,
            &scope,
            content,
            target,
            selected.as_deref().unwrap_or(&[]),
            show_tip,
            hand.as_ref(),
        );
    }
    if let Some((w, h)) = one_side {
        let aspect = (target[2] / target[3].max(1.0)).max(1e-3);
        let side = |n: f32| (n.round() as u32).clamp(16, 4_096);
        size = Some(match (w, h) {
            (Some(w), _) => [w, side(w as f32 / aspect)],
            (_, Some(h)) => [side(h as f32 * aspect), h],
            _ => unreachable!("one side is given"),
        });
    }
    let frame = if chrome {
        render::chrome::frame(&draft.document, render::chrome::WINDOW)
    } else {
        // A still picture of a wide target gets a longer side, so a deck is not a thin strip.
        let max = if format.is_some_and(ExportFormat::is_video) || scale.is_some() {
            1600
        } else {
            look::still_max(target, 1600, 540)
        };
        plan::frame(target, size, scale, max)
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
    let dark = theme.unwrap_or(draft.dark);
    // A speed-driven video's exact length is known here, before the child renderer starts, so
    // its frame count and the plan it plays agree to the last frame.
    let (seconds, speed) = match speed {
        Some(speed) => {
            let pace = crate::replay::ReplayPace::Speed(speed);
            let aspect = (frame.world[2] - frame.world[0]).max(1e-6)
                / (frame.world[3] - frame.world[1]).max(1e-6);
            let hand = crate::app::hand::saved();
            let seconds = if scenes_used {
                crate::scene_plan::ScenePlan::new(
                    &draft.document,
                    pace,
                    scene_hold,
                    hand.as_ref(),
                    dark,
                    aspect,
                    frame.px[0] as f32,
                    rest,
                    crate::scene_plan::Style::Draw,
                )
                .map_or(seconds, |plan| plan.duration() as f64)
            } else {
                // A fixed camera holds the finished drawing for half a second at the end.
                f64::from(
                    crate::replay::ReplayPlan::paced(&draft.document, pace, hand.as_ref(), dark)
                        .ink_duration(),
                ) + 0.5
            };
            (seconds, Some(speed))
        }
        // A slideshow's length is its slides: without a length asked for, the plan says how long
        // it lasts; with one, every slide is scaled to fit it, and it must be long enough.
        None if slides && scenes_used => {
            let pace = if seconds_explicit {
                crate::replay::ReplayPace::Duration(seconds as f32)
            } else {
                crate::replay::ReplayPace::Speed(1.0)
            };
            let aspect = (frame.world[2] - frame.world[0]).max(1e-6)
                / (frame.world[3] - frame.world[1]).max(1e-6);
            let hand = crate::app::hand::saved();
            let plan = crate::scene_plan::ScenePlan::new(
                &draft.document,
                pace,
                scene_hold,
                hand.as_ref(),
                dark,
                aspect,
                frame.px[0] as f32,
                rest,
                style,
            );
            let mut timing = Problems::default();
            let seconds = match plan {
                Some(plan) if seconds_explicit => {
                    if let Err(why) = plan.check_seconds(seconds as f32) {
                        timing.add("seconds", &why);
                    }
                    seconds
                }
                Some(plan) => plan.duration() as f64,
                None => seconds,
            };
            checked(timing)?;
            (seconds, None)
        }
        None => (seconds, None),
    };
    notes.extend(long_replay_note(format, seconds_explicit, seconds, speed));
    if let Some(format) = format {
        let checks = spec::Checks {
            format,
            size,
            scale,
            seconds,
            chrome,
            camera,
            has_scenes,
            captions,
            speed,
            scene_hold,
            seconds_explicit,
            pages: pages_mode,
            whole: scope == spec::ExportScope::Everything && content == spec::Crop::Drawing,
            style,
        };
        let mut checked_options = Problems::default();
        if let Err(problem) = spec::validate(&checks) {
            checked_options.add(problem.field, &problem.message);
        }
        checked(checked_options)?;
    }
    let request = ExportRequest {
        format: format.unwrap(),
        frame,
        dark,
        paper: paper.or(draft.paper.clone()),
        seconds,
        show_tip,
        chrome,
        script,
        motion,
        speed,
        pages: pages_mode,
        page_size: size,
        page_scale: scale,
    };
    let scene_count = scene_list.len();
    let camera_used = if scenes_used { "scenes" } else { "fixed" };
    let exports = export_dir(&dir);
    let project_location = location(&dir);
    let host = || ServiceHost {
        local: drawing_host(&dir, &draft.assets),
        dir: dir.clone(),
        exports: exports.clone(),
        location: project_location.clone(),
        crop: crop.clone(),
        scope: scope_name.clone(),
        only: only.clone(),
    };
    if matches!(
        request.format,
        ExportFormat::Png | ExportFormat::Svg | ExportFormat::Pdf
    ) {
        let mut output = host().export(&draft.document, &request).map_err(failure)?;
        if !notes.is_empty() {
            output["notes"] = json!(notes);
        }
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
        .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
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
            local: drawing_host(&dir, &draft.assets),
            dir: dir.clone(),
            exports,
            location: project_location,
            crop,
            scope: scope_name,
            only,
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
        json!({"id":id,"status":"running","stage":"exporting","camera":camera_used,"scenes":scene_count,"notes":notes,"say":"Call wait for the export."}),
    )
    .to_mcp())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas_api::script_ts;
    use std::sync::{Arc, Barrier, Mutex, atomic::AtomicUsize};

    struct JobFixture {
        root: PathBuf,
        service: Service,
        id: String,
        path: PathBuf,
    }

    impl JobFixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("crtalo-p0-{}", Uuid::new_v4().simple()));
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
                live_directory: Arc::new(root.join("live")),
                import_root: None,
                leases: crate::file_lease::Registry::at(root.join("leases")),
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
        fn accept(&self, revision: u64) -> Result<Value, Value> {
            let digest = checksum(&fs::read(&self.path).unwrap());
            self.call(
                "canvas_open",
                json!({"accept_external":true,"revision":revision,"external_digest":digest}),
            )
        }
    }

    impl Drop for JobFixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.root).unwrap();
        }
    }

    /// A small PNG whose bytes depend on `colour`, so each test's image has its own name.
    fn sample_png(colour: u8) -> Vec<u8> {
        let mut encoded = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            3,
            2,
            image::Rgba([colour, 53, 241, 255]),
        ))
        .write_to(&mut encoded, image::ImageFormat::Png)
        .unwrap();
        encoded.into_inner()
    }

    #[test]
    fn a_new_drawing_with_an_image_is_one_self_contained_file() {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        let f = JobFixture::new();
        let shared = f.root.join("fresh-shared-cache");
        let old_cache =
            crate::assets::EMBEDDED_FOLDER.with(|slot| slot.replace(Some(shared.clone())));
        let png = sample_png(19);
        let name = crate::assets::name_for(&png, "png");
        let placed = f
            .call(
                "place",
                json!({"revision":0,"image":format!("data:image/png;base64,{}", STANDARD.encode(&png)),"at":[50,60],"box":300}),
            )
            .unwrap();
        assert_eq!(placed["revision"], 1);

        // The editable file carries its image: nothing is left beside it to go missing.
        let saved: Value = serde_json::from_slice(&fs::read(&f.path).unwrap()).unwrap();
        assert_eq!(saved["embed_assets"], true);
        assert_eq!(saved["embedded_assets"][&name], STANDARD.encode(&png));

        // Only that file is copied somewhere else, and the app's loader reads it whole.
        let elsewhere = f.root.join("copied-elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        let copy = elsewhere.join("drawing.rune-canvas.json");
        fs::copy(&f.path, &copy).unwrap();
        let (doc, _) = crate::persistence::load(&copy).unwrap();
        assert!(doc.embed_assets);
        assert!(
            doc.elements
                .iter()
                .any(|e| e.image.as_ref().is_some_and(|image| image.asset == name))
        );
        assert!(
            crate::assets::missing_in(&doc, &[shared, elsewhere.join("drawing.assets")]).is_empty()
        );
        crate::assets::EMBEDDED_FOLDER.with(|slot| slot.replace(old_cache));
    }

    #[test]
    fn a_legacy_sidecar_job_opens_and_is_embedded_by_its_next_save() {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        let f = JobFixture::new();
        let shared = f.root.join("legacy-shared-cache");
        let old_cache = crate::assets::EMBEDDED_FOLDER.with(|slot| slot.replace(Some(shared)));
        let png = sample_png(41);
        let name = crate::assets::name_for(&png, "png");
        // The form older builds saved: the image sits beside the file and the file is not embedded.
        let (mut doc, _) = crate::persistence::load(&f.path).unwrap();
        doc.embed_assets = false;
        let mut picture = crate::scene::Element::new("image", 10.0, 10.0);
        picture.id = "legacy-picture".into();
        picture.image = Some(crate::scene::ImageData {
            asset: name.clone(),
            natural: [3.0, 2.0],
            ..Default::default()
        });
        doc.elements.push(picture);
        fs::write(&f.path, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
        let folder = asset_dir(f.path.parent().unwrap());
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join(&name), &png).unwrap();
        assert_eq!(f.accept(0).unwrap()["revision"], 1);
        let before: Value = serde_json::from_slice(&fs::read(&f.path).unwrap()).unwrap();
        assert_ne!(before["embed_assets"], true);

        // It still opens with no conflict, and its first save writes the self-contained form.
        assert_eq!(f.call("get_state", json!({})).unwrap()["revision"], 1);
        assert_eq!(f.shape(1, "after-open").unwrap()["revision"], 2);
        let after: Value = serde_json::from_slice(&fs::read(&f.path).unwrap()).unwrap();
        assert_eq!(after["embed_assets"], true);
        assert_eq!(after["embedded_assets"][&name], STANDARD.encode(&png));
        // The record names the same file, so the next call is not a conflict.
        assert_eq!(f.shape(2, "again").unwrap()["revision"], 3);
        crate::assets::EMBEDDED_FOLDER.with(|slot| slot.replace(old_cache));
    }

    #[test]
    fn an_imported_legacy_sidecar_copy_is_written_embedded() {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        let base = std::env::temp_dir().join(format!("crtalo-copy-{}", Uuid::new_v4().simple()));
        let import = base.join("imports");
        fs::create_dir_all(&import).unwrap();
        let import = fs::canonicalize(import).unwrap();
        // A drawing in the import folder in the older sidecar form, with its image beside it.
        let png = sample_png(77);
        let name = crate::assets::name_for(&png, "png");
        let source = import.join("plan.rune-canvas.json");
        let mut plan = Document::default();
        plan.meta.title = "Plan".into();
        let mut picture = crate::scene::Element::new("image", 10.0, 10.0);
        picture.id = "pic".into();
        picture.image = Some(crate::scene::ImageData {
            asset: name.clone(),
            natural: [3.0, 2.0],
            ..Default::default()
        });
        plan.elements.push(picture);
        fs::write(&source, serde_json::to_vec_pretty(&plan).unwrap()).unwrap();
        let sidecar = crate::assets::folder_for(&source);
        fs::create_dir(&sidecar).unwrap();
        fs::write(sidecar.join(&name), &png).unwrap();

        let service = Service {
            token: Arc::new(String::new()),
            root: Arc::new(base.join("jobs")),
            active: Arc::new(AtomicUsize::new(0)),
            prompt_lock: Arc::new(Mutex::new(())),
            prompt_client: Arc::new(Mutex::new(None)),
            canvas_lock: Arc::new(Mutex::new(())),
            live: Arc::new(Mutex::new(std::collections::HashMap::new())),
            live_directory: Arc::new(base.join("live")),
            import_root: Some(Arc::new(import)),
            leases: crate::file_lease::Registry::at(base.join("leases")),
        };
        private_dir(&service.root).unwrap();
        let reply = run(
            &service,
            "import_copy",
            json!({"path": source.to_str().unwrap()}),
        )
        .unwrap();
        assert_eq!(reply["images"], 1);
        let copy = PathBuf::from(reply["document_path"].as_str().unwrap());
        let saved: Value = serde_json::from_slice(&fs::read(&copy).unwrap()).unwrap();
        assert_eq!(saved["embed_assets"], true);
        assert_eq!(saved["embedded_assets"][&name], STANDARD.encode(&png));
        // The copy opens by itself: its image is in the file, not in a folder beside it.
        assert_eq!(
            run(&service, "get_state", json!({"id": reply["id"]})).unwrap()["revision"],
            0
        );
        fs::remove_dir_all(&base).unwrap();
    }

    /// The temp folder, or /tmp when TMPDIR is inside a hidden folder: project folders there are
    /// refused, and the merge queue points TMPDIR at ~/dev/.mq-tmp.
    fn visible_temp() -> PathBuf {
        let base = std::env::temp_dir();
        let hidden = base.components().any(|c| {
            matches!(c, std::path::Component::Normal(n) if n.to_string_lossy().starts_with('.'))
        });
        if hidden { PathBuf::from("/tmp") } else { base }
    }

    /// A service rooted in `root`, with no import folder.
    fn plain_service(root: PathBuf) -> Service {
        Service {
            token: Arc::new(String::new()),
            root: Arc::new(root.clone()),
            active: Arc::new(AtomicUsize::new(0)),
            prompt_lock: Arc::new(Mutex::new(())),
            prompt_client: Arc::new(Mutex::new(None)),
            canvas_lock: Arc::new(Mutex::new(())),
            live: Arc::new(Mutex::new(std::collections::HashMap::new())),
            live_directory: Arc::new(root.join("live")),
            import_root: None,
            leases: crate::file_lease::Registry::at(root.join("leases")),
        }
    }

    /// Whether any folder under `dir` is a `<name>.assets` sidecar folder.
    fn has_assets_folder(dir: &Path) -> bool {
        fs::read_dir(dir).unwrap().any(|entry| {
            let entry = entry.unwrap();
            if !entry.file_type().unwrap().is_dir() {
                return false;
            }
            entry.file_name().to_string_lossy().ends_with(".assets")
                || has_assets_folder(&entry.path())
        })
    }

    #[test]
    fn a_project_drawing_with_an_image_gets_no_sidecar_folder_and_stays_self_contained() {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        let base = visible_temp().join(format!("crtalo-project-{}", Uuid::new_v4().simple()));
        let project = base.join("project");
        fs::create_dir_all(&project).unwrap();
        let project = fs::canonicalize(project).unwrap();
        let root = base.join("jobs");
        private_dir(&root).unwrap();
        let service = plain_service(fs::canonicalize(root).unwrap());
        let shared = base.join("shared-cache");
        let old_cache = crate::assets::EMBEDDED_FOLDER.with(|slot| slot.replace(Some(shared)));

        let opened = run(
            &service,
            "canvas_open",
            json!({"title": "Fox", "folder": project.to_str().unwrap()}),
        )
        .unwrap();
        let id = opened["id"].as_str().unwrap().to_string();
        let path = PathBuf::from(opened["document_path"].as_str().unwrap());
        assert!(path.starts_with(&project));
        let png = sample_png(63);
        let name = crate::assets::name_for(&png, "png");
        let placed = run(
            &service,
            "place",
            json!({"id": id, "revision": 0, "image": format!("data:image/png;base64,{}", STANDARD.encode(&png)), "at": [50, 60], "box": 300}),
        )
        .unwrap();
        assert_eq!(placed["revision"], 1);

        // Nothing is made beside the project's drawing, and the file carries its image.
        assert!(
            !has_assets_folder(&project),
            "a project drawing made a sidecar folder"
        );
        let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["embed_assets"], true);
        assert_eq!(saved["embedded_assets"][&name], STANDARD.encode(&png));
        let elsewhere = base.join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        let copy = elsewhere.join("fox.rune-canvas.json");
        fs::copy(&path, &copy).unwrap();
        let (doc, _) = crate::persistence::load(&copy).unwrap();
        assert!(doc.embed_assets);
        assert!(
            doc.elements
                .iter()
                .any(|e| e.image.as_ref().is_some_and(|i| i.asset == name))
        );

        // A following edit succeeds without a conflict, and still leaves no sidecar.
        let edited = run(
            &service,
            "shapes",
            json!({"id": id, "revision": 1, "shapes": [{"id": "after", "kind": "rect", "at": [5, 5], "box": [80, 50]}]}),
        )
        .unwrap();
        assert_eq!(edited["revision"], 2);
        assert!(!has_assets_folder(&project));

        crate::assets::EMBEDDED_FOLDER.with(|slot| slot.replace(old_cache));
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_legacy_project_drawing_keeps_its_sidecar_and_embeds_on_its_next_edit() {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        let base =
            visible_temp().join(format!("crtalo-legacy-project-{}", Uuid::new_v4().simple()));
        let project = base.join("project");
        fs::create_dir_all(&project).unwrap();
        let project = fs::canonicalize(project).unwrap();
        let root = base.join("jobs");
        private_dir(&root).unwrap();
        let service = plain_service(fs::canonicalize(root).unwrap());
        let shared = base.join("shared-cache");
        let old_cache = crate::assets::EMBEDDED_FOLDER.with(|slot| slot.replace(Some(shared)));
        let opened = run(
            &service,
            "canvas_open",
            json!({"title": "Owl", "folder": project.to_str().unwrap()}),
        )
        .unwrap();
        let id = opened["id"].as_str().unwrap().to_string();
        let path = PathBuf::from(opened["document_path"].as_str().unwrap());

        // The older form, as already sitting in a project: the image in <name>.assets beside it.
        let png = sample_png(88);
        let name = crate::assets::name_for(&png, "png");
        let mut document = Document::default();
        let mut picture = crate::scene::Element::new("image", 10.0, 10.0);
        picture.id = "legacy-picture".into();
        picture.image = Some(crate::scene::ImageData {
            asset: name.clone(),
            natural: [3.0, 2.0],
            ..Default::default()
        });
        document.elements.push(picture);
        fs::write(&path, serde_json::to_vec_pretty(&document).unwrap()).unwrap();
        let sidecar = crate::assets::folder_for(&path);
        fs::create_dir(&sidecar).unwrap();
        fs::write(sidecar.join(&name), &png).unwrap();
        let digest = checksum(&fs::read(&path).unwrap());
        let adopted = run(
            &service,
            "canvas_open",
            json!({"id": id, "accept_external": true, "revision": 0, "external_digest": digest}),
        )
        .unwrap();
        assert_eq!(adopted["revision"], 1);
        let before: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_ne!(before["embed_assets"], true);

        // It opens with no conflict. Its first edit embeds the image; the sidecar stays as it was.
        assert_eq!(
            run(&service, "get_state", json!({"id": id})).unwrap()["revision"],
            1
        );
        let first = run(
            &service,
            "shapes",
            json!({"id": id, "revision": 1, "shapes": [{"id": "one", "kind": "rect", "at": [5, 5], "box": [80, 50]}]}),
        )
        .unwrap();
        assert_eq!(first["revision"], 2);
        let after: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(after["embed_assets"], true);
        assert_eq!(after["embedded_assets"][&name], STANDARD.encode(&png));
        assert_eq!(fs::read(sidecar.join(&name)).unwrap(), png);

        // The next edit is not a conflict, and the sidecar is still untouched.
        let second = run(
            &service,
            "shapes",
            json!({"id": id, "revision": 2, "shapes": [{"id": "two", "kind": "rect", "at": [5, 80], "box": [80, 50]}]}),
        )
        .unwrap();
        assert_eq!(second["revision"], 3);
        assert_eq!(fs::read(sidecar.join(&name)).unwrap(), png);

        crate::assets::EMBEDDED_FOLDER.with(|slot| slot.replace(old_cache));
        fs::remove_dir_all(&base).unwrap();
    }

    /// A service whose chat windows register in their own folder, so a test can stand in for one.
    /// Returns the service, the window folder and the data root, which the caller removes.
    fn live_service() -> (Service, PathBuf, PathBuf) {
        let root =
            std::env::temp_dir().join(format!("crtalo-live-svc-{}", Uuid::new_v4().simple()));
        private_dir(&root).unwrap();
        let root = fs::canonicalize(root).unwrap();
        let windows = root.join("live");
        private_dir(&windows).unwrap();
        let service = Service {
            token: Arc::new(String::new()),
            root: Arc::new(root.clone()),
            active: Arc::new(AtomicUsize::new(0)),
            prompt_lock: Arc::new(Mutex::new(())),
            prompt_client: Arc::new(Mutex::new(None)),
            canvas_lock: Arc::new(Mutex::new(())),
            live: Arc::new(Mutex::new(std::collections::HashMap::new())),
            live_directory: Arc::new(windows.clone()),
            import_root: None,
            leases: crate::file_lease::Registry::at(root.join("leases")),
        };
        (service, windows, root)
    }

    /// The JSON a tool reply carries in its first text item.
    fn reply_json(reply: &Value) -> Value {
        serde_json::from_str(reply["content"][0]["text"].as_str().unwrap()).unwrap()
    }

    #[test]
    fn canvas_open_scope_and_wait_are_checked_like_every_other_argument() {
        let (service, _windows, root) = live_service();
        let refused = |args: Value| run(&service, "canvas_open", args).unwrap_err().to_string();
        // Only a live drawing has a scope or a wait.
        assert!(refused(json!({"scope":"whole"})).contains("only used with live:true"));
        assert!(refused(json!({"wait":true})).contains("only used with live:true"));
        // Every problem is reported with its path; an unknown key gets a suggestion.
        let typo = refused(json!({"live":true,"scope":{"regoin":[0,0,10,10]}}));
        assert!(
            typo.contains("scope.regoin") && typo.contains("did you mean"),
            "{typo}"
        );
        let empty = refused(json!({"live":true,"scope":{"region":[0,0,0,10]}}));
        assert!(empty.contains("scope.region"), "{empty}");
        assert!(
            refused(json!({"live":true,"scope":{"region":[0,0,5,5],"scene":"s"}}))
                .contains("exactly one")
        );
        assert!(refused(json!({"live":true,"scope":"everything"})).contains("scope"));
        assert!(refused(json!({"live":true,"scope":{"elements":[]}})).contains("scope.elements"));
        // Valid arguments get as far as the window list: this test has no window.
        let none = refused(json!({"live":true,"scope":{"scene":"s1"},"wait":true}));
        assert!(
            none.contains("No window currently allows drawing"),
            "{none}"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn canvas_open_passes_scope_and_wait_to_the_window_and_its_refusal_comes_back_unchanged() {
        let (service, windows, root) = live_service();
        let mut bridge =
            live::LiveBridge::in_directory(windows.clone(), Arc::new(Mutex::new(None)));
        bridge.enable("Fake window").unwrap();
        let refusal = "This window is busy where you asked to draw: the left part is claimed by an AI run. Ask for a region that is free, or wait.";

        let asked = std::thread::spawn({
            let service = service.clone();
            move || {
                tool(
                    &service,
                    "canvas_open",
                    &json!({"live":true,"scope":{"region":[0,0,100,100]},"wait":true}),
                )
                .unwrap()
            }
        });
        match bridge.wait_event(Duration::from_secs(5)) {
            Some(live::LiveEvent::Open {
                scope, wait, reply, ..
            }) => {
                assert_eq!(
                    scope,
                    Some(live::ChatScope::Region([0.0, 0.0, 100.0, 100.0]))
                );
                assert!(wait);
                reply.send(Err(refusal.into())).unwrap();
            }
            other => panic!("{other:?}"),
        }
        let refused = asked.join().unwrap();
        assert_eq!(refused["isError"], true, "{refused}");
        assert_eq!(reply_json(&refused)["error"], refusal);

        let scene = live::LiveScene {
            document: Document::default(),
            revision: 0,
            selection: vec![],
            pointer: [0.0, 0.0],
            window: [1200.0, 800.0],
            dark: false,
            assets: None,
            claim: Some(live::ClaimInfo {
                holder: "AI run".into(),
                label: "Left".into(),
                rect: Some([0.0, 0.0, 200.0, 200.0]),
            }),
            other_claims: vec![live::ClaimInfo {
                holder: "OpenCode chat".into(),
                label: "Right".into(),
                rect: Some([800.0, 0.0, 100.0, 100.0]),
            }],
        };
        let opened = std::thread::spawn({
            let service = service.clone();
            move || tool(&service, "canvas_open", &json!({"live":true})).unwrap()
        });
        match bridge.wait_event(Duration::from_secs(5)) {
            Some(live::LiveEvent::Open {
                scope, wait, reply, ..
            }) => {
                assert_eq!((scope, wait), (None, false));
                reply.send(Ok(scene)).unwrap();
            }
            other => panic!("{other:?}"),
        }
        let opened = opened.join().unwrap();
        assert!(opened.get("isError").is_none(), "{opened}");
        let id = reply_json(&opened)["id"].as_str().unwrap().to_owned();

        // get_state on the live drawing reports the claim and the others, served by the window.
        let state = std::thread::spawn({
            let service = service.clone();
            move || tool(&service, "get_state", &json!({"id":id})).unwrap()
        })
        .join()
        .unwrap();
        let state = reply_json(&state);
        assert_eq!(state["claim"]["label"], "Left");
        assert_eq!(state["other_claims"][0]["label"], "Right");
        assert!(state["you_may"].as_str().unwrap().contains("region"));

        bridge.disable();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_chat_reaches_the_window_labelled_by_the_agent_that_opened_it() {
        let (service, windows, root) = live_service();
        let mut bridge = live::LiveBridge::in_directory(windows, Arc::new(Mutex::new(None)));
        bridge.enable("Fake window").unwrap();
        let asked = std::thread::spawn({
            let service = service.clone();
            move || {
                tool_as(
                    &service,
                    "canvas_open",
                    &json!({"live":true}),
                    &crate::agents::holder_label(Some("claude-code"), None),
                )
                .unwrap()
            }
        });
        match bridge.wait_event(Duration::from_secs(5)) {
            Some(live::LiveEvent::Open { client, reply, .. }) => {
                assert_eq!(client, "Claude Code chat");
                reply.send(Err("refused for this test".into())).unwrap();
            }
            other => panic!("{other:?}"),
        }
        let refused = asked.join().unwrap();
        assert_eq!(refused["isError"], true, "{refused}");
        bridge.disable();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn two_live_chats_in_one_window_get_separate_ids_that_route_to_their_own_drawings() {
        let (service, windows, root) = live_service();
        let mut bridge = live::LiveBridge::in_directory(windows, Arc::new(Mutex::new(None)));
        bridge.enable("Fake window").unwrap();
        let mut ids = Vec::new();
        for label in ["Left", "Right"] {
            let asked = std::thread::spawn({
                let service = service.clone();
                move || tool(&service, "canvas_open", &json!({"live":true})).unwrap()
            });
            match bridge.wait_event(Duration::from_secs(5)) {
                Some(live::LiveEvent::Open { reply, .. }) => {
                    reply
                        .send(Ok(live::LiveScene {
                            document: Document::default(),
                            revision: 0,
                            selection: vec![],
                            pointer: [0.0, 0.0],
                            window: [1200.0, 800.0],
                            dark: false,
                            assets: None,
                            claim: Some(live::ClaimInfo {
                                holder: "OpenCode chat".into(),
                                label: label.into(),
                                rect: Some([0.0, 0.0, 100.0, 100.0]),
                            }),
                            other_claims: vec![],
                        }))
                        .unwrap();
                }
                other => panic!("{other:?}"),
            }
            let opened = asked.join().unwrap();
            assert!(opened.get("isError").is_none(), "{opened}");
            ids.push(reply_json(&opened)["id"].as_str().unwrap().to_owned());
        }
        assert_ne!(ids[0], ids[1]);
        assert_eq!(bridge.drawings(), 2);
        for (id, label) in ids.iter().zip(["Left", "Right"]) {
            let state = std::thread::spawn({
                let service = service.clone();
                let id = id.clone();
                move || tool(&service, "get_state", &json!({"id": id})).unwrap()
            })
            .join()
            .unwrap();
            assert_eq!(reply_json(&state)["claim"]["label"], label);
        }
        bridge.disable();
        let _ = fs::remove_dir_all(root);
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
        assert!(f.accept(0).is_err());
        assert_eq!(fs::read(&f.path).unwrap(), edited);
        let accepted = f.accept(1).unwrap();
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
    fn external_approval_is_bound_to_the_reviewed_exact_file() {
        let f = JobFixture::new();
        f.shape(0, "first").unwrap();
        let record = fs::read(f.record()).unwrap();
        let (mut outside, _) = crate::persistence::load(&f.path).unwrap();
        outside.meta.title = "Reviewed A".into();
        crate::persistence::write_private(&f.path, &outside).unwrap();
        let a = fs::read(&f.path).unwrap();
        let conflict_a = f.call("get_state", json!({})).unwrap_err();
        assert_eq!(conflict_a["recorded_revision"], 1);
        assert_eq!(conflict_a["external_digest"], checksum(&a));
        outside.meta.title = "Changed B".into();
        crate::persistence::write_private(&f.path, &outside).unwrap();
        let b = fs::read(&f.path).unwrap();
        let refused = f.call("canvas_open", json!({"accept_external":true,"revision":1,"external_digest":conflict_a["external_digest"]})).unwrap_err();
        assert_eq!(refused["external_digest"], checksum(&b));
        assert!(refused.to_string().contains("fresh owner approval"));
        assert_eq!(fs::read(&f.path).unwrap(), b);
        assert_eq!(fs::read(f.record()).unwrap(), record);
        assert!(
            f.call("canvas_open", json!({"accept_external":true,"revision":1}))
                .is_err(),
            "digest is mandatory"
        );
        let accepted = f.call("canvas_open", json!({"accept_external":true,"revision":1,"external_digest":refused["external_digest"]})).unwrap();
        assert_eq!(accepted["revision"], 2);
        assert_eq!(fs::read(&f.path).unwrap(), b);
    }

    #[test]
    fn embedded_pixels_survive_cache_loss_export_edits_and_cross_cache_recovery() {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        use std::io::Cursor;
        let f = JobFixture::new();
        let cache_a = f.root.join("editor-cache-a");
        let cache_b = f.root.join("editor-cache-b");
        let old_cache = crate::assets::EMBEDDED_FOLDER.with(|slot| slot.replace(Some(cache_a)));
        let picture = image::RgbaImage::from_pixel(2, 2, image::Rgba([241, 53, 19, 255]));
        let mut encoded = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(picture)
            .write_to(&mut encoded, image::ImageFormat::Png)
            .unwrap();
        let png = encoded.into_inner();
        let name = crate::assets::name_for(&png, "png");
        let (mut document, _) = crate::persistence::load(&f.path).unwrap();
        document.embed_assets = true;
        document.version = crate::scene::EMBEDDED_VERSION;
        let mut image = crate::scene::Element::new("image", 10.0, 10.0);
        image.id = "red-picture".into();
        image.w = 40.0;
        image.h = 40.0;
        image.image = Some(crate::scene::ImageData {
            asset: name.clone(),
            natural: [2.0, 2.0],
            ..Default::default()
        });
        document.elements.push(image);
        document
            .embedded_assets
            .insert(name.clone(), STANDARD.encode(&png));
        fs::write(&f.path, serde_json::to_vec_pretty(&document).unwrap()).unwrap();
        assert_eq!(f.accept(0).unwrap()["revision"], 1);
        let dir = f.path.parent().unwrap();
        fs::remove_dir_all(embedded_cache(dir)).unwrap();
        crate::assets::EMBEDDED_FOLDER.with(|slot| {
            slot.replace(Some(cache_b));
        });
        let before = fs::read(&f.path).unwrap();
        f.call("get_state", json!({})).unwrap();
        assert_eq!(fs::read(&f.path).unwrap(), before);
        assert_eq!(fs::read(embedded_cache(dir).join(&name)).unwrap(), png);
        // The load an export performs must restore the image after the cache is pruned too.
        fs::remove_dir_all(embedded_cache(dir)).unwrap();
        let (draft, _, _, _) = load(&f.service, &f.id).unwrap();
        assert_eq!(fs::read(embedded_cache(dir).join(&name)).unwrap(), png);
        let host = ServiceHost {
            local: render::LocalHost::new(dir.to_path_buf(), asset_dir(dir), &draft.assets),
            dir: dir.to_path_buf(),
            exports: dir.to_path_buf(),
            location: None,
            crop: "drawing".into(),
            scope: "everything".into(),
            only: Vec::new(),
        };
        let folders = host.image_folders();
        assert!(folders.contains(&embedded_cache(dir)));
        let svg = crate::export::svg(
            &draft.document,
            &crate::export::Options {
                viewport: &draft.document.viewport,
                size: [400.0, 300.0],
                dark: false,
                paper: None,
                only: None,
                assets: &folders,
                mine: None,
            },
        );
        let encoded_image = svg
            .split("data:image/png;base64,")
            .nth(1)
            .expect("SVG embeds image")
            .split(['\'', '"'])
            .next()
            .unwrap();
        let pixel = image::load_from_memory(&STANDARD.decode(encoded_image).unwrap())
            .unwrap()
            .to_rgba8();
        assert_eq!(pixel.get_pixel(0, 0).0, [241, 53, 19, 255]);
        assert_eq!(f.shape(1, "unrelated").unwrap()["revision"], 2);
        let current: Document = serde_json::from_slice(&fs::read(&f.path).unwrap()).unwrap();
        assert_eq!(
            STANDARD.decode(&current.embedded_assets[&name]).unwrap(),
            png
        );

        // A cooperating editor with a different cache removes the picture after the headless save.
        // The prior baseline must remain recoverable without either cache or a sibling asset file.
        fs::remove_dir_all(embedded_cache(dir)).unwrap();
        let mut external = current;
        external.elements.retain(|e| e.id != "red-picture");
        external.embedded_assets.clear();
        fs::write(&f.path, serde_json::to_vec_pretty(&external).unwrap()).unwrap();
        let conflict = f.call("get_state", json!({})).unwrap_err();
        let accepted = f.call("canvas_open", json!({"accept_external":true,"revision":2,"external_digest":conflict["external_digest"]})).unwrap();
        let prior: Document = serde_json::from_slice(
            &fs::read(accepted["previous_document_backup"].as_str().unwrap()).unwrap(),
        )
        .unwrap();
        assert_eq!(STANDARD.decode(&prior.embedded_assets[&name]).unwrap(), png);
        assert!(prior.elements.iter().any(|e| e.id == "red-picture"));
        crate::assets::EMBEDDED_FOLDER.with(|slot| {
            slot.replace(old_cache);
        });
    }

    fn slide_settings(f: &JobFixture, revision: u64) -> Value {
        f.call(
            "scenes",
            json!({"revision": revision, "set": [
                {"at": [0, 0], "box": [300, 200], "show_for": 4.0},
                {"at": [400, 0], "box": [300, 200], "transition": "cut", "order": 2},
            ], "slides": {"auto_advance": true}}),
        )
        .expect("slide settings are accepted")
    }

    #[test]
    fn scene_slide_settings_do_not_make_the_next_calls_report_a_conflict() {
        let f = JobFixture::new();
        let shaped = f.shape(0, "box").unwrap();
        let placed = slide_settings(&f, shaped["revision"].as_u64().unwrap());
        let revision = placed["revision"].as_u64().unwrap();
        let state = f.call("get_state", json!({})).unwrap();
        assert_eq!(state["revision"], revision);
        let next = f.shape(revision, "after slides").unwrap();
        assert_eq!(next["revision"], revision + 1);
        // The record written now names the tag, so it agrees with the file it describes.
        let record: Value = serde_json::from_slice(&fs::read(f.record()).unwrap()).unwrap();
        assert_eq!(record["document"]["requires"], json!(["scene-slides"]));
    }

    #[test]
    fn a_drawing_recorded_before_the_slide_tag_was_stored_loads_again() {
        let f = JobFixture::new();
        let shaped = f.shape(0, "box").unwrap();
        let placed = slide_settings(&f, shaped["revision"].as_u64().unwrap());
        let revision = placed["revision"].as_u64().unwrap();
        // Reproduce the broken state: the editable file and baseline carry the tag, but the
        // revision record was written without it.
        let mut record: Value = serde_json::from_slice(&fs::read(f.record()).unwrap()).unwrap();
        record["document"]["requires"] = json!([]);
        fs::write(f.record(), serde_json::to_vec_pretty(&record).unwrap()).unwrap();
        let file: Value = serde_json::from_slice(&fs::read(&f.path).unwrap()).unwrap();
        assert_eq!(file["requires"], json!(["scene-slides"]));
        let state = f
            .call("get_state", json!({}))
            .expect("a drawing recorded without the tag loads again");
        assert_eq!(state["revision"], revision);
        assert!(f.shape(revision, "after recovery").is_ok());
        // Owner-approved recovery of the same drawing also reads its baseline.
        let accepted = f.accept(revision + 1).expect("recovery reads the baseline");
        assert_eq!(accepted["revision"], revision + 2);
    }

    #[test]
    fn a_genuine_edit_to_a_drawing_with_slide_settings_still_conflicts() {
        let f = JobFixture::new();
        let shaped = f.shape(0, "box").unwrap();
        slide_settings(&f, shaped["revision"].as_u64().unwrap());
        let record = fs::read(f.record()).unwrap();
        let (mut outside, _) = crate::persistence::load(&f.path).unwrap();
        assert!(outside.requires.contains("scene-slides"));
        outside.meta.title = "Edited outside Crtalo".into();
        crate::persistence::write_private(&f.path, &outside).unwrap();
        let edited = fs::read(&f.path).unwrap();
        let conflict = f.call("get_state", json!({})).unwrap_err();
        assert!(
            conflict
                .to_string()
                .contains("Drawing conflict at recorded revision 2"),
            "{conflict}"
        );
        assert_eq!(conflict["external_digest"], checksum(&edited));
        assert_eq!(fs::read(&f.path).unwrap(), edited);
        assert_eq!(fs::read(f.record()).unwrap(), record);
    }

    #[test]
    fn recordless_interrupted_save_requires_explicit_digest_bound_recovery() {
        let f = JobFixture::new();
        fs::remove_file(f.record()).unwrap();
        let original = fs::read(&f.path).unwrap();
        let backup = preserve_before_save(&f.path, f.path.parent().unwrap(), &original).unwrap();
        let mut document: Document = serde_json::from_slice(&original).unwrap();
        document.meta.title = "after interrupted first edit".into();
        crate::persistence::write_private(&f.path, &document).unwrap();
        let current = fs::read(&f.path).unwrap();
        let conflict = f.call("get_state", json!({})).unwrap_err();
        assert!(
            conflict
                .to_string()
                .contains("recordless legacy save was interrupted")
        );
        assert_eq!(conflict["external_digest"], checksum(&current));
        assert_eq!(fs::read(&backup).unwrap(), original);
        assert!(!f.record().exists());
        assert!(
            f.shape(
                conflict["recorded_revision"].as_u64().unwrap(),
                "unapproved"
            )
            .is_err()
        );
        let accepted = f.call("canvas_open", json!({"accept_external":true,"revision":conflict["recorded_revision"],"external_digest":conflict["external_digest"]})).unwrap();
        assert_eq!(fs::read(&f.path).unwrap(), current);
        assert_eq!(fs::read(&backup).unwrap(), original);
        assert!(
            accepted["interrupted_backups"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v.as_str() == backup.to_str())
        );
        assert_eq!(
            f.call("get_state", json!({})).unwrap()["revision"],
            accepted["revision"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn editable_file_symlink_and_fifo_are_refused_without_following_or_blocking() {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::symlink;
        let mut f = JobFixture::new();
        f.service.token = Arc::new("unit-token".into());
        let original = fs::read(&f.path).unwrap();
        let outside = f.root.join("outside.rune-canvas.json");
        let mut secret = Document::default();
        secret.meta.title = "OUTSIDE_SECRET_NEVER_RETURN".into();
        fs::write(&outside, serde_json::to_vec(&secret).unwrap()).unwrap();
        fs::remove_file(&f.path).unwrap();
        symlink(&outside, &f.path).unwrap();
        for (name, args) in [
            ("get_state", json!({})),
            ("canvas_open", json!({})),
            ("export", json!({"format":"svg"})),
            ("open_in_editor", json!({})),
            (
                "canvas_open",
                json!({"accept_external":true,"revision":0,"external_digest":"0".repeat(64)}),
            ),
        ] {
            let error = f.call(name, args).unwrap_err();
            assert!(!error.to_string().contains("OUTSIDE_SECRET_NEVER_RETURN"));
        }
        let http = || {
            let mut headers = axum::http::HeaderMap::new();
            headers.insert(
                axum::http::header::AUTHORIZATION,
                "Bearer unit-token".parse().unwrap(),
            );
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime
                .block_on(super::super::get_file(
                    axum::extract::State(f.service.clone()),
                    headers,
                    axum::extract::Path((f.id.clone(), "drawing.rune-canvas.json".to_string())),
                ))
                .status()
        };
        assert_eq!(http(), axum::http::StatusCode::NOT_FOUND);
        assert_eq!(
            fs::read(&outside).unwrap(),
            serde_json::to_vec(&secret).unwrap()
        );
        fs::remove_file(&f.path).unwrap();
        let name = CString::new(f.path.as_os_str().as_bytes()).unwrap();
        // SAFETY: name is a valid, NUL-terminated path in this test's private directory.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        let (tx, rx) = std::sync::mpsc::channel();
        let service = f.service.clone();
        let id = f.id.clone();
        std::thread::spawn(move || {
            let _ = tx.send(run(&service, "get_state", json!({"id":id})));
        });
        assert!(
            rx.recv_timeout(Duration::from_secs(2))
                .expect("FIFO blocked the canvas mutex")
                .is_err()
        );
        assert_eq!(http(), axum::http::StatusCode::NOT_FOUND);
        fs::remove_file(&f.path).unwrap();
        fs::write(&f.path, original).unwrap();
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
        assert!(f.accept(1).is_err());
        assert_eq!(fs::read(&f.path).unwrap(), b"{invalid");
        assert_eq!(fs::read(f.record()).unwrap(), old_record);
        fs::remove_file(&f.path).unwrap();
        assert!(f.call("get_state", json!({})).is_err());
        assert!(
            f.call(
                "canvas_open",
                json!({"accept_external":true,"revision":1,"external_digest":"0".repeat(64)})
            )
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
            (
                "canvas_open",
                json!({"accept_external":true,"revision":1,"external_digest":checksum(&drawing)}),
            ),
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
        let mut document = Document {
            embed_assets: true,
            ..Document::default()
        };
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
        stored.baseline_sha256 = None;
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
    fn every_advertised_headless_tool_is_routed_and_lists_each_field_once() {
        let f = JobFixture::new();
        for advertised in crate::canvas_api::tools(crate::canvas_api::Profile::Headless) {
            let name = advertised["name"].as_str().unwrap();
            let none = Vec::new();
            let required = advertised["inputSchema"]["required"]
                .as_array()
                .unwrap_or(&none);
            for (index, field) in required.iter().enumerate() {
                assert!(
                    !required[..index].contains(field),
                    "{name} lists {field} twice"
                );
            }
            // These are served by the service itself or by the editor's own list, not by tool().
            if matches!(
                name,
                "canvas_open"
                    | "import_copy"
                    | "export"
                    | "wait"
                    | "list"
                    | "stamps"
                    | "open_in_editor"
                    | "create_drawing"
                    | "get_drawing"
            ) {
                continue;
            }
            // An empty call reaches the drawing dispatch and fails on the missing id; it is not "Unknown".
            assert!(
                tool(&f.service, name, &json!({})).is_some(),
                "{name} is advertised but not routed"
            );
        }
    }

    #[test]
    fn a_fresh_window_lease_refuses_writes_and_a_stale_one_does_not() {
        use crate::file_lease::Holder;
        let f = JobFixture::new();
        let shape =
            json!({"revision":0,"shapes":[{"id":"box","kind":"rect","at":[5,5],"box":[80,50]}]});
        // A window in another live process (pid 1), refreshed just now.
        f.service
            .leases
            .plant(&f.path, Holder::Window, 1, "Plan", 0);
        let refused = f.call("shapes", shape.clone()).unwrap_err();
        assert!(
            refused
                .to_string()
                .contains("open in a Crtalo window (Plan)"),
            "{refused}"
        );
        assert!(f.call("get_state", json!({})).is_ok(), "reads keep working");
        // Nothing was written by the refused call.
        let (doc, _) = crate::persistence::load(&f.path).unwrap();
        assert!(doc.elements.is_empty());

        // Once the window's record is stale, the write goes through and this service records itself.
        f.service
            .leases
            .plant(&f.path, Holder::Window, 1, "Plan", 60);
        let written = f.call("shapes", shape).unwrap();
        assert_eq!(written["revision"], 1);
        assert_eq!(
            f.service.leases.current(&f.path).unwrap().holder,
            Holder::Headless
        );
    }

    #[test]
    fn headless_routes_edit_content_and_timeline_edit_by_element_id() {
        let f = JobFixture::new();
        let placed = f
            .call(
                "place",
                json!({"revision":0,"markdown":"# Notes","at":[40,40],"element_id":"notes"}),
            )
            .unwrap();
        let card = f
            .call(
                "edit_content",
                json!({"revision":placed["revision"],"edits":[{"id":"notes","markdown":"# Changed"}]}),
            )
            .unwrap();
        assert_eq!(card["revision"], placed["revision"].as_u64().unwrap() + 1);

        let placed = f
            .call(
                "place",
                json!({"revision":card["revision"],"timeline":"timeline\nlane home Home\nlane work Work\ntrack ana #e03131 Ana\n1990 start ana home Born\n","at":[40,200],"element_id":"tl1"}),
            )
            .unwrap();
        let edited = f
            .call(
                "timeline_edit",
                json!({"revision":placed["revision"],"element_id":"tl1","ops":[{"op":"add_lane","id":"club","label":"Club"}]}),
            )
            .unwrap();
        assert_eq!(edited["revision"], placed["revision"].as_u64().unwrap() + 1);
        let (doc, _) = crate::persistence::load(&f.path).unwrap();
        let timeline = doc.elements.iter().find(|e| e.id == "tl1").unwrap();
        let source = &timeline.timeline.as_ref().unwrap().text;
        assert!(source.contains("lane club Club"), "{source}");
        // Without element_id there is no timeline to edit, so the call fails and changes nothing.
        let before = fs::read(&f.path).unwrap();
        assert!(
            f.call(
                "timeline_edit",
                json!({"revision":edited["revision"],"ops":[{"op":"add_lane","id":"x","label":"X"}]}),
            )
            .is_err()
        );
        assert_eq!(fs::read(&f.path).unwrap(), before);
    }

    #[test]
    fn headless_routes_chart_edit_by_element_id() {
        let f = JobFixture::new();
        let placed = f
            .call(
                "place",
                json!({"revision":0,"chart":"chart bar\ntitle Sales\ndata\nQuarter,Sales\nQ1,120\nQ2,135\n","at":[40,40],"element_id":"c1"}),
            )
            .unwrap();
        let edited = f
            .call(
                "chart_edit",
                json!({"revision":placed["revision"],"element_id":"c1","ops":[{"op":"set_type","type":"line"}]}),
            )
            .unwrap();
        assert_eq!(edited["revision"], placed["revision"].as_u64().unwrap() + 1);
        let (doc, _) = crate::persistence::load(&f.path).unwrap();
        let chart = doc.elements.iter().find(|e| e.id == "c1").unwrap();
        let source = &chart.chart.as_ref().unwrap().text;
        assert!(source.starts_with("chart line"), "{source}");
        // Without element_id there is no chart to edit, so the call fails and changes nothing.
        let before = fs::read(&f.path).unwrap();
        assert!(
            f.call(
                "chart_edit",
                json!({"revision":edited["revision"],"ops":[{"op":"set_type","type":"pie"}]}),
            )
            .is_err()
        );
        assert_eq!(fs::read(&f.path).unwrap(), before);
    }

    #[test]
    fn headless_routes_picture_to_the_picture_it_names() {
        let f = JobFixture::new();
        let (mut doc, _) = crate::persistence::load(&f.path).unwrap();
        // The sidecar form older builds wrote: the image stays beside the file, not embedded.
        doc.embed_assets = false;
        let bytes = b"a screenshot by content hash";
        let name = crate::assets::name_for(bytes, "png");
        let mut shot = crate::scene::Element::new("image", 10.0, 10.0);
        shot.id = "shot1".into();
        (shot.x, shot.y, shot.w, shot.h) = (400.0, 150.0, 200.0, 100.0);
        shot.image = Some(crate::scene::ImageData {
            asset: name.clone(),
            natural: [200.0, 100.0],
            ..Default::default()
        });
        doc.elements.push(shot);
        fs::write(&f.path, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
        let folder = asset_dir(f.path.parent().unwrap());
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join(&name), bytes).unwrap();
        assert_eq!(f.accept(0).unwrap()["revision"], 1);
        let redacted = f
            .call(
                "picture",
                json!({"revision":1,"picture":"shot1","action":"redact","rect":[420,180,160,24]}),
            )
            .unwrap();
        assert_eq!(redacted["revision"], 2);
    }

    #[test]
    fn reopening_with_a_paper_sets_it_and_one_export_side_is_enough() {
        let f = JobFixture::new();
        let opened = f.call("canvas_open", json!({"paper":"#bfe3ff"})).unwrap();
        assert_eq!(opened["revision"], 0);
        let saved = fs::read_to_string(&f.path).unwrap();
        assert!(
            saved.contains("bfe3ff"),
            "the paper is saved with the drawing"
        );
        // A width alone is not refused for the missing height.
        if let Err(e) = f.call(
            "export",
            json!({"format":"png","width":800,"theme":"purple"}),
        ) {
            assert!(!e.to_string().contains("required when width"), "{e}");
        }
    }

    #[test]
    fn reopening_with_a_size_resizes_the_page_and_keeps_the_mode() {
        let f = JobFixture::new();
        let first = f.call("canvas_open", json!({"mode":"diagram"})).unwrap();
        let revision = first["revision"].clone();
        let resized = f.call("canvas_open", json!({"size":[7040,1000]})).unwrap();
        assert_eq!(resized["resized"], true);
        assert_eq!(resized["mode"], "diagram");
        assert_eq!(resized["revision"], revision);
        assert_eq!(resized["canvas"][2], 7040.0);
        // The record keeps it, and the same size again is not a change.
        let again = f.call("canvas_open", json!({"size":[7040,1000]})).unwrap();
        assert_eq!(again["canvas"][2], 7040.0);
        assert!(again.get("resized").is_none(), "{again}");
    }

    #[test]
    fn reopening_with_a_mode_switches_the_saved_drawing_and_reports_it() {
        let f = JobFixture::new();
        let (mut doc, _) = crate::persistence::load(&f.path).unwrap();
        // The sidecar form older builds wrote: the image stays beside the file, not embedded.
        doc.embed_assets = false;
        let bytes = b"a screenshot by content hash";
        let name = crate::assets::name_for(bytes, "png");
        let mut shot = crate::scene::Element::new("image", 10.0, 10.0);
        shot.id = "shot1".into();
        (shot.x, shot.y, shot.w, shot.h) = (400.0, 150.0, 200.0, 100.0);
        shot.image = Some(crate::scene::ImageData {
            asset: name.clone(),
            natural: [200.0, 100.0],
            ..Default::default()
        });
        doc.elements.push(shot);
        fs::write(&f.path, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
        let folder = asset_dir(f.path.parent().unwrap());
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join(&name), bytes).unwrap();
        assert_eq!(f.accept(0).unwrap()["revision"], 1);
        let spotlight =
            json!({"revision":1,"picture":"shot1","action":"spotlight","rect":[420,160,100,50]});

        // Reopened in diagram mode: the drawing is diagram now, and a picture is not changed.
        let diagram = f.call("canvas_open", json!({"mode":"diagram"})).unwrap();
        assert_eq!(diagram["mode"], "diagram");
        assert_eq!(diagram["revision"], 1);
        let refused = f
            .call("picture", spotlight.clone())
            .unwrap_err()
            .to_string();
        assert!(refused.contains("draw mode"), "{refused}");

        // Reopened with draw: the switch is kept by the record, so a fresh reopen says so too.
        let draw = f.call("canvas_open", json!({"mode":"draw"})).unwrap();
        assert_eq!(draw["mode"], "draw");
        let again = f.call("canvas_open", json!({})).unwrap();
        assert_eq!(again["mode"], "draw");
        let lit = f.call("picture", spotlight).unwrap();
        assert_eq!(lit["revision"], 2);
    }

    #[test]
    fn reopening_without_a_mode_keeps_the_saved_mode() {
        let f = JobFixture::new();
        let diagram = f.call("canvas_open", json!({"mode":"diagram"})).unwrap();
        assert_eq!(diagram["mode"], "diagram");
        let kept = f.call("canvas_open", json!({})).unwrap();
        assert_eq!(kept["mode"], "diagram");
        assert_eq!(kept["revision"], 0);
    }

    #[test]
    fn recovery_and_edits_reject_missing_or_corrupted_assets_before_writing() {
        let f = JobFixture::new();
        let record = fs::read(f.record()).unwrap();
        let (mut doc, _) = crate::persistence::load(&f.path).unwrap();
        // The sidecar form older builds wrote: the image stays beside the file, not embedded.
        doc.embed_assets = false;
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
        assert!(f.accept(0).is_err());
        assert_eq!(fs::read(&f.path).unwrap(), external);
        assert_eq!(fs::read(f.record()).unwrap(), record);
        let folder = asset_dir(f.path.parent().unwrap());
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join(&name), bytes).unwrap();
        assert_eq!(f.accept(0).unwrap()["revision"], 1);
        doc.meta.title = "Second external edit".into();
        fs::write(&f.path, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
        external = fs::read(&f.path).unwrap();
        let accepted = f.accept(1).unwrap();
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
        assert!(f.accept(2).is_err());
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
        let mut document = Document {
            embed_assets: true,
            ..Document::default()
        };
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
        let mut document = Document {
            embed_assets: true,
            ..Document::default()
        };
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
        stored.baseline_sha256 = None;
        let record = serde_json::to_vec(&stored).unwrap();
        fs::write(f.record(), &record).unwrap();
        let mut artifact = document;
        artifact
            .embedded_assets
            .insert(name.clone(), STANDARD.encode(image));
        for version in [crate::scene::VERSION, crate::scene::EMBEDDED_VERSION] {
            artifact.version = version;
            let bytes = serde_json::to_vec_pretty(&artifact).unwrap();
            fs::write(&f.path, &bytes).unwrap();
            assert_eq!(f.call("get_state", json!({})).unwrap()["revision"], 7);
            assert_eq!(fs::read(&f.path).unwrap(), bytes);
            assert_eq!(fs::read(f.record()).unwrap(), record);
        }
        // Both migrations left a baseline at revision 7. A later external edit must still find a
        // content-checked recorded copy instead of failing as ambiguous.
        artifact.meta.title = "Legacy external".into();
        let external = serde_json::to_vec_pretty(&artifact).unwrap();
        fs::write(&f.path, &external).unwrap();
        let conflict = f.call("get_state", json!({})).unwrap_err();
        let accepted = f.call(
            "canvas_open",
            json!({"accept_external":true,"revision":7,"external_digest":conflict["external_digest"]}),
        )
        .unwrap();
        assert_eq!(accepted["revision"], 8);
        assert_eq!(fs::read(&f.path).unwrap(), external);
        let previous: Document = serde_json::from_slice(
            &fs::read(accepted["previous_document_backup"].as_str().unwrap()).unwrap(),
        )
        .unwrap();
        assert!(previous.elements.iter().any(|e| e.id == "legacy-picture"));
        assert!(previous.embedded_assets.contains_key(&name));
    }

    #[test]
    fn legacy_record_reloads_embedded_bytes_after_the_shared_cache_is_pruned() {
        use std::io::Cursor;
        let f = JobFixture::new();
        let shared = f.root.join("pruned-shared-cache");
        let old_cache = crate::assets::EMBEDDED_FOLDER.with(|slot| slot.replace(Some(shared)));
        let picture = image::RgbaImage::from_pixel(2, 2, image::Rgba([19, 53, 241, 255]));
        let mut encoded = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(picture)
            .write_to(&mut encoded, image::ImageFormat::Png)
            .unwrap();
        let png = encoded.into_inner();
        let name = crate::assets::name_for(&png, "png");

        let (mut document, _) = crate::persistence::load(&f.path).unwrap();
        document.embed_assets = true;
        let mut image = crate::scene::Element::new("image", 10.0, 10.0);
        image.id = "legacy-picture".into();
        image.w = 40.0;
        image.h = 40.0;
        image.image = Some(crate::scene::ImageData {
            asset: name.clone(),
            natural: [2.0, 2.0],
            ..Default::default()
        });
        document.elements.push(image);
        crate::scene::retire_default_fills(&mut document);

        // Write the exact bytes the embedded writer produces, using a source folder that is then
        // discarded. Only the editable file carries the image; neither cache has it.
        let source = f.root.join("legacy-source");
        fs::create_dir(&source).unwrap();
        fs::write(source.join(&name), &png).unwrap();
        let embedded =
            crate::persistence::embedded(&document, std::slice::from_ref(&source)).unwrap();
        let bytes = serde_json::to_vec_pretty(&embedded).unwrap();
        fs::write(&f.path, &bytes).unwrap();

        let mut stored = read_stored(f.path.parent().unwrap()).unwrap().unwrap();
        stored.document = document;
        stored.revision = 9;
        stored.artifact_sha256 = None;
        stored.baseline_sha256 = None;
        fs::write(f.record(), serde_json::to_vec(&stored).unwrap()).unwrap();
        fs::remove_dir_all(&source).unwrap();

        let dir = f.path.parent().unwrap();
        assert!(!embedded_cache(dir).exists());
        assert_eq!(f.call("get_state", json!({})).unwrap()["revision"], 9);
        assert_eq!(fs::read(embedded_cache(dir).join(&name)).unwrap(), png);

        // The next load must not depend on the previous per-job cache either.
        fs::remove_dir_all(embedded_cache(dir)).unwrap();
        assert_eq!(f.call("canvas_open", json!({})).unwrap()["revision"], 9);
        assert_eq!(fs::read(embedded_cache(dir).join(&name)).unwrap(), png);
        assert_eq!(fs::read(&f.path).unwrap(), bytes, "a read rewrote the file");

        crate::assets::EMBEDDED_FOLDER.with(|slot| {
            slot.replace(old_cache);
        });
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
        let target = plan::scope_video_target(
            &d,
            &spec::ExportScope::Everything,
            spec::Crop::Drawing,
            target,
            &[],
            true,
            None,
        );
        let shown = plan::frame(target, None, None, 1600).world;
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
            e.brush = Some(Brush::Ink);
            e.style.stroke_width = 60.0;
            d.elements.push(e);
        }
        for show_tip in [false, true] {
            let target = look::padded(look::ink_bounds(&d).unwrap());
            let target = plan::scope_video_target(
                &d,
                &spec::ExportScope::Everything,
                spec::Crop::Drawing,
                target,
                &[],
                show_tip,
                None,
            );
            let shown = plan::frame(target, None, None, 1600).world;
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
            let target = plan::scope_video_target(
                &d,
                &spec::ExportScope::Everything,
                spec::Crop::Drawing,
                target,
                &[],
                show_tip,
                None,
            );
            let shown = plan::frame(target, None, None, 1600).world;
            for step in 0..60 {
                let time = step as f32 * 0.1;
                let moment = crate::replay::moment(&d, time, Some(6.0), show_tip);
                pieces += moment
                    .elements
                    .iter()
                    .filter(|e| e.id.starts_with("crtalo-replay-"))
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
            "crtalo-headless-stamps-{}",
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
        let root = base.join(format!("crtalo-export-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    /// Three frames side by side: a drawing with no scene elements, which the camera follows.
    fn three_frames(fixture: &JobFixture) {
        fixture
            .call(
                "shapes",
                json!({"revision":0,"shapes":[
                    {"id":"f1","kind":"frame","at":[0,0],"box":[300,200]},
                    {"id":"f2","kind":"frame","at":[400,0],"box":[300,200]},
                    {"id":"f3","kind":"frame","at":[800,0],"box":[300,200]}
                ]}),
            )
            .unwrap();
    }

    #[test]
    fn a_video_may_run_five_minutes_with_or_without_scenes() {
        let plain = JobFixture::new();
        // A plain two-minute replay is accepted now: the camera stays fixed and the job starts.
        let started = plain
            .call(
                "export",
                json!({"format":"mp4","seconds":120,"camera":"fixed"}),
            )
            .unwrap();
        assert_eq!(started["camera"], "fixed");
        let _ = plain.call("wait", json!({"seconds":30}));
        let long = plain
            .call(
                "export",
                json!({"format":"mp4","seconds":301,"camera":"fixed"}),
            )
            .unwrap_err();
        assert!(long.to_string().contains("300"), "{long}");

        let framed = JobFixture::new();
        three_frames(&framed);
        // Scenes share the same five-minute ceiling.
        let long = framed
            .call("export", json!({"format":"mp4","seconds":301}))
            .unwrap_err();
        assert!(long.to_string().contains("300"), "{long}");
    }

    #[test]
    fn pages_per_scene_is_a_pdf_of_the_whole_drawing_and_is_refused_otherwise() {
        let plain = JobFixture::new();
        plain.shape(0, "box").unwrap();
        let none = plain
            .call("export", json!({"format":"pdf","pages":"scenes"}))
            .unwrap_err();
        assert!(none.to_string().contains("no scenes or frames"), "{none}");

        let framed = JobFixture::new();
        three_frames(&framed);
        let picture = framed
            .call("export", json!({"format":"png","pages":"scenes"}))
            .unwrap_err();
        assert!(picture.to_string().contains("PDF only"), "{picture}");
        // scope "scenes" with pages "scenes" is the deck itself, so it is not refused for its scope.
        if let Err(deck) = framed.call(
            "export",
            json!({"format":"pdf","pages":"scenes","scope":"scenes"}),
        ) {
            assert!(!deck.to_string().contains("\"scope\""), "{deck}");
        }
        let scoped = framed
            .call(
                "export",
                json!({"format":"pdf","pages":"scenes","scope":"outside"}),
            )
            .unwrap_err();
        assert!(scoped.to_string().contains("slide deck"), "{scoped}");
        let cropped = framed
            .call(
                "export",
                json!({"format":"pdf","pages":"scenes","crop":"page"}),
            )
            .unwrap_err();
        assert!(
            cropped.to_string().contains("crop does not apply"),
            "{cropped}"
        );
        let window = framed
            .call(
                "export",
                json!({"format":"pdf","pages":"scenes","chrome":true}),
            )
            .unwrap_err();
        assert!(
            window.to_string().contains("not the app window"),
            "{window}"
        );
        let replay = framed
            .call("export", json!({"format":"pdf","rest":"first"}))
            .unwrap_err();
        assert!(replay.to_string().contains("not a replay"), "{replay}");
        let unknown = framed
            .call("export", json!({"format":"pdf","pages":"slides"}))
            .unwrap_err();
        assert!(unknown.to_string().contains("pages"), "{unknown}");
    }

    #[test]
    fn speed_and_scene_hold_are_validated_before_a_render_starts() {
        let plain = JobFixture::new();
        plain.shape(0, "box").unwrap();
        let both = plain
            .call("export", json!({"format":"mp4","seconds":8,"speed":2}))
            .unwrap_err();
        assert!(
            both.to_string().contains("either seconds or speed"),
            "{both}"
        );
        for speed in [0.1_f64, 11.0] {
            let error = plain
                .call("export", json!({"format":"mp4","speed":speed}))
                .unwrap_err();
            assert!(error.to_string().contains("0.25–10"), "{error}");
        }
        let picture = plain
            .call("export", json!({"format":"png","speed":2}))
            .unwrap_err();
        assert!(picture.to_string().contains("MP4 and GIF"), "{picture}");
        let fixed_hold = plain
            .call("export", json!({"format":"mp4","scene_hold":2}))
            .unwrap_err();
        assert!(
            fixed_hold.to_string().contains("follows scenes"),
            "{fixed_hold}"
        );
        let too_long = plain
            .call("export", json!({"format":"mp4","scene_hold":31}))
            .unwrap_err();
        assert!(too_long.to_string().contains("0–30"), "{too_long}");
        // A small drawing at 4x is under two seconds and is still a valid speed-driven video.
        let started = plain
            .call("export", json!({"format":"mp4","speed":4}))
            .expect("a short speed-driven video starts");
        assert_eq!(started["status"], "running");
        let _ = plain.call("wait", json!({"seconds":30}));
    }

    #[test]
    fn the_scenes_camera_needs_scenes_or_frames_and_captions_need_scenes() {
        let empty = JobFixture::new();
        let error = empty
            .call("export", json!({"format":"mp4","camera":"scenes"}))
            .unwrap_err();
        assert!(error.to_string().contains("no scenes or frames"), "{error}");
        let captions = empty
            .call("export", json!({"format":"mp4","captions":true}))
            .unwrap_err();
        assert!(captions.to_string().contains("Captions"), "{captions}");
        let bad = empty
            .call("export", json!({"format":"mp4","camera":"zoom"}))
            .unwrap_err();
        assert!(bad.to_string().contains("camera"), "{bad}");
    }

    #[test]
    fn the_export_style_is_draw_or_slides_and_slides_are_checked_before_a_render() {
        let fixture = JobFixture::new();
        let shaped = fixture.shape(0, "box").unwrap();
        let placed = fixture
            .call(
                "scenes",
                json!({"revision": shaped["revision"], "set": [
                    {"at": [0, 0], "box": [300, 200]},
                    {"at": [400, 0], "box": [300, 200]},
                ]}),
            )
            .unwrap();
        assert_eq!(placed["scenes"][0]["show_for"], 5.0);
        let refused = |args: Value| fixture.call("export", args).unwrap_err().to_string();
        // Slides draw nothing, so a speed is refused.
        let speed = refused(json!({"format":"mp4","camera":"scenes","style":"slides","speed":2}));
        assert!(speed.contains("Slides draw nothing"), "{speed}");
        // A picture is not a slideshow.
        let picture = refused(json!({"format":"png","style":"slides"}));
        assert!(picture.contains("MP4 or GIF"), "{picture}");
        // A fixed camera would be one still frame.
        let fixed = refused(json!({"format":"mp4","camera":"fixed","style":"slides"}));
        assert!(fixed.contains("fixed"), "{fixed}");
        // In slides, scene_hold is the time on screen: 0.5 to 120 seconds.
        let hold =
            refused(json!({"format":"mp4","camera":"scenes","style":"slides","scene_hold":0.2}));
        assert!(hold.contains("0.5"), "{hold}");
        // A length too short for the glides and the minimum slide times names the shortest.
        let short = refused(json!({"format":"mp4","camera":"scenes","style":"slides","seconds":2}));
        assert!(short.contains("need at least"), "{short}");
        let unknown = refused(json!({"format":"mp4","style":"dance"}));
        assert!(unknown.contains("style"), "{unknown}");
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
    fn a_crop_by_scene_id_exports_exactly_the_scene_wherever_it_sits() {
        let mut d = Document::default();
        let mut scene = crate::scene::Element::new("scene", 0.0, 0.0);
        scene.id = "c".into();
        (scene.x, scene.y, scene.w, scene.h) = (400.0, 300.0, 300.0, 200.0);
        d.elements.push(scene);
        // The export takes the scene's [x, y, w, h] as its target and frames exactly that.
        let target = crate::canvas_api::scenes::frame_of(&d, "c").unwrap();
        assert_eq!(target, [400.0, 300.0, 300.0, 200.0]);
        let shown = plan::frame(target, None, None, 1600).world;
        assert!(geometry::inside(target, shown, 0.5), "{shown:?}");
        assert!(
            (shown[0] - 400.0).abs() < 0.5 && (shown[1] - 300.0).abs() < 0.5,
            "{shown:?}"
        );
    }

    #[test]
    fn a_paced_export_that_runs_past_a_minute_says_so_in_its_answer() {
        let f = JobFixture::new();
        // A long zigzag of ink: at a quarter of natural pace it plays for well over a minute.
        let points: Vec<[f32; 2]> = (0..3000)
            .map(|i| [(i * 37 % 1000) as f32, (i * 53 % 800) as f32])
            .collect();
        f.call("draw", json!({"revision":0,"strokes":[{"points": points}]}))
            .unwrap();
        let started = f
            .call(
                "export",
                json!({"format":"mp4","speed":0.25,"camera":"fixed"}),
            )
            .unwrap();
        let notes = started["notes"].to_string();
        assert!(
            notes.contains("At speed 0.25 this replay lasts") && notes.contains("pass seconds"),
            "{notes}"
        );
    }

    #[test]
    fn a_long_paced_video_says_how_long_it_lasts_and_how_to_fix_it() {
        assert_eq!(
            long_replay_note(Some(ExportFormat::Mp4), false, 124.0, Some(1.0)).as_deref(),
            Some("At speed 1 this replay lasts 124 s; pass seconds for a fixed length.")
        );
        // A slideshow's length comes from its slides, with no speed.
        assert_eq!(
            long_replay_note(Some(ExportFormat::Gif), false, 90.0, None).as_deref(),
            Some("This replay lasts 90 s; pass seconds for a fixed length.")
        );
        // Exactly a minute is not long; a length asked for is never noted; stills are not videos.
        assert_eq!(
            long_replay_note(Some(ExportFormat::Mp4), false, 60.0, Some(1.0)),
            None
        );
        assert_eq!(
            long_replay_note(Some(ExportFormat::Mp4), true, 124.0, Some(1.0)),
            None
        );
        assert_eq!(
            long_replay_note(Some(ExportFormat::Png), false, 124.0, Some(1.0)),
            None
        );
        assert_eq!(long_replay_note(None, false, 124.0, None), None);
    }

    #[test]
    fn every_format_including_video_is_named_with_its_scope() {
        let dir = scratch("scoped-names");
        for extension in ["png", "svg", "pdf", "mp4", "gif"] {
            let scoped = export_file(&dir, &export_label("drawing", "scenes"), extension);
            fs::write(&scoped, b"x").unwrap();
            let name = scoped.file_name().unwrap().to_string_lossy().into_owned();
            assert!(
                name.starts_with("export-drawing-scenes-001."),
                "{extension}: {name}"
            );
            let whole = export_file(&dir, &export_label("drawing", "everything"), extension);
            let name = whole.file_name().unwrap().to_string_lossy().into_owned();
            assert!(
                name.starts_with("export-drawing-001."),
                "{extension}: {name}"
            );
        }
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

    #[test]
    fn script_is_listed_and_routed_only_when_enabled() {
        let f = JobFixture::new();
        let entry = |on: bool| {
            script::force_enabled(Some(on));
            crate::canvas_api::tools(Profile::Headless)
                .into_iter()
                .filter(|t| t["name"] == "script")
                .collect::<Vec<Value>>()
        };
        let code = json!({"id": f.id, "revision": 0, "code": "return 1"});

        assert!(entry(false).is_empty());
        script::force_enabled(Some(false));
        assert!(tool(&f.service, "script", &code).is_none());
        assert!(!crate::canvas_api::instructions(Profile::Headless).contains("script tool"));

        let listed = entry(true);
        assert_eq!(listed.len(), 1, "the script tool is listed once");
        let required = listed[0]["inputSchema"]["required"].as_array().unwrap();
        assert_eq!(required.len(), 2, "{required:?}");
        for name in ["id", "revision"] {
            assert!(required.contains(&json!(name)), "{name} is not required");
        }
        assert_eq!(
            listed[0]["inputSchema"]["properties"]["code"]["maxLength"],
            200_000
        );
        assert!(crate::canvas_api::instructions(Profile::Headless).contains("script tool"));
        script::force_enabled(None);
    }

    #[test]
    fn script_refuses_bad_arguments_before_it_runs_anything() {
        let f = JobFixture::new();
        script::force_enabled(Some(true));
        let revision = f.call("get_state", json!({})).unwrap()["revision"]
            .as_u64()
            .unwrap();
        let code = "canvas.shapes({shapes:[]}); return 1";

        let missing = f
            .call("script", json!({"code": code}))
            .unwrap_err()
            .to_string();
        assert!(missing.contains("revision is required"), "{missing}");

        let stale = f
            .call("script", json!({"revision": revision + 7, "code": code}))
            .unwrap_err()
            .to_string();
        assert!(
            stale.contains("it changed since you last saw it"),
            "{stale}"
        );

        let no_code = f
            .call("script", json!({"revision": revision}))
            .unwrap_err()
            .to_string();
        assert!(no_code.contains("code is required"), "{no_code}");

        let not_text = f
            .call("script", json!({"revision": revision, "code": 5}))
            .unwrap_err()
            .to_string();
        assert!(not_text.contains("code is required"), "{not_text}");

        let long = "x".repeat(script::MAX_SOURCE + 1);
        let too_long = f
            .call("script", json!({"revision": revision, "code": long}))
            .unwrap_err()
            .to_string();
        assert!(too_long.contains("longer than"), "{too_long}");

        assert_eq!(
            f.call("get_state", json!({})).unwrap()["revision"],
            revision
        );
        script::force_enabled(None);
    }

    #[test]
    fn a_library_and_memory_carry_from_one_script_to_the_next_and_a_failure_keeps_neither() {
        let f = JobFixture::new();
        script::force_enabled(Some(true));
        let revision = f.call("get_state", json!({})).unwrap()["revision"].clone();
        let set = f
            .call(
                "script",
                json!({"revision": revision, "library": "function box(id, x) { return { id, kind: 'rect', at: [x, 0], box: [40, 30] } }"}),
            )
            .unwrap();
        assert_eq!(set["ok"], true, "{set}");
        assert_eq!(set["library_lines"], 1);
        let used = f
            .call(
                "script",
                json!({"revision": set["revision"], "code": "canvas.shapes({ shapes: [box('a', 0), box('b', 60)] }); memory.set('made', ['a', 'b']); return memory.get('made').length"}),
            )
            .unwrap();
        assert_eq!(used["value"], 2, "{used}");
        assert_eq!(used["memory_keys"][0], "made");
        // A failing run changes neither the library nor the memory.
        let failed = f
            .call(
                "script",
                json!({"revision": used["revision"], "library": "function box() { return 1 }", "code": "memory.set('made', []); throw new Error('no')", "on_error": "rollback"}),
            )
            .unwrap_err();
        assert_eq!(failed["rolled_back"], true, "{failed}");
        let after = f
            .call(
                "script",
                json!({"revision": used["revision"], "code": "return [box('c', 0).kind, memory.get('made').length]"}),
            )
            .unwrap();
        assert_eq!(after["value"], json!(["rect", 2]), "{after}");
        script::force_enabled(None);
    }

    #[test]
    fn script_adds_three_shapes_as_one_saved_revision() {
        let f = JobFixture::new();
        script::force_enabled(Some(true));
        let before = f.call("get_state", json!({})).unwrap()["revision"]
            .as_u64()
            .unwrap();
        let code = "for (let i = 0; i < 3; i++) canvas.shapes({shapes:[{id:'b'+i, kind:'rect', at:[i*100,0], box:[80,50]}]}); return canvas.ids().length";
        let out = f
            .call("script", json!({"revision": before, "code": code}))
            .unwrap();
        assert_eq!(out["ok"], true, "{out}");
        assert_eq!(out["calls"], 4, "three shapes and one ids()");
        let revision = out["revision"].as_u64().unwrap();
        assert!(revision > before);

        let state = f.call("get_state", json!({})).unwrap();
        assert_eq!(state["revision"], revision);
        let shown = state.to_string();
        for id in ["b0", "b1", "b2"] {
            assert!(shown.contains(&format!("\"{id}\"")), "{id} is not shown");
        }
        // The save is on disk, so a fresh open reads the three elements back.
        let saved: Value = serde_json::from_slice(&fs::read(&f.path).unwrap()).unwrap();
        assert_eq!(saved["elements"].as_array().unwrap().len(), 3);
        script::force_enabled(None);
    }

    #[test]
    fn by_default_a_script_that_throws_keeps_and_saves_what_ran_before() {
        let f = JobFixture::new();
        script::force_enabled(Some(true));
        script::force_engine(Some("rust"));
        let before = f.call("get_state", json!({})).unwrap()["revision"]
            .as_u64()
            .unwrap();
        let code = "canvas.shapes({shapes:[{id:'kept', kind:'rect', at:[0,0], box:[80,50]}]}); throw new Error('boom')";
        let err = f
            .call("script", json!({"revision": before, "code": code}))
            .unwrap_err();
        assert_eq!(err["kept"], true, "{err}");
        assert_eq!(err["rolled_back"], false);
        let revision = err["revision"].as_u64().unwrap();
        assert!(revision > before);
        let saved = fs::read_to_string(&f.path).unwrap();
        assert!(saved.contains("\"kept\""), "the kept shape is on disk");
        script::force_engine(None);
        script::force_enabled(None);
    }

    #[test]
    fn interrupted_script_sidecars_follow_the_checked_drawing_revision() {
        let f = JobFixture::new();
        let dir = f.path.parent().unwrap();
        let rev = f.call("get_state", json!({})).unwrap()["revision"]
            .as_u64()
            .unwrap();
        let checkpoint = |label: &str| ScriptCheckpoint {
            library: format!("function {label}() {{}}"),
            memory: serde_json::from_value(json!({"which": label})).unwrap(),
            session: Some(STANDARD.encode(label.as_bytes())),
        };
        let put = |before_revision, after_revision| {
            let journal = ScriptJournal {
                before_revision,
                after_revision,
                before: checkpoint("old"),
                after: checkpoint("new"),
            };
            fs::write(
                dir.join(SCRIPT_JOURNAL),
                serde_json::to_vec(&journal).unwrap(),
            )
            .unwrap();
        };
        // The document has not committed: even partially written new files go back.
        put(rev, rev + 1);
        fs::write(dir.join(SCRIPT_MEMORY), b"corrupt partial state").unwrap();
        f.call("get_state", json!({})).unwrap();
        let state = script_context(dir).unwrap();
        assert_eq!(state.memory["which"], "old");
        assert_eq!(state.session.as_deref(), Some(&b"old"[..]));
        assert!(!dir.join(SCRIPT_JOURNAL).exists());

        // The document committed: complete all sidecars from the new checkpoint.
        put(rev + 1, rev);
        // Simulate a filesystem error after the earlier sidecars have been written.
        fs::remove_file(dir.join(SCRIPT_SESSION)).unwrap();
        fs::create_dir(dir.join(SCRIPT_SESSION)).unwrap();
        assert!(f.call("get_state", json!({})).is_err());
        assert!(
            dir.join(SCRIPT_JOURNAL).exists(),
            "failed recovery lost its journal"
        );
        fs::remove_dir(dir.join(SCRIPT_SESSION)).unwrap();
        f.call("get_state", json!({})).unwrap();
        let state = script_context(dir).unwrap();
        assert_eq!(state.memory["which"], "new");
        assert_eq!(state.session.as_deref(), Some(&b"new"[..]));
        assert!(state.library.contains("function new"));

        // Neither revision matches: refuse rather than guessing or deleting evidence.
        put(rev + 1, rev + 2);
        assert!(f.call("get_state", json!({})).is_err());
        assert!(dir.join(SCRIPT_JOURNAL).exists());
    }

    #[test]
    fn switching_to_rust_invalidates_a_stale_typescript_session() {
        let Some(fake) = script_ts::testing::fake() else {
            return;
        };
        let f = JobFixture::new();
        script::force_enabled(Some(true));
        script::force_engine(Some("ts"));
        script_ts::force_runtime(Some(Some(fake.runtime.clone())));
        script_ts::force_bundle(Some(fake.bundle.clone()));
        let rev = f.call("get_state", json!({})).unwrap()["revision"].clone();
        let first = f
            .call("script", json!({"revision":rev,"code":"first"}))
            .unwrap();
        let session = f.path.parent().unwrap().join(SCRIPT_SESSION);
        assert!(session.exists());
        script::force_engine(Some("rust"));
        let rust = f
            .call(
                "script",
                json!({"revision":first["revision"],"code":"memory.set('rust', true)"}),
            )
            .unwrap();
        assert!(!session.exists());
        script::force_engine(Some("ts"));
        let next = f
            .call("script", json!({"revision":rust["revision"],"code":"next"}))
            .unwrap();
        assert!(next["value"]["session_in"].is_null(), "{next}");
        script::force_enabled(None);
        script::force_engine(None);
        script_ts::force_runtime(None);
        script_ts::force_bundle(None);
    }

    #[test]
    fn a_script_that_throws_saves_nothing() {
        let f = JobFixture::new();
        script::force_enabled(Some(true));
        let before = f.call("get_state", json!({})).unwrap()["revision"]
            .as_u64()
            .unwrap();
        let bytes = fs::read(&f.path).unwrap();
        let code = "canvas.shapes({shapes:[{id:'rolled-back', kind:'rect', at:[0,0], box:[80,50]}]}); throw new Error('boom')";
        let err = f
            .call(
                "script",
                json!({"revision": before, "code": code, "on_error": "rollback"}),
            )
            .unwrap_err();
        assert_eq!(err["ok"], false, "{err}");
        assert_eq!(err["rolled_back"], true);
        assert_eq!(err["revision"], before);

        let state = f.call("get_state", json!({})).unwrap();
        assert_eq!(state["revision"], before);
        assert!(!state.to_string().contains("rolled-back"));
        assert_eq!(fs::read(&f.path).unwrap(), bytes, "the file was rewritten");
        script::force_enabled(None);
    }
    #[test]
    fn a_script_that_succeeds_keeps_its_engine_session_and_a_failure_keeps_the_old_one() {
        let Some(fake) = script_ts::testing::fake() else {
            eprintln!("skipped: no bun or node to run the fake engine");
            return;
        };
        let f = JobFixture::new();
        script::force_enabled(Some(true));
        script::force_engine(Some("ts"));
        script_ts::force_runtime(Some(Some(fake.runtime.clone())));
        script_ts::force_bundle(Some(fake.bundle.clone()));
        let session = f.path.parent().unwrap().join(SCRIPT_SESSION);
        let revision = f.call("get_state", json!({})).unwrap()["revision"].clone();

        let first = f
            .call("script", json!({"revision": revision, "code": "return 1"}))
            .unwrap();
        assert_eq!(first["ok"], true, "{first}");
        assert_eq!(first["engine"], "ts");
        assert_eq!(first["session"], true);
        let saved = fs::read(&session).unwrap();
        assert!(saved.starts_with(&b"bytes-of-run-"[..]));

        let failed = f
            .call(
                "script",
                json!({"revision": first["revision"], "code": "fail", "on_error": "rollback"}),
            )
            .unwrap_err();
        assert_eq!(failed["rolled_back"], true, "{failed}");
        assert_eq!(failed["engine"], "ts");
        assert!(failed.get("session").is_none(), "{failed}");
        assert_eq!(
            fs::read(&session).unwrap(),
            saved,
            "a failed run wrote the session"
        );

        let reset = f
            .call(
                "script",
                json!({"revision": first["revision"], "code": "return 3", "reset": true}),
            )
            .unwrap();
        assert_eq!(reset["value"]["reset_in"], true, "{reset}");
        assert_ne!(fs::read(&session).unwrap(), saved);

        script::force_enabled(None);
        script::force_engine(None);
        script_ts::force_runtime(None);
        script_ts::force_bundle(None);
    }

    #[test]
    fn granular_clears_persist_with_their_checkpoint_only() {
        let f = JobFixture::new();
        script::force_enabled(Some(true));
        script::force_engine(Some("rust"));
        let mut revision = f.call("get_state", json!({})).unwrap()["revision"]
            .as_u64()
            .unwrap();
        let call = |args: Value| f.call("script", args);
        // Seed a library and a memory entry.
        let seeded = call(json!({"revision": revision, "code": "memory.set('a', 1); return helper()", "library": "function helper() { return 7 }"})).unwrap();
        assert_eq!(seeded["value"], 7, "{seeded}");
        assert_eq!(seeded["memory_keys"], json!(["a"]));
        revision = seeded["revision"].as_u64().unwrap();
        // Clearing memory alone leaves the library working.
        let cleared = call(json!({"revision": revision, "code": "return [memory.get('a'), helper()]", "clear": ["memory"]})).unwrap();
        assert_eq!(cleared["value"], json!([null, 7]), "{cleared}");
        assert_eq!(cleared["clear"], json!(["memory"]));
        assert_eq!(cleared["clear_persisted"], true);
        revision = cleared["revision"].as_u64().unwrap();
        // A rolled-back failure does not persist its clear: the library survives.
        let failed = call(json!({"revision": revision, "code": "return helper()", "clear": ["library"], "on_error": "rollback"})).unwrap_err();
        // helper still exists for this run (the clear applies to what the run starts from is
        // beside the point): with rollback the saved library is untouched either way below.
        let _ = failed;
        let still = call(json!({"revision": revision, "code": "return helper()"})).unwrap();
        assert_eq!(still["value"], 7, "{still}");
        revision = still["revision"].as_u64().unwrap();
        // A successful clear of the library persists on its own (no code needed).
        let gone = call(json!({"revision": revision, "clear": ["library"]})).unwrap();
        assert_eq!(gone["clear_persisted"], true, "{gone}");
        revision = gone["revision"].as_u64().unwrap();
        let broken = call(json!({"revision": revision, "code": "return helper()"}));
        assert!(broken.is_err(), "helper survived its clear: {broken:?}");
        // Bad clear values are refused before anything runs.
        for bad in [json!(["bogus"]), json!("memory"), json!([1])] {
            let refused = call(json!({"revision": revision, "code": "return 1", "clear": bad}));
            assert!(refused.is_err(), "{bad} accepted");
        }
        // Library and clear-library together conflict.
        let conflict = call(
            json!({"revision": revision, "code": "return 1", "library": "function g() {}", "clear": ["library"]}),
        );
        assert!(conflict.is_err(), "{conflict:?}");
        script::force_engine(None);
        script::force_enabled(None);
    }

    #[test]
    fn scripts_on_two_drawings_run_in_parallel() {
        let Some(fake) = script_ts::testing::fake() else {
            eprintln!("skipped: no bun or node to run the fake engine");
            return;
        };
        // The rendezvous fake only answers once both drawings' runs have started, so a
        // serialized service (or a one-worker pool) cannot pass: the first run would time
        // out waiting for the second.
        let dir = fake.bundle.parent().unwrap().join("rendezvous");
        fs::create_dir_all(&dir).unwrap();
        let bundle = r#"import readline from "node:readline";
import fs from "node:fs";
const dir = "__DIR__";
const send = (m) => process.stdout.write(JSON.stringify(m) + "\n");
const runs = new Map();
send({ type: "ready", engine: "fake", version: "rendezvous", api: 2, pid: process.pid });
readline.createInterface({ input: process.stdin }).on("line", (line) => {
  const message = JSON.parse(line);
  if (message.type === "run") {
    fs.writeFileSync(dir + "/started-" + message.key, "x");
    let saw = false;
    const start = Date.now();
    while (Date.now() - start < 5000) {
      if (fs.readdirSync(dir).filter((n) => n.startsWith("started-")).length >= 2) { saw = true; break; }
      Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 10);
    }
    runs.set(message.run, saw);
    send({ type: "call", run: message.run, call: 1, tool: "shapes",
      args: { shapes: [{ id: "rr" + message.run + "-" + process.pid, kind: "rect", at: [0, 0], box: [80, 50] }] } });
  } else if (message.type === "reply") {
    send({ type: "done", run: message.run, ok: true,
      value: { saw_other: runs.get(message.run), pid: process.pid },
      logs: [], memory: {}, session: Buffer.from("s").toString("base64") });
    runs.delete(message.run);
  }
});
"#
        .replace("__DIR__", &dir.to_string_lossy());
        fs::write(&fake.bundle, bundle).unwrap();
        let f = JobFixture::new();
        let second = run(&f.service, "canvas_open", json!({"title": "Second"})).unwrap();
        let second_id = second["id"].as_str().unwrap().to_owned();
        script::force_enabled(Some(true));
        let first_rev = f.call("get_state", json!({})).unwrap()["revision"].clone();
        let second_rev =
            run(&f.service, "get_state", json!({"id": second_id.clone()})).unwrap()["revision"]
                .clone();
        let first_id = f.id.clone();
        let runtime = fake.runtime.clone();
        let bundle_path = fake.bundle.clone();
        let service = &f.service;
        let (one, two) = std::thread::scope(|scope| {
            let first = scope.spawn(|| {
                script::force_enabled(Some(true));
                script_ts::force_runtime(Some(Some(runtime.clone())));
                script_ts::force_bundle(Some(bundle_path.clone()));
                script::force_engine(Some("ts"));
                run(
                    service,
                    "script",
                    json!({"id": first_id.clone(), "revision": first_rev, "code": "return 1"}),
                )
            });
            let second = scope.spawn(|| {
                script::force_enabled(Some(true));
                script_ts::force_runtime(Some(Some(runtime.clone())));
                script_ts::force_bundle(Some(bundle_path.clone()));
                script::force_engine(Some("ts"));
                run(
                    service,
                    "script",
                    json!({"id": second_id.clone(), "revision": second_rev, "code": "return 1"}),
                )
            });
            (first.join().unwrap(), second.join().unwrap())
        });
        let one = one.unwrap();
        let two = two.unwrap();
        assert_eq!(
            one["value"]["saw_other"], true,
            "first run never saw the second: {one}"
        );
        assert_eq!(
            two["value"]["saw_other"], true,
            "second run never saw the first: {two}"
        );
        assert_eq!(one["engine"], "ts");
        assert_eq!(one["engine_info"]["api"], 2);
        assert_eq!(one["engine_info"]["version"], "rendezvous");
        script::force_enabled(None);
        script::force_engine(None);
        script_ts::force_runtime(None);
        script_ts::force_bundle(None);
    }

    #[test]
    fn a_crashing_runtime_fails_the_script_and_the_next_one_recovers() {
        let Some(fake) = script_ts::testing::fake() else {
            eprintln!("skipped: no bun or node to run the fake engine");
            return;
        };
        fs::write(
            &fake.bundle,
            "process.stdout.write(JSON.stringify({type:'ready',version:'x',api:2})+'\\n'); process.stdin.on('data', () => process.exit(3)); setInterval(() => {}, 1000);",
        )
        .unwrap();
        let f = JobFixture::new();
        script::force_enabled(Some(true));
        script::force_engine(Some("ts"));
        script_ts::force_runtime(Some(Some(fake.runtime.clone())));
        script_ts::force_bundle(Some(fake.bundle.clone()));
        let revision = f.call("get_state", json!({})).unwrap()["revision"].clone();
        let crashed = f
            .call("script", json!({"revision": revision, "code": "return 1"}))
            .unwrap_err();
        assert_eq!(crashed["rolled_back"], true, "{crashed}");
        assert_eq!(crashed["engine"], "ts");
        assert_eq!(
            f.call("get_state", json!({})).unwrap()["revision"],
            revision
        );
        let Some(good) = script_ts::testing::fake() else {
            return;
        };
        script_ts::force_runtime(Some(Some(good.runtime.clone())));
        script_ts::force_bundle(Some(good.bundle.clone()));
        let recovered = f
            .call("script", json!({"revision": revision, "code": "return 1"}))
            .unwrap();
        assert_eq!(recovered["ok"], true, "{recovered}");
        script::force_enabled(None);
        script::force_engine(None);
        script_ts::force_runtime(None);
        script_ts::force_bundle(None);
    }
}

#[cfg(test)]
mod project_tests {
    use super::*;
    use std::sync::{Arc, Mutex, atomic::AtomicUsize};

    /// Removes a test folder when the test ends, even when an assertion fails.
    struct Tree(PathBuf);
    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir =
            project::test_base().join(format!("crtalo-project-{name}-{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        fs::canonicalize(dir).unwrap()
    }

    /// A service with its own job root. The project folders are made by each test.
    fn service() -> (Service, Tree) {
        let root = scratch("svc");
        private_dir(&root.join("live")).unwrap();
        let service = Service {
            token: Arc::new(String::new()),
            root: Arc::new(root.clone()),
            active: Arc::new(AtomicUsize::new(0)),
            prompt_lock: Arc::new(Mutex::new(())),
            prompt_client: Arc::new(Mutex::new(None)),
            canvas_lock: Arc::new(Mutex::new(())),
            live: Arc::new(Mutex::new(std::collections::HashMap::new())),
            live_directory: Arc::new(root.join("live")),
            import_root: None,
            leases: crate::file_lease::Registry::at(root.join("leases")),
        };
        (service, Tree(root))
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

    fn open_in(service: &Service, folder: &Path, title: &str) -> Value {
        run(
            service,
            "canvas_open",
            json!({"title": title, "folder": folder.to_str().unwrap()}),
        )
        .unwrap()
    }

    fn id_of(reply: &Value) -> String {
        reply["id"].as_str().unwrap().to_owned()
    }

    fn rect(n: i64) -> Value {
        json!([{"id": format!("box{n}"), "kind": "rect", "at": [5, 5 + n * 60], "box": [80, 50]}])
    }

    #[test]
    fn a_project_drawing_is_edited_in_the_project_and_its_job_keeps_no_copy() {
        let (service, root) = service();
        let guard = Tree(scratch("fox-chat"));
        let project = guard.0.clone();
        let opened = open_in(&service, &project, "Fox");
        let id = id_of(&opened);
        let document = project.join(".crtalo/drawings/fox.rune-canvas.json");
        assert_eq!(
            PathBuf::from(opened["document_path"].as_str().unwrap()),
            document
        );
        assert_eq!(
            opened["folder"].as_str().unwrap(),
            project.to_str().unwrap()
        );
        assert!(document.is_file());
        let job = root.0.join(&id);
        assert!(job.join(project::LOCATION_FILE).is_file());
        assert!(!job.join("drawing.rune-canvas.json").exists());
        let before = fs::read(&document).unwrap();
        let drawn = run(
            &service,
            "shapes",
            json!({"id": id, "revision": 0, "shapes": rect(0)}),
        )
        .unwrap();
        assert_eq!(drawn["revision"], 1);
        assert_ne!(fs::read(&document).unwrap(), before);
    }

    #[test]
    fn two_drawings_with_the_same_title_get_numbered_files() {
        let (service, _root) = service();
        let guard = Tree(scratch("two-foxes"));
        let project = guard.0.clone();
        open_in(&service, &project, "Fox");
        let second = open_in(&service, &project, "Fox");
        assert_eq!(
            PathBuf::from(second["document_path"].as_str().unwrap()),
            project.join(".crtalo/drawings/fox-2.rune-canvas.json")
        );
        assert!(
            project
                .join(".crtalo/drawings/fox.rune-canvas.json")
                .is_file()
        );
    }

    #[test]
    fn exports_of_a_project_drawing_are_numbered_in_its_export_folder() {
        // The service renders through the app binary, which unit tests cannot start, so the naming
        // is checked on the host that every export uses.
        let (service, root) = service();
        let guard = Tree(scratch("exports"));
        let project = guard.0.clone();
        let opened = open_in(&service, &project, "Fox");
        let dir = root.0.join(id_of(&opened));
        let host = ServiceHost {
            local: render::LocalHost::new(dir.clone(), asset_dir(&dir), &[]),
            dir: dir.clone(),
            exports: export_dir(&dir),
            location: location(&dir),
            crop: "drawing".into(),
            scope: "everything".into(),
            only: Vec::new(),
        };
        let first = host.export_path("drawing", "svg");
        assert_eq!(
            first,
            project.join(".crtalo/drawings/export/fox-drawing-001.svg")
        );
        fs::write(&first, b"one").unwrap();
        let second = host.export_path("drawing", "svg");
        assert_eq!(
            second,
            project.join(".crtalo/drawings/export/fox-drawing-002.svg")
        );
        let relative = host
            .location
            .as_ref()
            .and_then(|l| l.relative(&second))
            .unwrap();
        assert_eq!(relative, ".crtalo/drawings/export/fox-drawing-002.svg");
    }

    #[test]
    fn a_drawing_without_a_folder_stays_in_the_job_folder_and_says_so() {
        let (service, root) = service();
        let opened = run(&service, "canvas_open", json!({"title": "Plain"})).unwrap();
        let job = root.0.join(id_of(&opened));
        assert!(!job.join(project::LOCATION_FILE).exists());
        assert_eq!(
            PathBuf::from(opened["document_path"].as_str().unwrap()),
            job.join("drawing.rune-canvas.json")
        );
        assert!(opened.get("folder").is_none());
        assert!(
            opened["warnings"][0]
                .as_str()
                .unwrap()
                .contains("private folder"),
            "{opened}"
        );
    }

    #[test]
    fn a_folder_that_is_relative_missing_or_hidden_is_refused_and_nothing_is_created() {
        let (service, root) = service();
        let guard = Tree(scratch("refused"));
        let project = guard.0.clone();
        let hidden = project.join(".hidden").join("proj");
        fs::create_dir_all(&hidden).unwrap();
        let before = fs::read_dir(&root.0).unwrap().count();
        for folder in [
            "relative/dir".to_string(),
            project.join("missing").display().to_string(),
            hidden.display().to_string(),
        ] {
            let refused = run(
                &service,
                "canvas_open",
                json!({"title": "Fox", "folder": folder}),
            );
            assert!(refused.is_err(), "{folder} was accepted");
        }
        assert_eq!(
            fs::read_dir(&root.0).unwrap().count(),
            before,
            "no job was made"
        );
        assert!(
            !project.join(".crtalo").exists(),
            "no project folder was made"
        );
        let opened = open_in(&service, &project, "Fox");
        let refused = run(
            &service,
            "canvas_open",
            json!({"id": id_of(&opened), "folder": project.to_str().unwrap()}),
        )
        .unwrap_err();
        assert!(
            refused.to_string().contains("only used for a new drawing"),
            "{refused}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_drawings_folder_replaced_by_a_symlink_is_refused_on_the_next_call() {
        let (service, root) = service();
        let guard = Tree(scratch("swap"));
        let project = guard.0.clone();
        let target = root.0.join("elsewhere");
        fs::create_dir_all(&target).unwrap();
        let opened = open_in(&service, &project, "Fox");
        let id = id_of(&opened);
        let drawings = project.join(".crtalo/drawings");
        fs::rename(&drawings, project.join(".crtalo/drawings-moved")).unwrap();
        std::os::unix::fs::symlink(&target, &drawings).unwrap();
        let refused = run(
            &service,
            "shapes",
            json!({"id": id, "revision": 0, "shapes": rect(0)}),
        )
        .unwrap_err();
        assert!(
            refused.to_string().contains("not a plain folder"),
            "{refused}"
        );
        assert_eq!(
            fs::read_dir(&target).unwrap().count(),
            0,
            "nothing written through the link"
        );
    }

    #[test]
    fn an_edit_made_outside_crtalo_to_a_project_drawing_is_a_conflict() {
        let (service, _root) = service();
        let guard = Tree(scratch("external"));
        let project = guard.0.clone();
        let opened = open_in(&service, &project, "Fox");
        let id = id_of(&opened);
        run(
            &service,
            "shapes",
            json!({"id": id, "revision": 0, "shapes": rect(0)}),
        )
        .unwrap();
        let document = project.join(".crtalo/drawings/fox.rune-canvas.json");
        let (mut outside, _) = crate::persistence::load(&document).unwrap();
        outside.meta.title = "Edited outside".into();
        crate::persistence::write_private(&document, &outside).unwrap();
        let digest = checksum(&fs::read(&document).unwrap());
        let conflict = run(&service, "get_state", json!({"id": id})).unwrap_err();
        assert_eq!(conflict["external_digest"], digest);
    }

    #[test]
    fn a_drawing_file_already_in_the_project_is_adopted_once_and_then_edited_in_place() {
        let (service, _root) = service();
        let guard = Tree(scratch("adopt"));
        let project = guard.0.clone();
        open_in(&service, &project, "Fox");
        let drawings = project.join(".crtalo/drawings");
        let plan = drawings.join("plan.rune-canvas.json");
        fs::copy(drawings.join("fox.rune-canvas.json"), &plan).unwrap();
        let folder = project.to_str().unwrap();
        let first = run(
            &service,
            "canvas_open",
            json!({"folder": folder, "file": "plan.rune-canvas.json"}),
        )
        .unwrap();
        assert_eq!(
            PathBuf::from(first["document_path"].as_str().unwrap()),
            plan
        );
        let again = run(
            &service,
            "canvas_open",
            json!({"folder": folder, "file": "plan.rune-canvas.json"}),
        )
        .unwrap();
        assert_eq!(
            again["id"], first["id"],
            "a second call reopens the same job"
        );
        let before = fs::read(&plan).unwrap();
        let drawn = run(
            &service,
            "shapes",
            json!({"id": id_of(&again), "revision": again["revision"], "shapes": rect(0)}),
        )
        .unwrap();
        assert_eq!(
            drawn["revision"],
            json!(again["revision"].as_u64().unwrap() + 1)
        );
        assert_ne!(
            fs::read(&plan).unwrap(),
            before,
            "the same file was rewritten"
        );
        let missing = run(
            &service,
            "canvas_open",
            json!({"folder": folder, "file": "nope.rune-canvas.json"}),
        )
        .unwrap_err();
        assert!(missing.to_string().contains("No such drawing"), "{missing}");
    }

    #[test]
    fn list_with_a_folder_shows_its_drawings_and_the_files_nobody_opened() {
        let (service, _root) = service();
        let guard = Tree(scratch("list"));
        let project = guard.0.clone();
        let opened = open_in(&service, &project, "Fox");
        let drawings = project.join(".crtalo/drawings");
        fs::copy(
            drawings.join("fox.rune-canvas.json"),
            drawings.join("loose.rune-canvas.json"),
        )
        .unwrap();
        let listed = run(
            &service,
            "list",
            json!({"folder": project.to_str().unwrap()}),
        )
        .unwrap();
        let entries = listed["drawings"].as_array().unwrap();
        let ours = entries
            .iter()
            .find(|e| e["id"] == json!(id_of(&opened)))
            .expect("the project drawing is listed");
        assert_eq!(ours["folder"].as_str().unwrap(), project.to_str().unwrap());
        assert_eq!(
            PathBuf::from(ours["document_path"].as_str().unwrap()),
            drawings.join("fox.rune-canvas.json")
        );
        let loose = entries
            .iter()
            .find(|e| e["file"] == "loose.rune-canvas.json")
            .expect("the unopened file is listed");
        assert_eq!(loose["status"], "not opened");
        assert!(loose.get("id").is_none());
    }

    #[test]
    fn before_save_backups_never_appear_beside_a_project_drawing() {
        let (service, root) = service();
        let guard = Tree(scratch("backups"));
        let project = guard.0.clone();
        let opened = open_in(&service, &project, "Fox");
        let id = id_of(&opened);
        let mut revision = opened["revision"].clone();
        for n in 0..3 {
            let drawn = run(
                &service,
                "shapes",
                json!({"id": id, "revision": revision, "shapes": rect(n)}),
            )
            .unwrap();
            revision = drawn["revision"].clone();
        }
        assert_eq!(revision, json!(3));
        let names: Vec<String> = fs::read_dir(project.join(".crtalo/drawings"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(names.iter().all(|n| !n.contains("before-")), "{names:?}");
        let job_names: Vec<String> = fs::read_dir(root.0.join(&id))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            job_names
                .iter()
                .all(|n| !n.starts_with("drawing-before-save-"))
        );
    }
}
