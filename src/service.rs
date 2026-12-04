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
use std::{
    fs,
    path::{Path as FsPath, PathBuf},
    process::Command,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use uuid::Uuid;

const MAX_REQUEST: usize = 24_000_000;
const MAX_JOBS: usize = 4;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    #[serde(default)]
    title: Option<String>,
    elements: Vec<Element>,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Video {
    #[serde(default = "default_duration")]
    duration_seconds: f64,
    #[serde(default)]
    show_tip: bool,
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
}
#[derive(Clone)]
struct Service {
    token: Arc<String>,
    root: Arc<PathBuf>,
    active: Arc<AtomicUsize>,
    prompt_lock: Arc<Mutex<()>>,
    prompt_client: Arc<Mutex<Option<ai::Client>>>,
    canvas_lock: Arc<Mutex<()>>,
    live: Arc<Mutex<std::collections::HashMap<String, canvas_api::live::Registration>>>,
}

fn argument(name: &str) -> Option<String> {
    let args: Vec<_> = std::env::args().collect();
    args.windows(2).find(|a| a[0] == name).map(|a| a[1].clone())
}
fn data_dir() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share")
        })
        .join("opendraw/jobs")
}
fn private_dir(path: &FsPath) -> Result<(), String> {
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
pub fn run() -> Result<(), String> {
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
    let root = argument("--data-dir")
        .map(PathBuf::from)
        .unwrap_or_else(data_dir);
    private_dir(&root)?;
    let root = fs::canonicalize(root).map_err(|e| e.to_string())?;
    let state = Service {
        token: Arc::new(token),
        root: Arc::new(root),
        active: Arc::new(AtomicUsize::new(0)),
        prompt_lock: Arc::new(Mutex::new(())),
        prompt_client: Arc::new(Mutex::new(None)),
        canvas_lock: Arc::new(Mutex::new(())),
        live: Arc::new(Mutex::new(std::collections::HashMap::new())),
    };
    let listener = std::net::TcpListener::bind(("127.0.0.1", port))
        .map_err(|e| format!("Cannot bind 127.0.0.1:{port}: {e}"))?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    recover_interrupted(&state);
    println!(
        "OpenDraw service listening at http://127.0.0.1:{port}; jobs: {}",
        state.root.display()
    );
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    rt.block_on(async move {
        let listener = tokio::net::TcpListener::from_std(listener).map_err(|e| e.to_string())?;
        axum::serve(listener, router(state))
            .await
            .map_err(|e| e.to_string())
    })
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
fn document(plan: &Plan) -> Result<Document, String> {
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
        .unwrap_or_else(|| "OpenDraw drawing".into());
    doc.elements = plan.elements.clone();
    if doc
        .elements
        .iter()
        .any(|e| matches!(e.kind.as_str(), "freehand" | "line" | "arrow") && e.points.len() < 2)
    {
        return Err(
            "Every freehand, line and arrow element needs at least two local [x,y] points".into(),
        );
    }
    if doc.elements.iter().map(|e| e.points.len()).sum::<usize>() > 50_000 {
        return Err("Too many points in plan".into());
    }
    doc.validate()?;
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
    if let Some(video) = &req.video
        && (!video.duration_seconds.is_finite() || !(2.0..=60.0).contains(&video.duration_seconds))
    {
        return Err("video.duration_seconds must be 2–60".into());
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
    if !fs::symlink_metadata(&file).is_ok_and(|m| m.file_type().is_file() && m.len() <= 1_000_000) {
        return Err("Unknown job".into());
    }
    let data = fs::read(file).map_err(|_| "Unknown job")?;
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
            job.status = "failed".into();
            job.stage = "interrupted".into();
            job.error = Some("Service stopped before this job finished; submit a new job.".into());
            let _ = write_job(s, &job);
        }
    }
}
fn submit(s: &Service, req: JobRequest) -> Result<Job, String> {
    validate(&req)?;
    s.active
        .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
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
    };
    let created = private_dir(&s.root.join(&id)).and_then(|_| write_job(s, &job));
    if let Err(e) = created {
        s.active.fetch_sub(1, Ordering::SeqCst);
        return Err(e);
    }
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
    let path = dir.join("drawing.rune-canvas.json");
    persistence::create_new(&path, &doc)?;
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
        stage(s, job, "rendering video")?;
        render(&path, &dir.join("replay.mp4"), Some(&video))?;
        job.mp4 = Some(format!("/v1/jobs/{}/files/replay.mp4", job.id));
        job.mp4_path = Some(dir.join("replay.mp4").to_string_lossy().into_owned());
    }
    Ok(())
}
fn render(doc: &FsPath, out: &FsPath, video: Option<&Video>) -> Result<(), String> {
    let mut command = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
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
    } else {
        command.args(["--snap", &out.to_string_lossy(), "--frames", "1"]);
    }
    let result = ai::output_with_timeout(
        &mut command,
        Duration::from_secs(if video.is_some() { 600 } else { 60 }),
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
    let doc = Document::default();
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
            mode: ai::Mode::guess(prompt),
            assets: None,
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
    if !valid_id(&id)
        || !matches!(
            name.as_str(),
            "drawing.rune-canvas.json" | "preview.png" | "replay.mp4" | "replay.gif"
        )
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Ok(job) = read_job(&s, &id) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let available = match name.as_str() {
        "drawing.rune-canvas.json" => job.document.is_some(),
        "preview.png" => job.png.is_some(),
        "replay.gif" => job.gif.is_some(),
        _ => job.mp4.is_some(),
    };
    if !available {
        return StatusCode::NOT_FOUND.into_response();
    }
    let path = s.root.join(id).join(&name);
    if !fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_file()) {
        return StatusCode::NOT_FOUND.into_response();
    }
    match fs::read(path) {
        Ok(bytes) => (
            [
                (
                    header::CONTENT_TYPE,
                    match name.as_str() {
                        "preview.png" => "image/png",
                        "replay.mp4" => "video/mp4",
                        "replay.gif" => "image/gif",
                        _ => "application/json",
                    },
                ),
                (header::CACHE_CONTROL, "no-store"),
            ],
            bytes,
        )
            .into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}
fn text(v: Value) -> Value {
    json!({"content":[{"type":"text","text":v.to_string()}]})
}
fn tool_error(e: &str) -> Value {
    json!({"isError":true,"content":[{"type":"text","text":e}]})
}
fn tool_call(s: &Service, params: &Value) -> Value {
    let args = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let name = params.get("name").and_then(Value::as_str).unwrap_or("");
    if let Some(result) = staged::tool(s, name, &args) {
        return result;
    }
    match name {
        "create_drawing" => {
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
            match serde_json::from_value::<JobRequest>(args).map_err(|e| e.to_string()).and_then(|r| { if r.prompt.is_some() { return Err("MCP accepts a structured plan, not a prompt; use the current model to supply the plan".into()); } submit(s,r) }) {
                Ok(job) => { let mut value = json!(job); if unstyled > 0 { value["warnings"] = json!([format!("{unstyled} freehand strokes have no style; default ink will be used.")]); } text(value) },
                Err(e) => tool_error(&e),
            }
        }
        "get_drawing" => {
            let Some(id) = args.get("job_id").and_then(Value::as_str) else {
                return tool_error("job_id is required");
            };
            let Ok(job) = read_job(s, id) else {
                return tool_error("Unknown job");
            };
            let mut content =
                vec![json!({"type":"text","text":serde_json::to_string(&job).unwrap()})];
            if args.get("include_preview").and_then(Value::as_bool) == Some(true)
                && job.png.is_some()
                && let Ok(bytes) = fs::read(s.root.join(id).join("preview.png"))
                && bytes.len() <= 2_000_000
            {
                content.push(
                    json!({"type":"image","data":STANDARD.encode(bytes),"mimeType":"image/png"}),
                );
            }
            json!({"content":content})
        }
        _ => tool_error("Unknown tool"),
    }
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
    let answer = move || {
        let server = canvas_api::rpc::Server {
            name: "opendraw-headless",
            profile: canvas_api::Profile::Headless,
        };
        canvas_api::rpc::respond(&server, &request, |params| tool_call(&s, params))
    };
    match tokio::task::spawn_blocking(answer).await {
        Ok(Some(reply)) => Json(reply).into_response(),
        Ok(None) => StatusCode::ACCEPTED.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_start_time_is_field_twenty_two_even_when_the_name_has_brackets() {
        let plain = "42 (opendraw) S 1 42 42 0 -1 4194304 1 2 3 4 5 6 7 8 9 10 11 12 778899 5";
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
        let dir = std::env::temp_dir().join(format!("opendraw-jobs-{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        let service = Service {
            token: Arc::new(String::new()),
            root: Arc::new(dir.clone()),
            active: Arc::new(AtomicUsize::new(0)),
            prompt_lock: Arc::new(Mutex::new(())),
            prompt_client: Arc::new(Mutex::new(None)),
            canvas_lock: Arc::new(Mutex::new(())),
            live: Arc::new(Mutex::new(std::collections::HashMap::new())),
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
