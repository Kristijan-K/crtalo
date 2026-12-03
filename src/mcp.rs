//! A local, authenticated Streamable HTTP MCP endpoint for a single active AI run.
use crate::ai::{Event, SharedWake, wake};
use crate::scene::{Document, Element, Patch, apply_patch};
use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
};
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, mpsc::Sender};

const MAX_REQUEST_BYTES: usize = 5_000_000;

#[derive(Clone)]
pub struct ServerState {
    pub token: String,
    pub active: Arc<Mutex<Option<Run>>>,
}

pub struct Run {
    pub session_id: String,
    pub settings: crate::ai::Settings,
    pub document: Document,
    pub revision: u64,
    pub selection: Vec<String>,
    pub generation: bool,
    pub cursor: [f32; 2],
    pub snapshot_base64: Option<String>,
    pub staged: Option<Patch>,
    pub tx: Sender<Event>,
    pub waker: SharedWake,
}

pub fn start(token: String, port: u16) -> Result<ServerState, String> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", port))
        .map_err(|e| format!("Cannot start OpenDraw MCP on 127.0.0.1:{port}: {e}"))?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let state = ServerState {
        token,
        active: Arc::new(Mutex::new(None)),
    };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .worker_threads(2)
        .build()
        .map_err(|e| format!("Cannot start OpenDraw MCP runtime: {e}"))?;
    let listener = {
        let _guard = runtime.enter();
        tokio::net::TcpListener::from_std(listener)
            .map_err(|e| format!("Cannot start OpenDraw MCP listener: {e}"))?
    };
    let server_state = state.clone();
    std::thread::Builder::new()
        .name("opendraw-mcp".into())
        .spawn(move || {
            runtime.block_on(async move {
                if let Err(e) = axum::serve(listener, router(server_state)).await {
                    eprintln!("OpenDraw MCP: {e}");
                }
            });
        })
        .map_err(|e| format!("Cannot start OpenDraw MCP thread: {e}"))?;
    Ok(state)
}

fn router(state: ServerState) -> Router {
    Router::new()
        .route("/mcp", post(handle))
        .layer(DefaultBodyLimit::max(MAX_REQUEST_BYTES))
        .with_state(state)
}

async fn handle(State(state): State<ServerState>, headers: HeaderMap, body: Bytes) -> Response {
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
    let id = request.get("id").cloned();
    let method = request.get("method").and_then(Value::as_str).unwrap_or("");
    if id.is_none() {
        return StatusCode::ACCEPTED.into_response();
    }
    let id = id.unwrap_or(Value::Null);
    let response = match method {
        "initialize" => {
            let protocol = request
                .pointer("/params/protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or("2025-03-26");
            json!({"jsonrpc":"2.0","id":id,"result":{"protocolVersion":protocol,"capabilities":{"tools":{"listChanged":false}},"serverInfo":{"name":"opendraw","version":"0.1.0"}}})
        }
        "ping" => json!({"jsonrpc":"2.0","id":id,"result":{}}),
        "tools/list" => json!({"jsonrpc":"2.0","id":id,"result":{"tools":tools()}}),
        "tools/call" => {
            let result = call_tool(&state, &request);
            json!({"jsonrpc":"2.0","id":id,"result":result})
        }
        _ => json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Method not found"}}),
    };
    Json(response).into_response()
}

pub(crate) fn constant_time_equal(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0_u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn result_text(value: Value) -> Value {
    json!({"content":[{"type":"text","text":value.to_string()}]})
}
fn error_text(message: impl AsRef<str>) -> Value {
    json!({"isError":true,"content":[{"type":"text","text":message.as_ref()}]})
}

fn call_tool(state: &ServerState, request: &Value) -> Value {
    let Some(session_id) = request
        .pointer("/params/_meta/ai.opencode~1sessionID")
        .and_then(Value::as_str)
    else {
        return error_text("The OpenCode session identity is required.");
    };
    let Ok(mut guard) = state.active.lock() else {
        return error_text("Canvas unavailable");
    };
    let Some(run) = guard.as_mut() else {
        return error_text("No active OpenDraw request");
    };
    if run.session_id != session_id {
        return error_text("This session is not the active OpenDraw request");
    }
    let name = request
        .pointer("/params/name")
        .and_then(Value::as_str)
        .unwrap_or("");
    let mut args = request
        .pointer("/params/arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    match name {
        "canvas_get_state" => {
            let state_json = json!({
                "scene": run.document,
                "revision": run.revision,
                "selected_ids": run.selection,
                "cursor_world_pos": run.cursor,
                "viewport": run.document.viewport,
                "scope": if run.generation { "generation" } else if run.selection.is_empty() { "canvas" } else { "selection" }
            });
            let mut content = vec![json!({"type":"text","text":state_json.to_string()})];
            if args
                .get("include_snapshot_png")
                .and_then(Value::as_bool)
                .unwrap_or(false)
                && let Some(base64) = &run.snapshot_base64
            {
                content.push(json!({"type":"image","data":base64,"mimeType":"image/png"}));
            }
            json!({"content":content})
        }
        "canvas_layout_align" => {
            let Some(ids) = args.get("ids").and_then(Value::as_array) else {
                return error_text("ids must be an array");
            };
            let ids: Vec<&str> = ids.iter().filter_map(Value::as_str).collect();
            let mode = args.get("mode").and_then(Value::as_str).unwrap_or("grid");
            let gap = args.get("gap").and_then(Value::as_f64).unwrap_or(24.0) as f32;
            if !gap.is_finite() || !(0.0..=1000.0).contains(&gap) || ids.len() > 500 {
                return error_text("Invalid gap or too many IDs");
            }
            let mut elements: Vec<Element> = ids
                .iter()
                .filter_map(|id| run.document.elements.iter().find(|e| e.id == *id).cloned())
                .collect();
            if elements.len() != ids.len() || elements.is_empty() {
                return error_text("Unknown or empty IDs");
            }
            if !run.selection.is_empty() && elements.iter().any(|e| !run.selection.contains(&e.id))
            {
                return error_text("Alignment outside selection");
            }
            let grid = run.document.meta.grid_size;
            match mode {
                "grid" => {
                    for e in &mut elements {
                        e.x = (e.x / grid).round() * grid;
                        e.y = (e.y / grid).round() * grid;
                    }
                }
                "row" => {
                    let y = elements[0].y;
                    let mut x = elements[0].x;
                    for e in &mut elements {
                        e.x = x;
                        e.y = y;
                        x += e.w + gap;
                    }
                }
                "column" => {
                    let x = elements[0].x;
                    let mut y = elements[0].y;
                    for e in &mut elements {
                        e.x = x;
                        e.y = y;
                        y += e.h + gap;
                    }
                }
                _ => return error_text("mode must be grid, row, or column"),
            }
            result_text(
                json!({"upsert_elements":elements,"note":"This is a proposal only. Include these elements in canvas_apply_patch to apply."}),
            )
        }
        "canvas_apply_patch" => {
            if let Err(e) = merge_existing_elements(&mut args, &run.document) {
                return error_text(e);
            }
            let patch: Patch = match serde_json::from_value(args) {
                Ok(p) => p,
                Err(e) => return error_text(format!("Invalid patch: {e}")),
            };
            if patch.base_revision != run.revision {
                return error_text("Patch revision is stale");
            }
            if let Some(existing) = &run.staged {
                if existing.operation_id == patch.operation_id
                    && serde_json::to_value(existing).ok() == serde_json::to_value(&patch).ok()
                {
                    return result_text(
                        json!({"accepted":true,"operation_id":patch.operation_id,"replayed":true}),
                    );
                }
                return error_text("A patch has already been accepted for this request");
            }
            if let Err(e) = apply_patch(&run.document, &patch, &run.selection, run.generation) {
                return error_text(e);
            }
            run.staged = Some(patch.clone());
            let _ = run.tx.send(Event::Preview {
                session_id: run.session_id.clone(),
                patch: patch.clone(),
            });
            wake(&run.waker);
            result_text(
                json!({"accepted":true,"operation_id":patch.operation_id,"note":"Staged; the app commits it after successful completion."}),
            )
        }
        _ => error_text("Unknown tool"),
    }
}

/// Existing elements are partial updates, not replacements with serde defaults.
/// Null/empty values explicitly clear optional fields; omitted values are retained.
fn merge_existing_elements(args: &mut Value, document: &Document) -> Result<(), String> {
    let Some(elements) = args
        .get_mut("upsert_elements")
        .and_then(Value::as_array_mut)
    else {
        return Ok(()); // Let Patch deserialization validate the request shape.
    };
    let existing: std::collections::HashMap<&str, &Element> = document
        .elements
        .iter()
        .map(|element| (element.id.as_str(), element))
        .collect();
    for element in elements {
        let Some(fields) = element.as_object() else {
            continue;
        };
        let Some(original) = fields
            .get("id")
            .and_then(Value::as_str)
            .and_then(|id| existing.get(id))
        else {
            continue;
        };
        let mut merged = serde_json::to_value(original).map_err(|e| e.to_string())?;
        let merged_fields = merged.as_object_mut().ok_or("Invalid existing element")?;
        for (key, value) in fields {
            if matches!(key.as_str(), "style" | "bindings")
                && let (Some(Value::Object(original)), Value::Object(changes)) =
                    (merged_fields.get_mut(key), value)
            {
                original.extend(changes.clone());
                continue;
            }
            merged_fields.insert(key.clone(), value.clone());
        }
        *element = merged;
    }
    Ok(())
}

fn tools() -> Vec<Value> {
    let element = json!({
        "type":"object","required":["id"],
        "description":"Existing IDs are partial updates: omitted fields, including nested style and bindings, are preserved. Set label or bindings to null, individual binding IDs to null, or points to [] to clear them. New elements must include kind, x, y, w and h.",
        "properties":{
            "id":{"type":"string","description":"Stable unique ID. Generate new IDs for new elements."},
            "kind":{"type":"string","enum":["rect","ellipse","diamond","arrow","line","text","freehand","ui_button","ui_input","ui_card","ui_modal","ui_navbar"]},
            "x":{"type":"number"},"y":{"type":"number"},"w":{"type":"number","minimum":0},"h":{"type":"number","minimum":0},
            "label":{"type":["string","null"]},
            "points":{"type":"array","items":{"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2}},
            "style":{"type":"object","properties":{
                "stroke":{"type":"string","description":"#rrggbb"},
                "fill":{"type":"string","description":"#rrggbb or transparent"},
                "stroke_width":{"type":"number"},"corner_radius":{"type":"number"},"roughness":{"type":"number"}
            }},
            "bindings":{"type":["object","null"],"properties":{"start_id":{"type":["string","null"]},"end_id":{"type":["string","null"]}}}
        }
    });
    vec![
        json!({"name":"canvas_get_state","description":"Read the exact frozen scene, revision, selection, cursor and optionally a canvas PNG. Call this first.","inputSchema":{"type":"object","properties":{"include_snapshot_png":{"type":"boolean"}}}}),
        json!({"name":"canvas_layout_align","description":"Calculate an alignment proposal, without changing the canvas. Include its elements in the final patch.","inputSchema":{"type":"object","required":["ids","mode"],"properties":{"ids":{"type":"array","items":{"type":"string"}},"mode":{"type":"string","enum":["grid","row","column"]},"gap":{"type":"number"}}}}),
        json!({"name":"canvas_apply_patch","description":"Stage exactly one atomic change. Existing IDs are merged, preserving omitted fields; new elements require kind and geometry. For arrows supply local points relative to their x,y and bindings where appropriate.","inputSchema":{"type":"object","required":["base_revision","operation_id","summary","delete_ids","upsert_elements"],"properties":{"base_revision":{"type":"integer"},"operation_id":{"type":"string"},"summary":{"type":"string"},"delete_ids":{"type":"array","items":{"type":"string"}},"upsert_elements":{"type":"array","items":element}}}}),
    ]
}

#[allow(dead_code)]
fn _assert_loopback(addr: SocketAddr) -> bool {
    addr.ip().is_loopback()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn authentication_comparison() {
        assert!(constant_time_equal(b"abc", b"abc"));
        assert!(!constant_time_equal(b"abc", b"abd"));
        assert!(!constant_time_equal(b"abc", b"ab"));
    }

    #[test]
    fn partial_updates_preserve_existing_content_and_style() {
        let mut element = Element::new("arrow", 100.0, 100.0);
        element.label = Some("Keep me".into());
        element.points = vec![[0.0, 0.0], [100.0, 30.0]];
        element.style.stroke = "#123456".into();
        let mut document = Document::default();
        document.elements.push(element.clone());
        let mut args =
            json!({"upsert_elements":[{"id":element.id,"x":200,"style":{"fill":"#abcdef"}}]});
        merge_existing_elements(&mut args, &document).unwrap();
        let merged: Element = serde_json::from_value(args["upsert_elements"][0].clone()).unwrap();
        assert_eq!(merged.x, 200.0);
        assert_eq!(merged.label, element.label);
        assert_eq!(merged.points, element.points);
        assert_eq!(merged.style.stroke, "#123456");
        assert_eq!(merged.style.fill, "#abcdef");
    }

    #[test]
    fn patch_requires_the_active_session_and_is_idempotent() {
        let (tx, rx) = std::sync::mpsc::channel();
        let state = ServerState {
            token: "secret".into(),
            active: Arc::new(Mutex::new(Some(Run {
                session_id: "ses_own".into(),
                settings: crate::ai::Settings::default(),
                document: Document::default(),
                revision: 3,
                selection: vec![],
                generation: true,
                cursor: [1.0, 2.0],
                snapshot_base64: None,
                staged: None,
                tx,
                waker: Arc::new(Mutex::new(None)),
            }))),
        };
        let element = Element::new("rect", 100.0, 100.0);
        let patch = json!({"base_revision":3,"operation_id":"once","summary":"Add","delete_ids":[],"upsert_elements":[element]});
        let request = |session: &str| json!({"params":{"name":"canvas_apply_patch","arguments":patch,"_meta":{"ai.opencode/sessionID":session}}});
        assert_eq!(call_tool(&state, &request("ses_other"))["isError"], true);
        assert!(call_tool(&state, &request("ses_own"))["isError"].is_null());
        assert!(rx.try_recv().is_ok());
        assert!(call_tool(&state, &request("ses_own"))["isError"].is_null());
        assert!(
            rx.try_recv().is_err(),
            "a retry must not stage another mutation"
        );
        let guard = state.active.lock().unwrap();
        assert!(
            guard.as_ref().unwrap().document.elements.is_empty(),
            "the live document is not mutated by a tool call"
        );
    }
}
