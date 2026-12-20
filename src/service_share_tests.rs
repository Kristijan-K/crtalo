//! The loopback share API, over a real loopback socket: the token is required, and a browser's
//! Origin is refused. Each test keeps its own folders and never touches the real data folder.
use super::{ShareApi, share_router, share_store};
use crate::collab::links::LinkStore;
use crate::collab::service_host::ServiceHost;
use crate::file_lease::Registry;
use crate::persistence;
use crate::scene::Document;
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::path::Path as FsPath;
use std::path::PathBuf;
use std::sync::Arc;

const TOKEN: &str = "test-token-0123456789abcdef0123456789abcdef";

struct Api {
    port: u16,
    host: Arc<ServiceHost>,
    root: PathBuf,
    drawing: PathBuf,
}

impl Drop for Api {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

async fn start() -> Api {
    let root = std::env::temp_dir().join(format!(
        "crtalo-share-api-{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let drawing = root.join("plan.rune-canvas.json");
    persistence::write_private(&drawing, &Document::default()).unwrap();
    let host = ServiceHost::new(
        LinkStore::at(root.join("data")),
        Registry::at(root.join("leases")),
        Arc::default(),
    );
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    let api = ShareApi {
        token: Arc::new(TOKEN.to_owned()),
        share: Arc::clone(&host),
    };
    tokio::spawn(async move {
        let _ = axum::serve(listener, share_router(api)).await;
    });
    Api {
        port,
        host,
        root,
        drawing,
    }
}

/// One HTTP/1.1 request over a plain socket. Returns the status and the body.
fn request(
    port: u16,
    method: &str,
    path: &str,
    token: Option<&str>,
    origin: bool,
    body: &str,
) -> (u16, String) {
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    let auth = token
        .map(|t| format!("Authorization: Bearer {t}\r\n"))
        .unwrap_or_default();
    let origin_line = if origin {
        "Origin: http://example.invalid\r\n"
    } else {
        ""
    };
    let text = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n{auth}{origin_line}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(text.as_bytes()).unwrap();
    let mut raw = String::new();
    stream.read_to_string(&mut raw).unwrap();
    let status = raw.split_whitespace().nth(1).unwrap().parse().unwrap();
    let reply = raw
        .split_once("\r\n\r\n")
        .map(|(_, b)| b.to_owned())
        .unwrap_or_default();
    (status, reply)
}

async fn call(
    api: &Api,
    method: &'static str,
    path: String,
    token: Option<&'static str>,
    origin: bool,
    body: String,
) -> (u16, String) {
    let port = api.port;
    tokio::task::spawn_blocking(move || request(port, method, &path, token, origin, &body))
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_share_api_requires_the_service_token_and_refuses_a_browser_origin() {
    let api = start().await;
    let list = || "/share/links".to_owned();
    assert_eq!(
        call(&api, "GET", list(), None, false, String::new())
            .await
            .0,
        401
    );
    assert_eq!(
        call(
            &api,
            "GET",
            list(),
            Some("not-the-token"),
            false,
            String::new()
        )
        .await
        .0,
        401
    );
    assert_eq!(
        call(&api, "GET", list(), Some(TOKEN), true, String::new())
            .await
            .0,
        401,
        "a request with an Origin header is a browser's, and is refused"
    );
    assert_eq!(
        call(&api, "GET", list(), Some(TOKEN), false, String::new())
            .await
            .0,
        200
    );
    api.host.stop(std::time::Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_share_api_creates_finds_pauses_and_revokes_a_link_without_showing_secrets() {
    let api = start().await;
    let body = json!({
        "drawing": api.drawing.to_string_lossy(),
        "label": "Plan",
        "access": "view_only",
        "lifetime": "7d",
        "max_guests": 3,
    })
    .to_string();
    let (status, created) = call(
        &api,
        "POST",
        "/share/links".into(),
        Some(TOKEN),
        false,
        body,
    )
    .await;
    assert_eq!(status, 201, "{created}");
    let link: Value = serde_json::from_str(&created).unwrap();
    let id = link["id"].as_str().unwrap().to_owned();
    assert_eq!(link["access"], "view_only");
    assert_eq!(link["state"], "active");
    assert_eq!(link["lifetime_days"], 7);
    assert!(
        !created.contains("secret"),
        "no secret in the listing: {created}"
    );

    let (status, ticket) = call(
        &api,
        "GET",
        format!("/share/links/{id}/link"),
        Some(TOKEN),
        false,
        String::new(),
    )
    .await;
    assert_eq!(status, 200);
    assert!(ticket.contains("crtalo://join/"), "{ticket}");

    let by_drawing = format!(
        "/share/links/by-drawing?path={}",
        api.drawing.to_string_lossy()
    );
    let (status, found) = call(&api, "GET", by_drawing, Some(TOKEN), false, String::new()).await;
    assert_eq!(status, 200);
    assert!(
        found.contains(&id),
        "the drawing's links include it: {found}"
    );

    let (status, paused) = call(
        &api,
        "PATCH",
        format!("/share/links/{id}"),
        Some(TOKEN),
        false,
        json!({"state": "paused"}).to_string(),
    )
    .await;
    assert_eq!(status, 200, "{paused}");
    assert_eq!(
        serde_json::from_str::<Value>(&paused).unwrap()["state"],
        "paused"
    );

    let (status, _) = call(
        &api,
        "DELETE",
        format!("/share/links/{id}"),
        Some(TOKEN),
        false,
        String::new(),
    )
    .await;
    assert_eq!(status, 200);
    let (_, after) = call(
        &api,
        "GET",
        "/share/links".into(),
        Some(TOKEN),
        false,
        String::new(),
    )
    .await;
    let remaining: Value = serde_json::from_str(&after).unwrap();
    assert_eq!(remaining["links"].as_array().unwrap().len(), 0, "{after}");
    api.host.stop(std::time::Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_share_api_refuses_a_bad_access_word_and_a_bad_state() {
    let api = start().await;
    let body = json!({"drawing": api.drawing.to_string_lossy(), "access": "everyone"}).to_string();
    let (status, reply) = call(
        &api,
        "POST",
        "/share/links".into(),
        Some(TOKEN),
        false,
        body,
    )
    .await;
    assert_eq!(status, 400, "{reply}");
    assert!(reply.contains("can_edit or view_only"), "{reply}");

    let body = json!({"drawing": api.drawing.to_string_lossy()}).to_string();
    let (_, created) = call(
        &api,
        "POST",
        "/share/links".into(),
        Some(TOKEN),
        false,
        body,
    )
    .await;
    let id = serde_json::from_str::<Value>(&created).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (status, _) = call(
        &api,
        "PATCH",
        format!("/share/links/{id}"),
        Some(TOKEN),
        false,
        json!({"state": "frozen"}).to_string(),
    )
    .await;
    assert_eq!(status, 400);
    api.host.stop(std::time::Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_share_api_manages_browser_access_without_putting_its_secret_in_lists() {
    let api = start().await;
    let body = json!({"drawing": api.drawing.to_string_lossy(), "access": "can_edit"}).to_string();
    let (status, created) = call(
        &api,
        "POST",
        "/share/links".into(),
        Some(TOKEN),
        false,
        body,
    )
    .await;
    assert_eq!(status, 201, "{created}");
    let id = serde_json::from_str::<Value>(&created).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();

    let (status, enabled) = call(
        &api,
        "POST",
        format!("/share/links/{id}/web"),
        Some(TOKEN),
        false,
        r#"{"access":"can_edit"}"#.into(),
    )
    .await;
    assert_eq!(status, 200, "{enabled}");
    let enabled: Value = serde_json::from_str(&enabled).unwrap();
    assert_eq!(enabled["web_enabled"], true);
    assert_eq!(
        enabled["web_access"], "view_only",
        "a can_edit access field creates no edit grant: {enabled}"
    );
    let url = enabled["web_url"].as_str().unwrap().to_owned();
    assert!(url.contains(&format!("#v1.{id}.")), "{url}");
    let secret_part = url.rsplit('.').next().unwrap().to_owned();
    assert!(
        enabled["web_listener"]
            .as_str()
            .is_some_and(|a| a.starts_with("127.0.0.1:")),
        "the loopback listener a provider attaches to: {enabled}"
    );

    // Lists show that browser access is on, never the secret or URL.
    let (status, listed) = call(
        &api,
        "GET",
        "/share/links".into(),
        Some(TOKEN),
        false,
        String::new(),
    )
    .await;
    assert_eq!(status, 200);
    assert!(listed.contains("\"web_enabled\":true"), "{listed}");
    assert!(
        !listed.contains(&secret_part),
        "no web secret in a list: {listed}"
    );
    assert!(
        !listed.contains("web_url"),
        "no web URL in a list: {listed}"
    );

    // There is no browser ceiling any more: a legacy web_access patch is ignored
    // (still view-only, still 200) and rotate still replaces the credential.
    let (status, patched) = call(
        &api,
        "PATCH",
        format!("/share/links/{id}"),
        Some(TOKEN),
        false,
        r#"{"web_access":"can_edit"}"#.into(),
    )
    .await;
    assert_eq!(status, 200, "{patched}");
    assert_eq!(
        serde_json::from_str::<Value>(&patched).unwrap()["web_access"],
        "view_only"
    );
    let (status, rotated) = call(
        &api,
        "POST",
        format!("/share/links/{id}/web/rotate"),
        Some(TOKEN),
        false,
        String::new(),
    )
    .await;
    assert_eq!(status, 200, "{rotated}");
    let rotated_url = serde_json::from_str::<Value>(&rotated).unwrap()["web_url"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(rotated_url, url);

    // Disabling is the owner's revoke for browser access; the native link stays.
    let (status, disabled) = call(
        &api,
        "DELETE",
        format!("/share/links/{id}/web"),
        Some(TOKEN),
        false,
        String::new(),
    )
    .await;
    assert_eq!(status, 200, "{disabled}");
    let disabled: Value = serde_json::from_str(&disabled).unwrap();
    assert_eq!(disabled["web_enabled"], false);
    assert_eq!(disabled["state"], "active", "the native link is unaffected");
    assert_eq!(
        call(
            &api,
            "POST",
            format!("/share/links/{id}/web/rotate"),
            Some(TOKEN),
            false,
            String::new(),
        )
        .await
        .0,
        400,
        "rotating while off is refused"
    );
    api.host.stop(std::time::Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_share_api_publishes_and_tears_down_a_tunnel_only_when_configured() {
    let api = start().await;
    let body = json!({"drawing": api.drawing.to_string_lossy()}).to_string();
    let (status, created) = call(
        &api,
        "POST",
        "/share/links".into(),
        Some(TOKEN),
        false,
        body,
    )
    .await;
    assert_eq!(status, 201, "{created}");
    let id = serde_json::from_str::<Value>(&created).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (status, _) = call(
        &api,
        "POST",
        format!("/share/links/{id}/web"),
        Some(TOKEN),
        false,
        r#"{"access":"view_only"}"#.into(),
    )
    .await;
    assert_eq!(status, 200);

    // Publishing with no provider configured reports unavailable, never a fake origin.
    let (status, patched) = call(
        &api,
        "PATCH",
        format!("/share/links/{id}"),
        Some(TOKEN),
        false,
        r#"{"web_tunnel":true}"#.into(),
    )
    .await;
    assert_eq!(status, 200, "{patched}");
    let patched: Value = serde_json::from_str(&patched).unwrap();
    assert_eq!(patched["web_tunnel"], true);
    assert_eq!(patched["web_status"], "unavailable", "{patched}");
    assert_eq!(patched["web_origin"], Value::Null);

    // Teardown without a provider is a clear refusal, not a silent no-op.
    assert_eq!(
        call(
            &api,
            "POST",
            "/share/web/teardown-profile".into(),
            Some(TOKEN),
            false,
            String::new(),
        )
        .await
        .0,
        400
    );
    api.host.stop(std::time::Duration::from_secs(3)).await;
}

/// The script surface reaches sharing only as the service-level crtalo.share.* functions:
/// list reads metadata, every other verb is an outside effect a drawing run refuses, and no
/// canvas.* (drawing-run) binding exists. The functions take a drawing id only — the behaviour
/// (view-only default, reuse, tunnel readiness, scoped stop) is covered end to end in
/// headless/share_script_tests.rs.
#[test]
fn the_script_surface_share_functions_are_service_level_only() {
    use crate::canvas_api::registry::{Effect, SCRIPT_FUNCTIONS, SERVICE_FUNCTIONS};
    for function in SERVICE_FUNCTIONS
        .iter()
        .filter(|f| f.js.starts_with("share."))
    {
        assert_eq!(function.tool, "script", "{}", function.js);
        if function.js == "share.list" {
            assert_eq!(function.effect, Effect::ReadOnly, "{}", function.js);
        } else {
            assert_eq!(function.effect, Effect::Outside, "{}", function.js);
        }
    }
    for verb in [
        "create",
        "list",
        "link",
        "pause",
        "resume",
        "revoke",
        "disable_web",
    ] {
        assert!(
            SERVICE_FUNCTIONS
                .iter()
                .any(|f| f.js == format!("share.{verb}")),
            "share.{verb} is registered"
        );
    }
    assert!(
        SCRIPT_FUNCTIONS.iter().all(|f| !f.name.contains("share")),
        "no canvas.* share binding may exist"
    );
}

/// The service must read the links every other part reads. A store moved away from the data folder
/// (the bug this guards) would serve nothing that the CLI fallback or a window wrote.
#[test]
fn the_service_serves_the_links_the_cli_and_the_windows_use() {
    use crate::collab::links::LinkStore;
    assert_eq!(
        share_store(None).root(),
        LinkStore::default_store().root(),
        "no --data-dir: the service and the CLI share one folder"
    );
    assert_eq!(
        share_store(Some(FsPath::new("/sandbox/data"))).root(),
        FsPath::new("/sandbox/data"),
        "an explicit --data-dir moves the store (sandboxes and tests only)"
    );
}
