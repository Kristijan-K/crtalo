//! Persistence and conflict recovery: the on-disk record, baseline snapshots, loading
//! with conflict detection, the one save/commit path, and owner-approved recovery.
//! Callers hold the drawing lock and the document file lock; nothing here knows about
//! tools or rendering beyond the preview bytes a look already produced.

use super::super::{Job, Service, read_job, valid_id, write_job};
use crate::canvas_api::{Draft, Mode, Problems, Profile, ToolResult, geometry, project, render};
use crate::scene::{Document, Stage};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;
#[derive(Serialize, Deserialize)]
pub(super) struct Stored {
    pub(super) document: Document,
    pub(super) revision: u64,
    pub(super) canvas: [f32; 4],
    pub(super) mode: String,
    pub(super) dark: bool,
    pub(super) brief: String,
    pub(super) looks: u32,
    pub(super) strokes_since_look: u32,
    pub(super) stage: Option<Stage>,
    /// Exact bytes of the editable file paired with this record. Missing in older records.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) artifact_sha256: Option<String>,
    /// Digest of the self-contained baseline saved independently of editor caches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) baseline_sha256: Option<String>,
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
            document: (*d.document).clone(),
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

pub(super) fn dir(s: &Service, id: &str) -> Result<PathBuf, String> {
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
pub(super) fn asset_dir(dir: &Path) -> PathBuf {
    crate::assets::folder_for(&document_path(dir))
}
/// The location a job folder records, if it has one. Only a folder that passed `dir` reaches here.
pub(super) fn location(dir: &Path) -> Option<project::Location> {
    project::read(dir).ok().flatten()
}
/// The editable file: in the project when the job has a location, else in the job folder.
pub(super) fn document_path(dir: &Path) -> PathBuf {
    location(dir).map_or_else(|| dir.join("drawing.rune-canvas.json"), |l| l.document())
}
/// Where a job's exports go: the project's export folder, else the job folder.
pub(super) fn export_dir(dir: &Path) -> PathBuf {
    location(dir).map_or_else(|| dir.to_path_buf(), |l| l.exports())
}
/// The host a drawing's own calls render with. New images go to the job's private cache, never
/// beside a project's file. A project drawing's folder of drawings is readable for `place`, so an
/// export can be placed back on its drawing.
pub(super) fn drawing_host(dir: &Path, assets: &[PathBuf]) -> render::LocalHost {
    let mut host = render::LocalHost::new(dir.to_path_buf(), embedded_cache(dir), assets);
    // A style or template board has no project folder of drawings: its place is only its own board.
    host.project = location(dir)
        .filter(|l| l.style.is_none() && l.template.is_none())
        .map(|l| l.drawings());
    host
}
pub(super) fn embedded_cache(dir: &Path) -> PathBuf {
    dir.join(".headless-embedded-assets")
}
pub(super) fn checksum(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(super) fn read_stored(dir: &Path) -> Result<Option<Stored>, String> {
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
pub(super) enum LoadError {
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
                "Drawing conflict at recorded revision {revision}: {reason}. The editable file and record have not been overwritten. Preserve the job folder and review the current file. After the owner confirms that exact file, run crtalo.open with id {id}, accept_external:true, revision:{revision}, and external_digest from this conflict ({}). This does not merge changes.",
                digest
                    .as_deref()
                    .unwrap_or("unavailable; repair or save a copy first")
            ),
        }
    }
}
impl LoadError {
    pub(super) fn to_mcp(&self) -> Value {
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

pub(super) fn is_digest(value: &str) -> bool {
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
pub(super) fn load(s: &Service, id: &str) -> Result<(Draft, Job, PathBuf, Vec<u8>), LoadError> {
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
                canvas: crate::export::spec::default_page(),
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
    super::script_tx::recover_script_journal(&dir, stored.revision)?;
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
    // Expired workspaces go, and the locked ones show in get_state (workspace.rs).
    super::workspace::attach(&dir, &mut draft);
    Ok((draft, job, dir, bytes))
}

/// Preserve the exact old file until the new file and record are both durable. In particular,
/// canvas.json does not itself contain embedded image bytes. A hard link is constant-space and
/// survives our atomic replacement; Crtalo writers cooperate through the document lock.
pub(super) fn preserve_before_save(
    path: &Path,
    dir: &Path,
    before: &[u8],
) -> Result<PathBuf, String> {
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
pub(super) fn save(draft: &Draft, dir: &Path, before: Option<&[u8]>) -> Result<(), String> {
    let path = document_path(dir);
    let previous = read_stored(dir).ok().flatten();
    // Every drawing this service saves is one self-contained file: its images are embedded in it.
    // A drawing saved before this rule is written in the new form by its next save. The file and
    // the record name the same form, and a reload reads the embedded file back as this version.
    let mut current = draft.stage();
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
    // A project drawing (in .crtalo/drawings) joins the editor's project index, so the
    // Projects explorer and Ctrl+O find agent-made projects without a scan. Best-effort.
    crate::app::projects::register_drawing_file(&path);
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
pub(super) fn claim_for_writing(s: &Service, dir: &Path, label: &str) -> Result<(), String> {
    let path = document_path(dir);
    if let Some(record) = s.leases.current(&path)
        && record.holder == crate::file_lease::Holder::Window
        && record.pid != std::process::id()
    {
        return Err(format!(
            "This drawing is open in a Crtalo window ({}). Use crtalo.open with live:true (in a script with no id) to draw in that window, or close it there first.",
            record.label
        ));
    }
    s.leases
        .record_activity(&path, crate::file_lease::Holder::Headless, label)
}

pub(super) fn failure(e: impl Into<String>) -> Value {
    ToolResult::error(e).to_mcp()
}
pub(super) fn checked(problems: Problems) -> Result<(), Value> {
    problems.check().map_err(|p| ToolResult::from(p).to_mcp())
}
pub(super) fn result(r: Result<Value, Value>) -> Value {
    r.unwrap_or_else(|e| e)
}

/// Explicitly adopt the editable file, never replacing it. The prior record is retained so the
/// choice is recoverable; callers must supply the revision from the conflict and owner consent.
pub(super) fn accept_external(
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
            canvas: crate::export::spec::default_page(),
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
    invalidate_preview(&dir)?;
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

/// Removes a superseded revision's cached preview and review counters. The job record
/// is cleared by the caller, but the files themselves must go too: a later pointer to a
/// preview must never be able to resurrect a rendering of the old page, paper or mode.
fn invalidate_preview(dir: &Path) -> Result<(), String> {
    for name in ["preview.png", "review.json"] {
        match fs::remove_file(dir.join(name)) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("Cannot clear stale preview {name}: {e}")),
        }
    }
    Ok(())
}

/// Saves a changed draft and marks its job succeeded, the one save path for edits. Caller holds the document lock.
pub(super) fn commit(
    s: &Service,
    dir: &Path,
    job: &mut Job,
    draft: &Draft,
    before: &[u8],
) -> Result<(), Value> {
    claim_for_writing(s, dir, &draft.document.meta.title).map_err(failure)?;
    invalidate_preview(dir).map_err(failure)?;
    job.png = None;
    job.png_path = None;
    job.mp4 = None;
    job.mp4_path = None;
    job.gif = None;
    job.gif_path = None;
    // A background script's answer describes the run that made it; a new save retires it.
    job.result = None;
    // A background run saves under its own running record: its answer is written once the save is
    // done, so `wait` never sees it succeed without its result (script_jobs.rs `finish`).
    if job.stage != "script" {
        job.status = "succeeded".into();
        job.stage = "ready".into();
    }
    job.error = None;
    write_job(s, job).map_err(failure)?;
    save(draft, dir, Some(before)).map_err(failure)?;
    Ok(())
}

/// Records the review a look leaves beside the drawing.
pub(super) fn write_review(dir: &Path, draft: &Draft) -> Result<(), Value> {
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
pub(super) fn write_preview(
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
