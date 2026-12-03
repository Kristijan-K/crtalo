//! Independent loopback drawing jobs. The editor's private canvas MCP is separate.
use crate::{
    ai, persistence,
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

const MAX_REQUEST: usize = 5_000_000;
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
    status: String,
    stage: String,
    error: Option<String>,
    document: Option<String>,
    png: Option<String>,
    mp4: Option<String>,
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
    let dir = s.root.join(&job.id);
    let temp = dir.join("job.json.tmp");
    fs::write(
        &temp,
        serde_json::to_vec_pretty(job).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    fs::rename(temp, dir.join("job.json")).map_err(|e| e.to_string())
}
fn read_job(s: &Service, id: &str) -> Result<Job, String> {
    if !valid_id(id) {
        return Err("Unknown job".into());
    }
    let data = fs::read(s.root.join(id).join("job.json")).map_err(|_| "Unknown job")?;
    serde_json::from_slice(&data).map_err(|_| "Invalid job record".into())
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
            #[cfg(target_os = "linux")]
            if job.owner_pid != 0 && FsPath::new(&format!("/proc/{}", job.owner_pid)).exists() {
                continue;
            }
            #[cfg(not(target_os = "linux"))]
            if job.owner_pid != 0 {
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
        status: "queued".into(),
        stage: "queued".into(),
        error: None,
        document: None,
        png: None,
        mp4: None,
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
            "--size",
            "1200x800",
            "--scale",
            "1",
        ])
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("DISPLAY");
    if let Some(v) = video {
        let frames = (v.duration_seconds * 12.0).ceil() as usize;
        command.args([
            "--replay",
            "--replay-duration",
            &(v.duration_seconds - 0.5).max(1.0).to_string(),
            "--video",
            &out.to_string_lossy(),
            "--fps",
            "12",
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
        let error = String::from_utf8_lossy(&result.stderr);
        return Err(format!(
            "Rune rendering failed: {}",
            error
                .chars()
                .rev()
                .take(500)
                .collect::<String>()
                .chars()
                .rev()
                .collect::<String>()
        ));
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
        ai::Request { document: doc.clone(), revision: 0, selection: vec![], pointer: [600.0, 400.0], window: [1200.0, 800.0], dark: false, text: prompt.to_owned(), mode: ai::Mode::guess(prompt), assets: None },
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
            "drawing.rune-canvas.json" | "preview.png" | "replay.mp4"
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
        _ => job.mp4.is_some(),
    };
    if !available {
        return StatusCode::NOT_FOUND.into_response();
    }
    match fs::read(s.root.join(id).join(&name)) {
        Ok(bytes) => (
            [
                (
                    header::CONTENT_TYPE,
                    match name.as_str() {
                        "preview.png" => "image/png",
                        "replay.mp4" => "video/mp4",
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
fn schema() -> Value {
    json!({"type":"object","additionalProperties":false,"required":["plan"],"properties":{
      "plan":{"type":"object","required":["elements"],"properties":{"title":{"type":"string"},"elements":{"type":"array","minItems":1,"maxItems":500,"items":{
        "type":"object","required":["id","kind","x","y","w","h"],"properties":{
          "id":{"type":"string","description":"Unique stable ID"},"kind":{"type":"string","enum":["rect","ellipse","diamond","arrow","line","text","freehand","ui_button","ui_input","ui_card","ui_modal","ui_navbar"]},
          "x":{"type":"number"},"y":{"type":"number"},"w":{"type":"number","minimum":0},"h":{"type":"number","minimum":0},"label":{"type":"string"},
          "points":{"type":"array","description":"Ordered local coordinates relative to x,y; required with >=2 points for freehand, line and arrow.","items":{"type":"array","prefixItems":[{"type":"number"},{"type":"number"}],"minItems":2,"maxItems":2}},
          "style":{"type":"object","properties":{"stroke":{"type":"string","description":"#rrggbb"},"fill":{"type":"string","description":"#rrggbb or transparent"},"stroke_width":{"type":"number"},"corner_radius":{"type":"number"},"roughness":{"type":"number"}}},
          "bindings":{"type":"object","properties":{"start_id":{"type":"string"},"end_id":{"type":"string"}}}
        }}}}},
      "video":{"type":"object","properties":{"duration_seconds":{"type":"number","minimum":2,"maximum":60},"show_tip":{"type":"boolean"}}}
    }})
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
    match params.get("name").and_then(Value::as_str).unwrap_or("") {
        "create_drawing" => match serde_json::from_value::<JobRequest>(args).map_err(|e| e.to_string()).and_then(|r| { if r.prompt.is_some() { return Err("MCP accepts a structured plan, not a prompt; use the current model to supply the plan".into()); } submit(s,r) }) { Ok(job) => text(json!(job)), Err(e) => tool_error(&e) },
        "get_drawing" => {
            let Some(id) = args.get("job_id").and_then(Value::as_str) else { return tool_error("job_id is required"); };
            let Ok(job) = read_job(s,id) else { return tool_error("Unknown job"); };
            let mut content = vec![json!({"type":"text","text":serde_json::to_string(&job).unwrap()})];
            if args.get("include_preview").and_then(Value::as_bool) == Some(true) && job.png.is_some() && let Ok(bytes) = fs::read(s.root.join(id).join("preview.png")) && bytes.len() <= 2_000_000 {
                content.push(json!({"type":"image","data":STANDARD.encode(bytes),"mimeType":"image/png"}));
            }
            json!({"content":content})
        },
        _ => tool_error("Unknown tool")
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
    let Some(id) = request.get("id") else {
        return StatusCode::ACCEPTED.into_response();
    };
    let params = request.get("params").cloned().unwrap_or_else(|| json!({}));
    let result = match request.get("method").and_then(Value::as_str).unwrap_or("") {
        "initialize" => {
            json!({"protocolVersion":params.get("protocolVersion").and_then(Value::as_str).unwrap_or("2025-03-26"),"capabilities":{"tools":{"listChanged":false}},"serverInfo":{"name":"opendraw-headless","version":"0.1.0"},"instructions":"Create drawings with a structured editable plan; never call another model. Poll get_drawing until complete. Coordinates are within a 1200x800 canvas. Ordered freehand paths replay as pen strokes."})
        }
        "ping" => json!({}),
        "tools/list" => json!({"tools":[
            {"name":"create_drawing","description":"Submit an editable drawing plan, not a prompt. Elements are in drawing order. For hand drawing use separate freehand elements with real ordered local points. Returns a job ID; poll get_drawing. Example: {\"plan\":{\"title\":\"Flow\",\"elements\":[{\"id\":\"box\",\"kind\":\"rect\",\"x\":100,\"y\":100,\"w\":220,\"h\":90,\"label\":\"Start\"},{\"id\":\"line\",\"kind\":\"freehand\",\"x\":360,\"y\":145,\"w\":180,\"h\":20,\"points\":[[0,0],[90,5],[180,20]]}]},\"video\":{\"duration_seconds\":8,\"show_tip\":true}}","inputSchema":schema()},
            {"name":"get_drawing","description":"Read job status and artifact URLs. Optionally return the PNG as a bounded image after it is ready.","inputSchema":{"type":"object","required":["job_id"],"properties":{"job_id":{"type":"string"},"include_preview":{"type":"boolean"}}}}
        ]}),
        "tools/call" => tool_call(&s, &params),
        _ => return Json(
            json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Method not found"}}),
        )
        .into_response(),
    };
    Json(json!({"jsonrpc":"2.0","id":id,"result":result})).into_response()
}

#[cfg(test)]
mod tests {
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
