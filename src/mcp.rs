//! A local, authenticated Streamable HTTP MCP endpoint for a single active AI run.
use crate::ai::{Event, SharedWake, wake};
use crate::canvas_api::control::{CALL_WAIT, Control, Gate, PEN_MESSAGE};
use crate::canvas_api::render::LocalHost;
use crate::canvas_api::{self, Draft, Profile, ToolResult, rpc};
use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc::Sender};

/// Pictures may be placed as base64.
const MAX_REQUEST_BYTES: usize = 24_000_000;

#[derive(Clone)]
pub struct ServerState {
    pub token: String,
    /// The AI runs in flight, by OpenCode session ID. Several may draw at once.
    pub active: Arc<Mutex<HashMap<String, Run>>>,
}

/// The turn that may draw now.
pub struct Run {
    pub session_id: String,
    pub settings: crate::ai::Settings,
    /// Everything drawn so far in this turn. The live document is never touched by tool calls.
    pub draft: Draft,
    pub control: Arc<Control>,
    /// Keeps one tool call at a time; parallel calls wait.
    pub serial: Arc<Mutex<()>>,
    /// Private folder for renders.
    pub directory: PathBuf,
    /// Private folder for images this turn adds.
    pub assets: PathBuf,
    pub tx: Sender<Event>,
    pub waker: SharedWake,
}

impl Run {
    fn send(&self, event: Event) {
        let _ = self.tx.send(event);
    }
}

pub fn start(token: String, port: u16) -> Result<ServerState, String> {
    let state = ServerState {
        token,
        active: Arc::default(),
    };
    listen(state.clone(), port)?;
    Ok(state)
}

/// Serves `state` on 127.0.0.1:`port` from a thread of its own.
fn listen(state: ServerState, port: u16) -> Result<(), String> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", port))
        .map_err(|e| format!("Cannot start Crtalo MCP on 127.0.0.1:{port}: {e}"))?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .worker_threads(2)
        .build()
        .map_err(|e| format!("Cannot start Crtalo MCP runtime: {e}"))?;
    let listener = {
        let _guard = runtime.enter();
        tokio::net::TcpListener::from_std(listener)
            .map_err(|e| format!("Cannot start Crtalo MCP listener: {e}"))?
    };
    std::thread::Builder::new()
        .name("crtalo-mcp".into())
        .spawn(move || {
            runtime.block_on(async move {
                if let Err(e) = axum::serve(listener, router(state)).await {
                    eprintln!("Crtalo MCP: {e}");
                }
            });
        })
        .map_err(|e| format!("Cannot start Crtalo MCP thread: {e}"))?;
    Ok(())
}

fn router(state: ServerState) -> Router {
    Router::new()
        .route("/mcp", post(handle))
        // Agents other than OpenCode do not send the run's identity, so the run is named in the path.
        .route("/mcp/run/{id}", post(handle_run))
        .layer(DefaultBodyLimit::max(MAX_REQUEST_BYTES))
        .with_state(state)
}

async fn handle(State(state): State<ServerState>, headers: HeaderMap, body: Bytes) -> Response {
    serve(state, None, headers, body).await
}

async fn handle_run(
    State(state): State<ServerState>,
    Path(run): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    serve(state, Some(run), headers, body).await
}

async fn serve(
    state: ServerState,
    run: Option<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if body.len() > MAX_REQUEST_BYTES {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }
    let valid_auth = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            constant_time_equal(v.as_bytes(), format!("Bearer {}", state.token).as_bytes())
        });
    if !valid_auth {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if let Some(origin) = headers.get("origin").and_then(|v| v.to_str().ok()) {
        // Browsers must not use a remote origin to reach the local canvas.
        let allowed = reqwest::Url::parse(origin).is_ok_and(|url| {
            url.scheme() == "http" && matches!(url.host_str(), Some("127.0.0.1" | "localhost"))
        });
        if !allowed {
            return StatusCode::FORBIDDEN.into_response();
        }
    }
    let request: Value =
        match serde_json::from_slice(&body) {
            Ok(v) => v,
            Err(_) => return Json(
                json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Invalid JSON"}}),
            )
            .into_response(),
        };
    let answer = move || {
        let server = rpc::Server {
            name: "crtalo",
            profile: Profile::Editor,
        };
        rpc::respond(&server, &request, |params| {
            call_tool_in(&state, run.as_deref(), params)
        })
    };
    // A tool call may render a picture or wait for the person, so it gets its own thread.
    match tokio::task::spawn_blocking(answer).await {
        Ok(Some(reply)) => Json(reply).into_response(),
        Ok(None) => StatusCode::ACCEPTED.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

pub(crate) fn constant_time_equal(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0_u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Runs a closure with the active run, if it is still this session's turn.
fn with_run<T>(
    state: &ServerState,
    session: &str,
    control: Option<&Arc<Control>>,
    f: impl FnOnce(&mut Run) -> T,
) -> Result<T, String> {
    let mut guard = state.active.lock().map_err(|_| "Canvas unavailable")?;
    let run = guard
        .get_mut(session)
        .ok_or("This session is not the active Crtalo request")?;
    // A follow-up reuses the session, so a late call of an earlier turn must not reach it.
    if control.is_some_and(|c| !Arc::ptr_eq(c, &run.control)) {
        return Err("This session is not the active Crtalo request".into());
    }
    Ok(f(run))
}

#[cfg(test)]
pub(crate) fn call_tool(state: &ServerState, params: &Value) -> Value {
    call_tool_in(state, None, params)
}

/// A tool call on the endpoint of `run` (from the URL path), or on the run named by the OpenCode
/// session identity when there is no path.
pub(crate) fn call_tool_in(state: &ServerState, run: Option<&str>, params: &Value) -> Value {
    run_tool_in(state, run, params, CALL_WAIT).unwrap_or_else(|e| ToolResult::error(e).to_mcp())
}

#[cfg(test)]
fn run_tool(
    state: &ServerState,
    params: &Value,
    patience: std::time::Duration,
) -> Result<Value, String> {
    run_tool_in(state, None, params, patience)
}

fn run_tool_in(
    state: &ServerState,
    run: Option<&str>,
    params: &Value,
    patience: std::time::Duration,
) -> Result<Value, String> {
    let session = match run {
        Some(run) => run,
        None => params
            .pointer("/_meta/ai.opencode~1sessionID")
            .and_then(Value::as_str)
            .ok_or("The OpenCode session identity is required.")?,
    };
    let name = params.get("name").and_then(Value::as_str).unwrap_or("");
    let empty = json!({});
    let arguments = params.get("arguments").unwrap_or(&empty);
    let (control, serial) = with_run(state, session, None, |r| {
        (r.control.clone(), r.serial.clone())
    })?;
    let _turn = serial.lock().map_err(|_| "Canvas unavailable")?;
    match control.wait(patience) {
        Gate::Open => {}
        Gate::Paused => return Ok(ToolResult::ok(json!({"wait":PEN_MESSAGE})).to_mcp()),
        Gate::Stopped => return Err("This Crtalo request has ended. Stop.".into()),
    }
    // The draft is copied so the window is never blocked while a picture renders.
    let (mut draft, mut host) = with_run(state, session, Some(&control), |r| {
        let mut host = LocalHost::new(r.directory.clone(), r.assets.clone(), &r.draft.assets);
        host.ai = Some(r.settings.clone());
        (r.draft.clone(), host)
    })?;
    let steps = draft.steps;
    let result = canvas_api::call(&mut draft, name, arguments, &mut host);
    // A person may have taken the pen while rendering or processing this call.
    match control.wait(patience) {
        Gate::Open => {}
        Gate::Paused => return Ok(ToolResult::ok(json!({"wait":PEN_MESSAGE})).to_mcp()),
        Gate::Stopped => return Err("This Crtalo request has ended. Stop.".into()),
    }
    with_run(state, session, Some(&control), |run| {
        if control.stopped() {
            return Err("This Crtalo request has ended. Stop.".to_owned());
        }
        run.draft = draft;
        for change in std::mem::take(&mut host.changes) {
            if let Some(stage) = change.stage {
                run.send(Event::Stage {
                    session_id: run.session_id.clone(),
                    stage,
                });
            }
            run.send(Event::Strokes {
                session_id: run.session_id.clone(),
                elements: change.elements,
                removed_ids: change.removed,
                stage: change.stage,
            });
        }
        for world in std::mem::take(&mut host.looks) {
            run.send(Event::Look {
                session_id: run.session_id.clone(),
                world,
            });
        }
        if run.draft.steps != steps
            && let Some(patch) = run.draft.patch("AI drawing")
        {
            run.send(Event::Preview {
                session_id: run.session_id.clone(),
                patch,
            });
        }
        wake(&run.waker);
        Ok(result.to_mcp())
    })?
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::canvas_api::Mode;
    use crate::scene::{Document, Element};
    use std::sync::mpsc::Receiver;
    use std::time::Duration;

    pub fn state(document: Document, mode: Mode) -> (ServerState, Receiver<Event>) {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut draft = Draft::new(document, 3, Profile::Editor, mode);
        draft.scope = mode.scope(&[], &[]);
        let directory = std::env::temp_dir();
        let state = ServerState {
            token: "secret".into(),
            active: Arc::new(Mutex::new(HashMap::from([(
                "ses_own".to_owned(),
                Run {
                    session_id: "ses_own".into(),
                    settings: crate::ai::Settings::default(),
                    draft,
                    control: Arc::default(),
                    serial: Arc::default(),
                    assets: directory.join("crtalo-no-assets"),
                    directory,
                    tx,
                    waker: Arc::new(Mutex::new(None)),
                },
            )]))),
        };
        (state, rx)
    }

    pub fn params(session: &str, name: &str, arguments: Value) -> Value {
        json!({"name":name,"arguments":arguments,"_meta":{"ai.opencode/sessionID":session}})
    }

    fn stroke() -> Value {
        json!({"stage":"contour","strokes":[{"points":[[1,2],[30,40]]}]})
    }

    fn bare(name: &str, arguments: Value) -> Value {
        json!({"name":name,"arguments":arguments})
    }

    #[test]
    fn a_run_path_names_the_run_without_opencode_metadata() {
        let (state, rx) = state(Document::default(), Mode::Draw);
        // Another agent sends no `_meta`; the path names the run.
        let reply = call_tool_in(&state, Some("ses_own"), &bare("draw", stroke()));
        assert!(reply["isError"].is_null(), "{reply}");
        let announced: Vec<Event> = rx.try_iter().collect();
        assert!(announced.iter().any(|e| matches!(e, Event::Strokes { .. })));
        // Without a path and without metadata there is no run to reach.
        assert_eq!(
            call_tool_in(&state, None, &bare("draw", stroke()))["isError"],
            true
        );
        // A path naming a run that is not active is refused and changes nothing.
        assert_eq!(
            call_tool_in(&state, Some("ses_gone"), &bare("draw", stroke()))["isError"],
            true
        );
        assert!(rx.try_recv().is_err());
    }

    /// The real endpoint over HTTP: the run path works with the bearer token and no metadata, a
    /// finished run is refused, and a request without the token is turned away.
    #[test]
    fn the_run_endpoint_answers_over_http_with_the_token_only() {
        let port = {
            let probe = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
            probe.local_addr().unwrap().port()
        };
        let (state, rx) = state(Document::default(), Mode::Draw);
        listen(state, port).unwrap();
        let client = reqwest::blocking::Client::new();
        let call = |path: &str, token: &str| {
            client
                .post(format!("http://127.0.0.1:{port}{path}"))
                .header("authorization", format!("Bearer {token}"))
                .json(&json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
                    "params":{"name":"draw","arguments":stroke()}}))
                .send()
                .unwrap()
        };
        let reply = call("/mcp/run/ses_own", "secret");
        assert_eq!(reply.status(), 200);
        let body: Value = reply.json().unwrap();
        assert!(body["result"]["isError"].is_null(), "{body}");
        let announced: Vec<Event> = rx.try_iter().collect();
        assert!(announced.iter().any(|e| matches!(e, Event::Strokes { .. })));
        let refused: Value = call("/mcp/run/ses_gone", "secret").json().unwrap();
        assert_eq!(refused["result"]["isError"], true, "{refused}");
        assert_eq!(call("/mcp/run/ses_own", "wrong").status(), 401);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn a_late_call_on_a_path_cannot_reach_a_finished_run() {
        let (state, rx) = state(Document::default(), Mode::Draw);
        let control = state
            .active
            .lock()
            .unwrap()
            .get("ses_own")
            .unwrap()
            .control
            .clone();
        control.stop();
        assert_eq!(
            call_tool_in(&state, Some("ses_own"), &bare("draw", stroke()))["isError"],
            true
        );
        state.active.lock().unwrap().clear();
        assert_eq!(
            call_tool_in(&state, Some("ses_own"), &bare("draw", stroke()))["isError"],
            true
        );
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn the_path_wins_over_opencode_metadata_and_the_opencode_path_still_works() {
        let (state, _rx) = state(Document::default(), Mode::Draw);
        // A metadata session that is not active does not matter when the path names the run.
        let mut request = params("ses_other", "draw", stroke());
        assert_eq!(call_tool(&state, &request)["isError"], true);
        assert!(call_tool_in(&state, Some("ses_own"), &request)["isError"].is_null());
        request = params("ses_own", "draw", stroke());
        assert!(call_tool(&state, &request)["isError"].is_null());
    }

    #[test]
    fn authentication_comparison() {
        assert!(constant_time_equal(b"abc", b"abc"));
        assert!(!constant_time_equal(b"abc", b"abd"));
        assert!(!constant_time_equal(b"abc", b"ab"));
    }

    #[test]
    fn patch_requires_the_active_session_and_is_idempotent() {
        let (state, rx) = state(Document::default(), Mode::Draw);
        let patch = json!({"base_revision":3,"operation_id":"once","summary":"Add","delete_ids":[],"upsert_elements":[Element::new("rect", 100.0, 100.0)]});
        let request = |session: &str| params(session, "canvas_apply_patch", patch.clone());
        assert_eq!(call_tool(&state, &request("ses_other"))["isError"], true);
        assert!(rx.try_recv().is_err());
        assert!(call_tool(&state, &request("ses_own"))["isError"].is_null());
        assert!(rx.try_iter().any(|e| matches!(e, Event::Preview { .. })));
        assert!(call_tool(&state, &request("ses_own"))["isError"].is_null());
        assert!(
            rx.try_recv().is_err(),
            "a retry must not stage another mutation"
        );
        let guard = state.active.lock().unwrap();
        assert!(guard.get("ses_own").unwrap().draft.base.elements.is_empty());
    }

    #[test]
    fn calls_accumulate_and_are_announced_in_order() {
        let (state, rx) = state(Document::default(), Mode::Draw);
        assert!(call_tool(&state, &params("ses_own", "draw", stroke()))["isError"].is_null());
        let events: Vec<Event> = rx.try_iter().collect();
        assert!(matches!(events[0], Event::Stage { .. }));
        assert!(matches!(&events[1], Event::Strokes { elements, .. } if elements.len() == 1));
        assert!(
            matches!(&events[2], Event::Preview { patch, .. } if patch.upsert_elements.len() == 1)
        );
        let id = match &events[1] {
            Event::Strokes { elements, .. } => elements[0].id.clone(),
            _ => unreachable!(),
        };
        call_tool(&state, &params("ses_own", "draw", stroke()));
        call_tool(
            &state,
            &params("ses_own", "revise", json!({"delete":[id.clone()]})),
        );
        let events: Vec<Event> = rx.try_iter().collect();
        assert!(events.iter().any(
            |e| matches!(e, Event::Strokes { removed_ids, .. } if *removed_ids == [id.clone()])
        ));
        assert!(
            matches!(events.last(), Some(Event::Preview { patch, .. }) if patch.upsert_elements.len() == 1)
        );
        let bad = call_tool(&state, &params("ses_own", "draw", json!({"strokez":[]})));
        assert!(
            bad["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("did you mean")
        );
        assert!(rx.try_recv().is_err(), "a refused call is silent");
    }

    #[test]
    fn a_cancelled_run_accepts_and_announces_nothing() {
        let (state, rx) = state(Document::default(), Mode::Draw);
        let control = state
            .active
            .lock()
            .unwrap()
            .get("ses_own")
            .unwrap()
            .control
            .clone();
        control.stop();
        assert_eq!(
            call_tool(&state, &params("ses_own", "draw", stroke()))["isError"],
            true
        );
        state.active.lock().unwrap().clear();
        assert_eq!(
            call_tool(&state, &params("ses_own", "draw", stroke()))["isError"],
            true
        );
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn a_late_call_of_an_earlier_turn_cannot_reach_the_next() {
        let (state, _rx) = state(Document::default(), Mode::Draw);
        let old = state
            .active
            .lock()
            .unwrap()
            .get("ses_own")
            .unwrap()
            .control
            .clone();
        state
            .active
            .lock()
            .unwrap()
            .get_mut("ses_own")
            .unwrap()
            .control = Arc::default();
        assert!(with_run(&state, "ses_own", Some(&old), |_| ()).is_err());
        assert!(with_run(&state, "ses_own", None, |_| ()).is_ok());
    }

    #[test]
    fn a_paused_run_tells_the_model_to_wait_and_changes_nothing() {
        let (state, rx) = state(Document::default(), Mode::Draw);
        let control = state
            .active
            .lock()
            .unwrap()
            .get("ses_own")
            .unwrap()
            .control
            .clone();
        control.pause();
        let request = params("ses_own", "draw", stroke());
        let reply = run_tool(&state, &request, Duration::from_millis(30)).unwrap();
        assert!(reply["isError"].is_null() && reply.to_string().contains("has the pen"));
        assert!(rx.try_recv().is_err());
        let waiting = {
            let (state, request) = (state.clone(), request.clone());
            std::thread::spawn(move || run_tool(&state, &request, Duration::from_secs(20)))
        };
        std::thread::sleep(Duration::from_millis(40));
        control.resume();
        assert!(waiting.join().unwrap().unwrap()["isError"].is_null());
        assert!(rx.try_recv().is_ok());
    }
}
