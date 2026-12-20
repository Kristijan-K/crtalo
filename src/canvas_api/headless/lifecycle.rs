//! Drawing lifecycle: opening (including adoption of a project file and metadata
//! changes on reopen), creating and importing drawings, and the read-side catalogue
//! (list, wait, stamps, open_in_editor). Creation claims a project file name under
//! the catalogue lock only until the claim is published; every other path here runs
//! under the drawing's own lock.

use super::super::{Job, Service, private_dir, read_job, valid_id, write_job};
use super::persistence::{
    LoadError, accept_external, checked, commit, dir, document_path, embedded_cache, failure,
    is_digest, load, location, read_stored, save,
};
use crate::canvas_api::{
    self, Draft, Mode, Profile, ToolResult,
    args::{Object, Problems},
    colour, geometry, live, look, project,
};
use crate::scene::Document;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use uuid::Uuid;
/// Crtalo's own folders and the job root: a project folder may not be inside any of them.
pub(crate) fn private_folders(s: &Service) -> Vec<PathBuf> {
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

/// The id of the job recording `wanted`, if one does. Best-effort catalogue scan (capped,
/// like adoption): unreadable job folders are skipped. Callers serializing claims hold
/// `catalogue_lock`, so every in-flight claim is already published in its job folder.
pub(super) fn job_with_location(s: &Service, wanted: &project::Location) -> Option<String> {
    let entries = fs::read_dir(s.root.as_ref()).ok()?;
    for entry in entries.flatten().take(10_000) {
        let id = entry.file_name().to_string_lossy().into_owned();
        if !valid_id(&id) {
            continue;
        }
        let Ok(job_dir) = dir(s, &id) else { continue };
        if project::read(&job_dir).ok().flatten().as_ref() == Some(wanted) {
            return Some(id);
        }
    }
    None
}

/// Claims the first free file name for a new project drawing. The caller holds
/// `catalogue_lock` until it has published the location in the new job folder.
/// `project::claim_name` alone only sees files already on disk, which misses a claim
/// whose owner is still saving; this scan also treats published locations as taken, so
/// the lock can be dropped as soon as the location is written. A dangling symlink
/// counts as taken, as in `claim_name`.
pub(crate) fn claim_project_location(
    s: &Service,
    folder: &Path,
    title: &str,
) -> Result<project::Location, String> {
    let taken = |path: &Path| match fs::symlink_metadata(path) {
        Ok(_) => true,
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    };
    let base = project::slug(title);
    // Start where the on-disk claim would: `claim_name` finds the first name no file
    // has taken, and the loop below only has to step past published-but-unsaved claims.
    let drawings = project::Location {
        folder: folder.to_path_buf(),
        name: String::new(),
        style: None,
        template: None,
    }
    .drawings();
    let first = project::claim_name(&drawings, title);
    let mut n: u32 = if first == base {
        1
    } else {
        first
            .strip_prefix(&format!("{base}-"))
            .and_then(|rest| rest.parse().ok())
            .unwrap_or(1)
    };
    loop {
        if n > 10_000 {
            return Err("Too many drawings with this title to name a new one".into());
        }
        let name = if n == 1 {
            base.clone()
        } else {
            format!("{base}-{n}")
        };
        let candidate = project::Location {
            folder: folder.to_path_buf(),
            name,
            style: None,
            template: None,
        };
        if !taken(&candidate.document())
            && !taken(
                &candidate
                    .drawings()
                    .join(format!("{}.assets", candidate.name)),
            )
            && job_with_location(s, &candidate).is_none()
        {
            return Ok(candidate);
        }
        n += 1;
    }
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
        style: None,
        template: None,
    };
    project::verify(&wanted)?;
    let document = wanted.document();
    match fs::symlink_metadata(&document) {
        Ok(metadata) if metadata.file_type().is_file() => {}
        Ok(_) => return Err(format!("{file} is not a regular file; nothing was changed")),
        Err(_) => return Err(no_such()),
    }
    adopt_location(s, &wanted)
}

/// The id of the job that records this location, or of a new job made for it (see `adopt`). The caller has checked
/// the location's files. Catalogue claims serialize on `catalogue_lock`, which the caller holds.
pub(super) fn adopt_location(s: &Service, wanted: &project::Location) -> Result<String, String> {
    if let Some(id) = job_with_location(s, wanted) {
        return Ok(id);
    }
    let document = wanted.document();
    let id = Uuid::new_v4().simple().to_string();
    let job_dir = s.root.join(&id);
    private_dir(&job_dir)?;
    project::write(&job_dir, wanted)?;
    let job = Job {
        id: id.clone(),
        owner_pid: std::process::id(),
        owner_start: super::super::process_start(std::process::id()).unwrap_or(0),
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
        result: None,
        progress: None,
        narration: None,
        srt_path: None,
        vtt_path: None,
        notes: Vec::new(),
    };
    write_job(s, &job)?;
    // Adopting a project file also indexes its project for the editor's explorer.
    crate::app::projects::register_drawing_file(&document);
    Ok(id)
}

const PRIVATE_WARNING: &str = "Saved in Crtalo's private folder. Pass folder (your working directory) to keep drawings and exports in <folder>/.crtalo/drawings.";

pub(super) fn open(s: &Service, args: &Value, client: &str) -> Result<Value, Value> {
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
        .unwrap_or_else(crate::export::spec::default_canvas_size);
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
    // wait:false is the schema's default spelled out, so it is accepted as a no-op;
    // only asking to wait without a live window is refused.
    if !is_live && wait {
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
    if !accept && expected.is_some() && id.is_none() {
        p.add("revision", "requires a saved id");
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
    // Catalogue serialization covers only publishing a new job in the catalogue:
    // adopting a project file here (scan-and-create must be atomic) and, on the creation
    // path below, claiming a project file name until its location is written. Reopening
    // an existing drawing takes only that drawing's lock.
    let catalogue = if file.is_some() {
        Some(
            s.catalogue_lock
                .lock()
                .map_err(|_| failure("Drawing unavailable"))?,
        )
    } else {
        None
    };
    // A project file is adopted by the job that records it, or by a new job for it.
    let id = match (id, file.as_deref()) {
        (None, Some(name)) => {
            Some(adopt(s, folder.as_deref().unwrap_or_default(), name).map_err(failure)?)
        }
        (id, _) => id,
    };
    if let Some(id) = id {
        drop(catalogue);
        let lock = s.drawing_lock(&id).map_err(failure)?;
        let _guard = lock.lock().map_err(|_| failure("Drawing unavailable"))?;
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
        let (mut draft, mut job, dir, before) = load(s, &id).map_err(|e| e.to_mcp())?;
        if matches!(job.status.as_str(), "queued" | "running") {
            return Err(failure("The drawing is still being prepared"));
        }
        // A mode given on reopen is the drawing's mode from now on, as it is for a new drawing.
        // Without one the saved mode stands.
        let mode_changed = a.has("mode") && draft.mode != mode;
        // A size given on reopen resizes the page from its top left, as it would have been made;
        // what is already drawn does not move.
        let page = [draft.canvas[0], draft.canvas[1], size[0], size[1]];
        let resized = a.has("size") && draft.canvas != page;
        // A paper given on reopen is the drawing's paper from now on, as size and mode are.
        let repapered = a.has("paper") && paper.is_some() && draft.document.meta.paper != paper;
        if expected.is_some_and(|revision| revision != draft.revision) {
            return Err(failure(format!(
                "The drawing is at revision {}, not {}: look again before reopening",
                draft.revision,
                expected.unwrap()
            )));
        }
        if mode_changed || resized || repapered {
            // A metadata change is a new revision, like any edit: it requires the
            // caller's expected revision (checked above when given), commits through
            // the one save path, and invalidates the cached preview (see `commit`).
            if expected.is_none() {
                return Err(failure(
                    "revision is required to change size, paper or mode on an existing drawing; reopen with the current revision",
                ));
            }
            draft.revision = draft
                .revision
                .checked_add(1)
                .ok_or_else(|| failure("Drawing revision exhausted"))?;
            if mode_changed {
                draft.mode = mode;
            }
            if repapered {
                draft.document_mut().meta.paper = paper.clone();
                draft.paper = paper.clone();
            }
            if resized {
                draft.canvas = page;
            }
            commit(s, &dir, &mut job, &draft, &before)?;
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
    // A project drawing names its file from the title before anything is written. The
    // catalogue lock covers the claim and publishing it in the job folder; the first
    // save below then runs under this drawing's own lock, so other creations and
    // drawings are not blocked behind it. With no folder nothing shared is claimed:
    // the fresh id is the whole catalogue entry.
    let mut catalogue = None;
    let project_location = match folder.as_deref() {
        Some(requested) => {
            let folder = project::check_folder(requested, &private_folders(s)).map_err(failure)?;
            project::prepare(&folder).map_err(failure)?;
            let guard = s
                .catalogue_lock
                .lock()
                .map_err(|_| failure("Drawing unavailable"))?;
            let claimed = claim_project_location(s, &folder, &title).map_err(failure)?;
            catalogue = Some(guard);
            Some(claimed)
        }
        None => None,
    };
    let dir = s.root.join(&id);
    private_dir(&dir).map_err(failure)?;
    if let Some(location) = &project_location {
        project::write(&dir, location).map_err(failure)?;
    }
    drop(catalogue);
    let mut doc = Document {
        embed_assets: true,
        ..Document::default()
    };
    doc.meta.title = title;
    doc.meta.paper = paper;
    crate::merge::lineage::ensure_drawing_id(&mut doc);
    let mut draft = Draft::new(doc, 0, Profile::Headless, mode);
    draft.canvas = [0.0, 0.0, size[0], size[1]];
    draft.dark = theme;
    draft.paper = draft.document.meta.paper.clone();
    draft.brief = brief;
    draft.assets.push(embedded_cache(&dir));
    let lock = s.drawing_lock(&id).map_err(failure)?;
    let _guard = lock.lock().map_err(|_| failure("Drawing unavailable"))?;
    let _file_lock = crate::persistence::lock_document(&document_path(&dir)).map_err(failure)?;
    save(&draft, &dir, None).map_err(failure)?;
    let path = document_path(&dir);
    let job = Job {
        id: id.clone(),
        owner_pid: std::process::id(),
        owner_start: super::super::process_start(std::process::id()).unwrap_or(0),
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
        result: None,
        progress: None,
        narration: None,
        srt_path: None,
        vtt_path: None,
        notes: Vec::new(),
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
pub(super) fn import_copy(s: &Service, args: &Value) -> Result<Value, Value> {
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
    // The copy is a fork of the file it was read from: its base is that file's content, so the copy
    // can merge back three-way (docs/next/collab-finish.md, Track B item 1).
    let mut source = plan.document;
    let mut document = crate::merge::lineage::fork(
        &mut source,
        crate::merge::lineage::ForkHow::ImportCopy,
        "",
        crate::merge::lineage::now_ms(),
    );
    document.embed_assets = true;
    let mut draft = Draft::new(document, 0, Profile::Headless, Mode::Draw);
    draft.canvas = crate::export::spec::default_page();
    draft.paper = draft.document.meta.paper.clone();
    draft.assets.push(folder);
    save(&draft, dir, None)?;
    let path = document_path(dir);
    let job = Job {
        id: id.to_owned(),
        owner_pid: std::process::id(),
        owner_start: super::super::process_start(std::process::id()).unwrap_or(0),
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
        result: None,
        progress: None,
        narration: None,
        srt_path: None,
        vtt_path: None,
        notes: Vec::new(),
    };
    write_job(s, &job)?;
    Ok(
        json!({"id":id,"revision":0,"title":draft.document.meta.title,"canvas":geometry::report(draft.canvas),"document_path":path,"source":"copy","elements":draft.document.elements.len(),"images":images}),
    )
}

/// When a drawing's editable file was last modified, for ordering `list` results.
fn modified_now(dir: &Path) -> Option<std::time::SystemTime> {
    fs::metadata(document_path(dir))
        .and_then(|m| m.modified())
        .ok()
}

pub(super) fn list(s: &Service, args: &Value) -> Result<Value, Value> {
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
            // A drawing being edited or scripted in this service must not stall the
            // catalogue: report its recorded snapshot as busy rather than waiting for
            // its lock. (A writer in another process holds only the file lock below,
            // exactly as before.)
            let lock = match s.drawing_lock(&id) {
                Ok(lock) => lock,
                Err(_) => continue,
            };
            let _drawing_guard = match lock.try_lock() {
                Ok(guard) => guard,
                Err(_) => {
                    if let Ok(Some(stored)) = read_stored(&dir)
                        && (query.is_empty()
                            || stored.document.meta.title.to_lowercase().contains(&query))
                    {
                        drawings.push((modified_now(&dir), placed(json!({"id":id,"title":stored.document.meta.title,"revision":stored.revision,"status":"busy"}), &dir)));
                    }
                    continue;
                }
            };
            let Ok(_file_lock) = crate::persistence::lock_document(&document_path(&dir)) else {
                continue;
            };
            let modified = modified_now(&dir);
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
            json!({"file":file,"status":"not opened","hint":"crtalo.open with folder and file"}),
        );
        if files.len() == 1000 {
            break;
        }
    }
    files
}

/// The saved stamps belong to this computer, not to one drawing, so they are listed without an id.
pub(super) fn stamps(args: &Value, folder: Option<PathBuf>) -> Result<Value, Value> {
    let mut p = Problems::default();
    if args.as_object().is_some_and(|map| !map.is_empty()) {
        p.add("arguments", "this tool takes no arguments");
    }
    checked(p)?;
    Ok(canvas_api::stamp_listing(folder).to_mcp())
}

pub(super) fn wait(s: &Service, args: &Value) -> Result<Value, Value> {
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
    // A job paused at crtalo.ask (or an error) answers its waiting fields and crop pictures too.
    if job.status == "waiting"
        && let Some(result) = job.result.as_ref()
    {
        for key in [
            "kind",
            "run",
            "question",
            "findings",
            "options",
            "crops",
            "crops_omitted",
            "crop_errors",
            "error",
            "failed_call",
            "say",
            "saved",
        ] {
            if let Some(value) = result.get(key).filter(|v| !v.is_null()) {
                answer.value[key] = value.clone();
            }
        }
        if let Some(run) = result["run"].as_str() {
            for picture in super::pause::job_pictures(&s.root.join(&id), run) {
                answer.pictures.push(picture);
            }
        }
    }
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
    // The preview file is only a fallback when the job's PNG is that preview itself;
    // a missing export must not resurrect an older look. (Commits also delete the
    // stale preview file, so this is the second line of defence.)
    let is_preview = job.png_path.as_deref().is_some_and(|p| {
        PathBuf::from(p)
            .file_name()
            .is_some_and(|n| n == "preview.png")
    });
    let bytes = exported.as_deref().and_then(read).or_else(|| {
        is_preview
            .then(|| read(&s.root.join(&id).join("preview.png")))
            .flatten()
    });
    if preview
        && job.png.is_some()
        && let Some(bytes) = bytes
    {
        answer.pictures.push(canvas_api::Picture {
            mime: "image/png",
            bytes,
        });
    }
    // The latest crtalo.progress picture of a background script job.
    if job
        .progress
        .as_ref()
        .is_some_and(|progress| progress["look"] == true)
        && let Some(bytes) = read(&s.root.join(&id).join("progress.png"))
    {
        answer.pictures.push(canvas_api::Picture {
            mime: "image/png",
            bytes,
        });
    }
    Ok(answer.to_mcp())
}

pub(super) fn open_editor(s: &Service, args: &Value) -> Result<Value, Value> {
    let mut p = Problems::default();
    let a = Object::read(args, "", &[("id", &[])], &mut p);
    let id = a.text("id", 128, &mut p).unwrap_or_default();
    if id.is_empty() {
        p.add("id", "required");
    }
    checked(p)?;
    let lock = s.drawing_lock(&id).map_err(failure)?;
    let _guard = lock.lock().map_err(|_| failure("Drawing unavailable"))?;
    let dir = dir(s, &id).map_err(failure)?;
    let path = document_path(&dir);
    let _file_lock = crate::persistence::lock_document(&path).map_err(failure)?;
    crate::persistence::read_headless_bytes(&path)
        .map_err(failure)?
        .ok_or_else(|| failure("Drawing is not ready"))?;
    // A matching old drawing gains its baseline before an editor is launched. A conflict is
    // deliberately still openable, so its owner can inspect it and save a separate copy.
    let _ = load(s, &id);
    let mut open =
        Command::new(crate::process::this_program().map_err(|e| failure(e.to_string()))?);
    open.arg("--file")
        .arg(&path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    crate::process::hide_console(&mut open);
    let child = open
        .spawn()
        .map_err(|e| failure(format!("Cannot open editor: {e}")))?;
    let mut answer = ToolResult::ok(json!({"opened":true,"pid":child.id(),"path":path.clone()}));
    // The window shows the drawing's workspace leases and refuses edits in them (window_leases.rs). Say so here too,
    // so the caller knows before it looks at the window.
    if let Some(notice) = super::window_leases::editor_notice(s.root.as_ref(), &path) {
        answer.value["workspaces"] = notice["workspaces"].clone();
        answer.value["warnings"] = notice["warnings"].clone();
    }
    Ok(answer.to_mcp())
}
