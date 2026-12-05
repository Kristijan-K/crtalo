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
fn load(s: &Service, id: &str) -> Result<(Draft, Job, PathBuf), String> {
    let dir = dir(s, id)?;
    let job = read_job(s, id)?;
    let record = dir.join("canvas.json");
    let stored = if record.is_file() {
        let data = fs::read(&record).map_err(|e| e.to_string())?;
        if data.len() > 64_000_000 {
            return Err("Drawing record is too large".into());
        }
        let mut stored =
            serde_json::from_slice::<Stored>(&data).map_err(|_| "Invalid drawing record")?;
        crate::scene::retire_default_fills(&mut stored.document);
        stored
    } else {
        if job.document.is_none() {
            return Err("The drawing is not ready yet".into());
        }
        let (document, _) = crate::persistence::load(&dir.join("drawing.rune-canvas.json"))?;
        Stored {
            document,
            revision: 0,
            canvas: [0.0, 0.0, 1200.0, 800.0],
            mode: "draw".into(),
            dark: false,
            brief: String::new(),
            looks: 0,
            strokes_since_look: 0,
            stage: None,
        }
    };
    stored.document.validate()?;
    let draft = stored.draft(asset_dir(&dir));
    Ok((draft, job, dir))
}
fn save(draft: &Draft, dir: &Path) -> Result<(), String> {
    // canvas.json is the authoritative document and revision, replaced atomically together.
    let bytes = serde_json::to_vec(&Stored::from_draft(draft)).map_err(|e| e.to_string())?;
    render::replace_private(&dir.join("canvas.json"), &bytes)?;
    let document = crate::persistence::embedded(&draft.document, &draft.assets)?;
    let bytes = serde_json::to_vec_pretty(&document).map_err(|e| e.to_string())?;
    render::replace_private(&dir.join("drawing.rune-canvas.json"), &bytes)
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

pub(super) fn tool(s: &Service, name: &str, args: &Value) -> Option<Value> {
    Some(match name {
        "canvas_open" => result(open(s, args)),
        "list" => result(list(s, args)),
        "stamps" => result(stamps(args, crate::stamps::dir())),
        "wait" => result(wait(s, args)),
        "open_in_editor" => result(open_editor(s, args)),
        "export" => result(export(s, args)),
        "import_copy" => result(import_copy(s, args)),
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
    if id.is_some() && is_live {
        p.add("id", "choose a saved id or live:true, not both");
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
        let (draft, job, dir) = load(s, &id).map_err(failure)?;
        if matches!(job.status.as_str(), "queued" | "running") {
            return Err(failure("The drawing is still being prepared"));
        }
        // Refresh the editable artifact from its atomic canonical record after a crash.
        save(&draft, &dir).map_err(failure)?;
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
    save(&draft, &dir).map_err(failure)?;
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
    let folder = asset_dir(dir);
    for (name, bytes) in &plan.images {
        crate::assets::keep_embedded(&folder, name, bytes)?;
    }
    let images = plan.images.len();
    let mut draft = Draft::new(plan.document, 0, Profile::Headless, Mode::Draw);
    draft.canvas = [0.0, 0.0, 1200.0, 800.0];
    draft.paper = draft.document.meta.paper.clone();
    draft.assets.push(folder);
    save(&draft, dir)?;
    let path = dir.join("drawing.rune-canvas.json");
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
    let (mut draft, mut job, dir) = load(s, &id).map_err(failure)?;
    if matches!(job.status.as_str(), "queued" | "running") {
        return Err(failure("The drawing is busy; wait for its job to finish"));
    }
    let revision = draft.revision;
    let mut host = render::LocalHost::new(dir.clone(), asset_dir(&dir), &draft.assets);
    host.files = true;
    let mut answer = canvas_api::call(&mut draft, name, &rest, &mut host);
    if !answer.error {
        save(&draft, &dir).map_err(failure)?;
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
            if let Ok((draft, job, dir)) = load(s, &id)
                && (query.is_empty() || draft.document.meta.title.to_lowercase().contains(&query))
            {
                let modified = fs::metadata(dir.join("drawing.rune-canvas.json"))
                    .and_then(|m| m.modified())
                    .ok();
                drawings.push((modified, json!({"id":id,"title":draft.document.meta.title,"revision":draft.revision,"status":job.status})));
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
    let (draft, mut job, dir) = load(s, &id).map_err(failure)?;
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
