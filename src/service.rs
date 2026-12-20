//! Independent loopback drawing jobs. The editor's private canvas MCP is separate.
#[path = "canvas_api/headless.rs"]
mod staged;
use crate::{
    ai,
    canvas_api::{self, ToolResult},
    persistence,
    scene::{Document, Element, apply_patch},
};
use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
/// Workspace leases as an open window reads and releases them (headless/window_leases.rs).
pub(crate) use staged::window_leases;
use std::{
    fs,
    path::{Path as FsPath, PathBuf},
    process::Command,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use uuid::Uuid;

const MAX_REQUEST: usize = 24_000_000;
const MAX_JOBS: usize = 4;
/// The largest preview or export served into memory. Document reads have their own tighter limit.
const MAX_SERVED_FILE: u64 = 2 * 1024 * 1024 * 1024;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Plan {
    #[serde(default)]
    title: Option<String>,
    #[serde(deserialize_with = "plan_elements")]
    elements: Vec<Element>,
}

/// Plan defaults are not document defaults: an omitted fill is not a request for the editor's
/// lavender surface. Preserve the document deserializer so already-saved drawings stay unchanged.
fn plan_elements<'de, D>(deserializer: D) -> Result<Vec<Element>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error;
    let mut values = Vec::<Value>::deserialize(deserializer)?;
    let closed_specified: Vec<bool> = values
        .iter()
        .map(|value| value.get("closed").is_some())
        .collect();
    for value in &mut values {
        if let Some(fields) = value.as_object_mut() {
            let style = fields.entry("style").or_insert_with(|| json!({}));
            if let Some(style) = style.as_object_mut() {
                style.entry("fill").or_insert_with(|| json!("transparent"));
            }
        }
    }
    let mut elements: Vec<Element> =
        serde_json::from_value(Value::Array(values)).map_err(D::Error::custom)?;
    for e in &mut elements {
        e.author.get_or_insert(crate::scene::Author::Ai);
    }
    // Only what a diagram draws makes the whole plan clean: a UI component, an arrow, a frame or
    // sticky note, a line bound to shapes, or a labelled box. Everything else is a hand drawing,
    // so an unlabelled outline, a sparse freehand contour or a bare pencil line is sketched.
    let diagram = elements.iter().any(|e| {
        let bound = e
            .bindings
            .as_ref()
            .is_some_and(|b| b.start_id.is_some() || b.end_id.is_some());
        let labelled = e.label.as_deref().is_some_and(|s| !s.trim().is_empty());
        e.kind.starts_with("ui_")
            || matches!(e.kind.as_str(), "arrow" | "frame" | "sticky")
            || (e.kind == "line" && bound)
            || (matches!(e.kind.as_str(), "rect" | "ellipse" | "diamond") && labelled)
    });
    let drawing = !diagram;
    if drawing {
        for e in elements.iter_mut().filter(|e| e.kind == "text") {
            hand_lettering(e);
        }
        use crate::scene::{Brush, FillStyle, Hand, Stage};
        for (e, specified) in elements.iter_mut().zip(closed_specified) {
            if !matches!(e.kind.as_str(), "freehand" | "rect" | "ellipse" | "diamond") {
                continue;
            }
            let sketch = construction(e);
            e.hand.get_or_insert(Hand::Sketch);
            e.brush
                .get_or_insert(if sketch { Brush::Pencil } else { Brush::Ink });
            if sketch {
                e.stage.get_or_insert(Stage::Construct);
            }
            if e.style.fill != "transparent" && e.style.fill_style == FillStyle::Solid {
                e.style.fill_style = FillStyle::Marker;
            }
            // A fill on a freehand plan implies a region. The old schema did not expose
            // `closed`; respect it when explicitly provided, otherwise close the region.
            if e.kind == "freehand" && e.style.fill != "transparent" && !specified {
                e.closed = e.points.len() >= 3 || e.d.is_some();
            }
        }
    }
    for e in &mut elements {
        canvas_api::legacy::measure(e);
    }
    Ok(elements)
}

/// A text element of a hand drawing is hand lettering, written as the letter tool writes it: the
/// same strokes, so the replay writes it with the pen and the still shows that handwriting. A
/// clean diagram keeps its typeset text, which stays readable.
fn hand_lettering(e: &mut Element) {
    use crate::scene::{Align, Brush, FillStyle, Hand, SourceData, Stage};
    let Some(text) = e.label.clone().filter(|t| !t.trim().is_empty()) else {
        return;
    };
    // A label's box says how big its letters are: most of its height, and never a tiny hand.
    let size = if e.h > 0.0 {
        (e.h * 0.6).clamp(14.0, 40.0)
    } else {
        crate::geometry::font_size(e)
    };
    let align = crate::geometry::align(e);
    let slant = crate::ink::profile(Hand::Sketch).slant;
    let lines = if e.w > 0.0 {
        crate::ink::wrap(&text, size, e.w).join("\n")
    } else {
        text.clone()
    };
    let lettering = crate::ink::letter_slanted(&lines, size, slant);
    let (w, h) = (lettering.width.max(1.0), lettering.height.max(1.0));
    // Placed where the typeset text was: aligned across the box and centred down it.
    e.x = match align {
        Align::Left => e.x,
        Align::Center => e.x + (e.w - w) / 2.0,
        Align::Right => e.x + e.w - w,
    };
    e.y += ((e.h - h) / 2.0).max(0.0);
    (e.w, e.h) = (w, h);
    e.d = Some(crate::ink::letter::svg_path(&lettering, align));
    e.points.clear();
    e.kind = "freehand".into();
    e.closed = false;
    e.label = None;
    e.hand = Some(Hand::Sketch);
    e.brush = Some(Brush::Ink);
    e.stage.get_or_insert(Stage::Detail);
    e.style.stroke_width = lettering.pen.max(0.6);
    e.style.fill = "transparent".into();
    e.style.fill_style = FillStyle::None;
    e.source = Some(SourceData {
        format: "text".into(),
        text,
    });
}

/// Thin, light neutral outlines are construction pencil, not a coloured shape.
fn construction(e: &Element) -> bool {
    if e.style.stroke_width > 2.5 || e.style.fill != "transparent" {
        return false;
    }
    let hex = e.style.stroke.strip_prefix('#').unwrap_or("");
    if hex.len() != 6 || !hex.is_ascii() {
        return false;
    }
    let bytes = (0..3).map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16));
    let rgb: Vec<u8> = bytes.filter_map(Result::ok).collect();
    rgb.len() == 3
        && *rgb.iter().min().unwrap_or(&0) >= 120
        && rgb.iter().max().unwrap_or(&0) - rgb.iter().min().unwrap_or(&0) <= 48
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Video {
    #[serde(default = "default_duration")]
    duration_seconds: f64,
    #[serde(default)]
    show_tip: bool,
    /// Draw the app window frame, with its toolbar and panels, around the replay. Off unless
    /// asked for; a drawn frame, not a screen capture.
    #[serde(default)]
    chrome: bool,
    /// The camera: "auto" (scenes when the drawing has any), "fixed" or "scenes".
    #[serde(default)]
    camera: Option<String>,
    /// Name each scene while the camera is on it. Needs a camera that follows scenes.
    #[serde(default)]
    captions: bool,
    /// What happens to elements no scene holds: "overview", "first" or "skip".
    #[serde(default)]
    rest: Option<String>,
    /// The replay's camera options, resolved against the drawing when the job renders.
    #[serde(skip)]
    motion: crate::export::spec::Motion,
}
/// The replay's camera options for a video, with the camera resolved against the drawing's scenes.
fn video_motion(video: &Video, doc: &crate::scene::Document) -> crate::export::spec::Motion {
    use crate::export::spec;
    let has_scenes = !crate::scenes::scenes(doc).is_empty();
    let camera = video
        .camera
        .as_deref()
        .and_then(spec::Camera::parse)
        .unwrap_or_default();
    let scenes = camera.follows_scenes(has_scenes);
    spec::Motion {
        scenes,
        captions: scenes && video.captions,
        rest: video
            .rest
            .as_deref()
            .and_then(spec::rest)
            .unwrap_or(crate::scene_plan::Rest::Overview),
        scene_hold: None,
        style: crate::scene_plan::Style::Draw,
    }
}
fn default_duration() -> f64 {
    8.0
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct JobRequest {
    #[serde(default)]
    plan: Option<Plan>,
    #[serde(default)]
    prompt: Option<String>,
    #[serde(default)]
    video: Option<Video>,
    /// The chat's working directory: the drawing and its exports are kept in its project.
    #[serde(default)]
    folder: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Job {
    id: String,
    #[serde(default)]
    owner_pid: u32,
    /// The owner's start time (`/proc/<pid>/stat` field 22). A PID alone is reused by other
    /// processes; zero for records written before it was kept.
    #[serde(default)]
    owner_start: u64,
    status: String,
    stage: String,
    error: Option<String>,
    document: Option<String>,
    png: Option<String>,
    mp4: Option<String>,
    #[serde(default)]
    gif: Option<String>,
    #[serde(default)]
    gif_path: Option<String>,
    #[serde(default)]
    document_path: Option<String>,
    #[serde(default)]
    png_path: Option<String>,
    #[serde(default)]
    mp4_path: Option<String>,
    /// A background script run's answer (headless/script_jobs.rs), once the run has ended. Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    /// The latest `crtalo.progress` step of a background script run (headless/service_calls.rs),
    /// or the speaking step of a narrated export ("speaking 2/5").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    progress: Option<Value>,
    /// Narration summary of a narrated video export: scenes, seconds, engine, leaves_machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    narration: Option<Value>,
    /// Subtitle files written beside a narrated MP4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    srt_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    vtt_path: Option<String>,
    /// Export notes for the caller, such as a GIF having no sound or narration stretching the
    /// video past the requested length. Absent when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    notes: Vec<String>,
}
#[derive(Clone)]
struct Service {
    token: Arc<String>,
    root: Arc<PathBuf>,
    active: Arc<AtomicUsize>,
    prompt_lock: Arc<Mutex<()>>,
    prompt_client: Arc<Mutex<Option<ai::Client>>>,
    /// Serializes only catalogue publication: adopting a project file, claiming a project
    /// file name, and writing the job record that publishes the claim. It is never held
    /// during drawing work, scripts, rendering or other IO; see docs/features/storage.md.
    catalogue_lock: Arc<Mutex<()>>,
    /// Per-drawing locks, resolved through this brief catalogue map (held only to
    /// create or look up the `Arc`). A drawing's own lock serializes its edits, scripts
    /// and exports; unrelated drawings proceed in parallel.
    drawing_locks: Arc<Mutex<std::collections::HashMap<String, std::sync::Weak<Mutex<()>>>>>,
    live: Arc<Mutex<std::collections::HashMap<String, canvas_api::live::Registration>>>,
    /// Where chat windows register: the live canvas folder, or a test's own.
    live_directory: Arc<PathBuf>,
    /// The one folder `import_copy` may read from; absent means importing is off.
    import_root: Option<Arc<PathBuf>>,
    /// Where drawing writers leave their claims, shared with the editor window. See file_lease.rs.
    leases: crate::file_lease::Registry,
}

impl Service {
    /// The lock for one drawing. The map mutex is held only to look up or create the
    /// per-drawing `Arc` (pruning entries whose last holder has gone); the caller then
    /// locks the returned mutex itself, so unrelated drawings never wait on each other.
    /// Callers keep the `Arc` alive for as long as they hold its guard.
    fn drawing_lock(&self, id: &str) -> Result<Arc<Mutex<()>>, String> {
        let mut locks = self
            .drawing_locks
            .lock()
            .map_err(|_| "Drawing catalogue unavailable")?;
        locks.retain(|_, lock| lock.strong_count() > 0);
        if let Some(lock) = locks.get(id).and_then(std::sync::Weak::upgrade) {
            return Ok(lock);
        }
        let lock = Arc::new(Mutex::new(()));
        locks.insert(id.to_owned(), Arc::downgrade(&lock));
        Ok(lock)
    }
}

fn argument(name: &str) -> Option<String> {
    let args: Vec<_> = std::env::args().collect();
    args.windows(2).find(|a| a[0] == name).map(|a| a[1].clone())
}
fn data_dir() -> PathBuf {
    crate::paths::jobs_dir()
}
fn private_dir(path: &FsPath) -> Result<(), String> {
    #[cfg(unix)]
    let existed = path.exists();
    fs::create_dir_all(path).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if existed {
            let metadata = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
            if !metadata.file_type().is_dir() || metadata.permissions().mode() & 0o077 != 0 {
                return Err(format!(
                    "{} must be a private directory (mode 0700)",
                    path.display()
                ));
            }
        } else {
            fs::set_permissions(path, fs::Permissions::from_mode(0o700))
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}
/// The file a running service writes about itself, in the state folder. `crtalo service status`
/// shows it. It never holds the token.
pub const RECORD_FILE: &str = "service.json";

/// The record of this process. It is removed on the way out, but only while the file still names
/// this process, so a newer service's record is never deleted by an older one.
struct Record {
    path: PathBuf,
    pid: u32,
    started_at: String,
}

/// The JSON a running service records: its process id, port, version and start time.
fn record_value(pid: u32, port: u16, version: &str, started_at: &str) -> Value {
    json!({ "pid": pid, "port": port, "version": version, "started_at": started_at })
}

/// Whether a record still names the process that wrote it. Anything unreadable is not ours.
fn record_is_ours(text: &str, pid: u32, started_at: &str) -> bool {
    serde_json::from_str::<Value>(text).is_ok_and(|value| {
        value.get("pid").and_then(Value::as_u64) == Some(u64::from(pid))
            && value.get("started_at").and_then(Value::as_str) == Some(started_at)
    })
}

impl Record {
    /// Writes the record through a temporary file, so a reader never sees half of it.
    fn write(state: &FsPath, port: u16) -> Result<Self, String> {
        fs::create_dir_all(state).map_err(|e| e.to_string())?;
        let pid = std::process::id();
        let started_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let path = state.join(RECORD_FILE);
        let temp = state.join(format!("{RECORD_FILE}.tmp"));
        let value = record_value(pid, port, crate::version::VERSION, &started_at);
        fs::write(&temp, value.to_string()).map_err(|e| e.to_string())?;
        fs::rename(&temp, &path).map_err(|e| e.to_string())?;
        Ok(Self {
            path,
            pid,
            started_at,
        })
    }
}

impl Drop for Record {
    fn drop(&mut self) {
        let ours = fs::read_to_string(&self.path)
            .is_ok_and(|text| record_is_ours(&text, self.pid, &self.started_at));
        if ours {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// The record a running service left in the state folder, if there is one and it parses.
pub(crate) fn recorded_process(state: &FsPath) -> Option<Value> {
    let text = fs::read_to_string(state.join(RECORD_FILE)).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn run() -> Result<(), String> {
    crate::migrate::on_startup();
    let file = argument("--token-file")
        .ok_or("--serve requires --token-file pointing to a private bearer token")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let metadata =
            fs::symlink_metadata(&file).map_err(|e| format!("Cannot read token file: {e}"))?;
        if !metadata.file_type().is_file() || metadata.permissions().mode() & 0o077 != 0 {
            return Err(
                "Token must be a regular file readable only by its owner (chmod 600)".into(),
            );
        }
    }
    let token = fs::read_to_string(file)
        .map_err(|e| format!("Cannot read token file: {e}"))?
        .trim()
        .to_owned();
    if token.len() < 32 || token.len() > 512 || !token.bytes().all(|c| c.is_ascii_graphic()) {
        return Err("Token must contain 32–512 printable non-space ASCII characters".into());
    }
    let port: u16 = argument("--port")
        .unwrap_or_else(|| "7332".into())
        .parse()
        .map_err(|_| "Invalid --port")?;
    if port == 0 {
        return Err("Use a fixed nonzero --port".into());
    }
    let explicit_data_dir = argument("--data-dir").map(PathBuf::from);
    let root = explicit_data_dir.clone().unwrap_or_else(data_dir);
    private_dir(&root)?;
    let root = fs::canonicalize(root).map_err(|e| e.to_string())?;
    let import_root = argument("--import-root")
        .map(|p| canvas_api::copy_import::import_root(&p).map(Arc::new))
        .transpose()?;
    let share = crate::collab::service_host::ServiceHost::new(
        share_store(explicit_data_dir.as_deref()),
        crate::file_lease::Registry::user(),
        Arc::default(),
    );
    let share_api = ShareApi {
        token: Arc::new(token.clone()),
        share: Arc::clone(&share),
    };
    let state = Service {
        token: Arc::new(token),
        root: Arc::new(root),
        import_root,
        leases: crate::file_lease::Registry::user(),
        active: Arc::new(AtomicUsize::new(0)),
        prompt_lock: Arc::new(Mutex::new(())),
        prompt_client: Arc::new(Mutex::new(None)),
        catalogue_lock: Arc::new(Mutex::new(())),
        drawing_locks: Arc::new(Mutex::new(std::collections::HashMap::new())),
        live: Arc::new(Mutex::new(std::collections::HashMap::new())),
        live_directory: Arc::new(canvas_api::live::directory()),
    };
    let listener = std::net::TcpListener::bind(("127.0.0.1", port))
        .map_err(|e| format!("Cannot bind 127.0.0.1:{port}: {e}"))?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    recover_interrupted(&state);
    println!(
        "Crtalo service listening at http://127.0.0.1:{port}; jobs: {}",
        state.root.display()
    );
    // The record is informational, so a folder that cannot hold it does not stop the service.
    let _record = match Record::write(&crate::paths::state_dir(), port) {
        Ok(record) => Some(record),
        Err(error) => {
            eprintln!(
                "Crtalo service: cannot record this process ({error}); status will not show it."
            );
            None
        }
    };
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    rt.block_on(async move {
        // The browser listener's setup, from the environment: CRTALO_WEB_DIR is the static
        // build folder, CRTALO_WEB_ORIGIN the exact public origin a tunnel presents, and
        // CRTALO_WEB_BIND where to listen (loopback only; default an ephemeral loopback port).
        match web_config_from_env() {
            Ok(config) => {
                if let Err(e) = share.set_web_config(config).await {
                    eprintln!("Crtalo service: browser access is off: {e}");
                }
            }
            Err(e) => eprintln!("Crtalo service: browser access is off: {e}"),
        }
        if let Err(e) = share.start().await {
            eprintln!("Crtalo service: persistent share links are off: {e}");
        }
        let listener = tokio::net::TcpListener::from_std(listener).map_err(|e| e.to_string())?;
        let served = axum::serve(listener, router(state).merge(share_router(share_api)))
            .with_graceful_shutdown(shutdown_signal())
            .await
            .map_err(|e| e.to_string());
        // Guests are told by the closed connection, not a message, and keep retrying; each room
        // saves and releases its drawing before the process goes.
        share.stop(SHARE_STOP_WITHIN).await;
        served
    })
}
/// The store the service serves persistent links from. It is the folder the CLI fallback, the windows
/// and `LinkStore::default_store()` all read. Only an explicit `--data-dir` (tests, sandboxes) moves
/// it, and then it is that folder's `share` directory, not the jobs folder.
fn share_store(explicit_data_dir: Option<&FsPath>) -> crate::collab::links::LinkStore {
    match explicit_data_dir {
        Some(dir) => crate::collab::links::LinkStore::at(dir),
        None => crate::collab::links::LinkStore::default_store(),
    }
}

/// How long the service gives its share rooms to save and release before it exits.
const SHARE_STOP_WITHIN: Duration = Duration::from_secs(3);

/// The browser listener's configuration from `CRTALO_WEB_DIR` / `CRTALO_WEB_ORIGIN` /
/// `CRTALO_WEB_BIND` (see `collab/web.rs` for the provider interface these feed).
fn web_config_from_env() -> Result<crate::collab::web::WebConfig, String> {
    let mut config = crate::collab::web::WebConfig {
        static_dir: std::env::var_os("CRTALO_WEB_DIR").map(PathBuf::from),
        allowed_origin: std::env::var("CRTALO_WEB_ORIGIN")
            .ok()
            .filter(|v| !v.is_empty()),
        provider: crate::collab::web_provider::ProviderKind::parse(
            std::env::var("CRTALO_WEB_PROVIDER")
                .as_deref()
                .unwrap_or("off"),
        )?,
        provider_api: std::env::var("CRTALO_WEB_API")
            .ok()
            .filter(|v| !v.is_empty()),
        provider_dir: std::env::var_os("CRTALO_WEB_PROFILE_DIR").map(PathBuf::from),
        ..Default::default()
    };
    if config.static_dir.is_none() {
        config.static_dir = crate::collab::web::resolve_static_dir(
            None,
            std::env::current_exe().ok(),
            &std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
        );
        if let Some(dir) = &config.static_dir {
            eprintln!("Crtalo service: browser build found at {}", dir.display());
        }
    }
    if let Ok(bind) = std::env::var("CRTALO_WEB_BIND")
        && !bind.is_empty()
    {
        config.bind = bind
            .parse()
            .map_err(|_| format!("CRTALO_WEB_BIND {bind:?} is not a socket address"))?;
    }
    config.validate()?;
    Ok(config)
}

/// Resolves when the service is asked to stop: SIGTERM or SIGINT on unix, Ctrl+C elsewhere.
async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match (
            signal(SignalKind::terminate()),
            signal(SignalKind::interrupt()),
        ) {
            (Ok(mut terminate), Ok(mut interrupt)) => {
                tokio::select! {
                    _ = terminate.recv() => {}
                    _ = interrupt.recv() => {}
                }
            }
            _ => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

fn router(state: Service) -> Router {
    Router::new()
        .route("/mcp", post(mcp))
        .route("/v1/jobs", post(create))
        .route("/v1/jobs/{id}", get(get_job))
        .route("/v1/jobs/{id}/files/{name}", get(get_file))
        .layer(DefaultBodyLimit::max(MAX_REQUEST))
        .with_state(state)
}
fn authorized(s: &Service, headers: &HeaderMap) -> bool {
    if headers.contains_key("origin") {
        return false;
    }
    headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            crate::mcp::constant_time_equal(v.as_bytes(), format!("Bearer {}", s.token).as_bytes())
        })
}
fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}
pub(crate) fn document(plan: &Plan) -> Result<Document, String> {
    if plan.elements.is_empty() || plan.elements.len() > 500 {
        return Err("A plan needs 1–500 elements".into());
    }
    if plan.title.as_ref().is_some_and(|s| s.len() > 500) {
        return Err("Title is too long".into());
    }
    let mut doc = Document::default();
    doc.meta.title = plan
        .title
        .clone()
        .unwrap_or_else(|| "Crtalo drawing".into());
    doc.elements = plan.elements.clone();
    if doc.elements.iter().any(|e| {
        matches!(e.kind.as_str(), "line" | "arrow") && e.points.len() < 2
            || e.kind == "freehand" && e.points.len() < 2 && e.d.is_none()
    }) {
        return Err(
            "Freehand needs an SVG d path or at least two local points; lines and arrows need at least two points".into(),
        );
    }
    if doc.elements.iter().map(|e| e.points.len()).sum::<usize>() > 50_000 {
        return Err("Too many points in plan".into());
    }
    doc.validate()?;
    crate::canvas_api::auto_recompute::recompute(&mut doc);
    Ok(doc)
}
fn validate(req: &JobRequest) -> Result<(), String> {
    match (&req.plan, &req.prompt) {
        (Some(plan), None) => {
            document(plan)?;
        }
        (None, Some(prompt)) if !prompt.trim().is_empty() && prompt.len() <= 20_000 => {}
        _ => return Err("Supply exactly one plan or nonempty prompt (up to 20,000 bytes)".into()),
    }
    if let Some(video) = &req.video {
        use crate::export::spec;
        let camera = match video.camera.as_deref() {
            None => spec::Camera::Auto,
            Some(name) => {
                spec::Camera::parse(name).ok_or("video.camera is auto, fixed or scenes")?
            }
        };
        if let Some(name) = video.rest.as_deref()
            && spec::rest(name).is_none()
        {
            return Err("video.rest is overview, first or skip".into());
        }
        let has_scenes = match &req.plan {
            Some(plan) => !crate::scenes::scenes(&document(plan)?).is_empty(),
            None => false,
        };
        let checks = spec::Checks {
            format: spec::Format::Mp4,
            size: None,
            scale: None,
            seconds: video.duration_seconds,
            chrome: video.chrome,
            camera,
            has_scenes,
            captions: video.captions,
            speed: None,
            scene_hold: None,
            style: crate::scene_plan::Style::Draw,
            seconds_explicit: true,
            pages: spec::Pages::One,
            whole: true,
        };
        if let Err(problem) = spec::validate(&checks) {
            return Err(if problem.field == "seconds" {
                let longest = if camera.follows_scenes(has_scenes) {
                    spec::MAX_SCENE_SECONDS as u32
                } else {
                    spec::MAX_SECONDS as u32
                };
                format!("video.duration_seconds must be 2–{longest}")
            } else {
                format!("video.{}: {}", problem.field, problem.message)
            });
        }
    }
    Ok(())
}
fn write_job(s: &Service, job: &Job) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(job).map_err(|e| e.to_string())?;
    canvas_api::render::replace_private(&s.root.join(&job.id).join("job.json"), &bytes)
}
fn read_job(s: &Service, id: &str) -> Result<Job, String> {
    if !valid_id(id) {
        return Err("Unknown job".into());
    }
    let dir = s.root.join(id);
    if !fs::symlink_metadata(&dir).is_ok_and(|m| m.file_type().is_dir()) {
        return Err("Unknown job".into());
    }
    let file = dir.join("job.json");
    let data = persistence::read_regular_bounded(&file, 1_000_000)
        .map_err(|_| "Unknown job")?
        .ok_or("Unknown job")?;
    serde_json::from_slice(&data).map_err(|_| "Invalid job record".into())
}
/// The start time of a process, in clock ticks since boot, from `/proc/<pid>/stat`.
#[cfg(target_os = "linux")]
fn process_start(pid: u32) -> Option<u64> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    parse_start_time(&stat)
}

#[cfg(not(target_os = "linux"))]
fn process_start(_pid: u32) -> Option<u64> {
    None
}

/// Field 22 of a `stat` line. The command name (field 2) is in parentheses and may hold spaces
/// and parentheses itself, so the fields are counted from the last one.
#[cfg(any(test, target_os = "linux"))]
fn parse_start_time(stat: &str) -> Option<u64> {
    let after_name = &stat[stat.rfind(')')? + 1..];
    // The first field after the name is field 3 (state), so field 22 is the 20th.
    after_name.split_whitespace().nth(19)?.parse().ok()
}

/// Whether the process that owns a job is still the one that started it. Records without a start
/// time, and platforms without `/proc`, fall back to the PID alone.
fn owner_running(pid: u32, start: u64) -> bool {
    if pid == 0 {
        return false;
    }
    owner_running_with(pid, start, process_start, crate::process::running)
}

fn owner_running_with(
    pid: u32,
    start: u64,
    read_start: impl FnOnce(u32) -> Option<u64>,
    running: impl FnOnce(u32) -> bool,
) -> bool {
    match read_start(pid) {
        Some(now) => start == 0 || now == start,
        None => running(pid),
    }
}

fn recover_interrupted(s: &Service) {
    // Expired workspaces go, and a background run the restart lost is marked failed (workspace.rs).
    staged::sweep_workspaces(s.root.as_ref());
    let Ok(entries) = fs::read_dir(s.root.as_ref()) else {
        return;
    };
    for entry in entries.flatten() {
        let id = entry.file_name().to_string_lossy().to_string();
        if !valid_id(&id) {
            continue;
        }
        if let Ok(mut job) = read_job(s, &id)
            && matches!(job.status.as_str(), "queued" | "running")
        {
            if owner_running(job.owner_pid, job.owner_start) {
                continue;
            }
            // A background script run (its job record is the drawing's) left nothing to finish: its
            // drawing was never saved mid-run, so the message says to run it again.
            let background_script = job.stage == "script";
            job.status = "failed".into();
            job.stage = "interrupted".into();
            job.error = Some(if background_script {
                "Service stopped before this background script finished; nothing it had not saved was kept. Run it again.".into()
            } else {
                "Service stopped before this job finished; submit a new job.".into()
            });
            let _ = write_job(s, &job);
        }
    }
}
/// Where a new job's document goes when the chat named a folder, with the catalogue lock
/// held: the folder is checked and prepared first, then a name is claimed (see
/// `staged::claim_project_location`). The caller keeps the guard until the claim is
/// published in the new job folder, so a concurrent claim cannot take the same name;
/// rendering the document itself happens after the guard is dropped.
fn project_location_locked<'a>(
    s: &'a Service,
    requested: &str,
    title: Option<&str>,
) -> Result<(canvas_api::project::Location, MutexGuard<'a, ()>), String> {
    let folder = canvas_api::project::check_folder(requested, &staged::private_folders(s))?;
    canvas_api::project::prepare(&folder)?;
    let guard = s
        .catalogue_lock
        .lock()
        .map_err(|_| "Drawing catalogue unavailable")?;
    let location = staged::claim_project_location(s, &folder, title.unwrap_or("drawing"))?;
    Ok((location, guard))
}
/// The claiming half of `project_location_locked`, for callers that publish the claim
/// themselves under their own synchronization. Nothing is written here. Test-only:
/// production callers keep the catalogue guard from `project_location_locked`.
#[cfg(test)]
fn project_location(
    s: &Service,
    folder: Option<&str>,
    title: Option<&str>,
) -> Result<Option<canvas_api::project::Location>, String> {
    let Some(requested) = folder else {
        return Ok(None);
    };
    Ok(Some(project_location_locked(s, requested, title)?.0))
}
/// Writes a new job's document: into its project when the job records a location, else into the
/// job folder. Returns the path it was written to.
fn save_document(dir: &FsPath, doc: &Document) -> Result<PathBuf, String> {
    let path = match canvas_api::project::read(dir)? {
        Some(location) => location.document(),
        None => dir.join("drawing.rune-canvas.json"),
    };
    // Like every drawing this service writes, the file is self-contained: images are embedded.
    let mut embedded_doc = doc.clone();
    embedded_doc.embed_assets = true;
    let document = persistence::embedded(&embedded_doc, &[crate::assets::folder_for(&path)])?;
    // Never point a job at a file another creator got to first.
    persistence::create_new(&path, &document)?
        .ok_or_else(|| format!("{} already exists; nothing was overwritten", path.display()))?;
    Ok(path)
}
fn submit(s: &Service, req: JobRequest) -> Result<Job, String> {
    validate(&req)?;
    let title = req.plan.as_ref().and_then(|plan| plan.title.as_deref());
    // A folder job claims its file name under the catalogue lock and keeps it until the
    // claim (location.json) and queued job record are published; the worker below then
    // renders without it. A claim is also visible to later claims through the published
    // location, so two jobs cannot claim one name.
    let (location, catalogue_guard) = match req.folder.as_deref() {
        Some(requested) => {
            let (location, guard) = project_location_locked(s, requested, title)?;
            (Some(location), Some(guard))
        }
        None => (None, None),
    };
    s.active
        .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
            (n < MAX_JOBS).then_some(n + 1)
        })
        .map_err(|_| "Too many active jobs; retry later")?;
    let id = Uuid::new_v4().simple().to_string();
    let job = Job {
        id: id.clone(),
        owner_pid: std::process::id(),
        owner_start: process_start(std::process::id()).unwrap_or(0),
        status: "queued".into(),
        stage: "queued".into(),
        error: None,
        document: None,
        png: None,
        mp4: None,
        gif: None,
        gif_path: None,
        document_path: None,
        png_path: None,
        mp4_path: None,
        result: None,
        progress: None,
        narration: None,
        srt_path: None,
        vtt_path: None,
        notes: Vec::new(),
    };
    let created = private_dir(&s.root.join(&id))
        .and_then(|()| match &location {
            Some(location) => canvas_api::project::write(&s.root.join(&id), location),
            None => Ok(()),
        })
        .and_then(|()| write_job(s, &job));
    if let Err(e) = created {
        s.active.fetch_sub(1, Ordering::SeqCst);
        return Err(e);
    }
    drop(catalogue_guard);
    let state = s.clone();
    let result = job.clone();
    std::thread::spawn(move || {
        let mut job = job;
        let outcome =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&state, &mut job, req)));
        match outcome {
            Ok(Ok(())) => {
                job.status = "succeeded".into();
                job.stage = "complete".into();
            }
            Ok(Err(e)) => {
                job.status = "failed".into();
                job.stage = "failed".into();
                job.error = Some(e);
            }
            Err(_) => {
                job.status = "failed".into();
                job.stage = "failed".into();
                job.error = Some("Drawing worker crashed".into());
            }
        }
        let _ = write_job(&state, &job);
        state.active.fetch_sub(1, Ordering::SeqCst);
    });
    Ok(result)
}
fn stage(s: &Service, job: &mut Job, name: &str) -> Result<(), String> {
    job.status = "running".into();
    job.stage = name.into();
    write_job(s, job)
}
fn work(s: &Service, job: &mut Job, req: JobRequest) -> Result<(), String> {
    let dir = s.root.join(&job.id);
    let doc = if let Some(plan) = req.plan {
        document(&plan)?
    } else {
        stage(s, job, "waiting for OpenCode")?;
        prompt_document(s, req.prompt.as_deref().unwrap_or(""))?
    };
    stage(s, job, "saving document")?;
    let path = save_document(&dir, &doc)?;
    job.document = Some(format!(
        "/v1/jobs/{}/files/drawing.rune-canvas.json",
        job.id
    ));
    job.document_path = Some(path.to_string_lossy().into_owned());
    stage(s, job, "rendering PNG")?;
    render(&path, &dir.join("preview.png"), None)?;
    job.png = Some(format!("/v1/jobs/{}/files/preview.png", job.id));
    job.png_path = Some(dir.join("preview.png").to_string_lossy().into_owned());
    if let Some(video) = req.video {
        let video = Video {
            motion: video_motion(&video, &doc),
            ..video
        };
        stage(s, job, "rendering video")?;
        if video.chrome {
            // The window draws the drawing under its own toolbar, so the view is fitted for it.
            let frame = crate::canvas_api::render::chrome::frame(
                &doc,
                crate::canvas_api::render::chrome::WINDOW,
            );
            let mut window = doc.clone();
            window.viewport.zoom = frame.scale;
            window.viewport.pan_x = -frame.world[0] * frame.scale;
            window.viewport.pan_y = -frame.world[1] * frame.scale;
            let window_path = dir.join("window.rune-canvas.json");
            persistence::create_new(&window_path, &window)?;
            render_window(&window_path, &dir.join("replay.mp4"), &video)?;
        } else {
            render(&path, &dir.join("replay.mp4"), Some(&video))?;
        }
        job.mp4 = Some(format!("/v1/jobs/{}/files/replay.mp4", job.id));
        job.mp4_path = Some(dir.join("replay.mp4").to_string_lossy().into_owned());
    }
    Ok(())
}
fn render(doc: &FsPath, out: &FsPath, video: Option<&Video>) -> Result<(), String> {
    let mut command = Command::new(crate::process::this_program().map_err(|e| e.to_string())?);
    command
        .args([
            "--headless-document",
            &doc.to_string_lossy(),
            "--canvas-only",
            "--theme",
            "light",
            "--fit",
            "--plain",
            "--size",
            "1200x800",
            "--scale",
            "1",
        ])
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("DISPLAY");
    if let Some(v) = video {
        let frames = (v.duration_seconds * 30.0).ceil() as usize;
        command.args([
            "--replay",
            "--replay-duration",
            &(v.duration_seconds - 0.5).max(1.0).to_string(),
            "--video",
            &out.to_string_lossy(),
            "--fps",
            "30",
            "--frames",
            &frames.to_string(),
        ]);
        if v.show_tip {
            command.arg("--replay-tip");
        }
        command.args(v.motion.arguments());
        let jobs = crate::canvas_api::segments::default_jobs();
        if jobs > 1 {
            command.args(["--video-jobs", &jobs.to_string()]);
        }
    } else {
        command.args(["--snap", &out.to_string_lossy(), "--frames", "1"]);
    }
    finish_render(command, out, video.is_some())
}
/// The replay inside the app window: the document already carries the fitted view.
fn render_window(doc: &FsPath, out: &FsPath, video: &Video) -> Result<(), String> {
    let frames = (video.duration_seconds * 30.0).ceil() as usize;
    let mut command = Command::new(crate::process::this_program().map_err(|e| e.to_string())?);
    command
        .args([
            "--headless-document",
            &doc.to_string_lossy(),
            "--theme",
            "light",
            "--size",
            "1280x800",
            "--scale",
            "1",
            "--replay",
            "--replay-duration",
            &(video.duration_seconds - 0.5).max(1.0).to_string(),
            "--video",
            &out.to_string_lossy(),
            "--fps",
            "30",
            "--frames",
            &frames.to_string(),
        ])
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("DISPLAY");
    if video.show_tip {
        command.arg("--replay-tip");
    }
    command.args(video.motion.arguments());
    finish_render(command, out, true)
}
fn finish_render(mut command: Command, out: &FsPath, video: bool) -> Result<(), String> {
    let result = ai::output_with_timeout(
        &mut command,
        Duration::from_secs(if video { 600 } else { 60 }),
    )?;
    if !result.status.success() || !out.is_file() {
        return Err(crate::canvas_api::render::render_error(
            "Rendering",
            result.status.code(),
            &result.stderr,
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(out, fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())?;
    }
    Ok(())
}
fn prompt_document(s: &Service, prompt: &str) -> Result<Document, String> {
    run_agent(s, Document::default(), prompt, ai::Mode::guess(prompt))
}

/// Runs the configured AI agent over `doc` with `prompt`, in the service's one AI worker (prompt_lock and
/// prompt_client), and returns `doc` with the agent's patch applied. The style AI pass calls it too (headless/service_styles.rs).
fn run_agent(s: &Service, doc: Document, prompt: &str, mode: ai::Mode) -> Result<Document, String> {
    let _guard = s.prompt_lock.lock().map_err(|_| "AI worker unavailable")?;
    let mut client = {
        let mut slot = s
            .prompt_client
            .lock()
            .map_err(|_| "AI client unavailable")?;
        if slot.is_none() {
            let probe = std::net::TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
            let port = probe.local_addr().map_err(|e| e.to_string())?.port();
            drop(probe);
            let mut settings = ai::Settings::load();
            settings.mcp_port = port;
            *slot = Some(ai::Client::start(settings)?);
        }
        slot.as_ref().unwrap().clone()
    };
    // The listener/location are stable, but model/server choices may have been
    // changed in the desktop since this service's previous prompt job.
    let settings = ai::Settings::load();
    client.settings.server = settings.server;
    client.settings.model = settings.model;
    let (tx, rx) = std::sync::mpsc::channel();
    let id = client.submit(
        ai::Request {
            document: doc.clone(),
            revision: 0,
            selection: vec![],
            pointer: [600.0, 400.0],
            window: [1200.0, 800.0],
            dark: false,
            text: prompt.to_owned(),
            mode,
            model: String::new(),
            assets: None,
            region: None,
            style: None,
        },
        tx,
        Arc::new(Mutex::new(None)),
    )?;
    loop {
        match rx.recv_timeout(Duration::from_secs(930)) {
            Ok(ai::Event::Finished {
                patch: Some(patch), ..
            }) => return apply_patch(&doc, &patch, &[], true),
            Ok(ai::Event::Finished { patch: None, .. }) => {
                return Err("OpenCode completed without a drawing patch".into());
            }
            Ok(ai::Event::Failed { message, .. }) => return Err(message),
            Ok(_) => {}
            Err(_) => {
                client.cancel(&id);
                return Err("OpenCode job timed out".into());
            }
        }
    }
}
async fn create(State(s): State<Service>, headers: HeaderMap, body: Bytes) -> Response {
    if !authorized(&s, &headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match serde_json::from_slice::<JobRequest>(&body)
        .map_err(|e| e.to_string())
        .and_then(|req| submit(&s, req))
    {
        Ok(job) => (StatusCode::ACCEPTED, Json(job)).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({"error":e}))).into_response(),
    }
}
async fn get_job(State(s): State<Service>, headers: HeaderMap, Path(id): Path<String>) -> Response {
    if !authorized(&s, &headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match read_job(&s, &id) {
        Ok(job) => Json(job).into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}
async fn get_file(
    State(s): State<Service>,
    headers: HeaderMap,
    Path((id, name)): Path<(String, String)>,
) -> Response {
    if !authorized(&s, &headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Some(path) = served_file(s.root.as_path(), &id, &name) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(job) = read_job(&s, &id) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let available = match name.as_str() {
        "drawing.rune-canvas.json" => job.document.is_some(),
        "preview.png" => job.png.is_some(),
        "replay.gif" => job.gif.is_some(),
        "replay.mp4" => job.mp4.is_some(),
        // An export file exists once export() wrote it; the file check below covers that.
        _ => true,
    };
    if !available {
        return StatusCode::NOT_FOUND.into_response();
    }
    let bytes = if name == "drawing.rune-canvas.json" {
        persistence::read_headless_bytes(&path).ok().flatten()
    } else {
        // A preview or export is opened through a non-following descriptor too: a symlink or a
        // FIFO swapped in after the name check must not escape the job folder or block a worker.
        persistence::read_regular_bounded(&path, MAX_SERVED_FILE)
            .ok()
            .flatten()
    };
    match bytes {
        Some(bytes) => (
            [
                (header::CONTENT_TYPE, content_type(&name)),
                (header::CACHE_CONTROL, "no-store"),
            ],
            bytes,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}
/// Where a job's served file is read from, or None when the job does not serve that name. A
/// project drawing's document and exports are in its project; its previews and replays stay in the
/// job folder, and its `export-…` names are not served. Nothing here reads a file's contents.
fn served_file(root: &FsPath, id: &str, name: &str) -> Option<PathBuf> {
    if !valid_id(id) {
        return None;
    }
    let dir = root.join(id);
    let location = canvas_api::project::read(&dir).ok()?;
    if let Some(location) = &location {
        canvas_api::project::verify(location).ok()?;
    }
    match (name, &location) {
        ("drawing.rune-canvas.json", Some(location)) => Some(location.document()),
        ("drawing.rune-canvas.json" | "preview.png" | "replay.mp4" | "replay.gif", _) => {
            Some(dir.join(name))
        }
        _ => match &location {
            Some(location) => canvas_api::project::is_export_name(&location.name, name)
                .then(|| location.exports().join(name)),
            None => is_export_name(name).then(|| dir.join(name)),
        },
    }
}
/// Whether a name is one `export_file` makes: `export-<label>-<nnn>.<ext>`, where the label is
/// lowercase letters, digits and dashes (at most 32), the counter has at least three digits and the
/// extension is an export format. Anything else, including a path, is not an export name.
fn is_export_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("export-") else {
        return false;
    };
    let Some((stem, extension)) = rest.rsplit_once('.') else {
        return false;
    };
    if !matches!(extension, "png" | "svg" | "pdf" | "mp4" | "gif") {
        return false;
    }
    let Some((label, counter)) = stem.rsplit_once('-') else {
        return false;
    };
    (1..=32).contains(&label.len())
        && label
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && counter.len() >= 3
        && counter.bytes().all(|b| b.is_ascii_digit())
}
/// The content type of a file the service serves, from its extension.
fn content_type(name: &str) -> &'static str {
    match name.rsplit_once('.').map(|(_, extension)| extension) {
        Some("png") => "image/png",
        Some("svg") => "image/svg+xml",
        Some("pdf") => "application/pdf",
        Some("mp4") => "video/mp4",
        Some("gif") => "image/gif",
        _ => "application/json",
    }
}
fn text(v: Value) -> Value {
    json!({"content":[{"type":"text","text":v.to_string()}]})
}
fn tool_error(e: &str) -> Value {
    json!({"isError":true,"content":[{"type":"text","text":e}]})
}
fn tool_call(s: &Service, params: &Value, client: &str) -> Value {
    let args = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let name = params.get("name").and_then(Value::as_str).unwrap_or("");
    // The one tool is `script`; every other name, cached lists included, is refused by name (see
    // registry::direct_refusal). The job and plan functions are crtalo.create_drawing and crtalo.job.
    staged::tool_as(s, name, &args, client)
}

/// `create_drawing`: a structured plan becomes a job. Shared by the MCP tool and `crtalo.create_drawing`.
fn create_drawing(s: &Service, args: &Value) -> Value {
    let elements = args
        .pointer("/plan/elements")
        .cloned()
        .unwrap_or(Value::Null);
    let mut problems = canvas_api::Problems::default();
    canvas_api::legacy::plan(&elements, "plan.elements", true, &mut problems);
    if !problems.is_empty() {
        return ToolResult::from(problems).to_mcp();
    }
    let unstyled = canvas_api::legacy::unstyled(&elements);
    match serde_json::from_value::<JobRequest>(args.clone()).map_err(|e| e.to_string()).and_then(|r| { if r.prompt.is_some() { return Err("MCP accepts a structured plan, not a prompt; use the current model to supply the plan".into()); } submit(s,r) }) {
        Ok(job) => { let mut value = json!(job); if unstyled > 0 { value["warnings"] = json!([format!("{unstyled} freehand strokes have no style; default ink will be used.")]); } text(value) },
        Err(e) => tool_error(&e),
    }
}

/// `get_drawing`: one job's status, with its preview picture when asked. Shared by the MCP tool and
/// `crtalo.job`.
fn job_status(s: &Service, args: &Value) -> Value {
    let Some(id) = args.get("job_id").and_then(Value::as_str) else {
        return tool_error("job_id is required");
    };
    let Ok(job) = read_job(s, id) else {
        return tool_error("Unknown job");
    };
    let mut content = vec![json!({"type":"text","text":serde_json::to_string(&job).unwrap()})];
    if args.get("include_preview").and_then(Value::as_bool) == Some(true)
        && job.png.is_some()
        && let Ok(bytes) = fs::read(s.root.join(id).join("preview.png"))
        && bytes.len() <= 2_000_000
    {
        content.push(json!({"type":"image","data":STANDARD.encode(bytes),"mimeType":"image/png"}));
    }
    if job
        .progress
        .as_ref()
        .is_some_and(|progress| progress["look"] == true)
        && let Ok(bytes) = fs::read(s.root.join(id).join("progress.png"))
        && bytes.len() <= 2_000_000
    {
        content.push(json!({"type":"image","data":STANDARD.encode(bytes),"mimeType":"image/png"}));
    }
    json!({"content":content})
}
async fn mcp(State(s): State<Service>, headers: HeaderMap, body: Bytes) -> Response {
    if !authorized(&s, &headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let request: Value =
        match serde_json::from_slice(&body) {
            Ok(v) => v,
            Err(_) => return Json(
                json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Parse error"}}),
            )
            .into_response(),
        };
    // The chat that draws here is labelled by the agent that sent the request (see agents.rs).
    let client = crate::agents::holder_label(
        headers
            .get(crate::agents::CLIENT_HEADER)
            .and_then(|v| v.to_str().ok()),
        headers
            .get(header::USER_AGENT)
            .and_then(|v| v.to_str().ok()),
    );
    let answer = move || {
        let server = canvas_api::rpc::Server {
            name: "crtalo-headless",
            profile: canvas_api::Profile::Headless,
        };
        canvas_api::rpc::respond(&server, &request, |params| tool_call(&s, params, &client))
    };
    match tokio::task::spawn_blocking(answer).await {
        Ok(Some(reply)) => Json(reply).into_response(),
        Ok(None) => StatusCode::ACCEPTED.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

// ---- Persistent Live Share links: the loopback API (docs/next/persistent-share-links.md, section 9).
// It takes the same bearer token as /mcp and refuses requests that carry an Origin header.

/// The state of the share routes: the service token and the service's share host.
#[derive(Clone)]
struct ShareApi {
    token: Arc<String>,
    share: Arc<crate::collab::service_host::ServiceHost>,
}

/// The loopback API for persistent links. It has its own state, so the other routes are unchanged.
fn share_router(api: ShareApi) -> Router {
    Router::new()
        .route("/share/links", get(share_list).post(share_create))
        .route("/share/links/by-drawing", get(share_by_drawing))
        .route(
            "/share/links/{id}",
            axum::routing::patch(share_patch).delete(share_revoke),
        )
        .route("/share/links/{id}/link", get(share_ticket))
        .route("/share/links/{id}/renew", post(share_renew))
        .route("/share/links/{id}/rotate", post(share_rotate))
        .route(
            "/share/links/{id}/web",
            get(share_web_get)
                .post(share_web_enable)
                .delete(share_web_disable),
        )
        .route("/share/links/{id}/web/rotate", post(share_web_rotate))
        .route("/share/web/teardown-profile", post(share_web_teardown))
        .route("/share/links/{id}/kick/{peer}", post(share_kick))
        .route("/share/stop-all", post(share_stop_all))
        .with_state(api)
}

fn share_denied(token: &str, headers: &HeaderMap) -> Option<Response> {
    let ok = !headers.contains_key("origin")
        && headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| {
                crate::mcp::constant_time_equal(v.as_bytes(), format!("Bearer {token}").as_bytes())
            });
    (!ok).then(|| StatusCode::UNAUTHORIZED.into_response())
}

fn share_failed(message: String) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({ "error": message }))).into_response()
}

fn share_link_json(view: &crate::collab::service_host::LinkView) -> Value {
    use crate::collab::links::LinkState;
    use crate::collab::service_host::{access_name, transport_name};
    let r = &view.record;
    json!({
        "id": r.id,
        "label": r.label,
        "drawing": r.drawing,
        "state": match r.state { LinkState::Active => "active", LinkState::Paused => "paused" },
        "access": access_name(r.access),
        // Browser access: enabled/access only — the web secret (and the URL carrying it) is
        // never in a list reply; enable/rotate replies carry `web_url` once.
        "web_enabled": r.web_enabled(),
        "web_access": r.web_access.word(),
        "web_tunnel": r.web_tunnel,
        "web_status": view.web_status,
        "web_origin": view.web_origin,
        "web_listener": view.web_listener,
        "status": view.status.label(),
        "created_unix_ms": r.created_unix_ms,
        "expires_unix_ms": r.expires_unix_ms,
        "lifetime_days": r.lifetime_days,
        "max_guests": r.max_guests,
        "last_join_unix_ms": r.last_join_unix_ms,
        "rotation": r.rotation,
        "participants": view
            .participants
            .iter()
            .map(|p| json!({
                "id": p.id,
                "name": p.name,
                "transport": if p.web { "web" } else { transport_name(p.transport) },
                "web": p.web,
                "owner": p.owner,
            }))
            .collect::<Vec<_>>(),
    })
}

fn share_view_reply(s: &ShareApi, id: &str) -> Response {
    match s.share.view(id) {
        Ok(view) => Json(share_link_json(&view)).into_response(),
        Err(e) => share_failed(e),
    }
}

#[derive(Deserialize)]
struct ShareCreate {
    drawing: String,
    label: Option<String>,
    access: Option<String>,
    lifetime: Option<String>,
    max_guests: Option<u32>,
}

#[derive(Deserialize)]
struct SharePatch {
    state: Option<String>,
    access: Option<String>,
    web_access: Option<String>,
    web_tunnel: Option<bool>,
    label: Option<String>,
    max_guests: Option<u32>,
}

#[derive(Default, Deserialize)]
struct ShareWebEnable {
    /// `view_only` (the default) or `can_edit`: the browser ceiling. Effective browser
    /// editing also needs the room itself to be editable.
    access: Option<String>,
    /// Publish the browser address through the tunnel provider (explicit opt-in).
    tunnel: Option<bool>,
}

/// The link's JSON with its one-time browser URL added (enable/rotate replies only).
fn share_web_reply(s: &ShareApi, id: &str, url: String) -> Response {
    match s.share.view(id) {
        Ok(view) => {
            let mut body = share_link_json(&view);
            body["web_url"] = json!(url);
            Json(body).into_response()
        }
        Err(e) => share_failed(e),
    }
}

async fn share_list(State(s): State<ShareApi>, headers: HeaderMap) -> Response {
    if let Some(denied) = share_denied(&s.token, &headers) {
        return denied;
    }
    match s.share.views() {
        Ok(views) => Json(json!({
            "links": views.iter().map(share_link_json).collect::<Vec<_>>(),
        }))
        .into_response(),
        Err(e) => share_failed(e),
    }
}

async fn share_by_drawing(
    State(s): State<ShareApi>,
    headers: HeaderMap,
    query: axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Response {
    if let Some(denied) = share_denied(&s.token, &headers) {
        return denied;
    }
    let Some(path) = query.get("path") else {
        return share_failed("Give the drawing as ?path=".into());
    };
    match s.share.views_for_drawing(FsPath::new(path)) {
        Ok(views) => Json(json!({
            "links": views.iter().map(share_link_json).collect::<Vec<_>>(),
        }))
        .into_response(),
        Err(e) => share_failed(e),
    }
}

async fn share_create(State(s): State<ShareApi>, headers: HeaderMap, body: Bytes) -> Response {
    if let Some(denied) = share_denied(&s.token, &headers) {
        return denied;
    }
    use crate::collab::links::{DEFAULT_MAX_GUESTS, Lifetime};
    let req: ShareCreate = match serde_json::from_slice(&body) {
        Ok(req) => req,
        Err(e) => return share_failed(e.to_string()),
    };
    let access = match req.access.as_deref() {
        None => crate::collab::AccessMode::ReadWrite,
        Some(text) => match crate::collab::service_host::parse_access(text) {
            Ok(access) => access,
            Err(e) => return share_failed(e),
        },
    };
    let lifetime = match req.lifetime.as_deref() {
        None => Lifetime::default(),
        Some(text) => match Lifetime::parse(text) {
            Ok(lifetime) => lifetime,
            Err(e) => return share_failed(e),
        },
    };
    match s
        .share
        .create(
            FsPath::new(&req.drawing),
            req.label.as_deref().unwrap_or(""),
            access,
            lifetime,
            req.max_guests.unwrap_or(DEFAULT_MAX_GUESTS),
        )
        .await
    {
        Ok(record) => match s.share.view(&record.id) {
            Ok(view) => (StatusCode::CREATED, Json(share_link_json(&view))).into_response(),
            Err(e) => share_failed(e),
        },
        Err(e) => share_failed(e),
    }
}

async fn share_ticket(
    State(s): State<ShareApi>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Some(denied) = share_denied(&s.token, &headers) {
        return denied;
    }
    match s
        .share
        .store()
        .get(&id)
        .and_then(|record| s.share.ticket(&record))
    {
        Ok(link) => Json(json!({ "link": link })).into_response(),
        Err(e) => share_failed(e),
    }
}

async fn share_patch(
    State(s): State<ShareApi>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    if let Some(denied) = share_denied(&s.token, &headers) {
        return denied;
    }
    let req: SharePatch = match serde_json::from_slice(&body) {
        Ok(req) => req,
        Err(e) => return share_failed(e.to_string()),
    };
    // An escalation (room or ceiling raised into edit rights) rotates the web credential;
    // the reply then carries the fresh `web_url`, like enable/rotate do.
    let generation_before = s.share.store().get(&id).map(|r| r.web_generation).ok();
    let step: Result<(), String> = async {
        if let Some(label) = &req.label {
            s.share.set_label(&id, label)?;
        }
        if let Some(max_guests) = req.max_guests {
            s.share.set_max_guests(&id, max_guests)?;
        }
        if let Some(text) = &req.access {
            let access = crate::collab::service_host::parse_access(text)?;
            s.share.set_access(&id, access)?;
        }
        if let Some(text) = &req.web_access {
            let access = crate::collab::links::WebAccess::parse(text)?;
            s.share.set_web_access(&id, access)?;
        }
        if let Some(on) = req.web_tunnel {
            s.share.set_web_tunnel(&id, on).await?;
        }
        match req.state.as_deref() {
            None => {}
            Some("paused") => {
                s.share.pause(&id).await?;
            }
            Some("active") => {
                s.share.resume(&id).await?;
            }
            Some(other) => return Err(format!("state must be active or paused, not {other:?}")),
        }
        Ok(())
    }
    .await;
    match step {
        Ok(()) => {
            let rotated = s
                .share
                .store()
                .get(&id)
                .map(|record| {
                    generation_before.is_some_and(|before| before != record.web_generation)
                        && record.web_enabled()
                })
                .unwrap_or(false);
            if rotated {
                match s.share.store().get(&id) {
                    Ok(record) => share_web_reply(&s, &id, s.share.web_url(&record)),
                    Err(e) => share_failed(e),
                }
            } else {
                share_view_reply(&s, &id)
            }
        }
        Err(e) => share_failed(e),
    }
}

async fn share_renew(
    State(s): State<ShareApi>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Some(denied) = share_denied(&s.token, &headers) {
        return denied;
    }
    match s.share.renew(&id) {
        Ok(_) => share_view_reply(&s, &id),
        Err(e) => share_failed(e),
    }
}

async fn share_rotate(
    State(s): State<ShareApi>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Some(denied) = share_denied(&s.token, &headers) {
        return denied;
    }
    match s.share.rotate(&id).await {
        Ok(_) => share_view_reply(&s, &id),
        Err(e) => share_failed(e),
    }
}

async fn share_web_enable(
    State(s): State<ShareApi>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    if let Some(denied) = share_denied(&s.token, &headers) {
        return denied;
    }
    let req: ShareWebEnable = if body.is_empty() {
        ShareWebEnable::default()
    } else {
        match serde_json::from_slice(&body) {
            Ok(req) => req,
            Err(e) => return share_failed(e.to_string()),
        }
    };
    let access = match req.access.as_deref() {
        None => crate::collab::links::WebAccess::ViewOnly,
        Some(text) => match crate::collab::links::WebAccess::parse(text) {
            Ok(access) => access,
            Err(e) => return share_failed(e),
        },
    };
    match s.share.enable_web(&id, access).await {
        Ok((_, _)) => {
            if req.tunnel == Some(true)
                && let Err(e) = s.share.set_web_tunnel(&id, true).await
            {
                return share_failed(e);
            }
            let record = s.share.store().get(&id);
            match record {
                Ok(record) => share_web_reply(&s, &id, s.share.web_url(&record)),
                Err(e) => share_failed(e),
            }
        }
        Err(e) => share_failed(e),
    }
}

/// Tears the tunnel provider profile down (server tunnel deleted, local credentials
/// removed). Token-only owner API; reported errors keep the local profile intact.
async fn share_web_teardown(State(s): State<ShareApi>, headers: HeaderMap) -> Response {
    if let Some(denied) = share_denied(&s.token, &headers) {
        return denied;
    }
    match s.share.teardown_web_profile().await {
        Ok(()) => Json(json!({ "torn_down": true })).into_response(),
        Err(e) => share_failed(e),
    }
}

/// The link's current browser URL, for the owner's own "Copy web link". Token-only local
/// API (an Origin header is refused), like the native ticket endpoint.
async fn share_web_get(
    State(s): State<ShareApi>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Some(denied) = share_denied(&s.token, &headers) {
        return denied;
    }
    match s.share.store().get(&id) {
        Ok(record) if record.web_enabled() => {
            let url = s.share.web_url(&record);
            share_web_reply(&s, &id, url)
        }
        Ok(_) => share_failed("Browser access is not enabled for this link".into()),
        Err(e) => share_failed(e),
    }
}

async fn share_web_rotate(
    State(s): State<ShareApi>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Some(denied) = share_denied(&s.token, &headers) {
        return denied;
    }
    match s.share.rotate_web(&id).await {
        Ok((_, url)) => share_web_reply(&s, &id, url),
        Err(e) => share_failed(e),
    }
}

async fn share_web_disable(
    State(s): State<ShareApi>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Some(denied) = share_denied(&s.token, &headers) {
        return denied;
    }
    match s.share.disable_web(&id).await {
        Ok(_) => share_view_reply(&s, &id),
        Err(e) => share_failed(e),
    }
}

async fn share_kick(
    State(s): State<ShareApi>,
    headers: HeaderMap,
    Path((id, peer)): Path<(String, String)>,
) -> Response {
    if let Some(denied) = share_denied(&s.token, &headers) {
        return denied;
    }
    match s.share.kick(&id, &peer) {
        Ok(()) => Json(json!({ "kicked": peer })).into_response(),
        Err(e) => share_failed(e),
    }
}

async fn share_revoke(
    State(s): State<ShareApi>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Some(denied) = share_denied(&s.token, &headers) {
        return denied;
    }
    match s.share.revoke(&id).await {
        Ok(()) => Json(json!({ "revoked": id })).into_response(),
        Err(e) => share_failed(e),
    }
}

async fn share_stop_all(State(s): State<ShareApi>, headers: HeaderMap) -> Response {
    if let Some(denied) = share_denied(&s.token, &headers) {
        return denied;
    }
    match s.share.stop_all().await {
        Ok(paused) => Json(json!({ "paused": paused })).into_response(),
        Err(e) => share_failed(e),
    }
}

#[cfg(test)]
#[path = "service_share_tests.rs"]
mod share_api_tests;

#[cfg(test)]
#[path = "canvas_api/example_replay_tests.rs"]
mod example_replay_tests;

#[cfg(test)]
mod tests {
    use std::fs;
    #[cfg(unix)]
    use std::path::PathBuf;

    #[cfg(unix)]
    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("crtalo-service-{name}-{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[cfg(unix)]
    fn protocol_service(root: &std::path::Path) -> Service {
        Service {
            token: Arc::new(String::new()),
            root: Arc::new(root.to_path_buf()),
            active: Arc::new(AtomicUsize::new(0)),
            prompt_lock: Arc::new(Mutex::new(())),
            prompt_client: Arc::new(Mutex::new(None)),
            catalogue_lock: Arc::new(Mutex::new(())),
            drawing_locks: Arc::new(Mutex::new(std::collections::HashMap::new())),
            live: Arc::new(Mutex::new(std::collections::HashMap::new())),
            live_directory: Arc::new(root.join("live")),
            import_root: None,
            leases: crate::file_lease::Registry::at(root.join("leases")),
        }
    }

    /// Calls one tool through the real MCP protocol (tools/list + tools/call
    /// into `tool_call`), the way a client does, and returns the reply text.
    #[cfg(unix)]
    fn protocol_call(service: &Service, name: &str, args: Value) -> String {
        let server = canvas_api::rpc::Server {
            name: "test",
            profile: canvas_api::Profile::Headless,
        };
        let reply = canvas_api::rpc::respond(
            &server,
            &json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}}),
            |params| tool_call(service, params, "registry-test"),
        )
        .unwrap();
        reply["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }

    #[cfg(unix)]
    fn protocol_listed(service: &Service) -> Vec<String> {
        let server = canvas_api::rpc::Server {
            name: "test",
            profile: canvas_api::Profile::Headless,
        };
        let reply = canvas_api::rpc::respond(
            &server,
            &json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}),
            |params| tool_call(service, params, "registry-test"),
        )
        .unwrap();
        reply["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect()
    }

    /// The registry is honest: every tool the service advertises routes
    /// somewhere real through the protocol, with scripting on and off. An
    /// empty call may fail validation, but never with "Unknown tool".
    #[cfg(unix)]
    #[test]
    fn every_advertised_tool_routes_through_the_service_protocol() {
        let root = scratch("registry-routes");
        let service = protocol_service(&root);
        for scripting in [false, true] {
            canvas_api::script::force_enabled(Some(scripting));
            for name in protocol_listed(&service) {
                let text = protocol_call(&service, &name, json!({}));
                assert!(
                    !text.contains("Unknown tool"),
                    "{name} (scripting={scripting}): {text}"
                );
            }
        }
        canvas_api::script::force_enabled(None);
        let _ = fs::remove_dir_all(&root);
    }

    /// The one tool list is `script`, and a direct name is refused by name (never "Unknown tool"): the
    /// refusal names the JavaScript form of the call, and every function a direct call used to reach is
    /// a `canvas.<tool>` or `crtalo.<fn>` inside a program.
    #[cfg(unix)]
    #[test]
    fn the_one_tool_list_is_script_and_direct_names_are_refused_by_name() {
        let root = scratch("registry-script-only");
        let service = protocol_service(&root);
        canvas_api::script::force_enabled(Some(true));
        assert_eq!(protocol_listed(&service), ["script"]);
        for name in [
            "draw",
            "canvas_open",
            "get_drawing",
            "create_drawing",
            "tool_reference",
            "inspect",
            "stamps",
        ] {
            let text = protocol_call(&service, name, json!({}));
            assert!(text.contains("Crtalo is script-only"), "{name}: {text}");
            assert!(!text.contains("Unknown tool"), "{name}: {text}");
        }
        let draw = protocol_call(&service, "draw", json!({}));
        assert!(draw.contains("canvas.draw(args)"), "{draw}");
        let open = protocol_call(&service, "canvas_open", json!({}));
        assert!(open.contains("crtalo.open(args)"), "{open}");
        // The service functions answer inside `script` (a service-level run, no id).
        let stamps: Value = serde_json::from_str(&protocol_call(
            &service,
            "script",
            json!({"code": "return crtalo.stamps()"}),
        ))
        .unwrap();
        assert_eq!(stamps["ok"], true, "{stamps}");
        canvas_api::script::force_enabled(None);
        let _ = fs::remove_dir_all(&root);
    }

    /// With scripting off the one tool is still listed, and every call to it fails with the off reason.
    /// No direct tool is offered in its place.
    #[cfg(unix)]
    #[test]
    fn scripting_off_still_lists_script_and_fails_every_call_with_the_reason() {
        let root = scratch("registry-script-off");
        let service = protocol_service(&root);
        canvas_api::script::force_enabled(Some(false));
        assert_eq!(protocol_listed(&service), ["script"]);
        let text = protocol_call(&service, "script", json!({"code": "return 1"}));
        assert!(text.contains("CRTALO_SCRIPT"), "{text}");
        assert!(!text.contains("Unknown tool"), "{text}");
        let draw = protocol_call(&service, "draw", json!({}));
        assert!(draw.contains("Crtalo is script-only"), "{draw}");
        canvas_api::script::force_enabled(None);
        let _ = fs::remove_dir_all(&root);
    }

    /// Inspect answers inside a program with its real findings, the same report the Rust engine binding
    /// gives; the direct `inspect` name is refused.
    #[cfg(unix)]
    #[test]
    fn inspect_reports_its_findings_inside_script() {
        let root = scratch("registry-inspect");
        let service = protocol_service(&root);
        canvas_api::script::force_enabled(Some(true));
        canvas_api::script::force_engine(Some("rust"));
        let made: Value = serde_json::from_str(&protocol_call(
            &service,
            "script",
            json!({"code": "return crtalo.open({title: 'Inspect', mode: 'diagram'})"}),
        ))
        .unwrap();
        assert_eq!(made["ok"], true, "{made}");
        let id = made["value"]["id"].as_str().unwrap().to_owned();
        let revision = made["value"]["revision"].clone();
        let built: Value = serde_json::from_str(&protocol_call(
            &service,
            "script",
            json!({
                "id": id,
                "revision": revision,
                "code": "canvas.shapes({shapes:[{id:'tiny',kind:'rect',at:[40,40],box:[160,30],label:'Quarterly results',font_size:40}]})"
            }),
        ))
        .unwrap();
        assert_eq!(built["ok"], true, "{built}");
        let revision = built["revision"].clone();
        let direct = protocol_call(
            &service,
            "inspect",
            json!({"id": id, "codes": ["text_clipped"]}),
        );
        assert!(direct.contains("Crtalo is script-only"), "{direct}");
        let scripted: Value = serde_json::from_str(&protocol_call(
            &service,
            "script",
            json!({
                "id": id,
                "revision": revision,
                "code": "return canvas.inspect({codes:['text_clipped']})"
            }),
        ))
        .unwrap();
        assert_eq!(scripted["ok"], true, "{scripted}");
        let report = &scripted["value"];
        assert_eq!(report["summary"]["total"], 1, "{report}");
        let finding = &report["findings"][0];
        assert_eq!(finding["code"], "text_clipped", "{finding}");
        assert_eq!(finding["severity"], "blocking", "{finding}");
        assert_eq!(finding["ids"], json!(["tiny"]), "{finding}");
        assert_eq!(finding["fix"]["tool"], "revise", "{finding}");
        assert!(
            finding["details"]["needed_height"].as_f64().unwrap() > 30.0,
            "{finding}"
        );
        assert_eq!(report["summary"]["truncated"], false, "{report}");
        assert_eq!(report["summary"]["advisory_truncated"], false, "{report}");
        canvas_api::script::force_engine(None);
        canvas_api::script::force_enabled(None);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn export_names_are_the_names_export_file_makes() {
        use super::is_export_name;
        assert!(is_export_name("export-drawing-001.png"));
        assert!(is_export_name("export-page-012.svg"));
        assert!(is_export_name("export-drawing-1000.pdf"));
        assert!(is_export_name("export-a-b-2-001.mp4"));
        assert!(is_export_name("export--x-001.gif"));
        assert!(is_export_name(&format!(
            "export-{}-001.png",
            "a".repeat(32)
        )));
    }

    #[test]
    fn export_names_reject_paths_other_extensions_and_odd_labels() {
        use super::is_export_name;
        assert!(!is_export_name("../export-drawing-001.png"));
        assert!(!is_export_name("export-../x-001.png"));
        assert!(!is_export_name("export-drawing/../../x-001.png"));
        assert!(!is_export_name("export-drawing\\x-001.png"));
        assert!(!is_export_name("/export-drawing-001.png"));
        assert!(!is_export_name("export-drawing-001.exe"));
        assert!(!is_export_name("export-drawing-001.png.exe"));
        assert!(!is_export_name("export-drawing-001.json"));
        assert!(!is_export_name("export-drawing-001.PNG"));
        assert!(!is_export_name("export-Drawing-001.png"));
        assert!(!is_export_name("export-drawing-01.png"));
        assert!(!is_export_name("export-drawing-abc.png"));
        assert!(!is_export_name("export-drawing.png"));
        assert!(!is_export_name("export-drawing_x-001.png"));
        assert!(!is_export_name("export--001.png"));
        assert!(!is_export_name("export-drawing-001"));
        assert!(!is_export_name("job.json"));
        assert!(!is_export_name("preview.png"));
        assert!(!is_export_name(&format!(
            "export-{}-001.png",
            "a".repeat(33)
        )));
    }

    #[cfg(unix)]
    #[test]
    fn a_symbolic_link_is_not_a_served_file() {
        let dir = scratch("symlink");
        let target = dir.join("secret.txt");
        fs::write(&target, b"outside").unwrap();
        let link = dir.join("export-drawing-001.png");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(persistence::read_regular_bounded(&link, 1024).is_err());
        assert_eq!(
            persistence::read_regular_bounded(&target, 1024)
                .unwrap()
                .unwrap(),
            b"outside"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn served_files_have_the_content_type_of_their_format() {
        use super::content_type;
        assert_eq!(content_type("preview.png"), "image/png");
        assert_eq!(content_type("export-drawing-001.svg"), "image/svg+xml");
        assert_eq!(content_type("export-drawing-001.pdf"), "application/pdf");
        assert_eq!(content_type("replay.mp4"), "video/mp4");
        assert_eq!(content_type("replay.gif"), "image/gif");
        assert_eq!(content_type("drawing.rune-canvas.json"), "application/json");
    }

    #[test]
    fn a_text_label_in_a_hand_drawing_is_hand_lettering_and_a_diagram_keeps_its_text() {
        let drawing: Plan = serde_json::from_value(json!({"elements": [
            {"id": "ink", "kind": "freehand", "x": 10, "y": 10, "w": 100, "h": 40,
             "points": [[0, 0], [100, 40]]},
            {"id": "label", "kind": "text", "x": 20, "y": 120, "w": 160, "h": 30, "label": "Z z z"}
        ]}))
        .unwrap();
        let doc = document(&drawing).unwrap();
        let label = doc.elements.iter().find(|e| e.id == "label").unwrap();
        assert_eq!(label.kind, "freehand");
        assert!(label.d.as_deref().is_some_and(|d| d.starts_with('M')));
        assert_eq!(
            label.source.as_ref().map(|s| s.text.as_str()),
            Some("Z z z")
        );
        assert!(label.label.is_none());
        let diagram: Plan = serde_json::from_value(json!({"elements": [
            {"id": "a", "kind": "arrow", "x": 0, "y": 0, "w": 100, "h": 0,
             "points": [[0, 0], [100, 0]]},
            {"id": "label", "kind": "text", "x": 20, "y": 30, "w": 160, "h": 30, "label": "Step"}
        ]}))
        .unwrap();
        let doc = document(&diagram).unwrap();
        let label = doc.elements.iter().find(|e| e.id == "label").unwrap();
        assert_eq!(label.kind, "text");
        assert_eq!(label.label.as_deref(), Some("Step"));
    }

    #[test]
    fn a_plan_that_asks_for_the_old_lavender_keeps_it_after_a_save() {
        let plan: super::Plan = serde_json::from_value(serde_json::json!({"elements":[
            {"id":"s_body","kind":"ellipse","x":0,"y":0,"w":100,"h":60,"style":{"stroke":"#a0aec0","fill":"#eeebff"}}
        ]})).unwrap();
        let doc = super::document(&plan).unwrap();
        assert_eq!(doc.elements[0].author, Some(crate::scene::Author::Ai));
        let dir =
            std::env::temp_dir().join(format!("crtalo-plan-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("plan.rune-canvas.json");
        crate::persistence::write_private(&path, &doc).unwrap();
        let (loaded, _) = crate::persistence::load(&path).unwrap();
        assert_eq!(loaded.elements[0].style.fill, "#eeebff");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn legacy_hand_plans_do_not_invent_fills_and_use_ink() {
        let plan: super::Plan = serde_json::from_value(serde_json::json!({"elements":[
            {"id":"sketch","kind":"ellipse","x":0,"y":0,"w":100,"h":60,"style":{"stroke":"#a0aec0","stroke_width":2}},
            {"id":"contour","kind":"freehand","x":0,"y":0,"w":80,"h":50,"points":[[0,0],[40,50],[80,0]]},
            {"id":"colour","kind":"ellipse","x":5,"y":5,"w":90,"h":50,"style":{"fill":"#e9772c"}}
        ]})).unwrap();
        let doc = super::document(&plan).unwrap();
        use crate::scene::{Brush, FillStyle, Hand};
        assert_eq!(doc.elements[0].style.fill, "transparent");
        assert_eq!(doc.elements[0].brush, Some(Brush::Pencil));
        assert_eq!(doc.elements[1].hand, Some(Hand::Sketch));
        assert_eq!(doc.elements[1].style.fill, "transparent");
        assert_eq!(doc.elements[2].style.fill_style, FillStyle::Marker);
    }

    #[test]
    fn legacy_diagrams_remain_clean_and_explicit_fills_survive() {
        let plan: super::Plan = serde_json::from_value(serde_json::json!({"elements":[
            {"id":"box","kind":"rect","x":0,"y":0,"w":100,"h":60,"label":"Start","style":{"fill":"#abcdef"}},
            {"id":"a","kind":"arrow","x":0,"y":0,"w":80,"h":50,"points":[[0,0],[80,50]]},
            {"id":"mark","kind":"freehand","x":0,"y":0,"w":80,"h":50,"points":[[0,0],[40,50],[80,0]]}
        ]})).unwrap();
        let doc = super::document(&plan).unwrap();
        assert_eq!(doc.elements[0].hand, None);
        assert_eq!(doc.elements[0].style.fill, "#abcdef");
        assert_eq!(
            doc.elements[0].style.fill_style,
            crate::scene::FillStyle::Solid
        );
        assert_eq!(doc.elements[2].style.fill, "transparent");
    }

    #[test]
    fn unlabelled_shapes_are_a_hand_drawing_even_without_freehand() {
        // No freehand and no grey construction: only the shape kinds decide, so a bare coloured
        // box is sketched and its fill is a marker pass rather than a flat vector fill.
        let plan: super::Plan = serde_json::from_value(serde_json::json!({"elements":[
            {"id":"blob","kind":"ellipse","x":0,"y":0,"w":120,"h":80,"style":{"stroke":"#1a1a1a","fill":"#e9772c"}}
        ]})).unwrap();
        let doc = super::document(&plan).unwrap();
        use crate::scene::{Brush, FillStyle, Hand};
        assert_eq!(doc.elements[0].hand, Some(Hand::Sketch));
        assert_eq!(doc.elements[0].brush, Some(Brush::Ink));
        assert_eq!(doc.elements[0].style.fill_style, FillStyle::Marker);
    }

    #[test]
    fn a_plain_line_in_a_hand_drawing_does_not_make_it_a_diagram() {
        let plan: super::Plan = serde_json::from_value(serde_json::json!({"elements":[
            {"id":"whisker","kind":"line","x":0,"y":0,"w":60,"h":4,"points":[[0,0],[60,4]],"style":{"stroke":"#1a1a1a"}},
            {"id":"head","kind":"ellipse","x":0,"y":0,"w":120,"h":80,"style":{"stroke":"#1a1a1a","fill":"#e9772c"}}
        ]})).unwrap();
        let doc = super::document(&plan).unwrap();
        use crate::scene::{FillStyle, Hand};
        assert_eq!(doc.elements[1].hand, Some(Hand::Sketch));
        assert_eq!(doc.elements[1].style.fill_style, FillStyle::Marker);
    }

    #[test]
    fn a_bound_connector_makes_a_diagram_and_keeps_its_flat_fill() {
        let plan: super::Plan = serde_json::from_value(serde_json::json!({"elements":[
            {"id":"a","kind":"rect","x":0,"y":0,"w":80,"h":40,"style":{"fill":"#e9772c"}},
            {"id":"b","kind":"rect","x":200,"y":0,"w":80,"h":40},
            {"id":"link","kind":"line","x":80,"y":20,"w":120,"h":0,"points":[[0,0],[120,0]],"bindings":{"start_id":"a","end_id":"b"}}
        ]})).unwrap();
        let doc = super::document(&plan).unwrap();
        assert_eq!(doc.elements[0].hand, None);
        assert_eq!(
            doc.elements[0].style.fill_style,
            crate::scene::FillStyle::Solid
        );
    }

    #[test]
    fn legacy_filled_freehand_is_a_closed_measured_region_unless_opted_out() {
        let plan: super::Plan = serde_json::from_value(serde_json::json!({"elements":[
            {"id":"region","kind":"freehand","x":10,"y":20,"w":500,"h":500,"points":[[5,10],[80,10],[20,70]],"style":{"fill":"#e9772c"}},
            {"id":"open","kind":"freehand","x":0,"y":0,"w":80,"h":50,"closed":false,"points":[[0,0],[40,50],[80,0]],"style":{"fill":"#e9772c"}}
        ]})).unwrap();
        let doc = super::document(&plan).unwrap();
        assert!(doc.elements[0].closed);
        assert!(!doc.elements[1].closed);
        assert_eq!(
            [
                doc.elements[0].x,
                doc.elements[0].y,
                doc.elements[0].w,
                doc.elements[0].h
            ],
            [15.0, 30.0, 75.0, 60.0]
        );
    }

    #[test]
    fn legacy_freehand_can_use_an_svg_path_instead_of_points() {
        let plan: super::Plan = serde_json::from_value(serde_json::json!({"elements":[
            {"id":"curve","kind":"freehand","x":10,"y":20,"w":200,"h":100,"d":"M0 0 C40 80 120 -20 180 50","style":{"stroke":"#123456"}}
        ]})).unwrap();
        let doc = super::document(&plan).unwrap();
        assert!(doc.elements[0].d.is_some());
        assert!(doc.elements[0].points.is_empty());
        assert!(
            crate::geometry::paths(&crate::geometry::Index::new(&doc), &doc.elements[0])[0].len()
                > 5
        );
    }
    #[test]
    fn the_start_time_is_field_twenty_two_even_when_the_name_has_brackets() {
        let plain = "42 (crtalo) S 1 42 42 0 -1 4194304 1 2 3 4 5 6 7 8 9 10 11 12 778899 5";
        assert_eq!(parse_start_time(plain), Some(778899));
        let tricky = "42 (a) b) S 1 42 42 0 -1 4194304 1 2 3 4 5 6 7 8 9 10 11 12 778899 5";
        assert_eq!(parse_start_time(tricky), Some(778899));
        assert_eq!(parse_start_time("42 (short) S 1"), None);
        assert_eq!(parse_start_time("no name here"), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_reused_pid_with_another_start_time_is_not_the_owner() {
        let pid = std::process::id();
        let start = process_start(pid).expect("this process has a start time");
        assert!(owner_running(pid, start));
        assert!(
            owner_running(pid, 0),
            "records without a start time use the PID"
        );
        assert!(!owner_running(pid, start.wrapping_add(1)));
        assert!(!owner_running(0, start));
    }

    #[test]
    fn a_live_owner_is_not_lost_when_its_start_time_is_unreadable() {
        assert!(owner_running_with(42, 123, |_| None, |_| true));
        assert!(!owner_running_with(42, 123, |_| None, |_| false));
        assert!(!owner_running_with(42, 123, |_| Some(124), |_| true));
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn interrupted_job_recovery_preserves_live_owners_and_fails_dead_ones() {
        let dir = std::env::temp_dir().join(format!("crtalo-jobs-{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        let service = Service {
            token: Arc::new(String::new()),
            root: Arc::new(dir.clone()),
            import_root: None,
            leases: crate::file_lease::Registry::at(dir.join("leases")),
            active: Arc::new(AtomicUsize::new(0)),
            prompt_lock: Arc::new(Mutex::new(())),
            prompt_client: Arc::new(Mutex::new(None)),
            catalogue_lock: Arc::new(Mutex::new(())),
            drawing_locks: Arc::new(Mutex::new(std::collections::HashMap::new())),
            live: Arc::new(Mutex::new(std::collections::HashMap::new())),
            live_directory: Arc::new(dir.join("live")),
        };
        let mut jobs = Vec::new();
        for (pid, status) in [
            (std::process::id(), "running"),
            (u32::MAX, "running"),
            (0, "queued"),
            (u32::MAX, "succeeded"),
        ] {
            let job = Job {
                id: Uuid::new_v4().simple().to_string(),
                owner_pid: pid,
                owner_start: if pid == std::process::id() {
                    process_start(pid).unwrap_or(0)
                } else {
                    0
                },
                status: status.into(),
                stage: status.into(),
                error: None,
                document: None,
                png: None,
                mp4: None,
                gif: None,
                gif_path: None,
                document_path: None,
                png_path: None,
                mp4_path: None,
                result: None,
                progress: None,
                narration: None,
                srt_path: None,
                vtt_path: None,
                notes: Vec::new(),
            };
            fs::create_dir_all(dir.join(&job.id)).unwrap();
            write_job(&service, &job).unwrap();
            jobs.push(job);
        }
        recover_interrupted(&service);
        assert_eq!(read_job(&service, &jobs[0].id).unwrap().status, "running");
        for job in &jobs[1..3] {
            let recovered = read_job(&service, &job.id).unwrap();
            assert_eq!(recovered.status, "failed");
            assert_eq!(recovered.stage, "interrupted");
        }
        assert_eq!(read_job(&service, &jobs[3].id).unwrap().status, "succeeded");
        fs::remove_dir_all(dir).unwrap();
    }

    use super::*;
    #[test]
    fn validates_plan_and_rejects_bad_geometry_and_prompts() {
        let good: JobRequest = serde_json::from_value(json!({"plan":{"elements":[{"id":"a","kind":"freehand","x":0,"y":0,"w":10,"h":10,"points":[[0,0],[10,10]]}]}})).unwrap();
        validate(&good).unwrap();
        let mut bad = good.clone();
        bad.plan.as_mut().unwrap().elements[0].points.clear();
        assert!(validate(&bad).is_err());
        bad = good.clone();
        bad.prompt = Some("also prompt".into());
        assert!(validate(&bad).is_err());
        assert!(!valid_id("../../escape"));
    }
}

#[cfg(test)]
mod record_tests {
    use super::*;

    #[test]
    fn record_names_this_process_and_its_version() {
        let value = record_value(4242, 7332, "0.2.0", "2026-12-07T10:00:00Z");
        assert_eq!(value["pid"], 4242);
        assert_eq!(value["port"], 7332);
        assert_eq!(value["version"], "0.2.0");
        assert_eq!(value["started_at"], "2026-12-07T10:00:00Z");
        assert!(!value.to_string().contains("token"));
    }

    #[test]
    fn record_is_only_ours_while_it_names_this_process_and_start() {
        let text = record_value(4242, 7332, "0.2.0", "start-a").to_string();
        assert!(record_is_ours(&text, 4242, "start-a"));
        assert!(!record_is_ours(&text, 4243, "start-a"));
        assert!(!record_is_ours(&text, 4242, "start-b"));
        assert!(!record_is_ours("not json", 4242, "start-a"));
        assert!(!record_is_ours("{}", 4242, "start-a"));
    }

    #[test]
    fn a_stopping_service_removes_only_its_own_record() {
        let root = std::env::temp_dir().join(format!("crtalo-record-{}", Uuid::new_v4()));
        let path = root.join(RECORD_FILE);
        {
            let record = Record::write(&root, 7332).expect("write the record");
            assert!(path.is_file());
            assert_eq!(record.pid, std::process::id());
            let text = fs::read_to_string(&path).expect("read the record");
            assert!(record_is_ours(&text, record.pid, &record.started_at));
        }
        assert!(!path.exists(), "its own record is removed on the way out");

        let other = record_value(1, 7332, "0.1.0", "someone-else").to_string();
        fs::write(&path, &other).expect("write another record");
        {
            let _record = Record::write(&root, 7332).expect("write the record");
            fs::write(&path, &other).expect("a newer service replaces the record");
        }
        assert_eq!(
            fs::read_to_string(&path).expect("keeps the newer record"),
            other
        );
        let _ = fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod project_job_tests {
    use super::*;
    use crate::canvas_api::project;
    use std::sync::atomic::Ordering;

    /// Removes a test folder when the test ends, even when an assertion fails.
    struct Tree(PathBuf);
    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn scratch(name: &str) -> Tree {
        let dir =
            project::test_base().join(format!("crtalo-jobs-{name}-{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        Tree(fs::canonicalize(dir).unwrap())
    }

    fn service_in(root: &FsPath) -> Service {
        private_dir(&root.join("live")).unwrap();
        Service {
            token: Arc::new(String::new()),
            root: Arc::new(root.to_path_buf()),
            active: Arc::new(AtomicUsize::new(0)),
            prompt_lock: Arc::new(Mutex::new(())),
            prompt_client: Arc::new(Mutex::new(None)),
            catalogue_lock: Arc::new(Mutex::new(())),
            drawing_locks: Arc::new(Mutex::new(std::collections::HashMap::new())),
            live: Arc::new(Mutex::new(std::collections::HashMap::new())),
            live_directory: Arc::new(root.join("live")),
            import_root: None,
            leases: crate::file_lease::Registry::at(root.join("leases")),
        }
    }

    fn plan_request(folder: Option<&str>) -> JobRequest {
        let mut value = json!({"plan": {"title": "Fox", "elements": [
            {"id": "box", "kind": "rect", "x": 0, "y": 0, "w": 80, "h": 50}
        ]}});
        if let Some(folder) = folder {
            value["folder"] = json!(folder);
        }
        serde_json::from_value(value).unwrap()
    }

    /// A job folder that records the project location a new job would get, as submit does.
    fn job_in(service: &Service, id: &str, folder: &FsPath, title: &str) -> PathBuf {
        let job = service.root.join(id);
        private_dir(&job).unwrap();
        let location = project_location(service, folder.to_str(), Some(title))
            .unwrap()
            .unwrap();
        project::write(&job, &location).unwrap();
        job
    }

    #[test]
    fn a_refused_project_folder_stops_the_job_before_anything_is_made() {
        let root = scratch("refused");
        let service = service_in(&root.0);
        let before = fs::read_dir(&root.0).unwrap().count();
        let refused = submit(&service, plan_request(Some("relative/dir"))).unwrap_err();
        assert!(refused.contains("absolute"), "{refused}");
        assert_eq!(
            service.active.load(Ordering::SeqCst),
            0,
            "no job is counted"
        );
        assert_eq!(
            fs::read_dir(&root.0).unwrap().count(),
            before,
            "no job folder"
        );
    }

    #[test]
    fn a_project_job_writes_its_document_into_the_project_and_only_its_record_into_its_folder() {
        let root = scratch("job");
        let project_folder = scratch("job-project");
        let service = service_in(&root.0);
        let folder = project_folder.0.to_str().unwrap();
        let location = project_location(&service, Some(folder), Some("Fox"))
            .unwrap()
            .unwrap();
        assert_eq!(location.name, "fox");
        let job = root.0.join("job");
        private_dir(&job).unwrap();
        project::write(&job, &location).unwrap();

        let saved = save_document(&job, &Document::default()).unwrap();
        assert_eq!(
            saved,
            project_folder
                .0
                .join(".crtalo/drawings/fox.rune-canvas.json")
        );
        assert!(saved.is_file());
        assert!(!job.join("drawing.rune-canvas.json").exists());
        assert!(job.join(project::LOCATION_FILE).is_file());

        let again = project_location(&service, Some(folder), Some("Fox"))
            .unwrap()
            .unwrap();
        assert_eq!(
            again.name, "fox-2",
            "a second drawing with the title gets a new name"
        );
    }

    #[test]
    fn a_job_without_a_folder_keeps_its_document_in_the_job_folder() {
        let root = scratch("plain");
        let service = service_in(&root.0);
        assert!(
            project_location(&service, None, Some("Fox"))
                .unwrap()
                .is_none()
        );
        let job = root.0.join("job");
        private_dir(&job).unwrap();
        let saved = save_document(&job, &Document::default()).unwrap();
        assert_eq!(saved, job.join("drawing.rune-canvas.json"));
        assert!(!job.join(project::LOCATION_FILE).exists());
    }

    #[test]
    fn a_created_document_file_is_self_contained() {
        let root = scratch("self-contained");
        let job = root.0.join("job");
        private_dir(&job).unwrap();
        let saved = save_document(&job, &Document::default()).unwrap();
        let text: serde_json::Value = serde_json::from_slice(&fs::read(&saved).unwrap()).unwrap();
        assert_eq!(text["embed_assets"], true);
        let (loaded, _) = persistence::load(&saved).unwrap();
        assert!(loaded.embed_assets);
    }

    #[test]
    fn a_project_drawings_files_are_served_from_the_project_and_other_names_are_not() {
        let root = scratch("serve");
        let project_folder = scratch("serve-project");
        let service = service_in(&root.0);
        let id = Uuid::new_v4().simple().to_string();
        let job = job_in(&service, &id, &project_folder.0, "Fox");
        let document = save_document(&job, &Document::default()).unwrap();
        let exports = project_folder.0.join(".crtalo/drawings/export");
        fs::write(exports.join("fox-drawing-001.png"), b"png").unwrap();
        fs::write(job.join("preview.png"), b"preview").unwrap();
        fs::write(job.join("export-drawing-001.png"), b"job copy").unwrap();
        let root_path = service.root.as_path();

        assert_eq!(
            served_file(root_path, &id, "drawing.rune-canvas.json"),
            Some(document)
        );
        assert_eq!(
            served_file(root_path, &id, "fox-drawing-001.png"),
            Some(exports.join("fox-drawing-001.png"))
        );
        assert_eq!(
            served_file(root_path, &id, "preview.png"),
            Some(job.join("preview.png"))
        );
        // Another drawing's export name, an export name in the job folder and a traversal name.
        assert_eq!(served_file(root_path, &id, "bird-drawing-001.png"), None);
        assert_eq!(served_file(root_path, &id, "export-drawing-001.png"), None);
        assert_eq!(served_file(root_path, &id, "../fox-drawing-001.png"), None);
        assert_eq!(served_file(root_path, &id, "fox-drawing-001.exe"), None);
        assert_eq!(served_file(root_path, &id, "fox/../../x-001.png"), None);
        // A name that only exists in a different folder resolves into this project and is absent.
        let other = scratch("serve-other");
        fs::write(other.0.join("fox-scene-001.png"), b"elsewhere").unwrap();
        let only_elsewhere = served_file(root_path, &id, "fox-scene-001.png").unwrap();
        assert!(
            fs::read(&only_elsewhere).is_err(),
            "served from the project only"
        );
    }

    #[test]
    fn drawing_locks_are_per_drawing_and_dead_entries_are_pruned() {
        let root = scratch("locks");
        let service = service_in(&root.0);
        let a1 = service.drawing_lock("a").unwrap();
        let a2 = service.drawing_lock("a").unwrap();
        assert!(Arc::ptr_eq(&a1, &a2), "same drawing, same lock");
        let b = service.drawing_lock("b").unwrap();
        assert!(
            !Arc::ptr_eq(&a1, &b),
            "unrelated drawings lock independently"
        );

        let guard = a1.lock().unwrap();
        assert!(
            a2.try_lock().is_err(),
            "the holder excludes the same drawing"
        );
        assert!(b.try_lock().is_ok(), "another drawing is not excluded");
        drop(guard);
        drop(a1);
        drop(a2);
        drop(b);

        // Resolving another drawing prunes entries whose last holder has gone.
        let _c = service.drawing_lock("c").unwrap();
        let locks = service.drawing_locks.lock().unwrap();
        assert!(locks.contains_key("c"));
        assert!(
            !locks.contains_key("a") && !locks.contains_key("b"),
            "dead entries pruned: {}",
            locks.len()
        );
    }

    #[test]
    fn a_job_without_a_folder_serves_its_own_export_names_from_the_job_folder() {
        let root = scratch("serve-plain");
        let id = Uuid::new_v4().simple().to_string();
        let job = root.0.join(&id);
        private_dir(&job).unwrap();
        fs::write(job.join("export-drawing-001.png"), b"png").unwrap();
        assert_eq!(
            served_file(&root.0, &id, "export-drawing-001.png"),
            Some(job.join("export-drawing-001.png"))
        );
        assert_eq!(served_file(&root.0, &id, "fox-drawing-001.png"), None);
        assert_eq!(served_file(&root.0, "not-an-id", "preview.png"), None);
    }
}
