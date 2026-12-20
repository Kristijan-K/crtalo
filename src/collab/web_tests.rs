//! Browser guest tests: contract, gates, mixed native/web rooms, static serving.
//! Each test uses its own temporary folders and endpoints; nothing touches the real
//! data folder or the running service.
use super::*;
use crate::collab::client::{ClientEvent, Dial, GuestSession};
use crate::collab::links::{Lifetime, LinkRecord};
use crate::collab::protocol::ControlMsg;
use crate::collab::service_host::{ServiceHost, Timing};
use crate::collab::{AccessMode, SyncDelta};
use crate::file_lease::Registry;
use crate::merge::lineage::Lineage;
use crate::persistence;
use crate::scene::{Document, Element};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use futures_util::{SinkExt, StreamExt};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;

const STOP_WITHIN: Duration = Duration::from_secs(3);

#[test]
fn loopback_origins_pass_and_foreign_ones_need_the_configured_origin() {
    let config = WebConfig {
        allowed_origin: Some("https://room.example.com".into()),
        ..Default::default()
    };
    let headers = |origin: Option<&str>, host: Option<&str>| {
        let mut map = HeaderMap::new();
        if let Some(origin) = origin {
            map.insert(header::ORIGIN, origin.parse().unwrap());
        }
        if let Some(host) = host {
            map.insert(header::HOST, host.parse().unwrap());
        }
        map
    };
    let allowed = |origin: Option<&str>, host: Option<&str>| {
        origin_allowed(&headers(origin, host), &config, None)
    };
    assert!(allowed(Some("http://127.0.0.1:7333"), None));
    assert!(allowed(Some("http://[::1]:7333"), None));
    assert!(allowed(
        Some("https://room.example.com"),
        Some("room.example.com")
    ));
    assert!(!allowed(
        Some("https://evil.example.com"),
        Some("room.example.com")
    ));
    assert!(!allowed(None, Some("evil.example.com")));

    // Public mode has no loopback bypass: a loopback Origin presented with the public
    // Host is refused, as is the right origin with the wrong (or no) Host.
    assert!(!allowed(
        Some("http://127.0.0.1:7333"),
        Some("room.example.com")
    ));
    assert!(!allowed(
        Some("https://room.example.com"),
        Some("other.example.com")
    ));
    assert!(allowed(Some("https://room.example.com"), None));
    assert!(!allowed(None, Some("room.example.com")));

    // A tunnel session's origin counts as the effective public origin.
    let tunneled = |origin: Option<&str>, host: Option<&str>| {
        origin_allowed(
            &headers(origin, host),
            &WebConfig::default(),
            Some("https://room.example.com"),
        )
    };
    assert!(tunneled(
        Some("https://room.example.com"),
        Some("room.example.com")
    ));
    assert!(!tunneled(
        Some("http://localhost:7333"),
        Some("room.example.com")
    ));

    let local_only = WebConfig::default();
    assert!(!origin_allowed(
        &headers(Some("https://room.example.com"), Some("room.example.com")),
        &local_only,
        None
    ));
    assert!(origin_allowed(&headers(None, None), &local_only, None));
}

#[test]
fn static_dir_resolution_prefers_explicit_then_exe_layouts_then_cwd_build() {
    let root = std::env::temp_dir().join(format!(
        "crtalo-web-resolve-{}",
        uuid::Uuid::new_v4().simple()
    ));
    let build = |dir: &Path| {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("index.html"), "page").unwrap();
        std::fs::write(dir.join("app.wasm"), "wasm").unwrap();
        std::fs::write(dir.join(VIEWER_MARKER), VIEWER_MARKER_CONTENT).unwrap();
    };
    let exe = root.join("bin/crtalo");
    let cwd = root.join("checkout");

    // Explicit wins even when it is not a build.
    let explicit = root.join("explicit");
    std::fs::create_dir_all(&explicit).unwrap();
    build(&root.join("bin/web"));
    assert_eq!(
        resolve_static_dir(Some(explicit.clone()), Some(exe.clone()), &cwd),
        Some(explicit)
    );

    // `<exe>/web` beats `<exe>/../web` (the local target/web layout).
    assert_eq!(
        resolve_static_dir(None, Some(exe.clone()), &cwd),
        Some(root.join("bin/web"))
    );
    std::fs::remove_dir_all(root.join("bin/web")).unwrap();
    build(&root.join("web"));
    assert_eq!(
        resolve_static_dir(None, Some(exe.clone()), &cwd),
        Some(root.join("web"))
    );

    // A folder with a page but no wasm is not a build (e.g. the repo's web/ sources):
    // it is skipped for the checkout's target/web.
    let not_a_build = root.join("web");
    std::fs::remove_file(not_a_build.join("app.wasm")).unwrap();
    build(&cwd.join("target/web"));
    assert_eq!(
        resolve_static_dir(None, Some(exe.clone()), &cwd),
        Some(cwd.join("target/web"))
    );

    std::fs::remove_dir_all(&cwd).unwrap();
    assert_eq!(resolve_static_dir(None, Some(exe), &cwd), None);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn auto_discovery_requires_the_viewer_marker_on_a_real_folder() {
    let root = std::env::temp_dir().join(format!(
        "crtalo-web-marker-{}",
        uuid::Uuid::new_v4().simple()
    ));
    let build = |dir: &Path, marker: Option<&str>| {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("index.html"), "page").unwrap();
        std::fs::write(dir.join("app.wasm"), "wasm").unwrap();
        if let Some(text) = marker {
            std::fs::write(dir.join(VIEWER_MARKER), text).unwrap();
        }
    };
    let exe = root.join("bin/crtalo");
    let cwd = root.join("checkout");
    let bin_web = root.join("bin/web");

    // An unrelated folder with a page and a wasm, but no marker, is not the viewer.
    build(&bin_web, None);
    assert_eq!(resolve_static_dir(None, Some(exe.clone()), &cwd), None);
    // A marker with someone else's text is not ours either.
    std::fs::write(bin_web.join(VIEWER_MARKER), "someone else's web folder\n").unwrap();
    assert_eq!(resolve_static_dir(None, Some(exe.clone()), &cwd), None);
    // The matching marker (the installer's exact content) is discovered, and the
    // match tolerates a missing trailing newline, like the installer check.
    std::fs::write(bin_web.join(VIEWER_MARKER), VIEWER_MARKER_CONTENT).unwrap();
    assert_eq!(
        resolve_static_dir(None, Some(exe.clone()), &cwd),
        Some(bin_web.clone())
    );
    std::fs::write(
        bin_web.join(VIEWER_MARKER),
        VIEWER_MARKER_CONTENT.trim_end(),
    )
    .unwrap();
    assert_eq!(
        resolve_static_dir(None, Some(exe.clone()), &cwd),
        Some(bin_web.clone())
    );

    // The explicit folder is still honoured exactly as before, marker or not.
    let elsewhere = root.join("elsewhere");
    build(&elsewhere, None);
    assert_eq!(
        resolve_static_dir(Some(elsewhere.clone()), Some(exe.clone()), &cwd),
        Some(elsewhere)
    );

    #[cfg(unix)]
    {
        // A symlinked candidate folder is skipped even when its target is a marked
        // viewer; the next marked candidate (the checkout's target/web) wins.
        let real = root.join("real-web");
        build(&real, Some(VIEWER_MARKER_CONTENT));
        std::fs::remove_dir_all(&bin_web).unwrap();
        std::os::unix::fs::symlink(&real, &bin_web).unwrap();
        build(&cwd.join("target/web"), Some(VIEWER_MARKER_CONTENT));
        assert_eq!(
            resolve_static_dir(None, Some(exe.clone()), &cwd),
            Some(cwd.join("target/web"))
        );
        // A symlinked marker file does not count as ours either.
        std::fs::remove_file(&bin_web).unwrap();
        build(&bin_web, None);
        std::os::unix::fs::symlink(real.join(VIEWER_MARKER), bin_web.join(VIEWER_MARKER)).unwrap();
        std::fs::remove_dir_all(&cwd).unwrap();
        assert_eq!(resolve_static_dir(None, Some(exe.clone()), &cwd), None);
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn config_refuses_a_non_loopback_bind() {
    let config = WebConfig {
        bind: "0.0.0.0:7333".parse().unwrap(),
        ..Default::default()
    };
    assert!(config.validate().is_err());
    let config = WebConfig {
        bind: "127.0.0.1:0".parse().unwrap(),
        ..Default::default()
    };
    assert!(config.validate().is_ok());
    let config = WebConfig {
        allowed_origin: Some("room.example.com".into()),
        ..Default::default()
    };
    assert!(config.validate().is_err());
}

/// A link test's own folders, drawing (with lineage and an embedded-by-folder image), and
/// static build folder. Removed on drop.
struct Fixture {
    root: PathBuf,
    drawing: PathBuf,
    store: crate::collab::links::LinkStore,
    registry: Registry,
    static_dir: PathBuf,
    asset_name: String,
    asset_bytes: Vec<u8>,
}

impl Fixture {
    fn new(name: &str, access: AccessMode, max_guests: u32) -> (Self, LinkRecord) {
        let root = std::env::temp_dir().join(format!(
            "crtalo-web-{name}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let asset_bytes = b"synthetic-test-image-bytes".to_vec();
        let asset_name = format!(
            "sha256-{}.png",
            Sha256::digest(&asset_bytes)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        );
        let mut rect = Element::new("rect", 10.0, 10.0);
        rect.id = "saved".into();
        rect.w = 40.0;
        rect.h = 30.0;
        let mut pic = Element::new("image", 100.0, 100.0);
        pic.id = "pic".into();
        pic.w = 64.0;
        pic.h = 48.0;
        pic.image = Some(crate::scene::ImageData {
            asset: asset_name.clone(),
            natural: [64.0, 48.0],
            alt: Some("test".into()),
            ..Default::default()
        });
        let mut meta = Document::default().meta;
        meta.title = "Web test".into();
        meta.lineage = Some(Lineage {
            drawing_id: "d_0123456789ab".into(),
            base_doc: Some("SECRET_BASE_DOC".into()),
            ..Default::default()
        });
        let doc = Document {
            elements: vec![rect, pic],
            meta,
            ..Document::default()
        };
        let drawing = root.join("arch.rune-canvas.json");
        persistence::write_private(&drawing, &doc).unwrap();
        let assets_dir = crate::assets::folder_for(&drawing);
        std::fs::create_dir_all(&assets_dir).unwrap();
        std::fs::write(assets_dir.join(&asset_name), &asset_bytes).unwrap();

        let static_dir = root.join("web-build");
        std::fs::create_dir_all(&static_dir).unwrap();
        std::fs::write(static_dir.join("index.html"), "<html>shell</html>").unwrap();
        std::fs::write(static_dir.join("app-1234abcd.js"), "console.log(1)").unwrap();
        std::fs::write(
            static_dir.join("manifest.json"),
            r#"["index.html","app-1234abcd.js"]"#,
        )
        .unwrap();
        std::fs::write(static_dir.join("secret.txt"), "do not serve").unwrap();

        let fixture = Self {
            root: root.clone(),
            drawing,
            store: crate::collab::links::LinkStore::at(root.join("data")),
            registry: Registry::at(root.join("leases")),
            static_dir,
            asset_name,
            asset_bytes,
        };
        let record = fixture
            .store
            .create(
                &fixture.drawing,
                "Review",
                access,
                Lifetime::OneDay,
                max_guests,
                unix_now_ms(),
            )
            .unwrap();
        (fixture, record)
    }

    fn host(&self) -> Arc<ServiceHost> {
        ServiceHost::with_timing(
            self.store.clone(),
            self.registry.clone(),
            Arc::default(),
            Timing {
                unload_after: Duration::from_millis(300),
                tick: Duration::from_millis(50),
                records_recheck: Duration::from_millis(200),
            },
        )
    }

    async fn started_host(
        &self,
        record: &LinkRecord,
        allowed_origin: Option<String>,
    ) -> Arc<ServiceHost> {
        let host = self.host();
        host.set_web_config(WebConfig {
            static_dir: Some(self.static_dir.clone()),
            allowed_origin,
            bind: "127.0.0.1:0".parse().unwrap(),
            ..Default::default()
        })
        .await
        .unwrap();
        host.start().await.unwrap();
        host.enable_web(&record.id).await.unwrap();
        host
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

type Ws = WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn ws_connect(host: &ServiceHost) -> Ws {
    let addr = host.web_addr().expect("the browser listener is bound");
    let (stream, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/v1/live"))
        .await
        .expect("the websocket upgrades");
    stream
}

async fn send_json(ws: &mut Ws, value: serde_json::Value) {
    ws.send(Message::Text(value.to_string().into()))
        .await
        .unwrap();
}

/// The next text message as JSON, within a few seconds.
async fn recv_json(ws: &mut Ws) -> serde_json::Value {
    let next = tokio::time::timeout(Duration::from_secs(10), ws.next()).await;
    let message = next
        .expect("a reply arrives in time")
        .expect("the socket stays open")
        .expect("the socket does not error");
    match message {
        Message::Text(text) => serde_json::from_str(&text).unwrap(),
        other => panic!("expected a text frame, got {other:?}"),
    }
}

fn web_secret(fixture: &Fixture, record: &LinkRecord) -> String {
    let fresh = fixture.store.get(&record.id).unwrap();
    URL_SAFE_NO_PAD.encode(fresh.web_secret.unwrap())
}

async fn web_join(
    fixture: &Fixture,
    host: &ServiceHost,
    record: &LinkRecord,
    name: &str,
) -> (Ws, serde_json::Value) {
    let mut ws = ws_connect(host).await;
    send_json(
        &mut ws,
        serde_json::json!({
            "type": "Join", "version": 1, "link": record.id,
            "secret": web_secret(fixture, record), "name": name, "features": [],
        }),
    )
    .await;
    let welcome = recv_json(&mut ws).await;
    assert_eq!(welcome["type"], "Welcome", "join reply: {welcome}");
    (ws, welcome)
}

async fn web_join_expect(host: &ServiceHost, link: &str, secret: &str) -> serde_json::Value {
    let mut ws = ws_connect(host).await;
    send_json(
        &mut ws,
        serde_json::json!({
            "type": "Join", "version": 1, "link": link,
            "secret": secret, "name": "Probe", "features": [],
        }),
    )
    .await;
    let reply = recv_json(&mut ws).await;
    let _ = ws.close(None).await;
    reply
}

fn edit_delta(id: &str) -> SyncDelta {
    serde_json::from_value(serde_json::json!({
        "upserts": [{
            "id": id, "kind": "rect", "x": 10, "y": 10, "w": 40, "h": 30,
            "style": {"stroke": "#112233", "fill": "#ddeeff", "stroke_width": 2},
        }],
    }))
    .unwrap()
}

async fn web_submit(ws: &mut Ws, op_id: &str, base_seq: u64, id: &str) {
    send_json(
        ws,
        serde_json::json!({
            "type": "OpSubmit", "op_id": op_id, "base_seq": base_seq,
            "delta": serde_json::to_value(edit_delta(id)).unwrap(),
        }),
    )
    .await;
}

fn native_guest(host: &ServiceHost, record: &LinkRecord, name: &str) -> GuestSession {
    let dial = Dial {
        addr: host.endpoint_addr().expect("the endpoint is bound"),
        secret: [0; 16],
        link: Some(record.id.clone()),
        secret32: Some(record.secret),
        owner_proof: None,
        persistent: true,
    };
    GuestSession::connect_dial(
        dial,
        name.into(),
        std::env::temp_dir(),
        Arc::new(Mutex::new(None)),
    )
    .expect("the guest starts")
}

async fn native_event(
    guest: &GuestSession,
    within: Duration,
    mut want: impl FnMut(&ClientEvent) -> bool,
) -> Option<ClientEvent> {
    let deadline = tokio::time::Instant::now() + within;
    loop {
        while let Some(event) = guest.try_recv() {
            if want(&event) {
                return Some(event);
            }
        }
        if tokio::time::Instant::now() >= deadline {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn native_connected(guest: &GuestSession) -> ClientEvent {
    native_event(guest, Duration::from_secs(15), |e| {
        matches!(e, ClientEvent::Connected { .. })
    })
    .await
    .expect("the native guest connects")
}

/// One raw HTTP request/response on the browser listener.
fn http(addr: std::net::SocketAddr, request: &str) -> String {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    stream.write_all(request.as_bytes()).unwrap();
    let mut text = String::new();
    let _ = stream.read_to_string(&mut text);
    text
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_browser_guest_gets_a_projected_snapshot_and_cannot_edit_on_a_view_only_ceiling() {
    let (fixture, record) = Fixture::new("projected", AccessMode::ReadWrite, 8);
    let host = fixture.started_host(&record, None).await;
    let (mut ws, welcome) = web_join(&fixture, &host, &record, "Bea").await;
    assert_eq!(welcome["access"], "view_only", "{welcome}");
    assert!(!welcome["instance"].as_str().unwrap().is_empty());
    let text = welcome["snapshot"].to_string();
    assert!(
        text.contains("\"saved\"") && text.contains("\"pic\""),
        "{text}"
    );
    assert!(
        !text.contains("SECRET_BASE_DOC") && !text.contains("lineage"),
        "the snapshot must not carry the merge lineage: {text}"
    );
    assert!(
        welcome["snapshot"].get("embedded_assets").is_none(),
        "image bytes travel by AssetGet, not in the snapshot: {welcome}"
    );

    // Assets: the referenced one arrives byte-exact; anything else is empty, never a path.
    send_json(
        &mut ws,
        serde_json::json!({"type": "AssetGet", "name": fixture.asset_name.clone()}),
    )
    .await;
    let asset = recv_json(&mut ws).await;
    assert_eq!(asset["type"], "Asset");
    assert_eq!(
        base64::Engine::decode(&STANDARD, asset["data"].as_str().unwrap()).unwrap(),
        fixture.asset_bytes
    );
    for name in [
        "sha256-0000000000000000000000000000000000000000000000000000000000000000.png",
        "../arch.rune-canvas.json",
    ] {
        send_json(
            &mut ws,
            serde_json::json!({"type": "AssetGet", "name": name}),
        )
        .await;
        let refused = recv_json(&mut ws).await;
        assert_eq!(refused["data"], "", "{name}: {refused}");
    }

    // View-only ceiling: the submit is rejected and the room does not move.
    web_submit(&mut ws, "web-op-1", 0, "web-edit").await;
    let rejected = recv_json(&mut ws).await;
    assert_eq!(rejected["type"], "OpReject", "{rejected}");
    assert_eq!(rejected["op_id"], "web-op-1");

    let mut native = native_guest(&host, &record, "Ana");
    let connected = native_connected(&native).await;
    let ClientEvent::Connected { seq, .. } = connected else {
        panic!("expected Connected, got {connected:?}");
    };
    assert_eq!(seq, 0, "the rejected browser edit changed nothing");
    native.disconnect();
    host.stop(STOP_WITHIN).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_view_only_link_starts_its_room_view_only_for_browser_and_native_guests() {
    // The stored-access fix: a view-only link's room must not start editable for the first
    // guest, whichever transport arrives first.
    let (fixture, record) = Fixture::new("roomaccess", AccessMode::ReadOnly, 8);
    let host = fixture.started_host(&record, None).await;

    let (mut ws, welcome) = web_join(&fixture, &host, &record, "Bea").await;
    assert_eq!(
        welcome["access"], "view_only",
        "browser guests are always view-only: {welcome}"
    );

    let mut native = native_guest(&host, &record, "Ana");
    let connected = native_connected(&native).await;
    let ClientEvent::Connected { access, .. } = connected else {
        panic!("expected Connected, got {connected:?}");
    };
    assert_eq!(access, AccessMode::ReadOnly);

    web_submit(&mut ws, "web-op-ro", 0, "web-edit").await;
    let rejected = recv_json(&mut ws).await;
    assert_eq!(rejected["type"], "OpReject", "{rejected}");

    native.send(ControlMsg::OpSubmit {
        op_id: "native-op-ro".into(),
        base_seq: 0,
        delta: edit_delta("native-edit"),
    });
    let refused = native_event(&native, Duration::from_secs(10), |e| {
        matches!(e, ClientEvent::OpReject { .. })
    })
    .await;
    assert!(refused.is_some(), "the native guest is view-only too");
    native.disconnect();
    host.stop(STOP_WITHIN).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_browser_guest_watches_a_native_guest_edit_the_same_room() {
    let (fixture, record) = Fixture::new("mixed", AccessMode::ReadWrite, 8);
    let host = fixture.started_host(&record, None).await;
    let mut native = native_guest(&host, &record, "Ana");
    let connected = native_connected(&native).await;
    let ClientEvent::Connected {
        peer_id: native_id, ..
    } = connected
    else {
        panic!("expected Connected");
    };

    let (mut ws, welcome) = web_join(&fixture, &host, &record, "Bea").await;
    assert_eq!(welcome["access"], "view_only", "{welcome}");

    // A browser submit is refused outright, whatever base it claims.
    web_submit(&mut ws, "web-op-1", 0, "web-edit").await;
    let rejected = recv_json(&mut ws).await;
    assert_eq!(rejected["type"], "OpReject", "{rejected}");

    // Native edit -> browser Commit (viewing stays live and current).
    native.send(ControlMsg::OpSubmit {
        op_id: "native-op-1".into(),
        base_seq: 0,
        delta: edit_delta("native-edit"),
    });
    let mut saw_native = None;
    for _ in 0..8 {
        let msg = recv_json(&mut ws).await;
        if msg["author_id"] == native_id {
            saw_native = Some(msg);
            break;
        }
    }
    let saw_native = saw_native.expect("the browser guest sees the native edit");
    assert_eq!(saw_native["seq"], 1);
    assert!(
        saw_native["delta"]["upserts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|u| u["id"] == "native-edit"),
        "{saw_native}"
    );
    let seen = native_event(&native, Duration::from_secs(10), |e| {
        matches!(e, ClientEvent::OpCommit(op) if op.delta.upserts.iter().any(|u| u.id == "native-edit"))
    })
    .await;
    assert!(seen.is_some(), "the native guest sees its own commit");

    // Presence flows both ways; a stale-base browser submit is still just refused.
    web_submit(&mut ws, "web-op-stale", 0, "web-edit").await;
    let rejected = recv_json(&mut ws).await;
    assert_eq!(rejected["type"], "OpReject", "{rejected}");
    native.send(ControlMsg::PeerPresence {
        peer_id: native_id.clone(),
        cursor: Some([1.0, 2.0]),
        selected: vec!["saved".into()],
        editing_text: false,
    });
    let mut saw_presence = None;
    for _ in 0..8 {
        let msg = recv_json(&mut ws).await;
        if msg["type"] == "Presence" {
            saw_presence = Some(msg);
            break;
        }
    }
    let presence = saw_presence.expect("browser sees native presence");
    assert_eq!(presence["cursor"], serde_json::json!([1.0, 2.0]));
    assert_eq!(presence["selected"], serde_json::json!(["saved"]));

    send_json(
        &mut ws,
        serde_json::json!({"type": "Presence", "cursor": [3.0, 4.0], "selected": ["pic"]}),
    )
    .await;
    let seen = native_event(&native, Duration::from_secs(10), |e| {
        matches!(
            e,
            ClientEvent::PeerPresence {
                cursor: Some([3.0, 4.0]),
                ..
            }
        )
    })
    .await;
    assert!(seen.is_some(), "the native guest sees browser presence");

    native.disconnect();
    host.stop(STOP_WITHIN).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn room_policy_changes_never_grant_browser_editing() {
    let (fixture, record) = Fixture::new("downgrade", AccessMode::ReadWrite, 8);
    let host = fixture.started_host(&record, None).await;
    let (mut ws, welcome) = web_join(&fixture, &host, &record, "Bea").await;
    assert_eq!(welcome["access"], "view_only");

    host.set_access(&record.id, AccessMode::ReadOnly).unwrap();
    let changed = recv_json(&mut ws).await;
    assert_eq!(changed["type"], "AccessChanged", "{changed}");
    assert_eq!(changed["access"], "view_only");
    web_submit(&mut ws, "after-downgrade", 0, "web-edit").await;
    assert_eq!(recv_json(&mut ws).await["type"], "OpReject");

    // Re-enabling the room changes nothing for the browser socket: it stays open,
    // stays view-only, and viewing (assets) keeps working.
    host.set_access(&record.id, AccessMode::ReadWrite).unwrap();
    let changed = recv_json(&mut ws).await;
    assert_eq!(changed["access"], "view_only", "{changed}");
    web_submit(&mut ws, "after-upgrade", 0, "web-edit").await;
    assert_eq!(recv_json(&mut ws).await["type"], "OpReject");
    send_json(
        &mut ws,
        serde_json::json!({"type": "AssetGet", "name": fixture.asset_name.clone()}),
    )
    .await;
    let asset = recv_json(&mut ws).await;
    assert_eq!(asset["type"], "Asset", "{asset}");
    host.stop(STOP_WITHIN).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stored_edit_grant_never_takes_effect() {
    let (fixture, record) = Fixture::new("storedgrant", AccessMode::ReadWrite, 8);
    let host = fixture.started_host(&record, None).await;
    // Simulate a record written while browser editing existed: the stored grant
    // must read as view-only and submits must be refused.
    let path = fixture
        .store
        .root()
        .join("share/links")
        .join(format!("{}.json", record.id));
    let mut value: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    value["web_access"] = serde_json::json!("can_edit");
    value["web_edit_epoch"] = serde_json::json!(9);
    std::fs::write(&path, serde_json::to_string_pretty(&value).unwrap()).unwrap();

    let (mut ws, welcome) = web_join(&fixture, &host, &record, "Bea").await;
    assert_eq!(welcome["access"], "view_only", "{welcome}");
    web_submit(&mut ws, "crafted-op", 0, "web-edit").await;
    let rejected = recv_json(&mut ws).await;
    assert_eq!(rejected["type"], "OpReject", "{rejected}");
    host.stop(STOP_WITHIN).await;
}

fn owner_guest(host: &ServiceHost, record: &LinkRecord) -> GuestSession {
    let dial = Dial {
        addr: host.endpoint_addr().expect("the endpoint is bound"),
        secret: [0; 16],
        link: Some(record.id.clone()),
        secret32: Some(record.secret),
        owner_proof: Some(record.owner_secret),
        persistent: true,
    };
    GuestSession::connect_dial(
        dial,
        "Owner".into(),
        std::env::temp_dir(),
        Arc::new(Mutex::new(None)),
    )
    .expect("the owner starts")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn owner_window_set_access_persists_and_browser_stays_view_only() {
    let (fixture, record) = Fixture::new("ownerpolicy", AccessMode::ReadWrite, 8);
    let host = fixture.started_host(&record, None).await;
    let secret_before = web_secret(&fixture, &record);
    let generation_before = fixture.store.get(&record.id).unwrap().web_generation;

    let (mut ws, welcome) = web_join(&fixture, &host, &record, "Bea").await;
    assert_eq!(welcome["access"], "view_only");
    web_submit(&mut ws, "op-1", 0, "web-edit").await;
    assert_eq!(recv_json(&mut ws).await["type"], "OpReject");

    let mut owner = owner_guest(&host, &record);
    let connected = native_connected(&owner).await;
    let ClientEvent::Connected { access, .. } = connected else {
        panic!("expected Connected, got {connected:?}");
    };
    assert_eq!(access, AccessMode::ReadWrite);

    // Downgrade from the owner's window: persisted, and the browser socket hears it.
    owner.send(ControlMsg::SetAccess {
        access: AccessMode::ReadOnly,
    });
    let changed = recv_json(&mut ws).await;
    assert_eq!(changed["access"], "view_only", "{changed}");
    let stored = fixture.store.get(&record.id).unwrap();
    assert_eq!(
        stored.access,
        AccessMode::ReadOnly,
        "the downgrade is persisted"
    );
    web_submit(&mut ws, "op-after-window-downgrade", 0, "web-edit").await;
    assert_eq!(recv_json(&mut ws).await["type"], "OpReject");

    // Re-enable from the window: no credential rotation (there is no edit grant to
    // escalate), the same socket and URL keep working as viewers.
    owner.send(ControlMsg::SetAccess {
        access: AccessMode::ReadWrite,
    });
    let changed = recv_json(&mut ws).await;
    assert_eq!(changed["access"], "view_only", "{changed}");
    let stored = fixture.store.get(&record.id).unwrap();
    assert_eq!(stored.access, AccessMode::ReadWrite);
    assert_eq!(
        stored.web_generation, generation_before,
        "re-enabling the room does not rotate the web credential"
    );
    web_submit(&mut ws, "op-after-reenable", 0, "web-edit").await;
    assert_eq!(recv_json(&mut ws).await["type"], "OpReject");
    let welcome = web_join_expect(&host, &record.id, &secret_before).await;
    assert_eq!(welcome["type"], "Welcome", "{welcome}");
    assert_eq!(welcome["access"], "view_only", "{welcome}");
    owner.disconnect();
    host.stop(STOP_WITHIN).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn owner_window_downgrade_survives_restart() {
    let (fixture, record) = Fixture::new("ownerrestart", AccessMode::ReadWrite, 8);
    let host = fixture.started_host(&record, None).await;
    let mut owner = owner_guest(&host, &record);
    let _ = native_connected(&owner).await;
    owner.send(ControlMsg::SetAccess {
        access: AccessMode::ReadOnly,
    });
    // Wait until the persisted record shows the downgrade.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while fixture.store.get(&record.id).unwrap().access != AccessMode::ReadOnly {
        assert!(
            tokio::time::Instant::now() < deadline,
            "downgrade never persisted"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    owner.disconnect();
    host.stop(STOP_WITHIN).await;

    // A fresh service over the same store loads the room view-only: neither transport
    // starts editable, and the browser ceiling alone cannot raise it.
    let host2 = fixture.host();
    host2.start().await.unwrap();
    let mut native = native_guest(&host2, &record, "Ana");
    let connected = native_connected(&native).await;
    let ClientEvent::Connected { access, .. } = connected else {
        panic!("expected Connected, got {connected:?}");
    };
    assert_eq!(access, AccessMode::ReadOnly);
    let (mut ws, welcome) = web_join(&fixture, &host2, &record, "Bea").await;
    assert_eq!(welcome["access"], "view_only", "{welcome}");
    web_submit(&mut ws, "op-after-restart", 0, "web-edit").await;
    assert_eq!(recv_json(&mut ws).await["type"], "OpReject");
    native.disconnect();
    host2.stop(STOP_WITHIN).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn owner_window_set_access_fails_closed_when_persistence_fails() {
    let (fixture, record) = Fixture::new("ownerfail", AccessMode::ReadWrite, 8);
    let host = fixture.started_host(&record, None).await;
    let (mut ws, welcome) = web_join(&fixture, &host, &record, "Bea").await;
    assert_eq!(welcome["access"], "view_only");
    web_submit(&mut ws, "op-1", 0, "web-edit").await;
    assert_eq!(recv_json(&mut ws).await["type"], "OpReject");

    let native = native_guest(&host, &record, "Ana");
    let _ = native_connected(&native).await;
    let mut owner = owner_guest(&host, &record);
    let _ = native_connected(&owner).await;
    // The record vanishes: the next owner SetAccess cannot persist.
    let path = fixture
        .store
        .root()
        .join("share/links")
        .join(format!("{}.json", record.id));
    std::fs::remove_file(&path).unwrap();

    owner.send(ControlMsg::SetAccess {
        access: AccessMode::ReadOnly,
    });
    // Fail closed: the room is unchanged, and the requester is told the current access.
    let echoed = native_event(&owner, Duration::from_secs(10), |e| {
        matches!(e, ClientEvent::AccessChanged(AccessMode::ReadWrite))
    })
    .await;
    assert!(echoed.is_some(), "the owner is told the unchanged access");
    // The room itself is unchanged (a native guest still edits), while browser submits
    // fail closed: with no record to verify the epoch against, they are refused.
    native.send(ControlMsg::OpSubmit {
        op_id: "native-op".into(),
        base_seq: 0,
        delta: edit_delta("native-edit"),
    });
    let committed = native_event(
        &native,
        Duration::from_secs(10),
        |e| matches!(e, ClientEvent::OpCommit(op) if op.op_id == "native-op"),
    )
    .await;
    assert!(
        committed.is_some(),
        "the room stayed editable: {committed:?}"
    );
    web_submit(&mut ws, "op-fail-closed", 2, "web-edit").await;
    // Drain the native commit broadcast first, then expect our own refusal.
    let mut rejected = None;
    for _ in 0..6 {
        let msg = recv_json(&mut ws).await;
        if msg["type"] == "OpReject" && msg["op_id"] == "op-fail-closed" {
            rejected = Some(msg);
            break;
        }
    }
    assert!(rejected.is_some(), "browser submit fails closed");
    assert!(
        fixture.store.get(&record.id).is_err(),
        "nothing was persisted"
    );
    owner.disconnect();
    host.stop(STOP_WITHIN).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rotating_or_disabling_browser_access_ends_guests_and_kills_the_old_url() {
    let (fixture, record) = Fixture::new("rotateweb", AccessMode::ReadWrite, 8);
    let host = fixture.started_host(&record, None).await;
    let old_secret = web_secret(&fixture, &record);
    let (mut ws, _) = web_join(&fixture, &host, &record, "Bea").await;

    host.rotate_web(&record.id).await.unwrap();
    let ended = recv_json(&mut ws).await;
    assert_eq!(ended["type"], "Ended", "{ended}");

    let refused = web_join_expect(&host, &record.id, &old_secret).await;
    assert_eq!(refused["type"], "Rejected");
    assert_eq!(refused["reason"], "Invalid share link secret", "{refused}");

    let (mut ws, _) = web_join(&fixture, &host, &record, "Bea").await;
    host.disable_web(&record.id).await.unwrap();
    let ended = recv_json(&mut ws).await;
    assert_eq!(ended["type"], "Ended", "{ended}");

    // With no link allowing browser access the listener itself closes.
    assert_eq!(host.web_addr(), None);
    host.stop(STOP_WITHIN).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn browser_and_native_guests_share_one_guest_limit() {
    let (fixture, record) = Fixture::new("capacity", AccessMode::ReadWrite, 1);
    let host = fixture.started_host(&record, None).await;
    let mut native = native_guest(&host, &record, "Ana");
    let _ = native_connected(&native).await;

    let refused = web_join_expect(&host, &record.id, &web_secret(&fixture, &record)).await;
    assert_eq!(refused["type"], "Rejected", "{refused}");
    assert_eq!(refused["reason"], "Room is full", "{refused}");

    native.disconnect();
    // The slot frees when the native session ends; retry until the room lets us in.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    let mut joined = None;
    while tokio::time::Instant::now() < deadline {
        let reply = web_join_expect(&host, &record.id, &web_secret(&fixture, &record)).await;
        if reply["type"] == "Welcome" {
            joined = Some(reply);
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        joined.is_some(),
        "the browser guest joins once the slot frees"
    );
    host.stop(STOP_WITHIN).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bad_secrets_get_the_same_generic_refusal_as_unknown_links() {
    let (fixture, record) = Fixture::new("badsecret", AccessMode::ReadWrite, 8);
    let host = fixture.started_host(&record, None).await;
    let wrong = URL_SAFE_NO_PAD.encode([7u8; 32]);
    let refused = web_join_expect(&host, &record.id, &wrong).await;
    assert_eq!(refused["reason"], "Invalid share link secret", "{refused}");
    let refused = web_join_expect(&host, "lnk_aaaaaaaaaaaa", &wrong).await;
    assert_eq!(refused["reason"], "Invalid share link secret", "{refused}");
    host.stop(STOP_WITHIN).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_listener_serves_only_the_build_with_safe_headers() {
    let (fixture, record) = Fixture::new("static", AccessMode::ReadWrite, 8);
    let host = fixture.started_host(&record, None).await;
    let addr = host.web_addr().unwrap();

    let page = http(
        addr,
        "GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
    );
    assert!(page.starts_with("HTTP/1.1 200"), "{page}");
    assert!(page.contains("<html>shell</html>"), "{page}");
    let lower = page.to_lowercase();
    assert!(lower.contains("x-content-type-options: nosniff"), "{page}");
    assert!(lower.contains("cache-control: no-store"), "{page}");
    assert!(lower.contains("frame-ancestors 'none'"), "{page}");

    let script = http(
        addr,
        "GET /app-1234abcd.js HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
    );
    assert!(script.starts_with("HTTP/1.1 200"), "{script}");
    assert!(script.contains("immutable"), "{script}");

    for (request, want) in [
        (
            "GET /secret.txt HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
            "404",
        ),
        (
            "GET /missing.js HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
            "404",
        ),
        (
            "GET /%2e%2e/manifest.json HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
            "404",
        ),
        (
            "POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            "405",
        ),
    ] {
        let reply = http(addr, request);
        assert!(
            reply.starts_with(&format!("HTTP/1.1 {want}")),
            "{request:?} -> {reply}"
        );
    }
    host.stop(STOP_WITHIN).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_configured_public_origin_is_required_of_foreign_browsers() {
    let (fixture, record) = Fixture::new("origin", AccessMode::ReadWrite, 8);
    let host = fixture
        .started_host(&record, Some("https://room.example.com".into()))
        .await;
    let addr = host.web_addr().unwrap();

    // A foreign origin is refused before any upgrade.
    let reply = http(
        addr,
        "GET /v1/live HTTP/1.1\r\nHost: room.example.com\r\nOrigin: https://evil.example.com\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n",
    );
    assert!(reply.starts_with("HTTP/1.1 403"), "{reply}");

    // Public mode has no loopback bypass: a loopback Origin with the public Host is
    // refused too, even though the same Origin passes against a loopback Host.
    let reply = http(
        addr,
        &format!(
            "GET /v1/live HTTP/1.1\r\nHost: room.example.com\r\nOrigin: http://127.0.0.1:{}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n",
            addr.port()
        ),
    );
    assert!(reply.starts_with("HTTP/1.1 403"), "{reply}");

    // The configured origin upgrades and joins.
    let url = format!("ws://{addr}/v1/live");
    let mut request = url.as_str().into_client_request().unwrap();
    request
        .headers_mut()
        .insert("Origin", "https://room.example.com".parse().unwrap());
    request
        .headers_mut()
        .insert("Host", "room.example.com".parse().unwrap());
    let (mut ws, _) = tokio_tungstenite::connect_async(request)
        .await
        .expect("the configured origin upgrades");
    send_json(
        &mut ws,
        serde_json::json!({
            "type": "Join", "version": 1, "link": record.id,
            "secret": web_secret(&fixture, &record), "name": "Bea", "features": [],
        }),
    )
    .await;
    let welcome = recv_json(&mut ws).await;
    assert_eq!(welcome["type"], "Welcome", "{welcome}");
    host.stop(STOP_WITHIN).await;
}
