//! Milestone C provider tests: the fake provider drives publish/restart/failure/
//! teardown through the real service host. The real SDK is exercised only locally
//! (profile storage and teardown semantics) — no public connection is made.
use super::*;
use crate::collab::client::{ClientEvent, Dial, GuestSession};
use crate::collab::links::{Lifetime, LinkStore};
use crate::collab::protocol::ControlMsg;
use crate::collab::service_host::{ServiceHost, Timing};
use crate::collab::{AccessMode, SyncDelta, unix_now_ms};
use crate::file_lease::Registry;
use crate::persistence;
use crate::scene::Document;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const STOP_WITHIN: Duration = Duration::from_secs(3);

struct Fixture {
    root: PathBuf,
    drawing: PathBuf,
    store: LinkStore,
    registry: Registry,
    provider_dir: PathBuf,
    build_dir: PathBuf,
}

impl Fixture {
    fn new(name: &str) -> (Self, crate::collab::links::LinkRecord) {
        let root = std::env::temp_dir().join(format!(
            "crtalo-webprov-{name}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let drawing = root.join("arch.rune-canvas.json");
        persistence::write_private(&drawing, &Document::default()).unwrap();
        // A minimal browser build (shell + a top-level .wasm): the tunnel gate
        // refuses to expose a folder that is not a build.
        let build_dir = root.join("web-build");
        std::fs::create_dir_all(&build_dir).unwrap();
        std::fs::write(build_dir.join("index.html"), "<html>shell</html>").unwrap();
        std::fs::write(build_dir.join("app-1234abcd.wasm"), b"wasm").unwrap();
        let fixture = Self {
            provider_dir: root.join("provider-storage"),
            build_dir,
            root: root.clone(),
            drawing,
            store: LinkStore::at(root.join("data")),
            registry: Registry::at(root.join("leases")),
        };
        let record = fixture
            .store
            .create(
                &fixture.drawing,
                "Review",
                AccessMode::ReadWrite,
                Lifetime::OneDay,
                8,
                unix_now_ms(),
            )
            .unwrap();
        (fixture, record)
    }

    /// A host with the fake provider injected (same storage across restarts).
    fn host(&self, fake: &Arc<FakeProvider>) -> Arc<ServiceHost> {
        let host = ServiceHost::with_timing(
            self.store.clone(),
            self.registry.clone(),
            Arc::default(),
            Timing {
                unload_after: Duration::from_millis(300),
                tick: Duration::from_millis(50),
                records_recheck: Duration::from_millis(200),
            },
        );
        host.set_provider_for_test(fake.clone());
        host
    }

    /// The web config these tests publish with: the fake build above. The provider
    /// kind is OpenTunnel; the injected fake (set in `host`) wins over the built one.
    fn build_config(&self) -> crate::collab::web::WebConfig {
        crate::collab::web::WebConfig {
            static_dir: Some(self.build_dir.clone()),
            provider: crate::collab::web_provider::ProviderKind::OpenTunnel,
            ..Default::default()
        }
    }

    async fn started(
        &self,
        fake: &Arc<FakeProvider>,
        record: &crate::collab::links::LinkRecord,
    ) -> Arc<ServiceHost> {
        let host = self.host(fake);
        host.start().await.unwrap();
        host.set_web_config(self.build_config()).await.unwrap();
        host.enable_web(&record.id).await.unwrap();
        host
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

async fn wait_status(host: &ServiceHost, id: &str, want: &str) -> String {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let view = host.view(id).unwrap();
        if view.web_status == want {
            return view.web_origin.unwrap_or_else(|| view.web_status.clone());
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for web_status={want}, last={}",
            view.web_status
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[test]
fn routes_attach_only_the_loopback_browser_listener() {
    let target: SocketAddr = "127.0.0.1:7333".parse().unwrap();
    let routes = routes_for(target);
    assert_eq!(routes.len(), 1, "exactly one route is ever attached");
    let (name, route) = routes.iter().next().unwrap();
    assert_eq!(name, ROUTE_NAME);
    assert_eq!(route.target, "127.0.0.1:7333");
    assert!(route.proxy_protocol.is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn publishing_attaches_the_tunnel_to_the_browser_listener_and_only_that() {
    let (fixture, record) = Fixture::new("publish");
    let fake = Arc::new(FakeProvider::new(fixture.provider_dir.clone()));
    let host = fixture.started(&fake, &record).await;
    assert_eq!(host.view(&record.id).unwrap().web_status, "loopback");

    host.set_web_tunnel(&record.id, true).await.unwrap();
    let origin = wait_status(&host, &record.id, "ready").await;
    assert!(origin.starts_with("https://crtalo-"), "{origin}");
    assert_eq!(
        fake.targets(),
        vec![host.web_addr().unwrap()],
        "the tunnel points at the dedicated browser listener, never the MCP port"
    );
    let url = host.web_url(&host.store().get(&record.id).unwrap());
    assert!(url.starts_with(&origin), "{url}");

    // Unpublishing detaches; the loopback URL keeps working shape.
    host.set_web_tunnel(&record.id, false).await.unwrap();
    assert_eq!(host.view(&record.id).unwrap().web_status, "loopback");
    assert!(fake.shutdowns() >= 1, "detach happened on unpublish");
    host.stop(STOP_WITHIN).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restarted_service_reuses_the_same_tunnel_origin() {
    let (fixture, record) = Fixture::new("restart");
    let fake1 = Arc::new(FakeProvider::new(fixture.provider_dir.clone()));
    let host1 = fixture.started(&fake1, &record).await;
    host1.set_web_tunnel(&record.id, true).await.unwrap();
    let origin1 = wait_status(&host1, &record.id, "ready").await;
    host1.stop(STOP_WITHIN).await;
    assert!(fake1.shutdowns() >= 1, "the first service detached on stop");

    // A fresh host (and fresh provider object) over the same folders: the durable
    // profile re-derives the same stable hostname, so published URLs survive restart.
    let fake2 = Arc::new(FakeProvider::new(fixture.provider_dir.clone()));
    let host2 = fixture.host(&fake2);
    host2.start().await.unwrap();
    host2.set_web_config(fixture.build_config()).await.unwrap();
    let origin2 = wait_status(&host2, &record.id, "ready").await;
    assert_eq!(origin1, origin2, "route reuse across restart");
    host2.stop(STOP_WITHIN).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failing_provider_never_takes_native_sharing_down() {
    let (fixture, record) = Fixture::new("failure");
    let fake = Arc::new(FakeProvider::new(fixture.provider_dir.clone()));
    let host = fixture.started(&fake, &record).await;
    fake.fail_next_starts(1);
    host.set_web_tunnel(&record.id, true).await.unwrap();
    // The first attach fails; the records recheck retries and the second succeeds.
    let origin = wait_status(&host, &record.id, "ready").await;
    assert!(origin.starts_with("https://"), "{origin}");
    assert!(
        fake.starts() >= 2,
        "the attach was retried: {}",
        fake.starts()
    );

    // While the provider is down, native guests still join and edit.
    fake.fail_next_starts(1000);
    host.set_web_tunnel(&record.id, false).await.unwrap();
    host.set_web_tunnel(&record.id, true).await.unwrap();
    wait_status(&host, &record.id, "unavailable").await;
    let dial = Dial {
        addr: host.endpoint_addr().unwrap(),
        secret: [0; 16],
        link: Some(record.id.clone()),
        secret32: Some(record.secret),
        owner_proof: None,
        persistent: true,
    };
    let mut guest = GuestSession::connect_dial(
        dial,
        "Ana".into(),
        std::env::temp_dir(),
        Arc::new(Mutex::new(None)),
    )
    .unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    let mut connected = false;
    while tokio::time::Instant::now() < deadline && !connected {
        if let Some(ClientEvent::Connected { .. }) = guest.try_recv() {
            connected = true;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(connected, "native guest joins while the tunnel is down");
    let delta: SyncDelta = serde_json::from_value(serde_json::json!({
        "upserts": [{"id": "native-edit", "kind": "rect", "x": 0, "y": 0, "w": 10, "h": 10}],
    }))
    .unwrap();
    guest.send(ControlMsg::OpSubmit {
        op_id: "native-op".into(),
        base_seq: 0,
        delta,
    });
    let mut committed = false;
    while tokio::time::Instant::now() < deadline && !committed {
        if let Some(ClientEvent::OpCommit(op)) = guest.try_recv() {
            committed = op.delta.upserts.iter().any(|u| u.id == "native-edit");
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(committed, "native edit commits while the tunnel is down");
    guest.disconnect();
    host.stop(STOP_WITHIN).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn teardown_detaches_and_forgets_the_profile_until_republished() {
    let (fixture, record) = Fixture::new("teardown");
    let fake = Arc::new(FakeProvider::new(fixture.provider_dir.clone()));
    let host = fixture.started(&fake, &record).await;
    host.set_web_tunnel(&record.id, true).await.unwrap();
    let origin1 = wait_status(&host, &record.id, "ready").await;

    host.teardown_web_profile().await.unwrap();
    assert_eq!(host.view(&record.id).unwrap().web_status, "unavailable");
    assert!(
        !fixture.provider_dir.join("hostname").exists(),
        "the fake profile's durable state is gone"
    );
    // No silent re-attach (and no new origin) until the owner republishes.
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(host.view(&record.id).unwrap().web_status, "unavailable");

    host.set_web_tunnel(&record.id, true).await.unwrap();
    let origin2 = wait_status(&host, &record.id, "ready").await;
    assert_ne!(
        origin1, origin2,
        "a fresh profile is a fresh origin, explicitly chosen"
    );
    host.stop(STOP_WITHIN).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn disabling_the_last_browser_link_detaches_then_closes_the_listener() {
    let (fixture, record) = Fixture::new("lastlink");
    let fake = Arc::new(FakeProvider::new(fixture.provider_dir.clone()));
    let host = fixture.started(&fake, &record).await;
    host.set_web_tunnel(&record.id, true).await.unwrap();
    wait_status(&host, &record.id, "ready").await;
    let shutdowns_before = fake.shutdowns();

    host.disable_web(&record.id).await.unwrap();
    assert_eq!(
        host.web_addr(),
        None,
        "the listener closes with the last link"
    );
    assert!(
        fake.shutdowns() > shutdowns_before,
        "the tunnel detached before the listener was released"
    );
    host.stop(STOP_WITHIN).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_real_sdk_teardown_is_server_first_and_local_removal_works() {
    // No network: a closed loopback API port. Client::remove must fail (the server
    // delete comes first) and keep the local identity; the local-only removal then
    // clears it. This pins the semantics the owner teardown command relies on.
    let root = std::env::temp_dir().join(format!(
        "crtalo-webprov-sdk-{}",
        uuid::Uuid::new_v4().simple()
    ));
    let storage = opentunnel::Storage::at(root.join("opentunnel"));
    let identity = opentunnel::Identity {
        id: "demo".into(),
        hostname: "demo.test".into(),
        token: "token".into(),
        private_key: "key".into(),
        certificate: "certificate".into(),
        chain: String::new(),
        certificate_expiry: "2099-01-01T00:00:00.000Z".into(),
    };
    storage.save(PROFILE, &identity).unwrap();
    assert!(storage.load(PROFILE).unwrap().is_some());

    let provider = OpenTunnelProvider::new(
        root.join("opentunnel"),
        Some("http://127.0.0.1:1".parse().unwrap()),
    );
    let removed = tokio::time::timeout(Duration::from_secs(30), provider.remove_profile()).await;
    match removed {
        Ok(Err(_)) => {}
        Ok(Ok(())) => panic!("teardown cannot succeed against a closed API"),
        Err(_) => {} // still retrying against the closed port when the timeout hit
    }
    assert!(
        storage.load(PROFILE).unwrap().is_some(),
        "a failed server delete keeps the local profile"
    );
    storage.remove(PROFILE).unwrap();
    assert!(
        storage.load(PROFILE).unwrap().is_none(),
        "local teardown works"
    );
    assert!(
        !root.join("opentunnel").join(PROFILE).exists(),
        "the profile folder is gone"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn provider_from_env_defaults_to_opentunnel_only_when_unset() {
    assert_eq!(
        ProviderKind::from_env_value(None).unwrap(),
        ProviderKind::OpenTunnel,
        "unset is the no-setup default"
    );
    assert_eq!(
        ProviderKind::from_env_value(Some("opentunnel")).unwrap(),
        ProviderKind::OpenTunnel
    );
    // An explicit off stays local-only, in every spelling the parser accepts.
    for off in ["off", "none", ""] {
        assert_eq!(
            ProviderKind::from_env_value(Some(off)).unwrap(),
            ProviderKind::Off,
            "{off:?} is an explicit off"
        );
    }
    assert!(ProviderKind::from_env_value(Some("bogus")).is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_is_provisioned_until_the_first_explicit_publish() {
    let (fixture, record) = Fixture::new("optin");
    // A second, native-only link (no browser access at all).
    let drawing2 = fixture.root.join("native.rune-canvas.json");
    persistence::write_private(&drawing2, &Document::default()).unwrap();
    let native_only = fixture
        .store
        .create(
            &drawing2,
            "Native",
            AccessMode::ReadOnly,
            Lifetime::OneDay,
            8,
            unix_now_ms(),
        )
        .unwrap();
    let fake = Arc::new(FakeProvider::new(fixture.provider_dir.clone()));
    // Browser access on (loopback), but never published.
    let host = fixture.started(&fake, &record).await;
    assert_eq!(fake.starts(), 0, "no tunnel attachment before Publish");
    assert!(
        !fixture.provider_dir.join("hostname").exists(),
        "no provider profile is provisioned before Publish"
    );
    assert_eq!(host.view(&record.id).unwrap().web_status, "loopback");
    assert_eq!(host.view(&native_only.id).unwrap().web_status, "off");

    // The first explicit publish provisions automatically and attaches.
    host.set_web_tunnel(&record.id, true).await.unwrap();
    let origin = wait_status(&host, &record.id, "ready").await;
    assert!(origin.starts_with("https://crtalo-"), "{origin}");
    assert_eq!(fake.starts(), 1, "first publish attached exactly once");
    assert!(
        fixture.provider_dir.join("hostname").exists(),
        "first publish provisioned the profile"
    );
    host.stop(STOP_WITHIN).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_shared_tunnel_serves_many_links_until_the_last_one_ends() {
    let (fixture, a) = Fixture::new("shared");
    let drawing_b = fixture.root.join("b.rune-canvas.json");
    persistence::write_private(&drawing_b, &Document::default()).unwrap();
    let b = fixture
        .store
        .create(
            &drawing_b,
            "B",
            AccessMode::ReadOnly,
            Lifetime::OneDay,
            8,
            unix_now_ms(),
        )
        .unwrap();
    let fake = Arc::new(FakeProvider::new(fixture.provider_dir.clone()));
    let host = fixture.started(&fake, &a).await;
    host.enable_web(&b.id).await.unwrap();

    // Two published drawings, one shared attachment and one origin.
    host.set_web_tunnel(&a.id, true).await.unwrap();
    let origin = wait_status(&host, &a.id, "ready").await;
    host.set_web_tunnel(&b.id, true).await.unwrap();
    assert_eq!(wait_status(&host, &b.id, "ready").await, origin);
    assert_eq!(fake.starts(), 1, "the second publish reuses the one route");
    assert_eq!(fake.shutdowns(), 0);
    let url_a = host.web_url(&fixture.store.get(&a.id).unwrap());
    let url_b = host.web_url(&fixture.store.get(&b.id).unwrap());
    assert!(
        url_a.starts_with(&origin) && url_b.starts_with(&origin),
        "{url_a} {url_b}"
    );
    assert_ne!(url_a, url_b, "each link keeps its own secret fragment");

    // Unpublishing one of two leaves the shared tunnel running for the other.
    host.set_web_tunnel(&a.id, false).await.unwrap();
    assert_eq!(fake.shutdowns(), 0, "still published through B");
    assert_eq!(host.view(&b.id).unwrap().web_status, "ready");

    // Pausing the last published link detaches; resuming re-attaches (same profile).
    host.pause(&b.id).await.unwrap();
    assert_eq!(fake.shutdowns(), 1, "last active publication ended");
    assert_eq!(host.tunnel_origin(), None);
    host.resume(&b.id).await.unwrap();
    assert_eq!(wait_status(&host, &b.id, "ready").await, origin);
    assert_eq!(fake.starts(), 2);

    // Revoking one of two published links leaves the shared tunnel running.
    host.set_web_tunnel(&a.id, true).await.unwrap();
    wait_status(&host, &a.id, "ready").await;
    host.revoke(&b.id).await.unwrap();
    assert_eq!(fake.shutdowns(), 1, "revoking B did not detach A's tunnel");
    assert_eq!(wait_status(&host, &a.id, "ready").await, origin);

    // Disabling browser access on the last published link detaches it, and the
    // stored opt-in is gone with it: re-enabling later must not silently republish.
    host.disable_web(&a.id).await.unwrap();
    assert_eq!(fake.shutdowns(), 2, "disable detached the tunnel");
    assert_eq!(host.tunnel_origin(), None);
    assert_eq!(
        host.web_addr(),
        None,
        "no browser link left: listener closes"
    );
    assert!(
        !fixture.store.get(&a.id).unwrap().web_tunnel,
        "disable cleared the publish opt-in"
    );

    // Publish again explicitly, then let the last publication expire: teardown.
    host.enable_web(&a.id).await.unwrap();
    assert_eq!(
        fake.starts(),
        2,
        "re-enabling browser access alone does not publish"
    );
    host.set_web_tunnel(&a.id, true).await.unwrap();
    wait_status(&host, &a.id, "ready").await;
    let path = fixture
        .store
        .root()
        .join("share/links")
        .join(format!("{}.json", a.id));
    let mut value: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    value["expires_unix_ms"] = serde_json::json!(1);
    std::fs::write(&path, serde_json::to_string_pretty(&value).unwrap()).unwrap();
    host.refresh().await.unwrap();
    assert_eq!(host.view(&a.id).unwrap().status.label(), "expired");
    assert_eq!(fake.shutdowns(), 3, "expiry detached the tunnel");
    assert_eq!(host.tunnel_origin(), None);
    host.stop(STOP_WITHIN).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn publishing_without_a_browser_build_provisions_and_exposes_nothing() {
    let (fixture, record) = Fixture::new("nobuild");
    let fake = Arc::new(FakeProvider::new(fixture.provider_dir.clone()));
    let host = fixture.host(&fake);
    host.start().await.unwrap();
    // Assets unavailable: no static build configured at all.
    host.set_web_config(crate::collab::web::WebConfig {
        static_dir: None,
        provider: crate::collab::web_provider::ProviderKind::OpenTunnel,
        ..Default::default()
    })
    .await
    .unwrap();
    host.enable_web(&record.id).await.unwrap();
    host.set_web_tunnel(&record.id, true).await.unwrap();

    let view = host.view(&record.id).unwrap();
    assert_eq!(view.web_status, "unavailable", "{view:?}");
    assert_eq!(view.web_origin, None);
    assert_eq!(host.tunnel_origin(), None);
    assert_eq!(fake.starts(), 0, "nothing was attached");
    assert!(
        !fixture.provider_dir.join("hostname").exists(),
        "nothing was provisioned"
    );
    // Loopback browser access and the native link are unaffected.
    assert!(
        host.web_addr().is_some(),
        "the loopback listener still binds"
    );
    assert!(
        host.endpoint_addr().is_some(),
        "the native endpoint still binds"
    );
    let url = host.web_url(&fixture.store.get(&record.id).unwrap());
    assert!(url.starts_with("/#v1."), "no made-up origin: {url}");
    // The periodic recheck must not provision either.
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(fake.starts(), 0);

    // When a build arrives, the same explicit publication attaches at once.
    host.set_web_config(fixture.build_config()).await.unwrap();
    wait_status(&host, &record.id, "ready").await;
    assert_eq!(fake.starts(), 1);
    host.stop(STOP_WITHIN).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn provider_starts_refuse_non_loopback_targets() {
    let root = std::env::temp_dir().join(format!(
        "crtalo-webprov-loopback-{}",
        uuid::Uuid::new_v4().simple()
    ));
    let provider = OpenTunnelProvider::new(root.clone(), None);
    let target: SocketAddr = "203.0.113.10:7333".parse().unwrap();
    let refused = provider.start(target).await;
    assert!(
        refused.is_err(),
        "a non-loopback target is refused before any SDK call"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lifecycle_guards_handle_disabled_paused_rotated_and_stopped_links() {
    let (fixture, record) = Fixture::new("lifecycle");
    let fake = Arc::new(FakeProvider::new(fixture.provider_dir.clone()));
    let host = fixture.host(&fake);
    host.start().await.unwrap();
    host.set_web_config(fixture.build_config()).await.unwrap();

    // set_web_tunnel(_, true) refuses when web access is not enabled.
    assert!(
        host.set_web_tunnel(&record.id, true).await.is_err(),
        "cannot enable tunnel without web access"
    );

    // Enable web + tunnel, then pause: paused link reports web_status="off" even though
    // web_enabled and web_tunnel remain true on disk.
    let (enabled, _) = host.enable_web(&record.id).await.unwrap();
    host.set_web_tunnel(&record.id, true).await.unwrap();
    wait_status(&host, &record.id, "ready").await;
    host.pause(&record.id).await.unwrap();
    let paused = host.view(&record.id).unwrap();
    assert_eq!(paused.web_status, "off", "{paused:?}");
    assert_eq!(paused.web_origin, None);

    // Resume and rotate: rotate returns the updated record with the rotated web credential.
    host.resume(&record.id).await.unwrap();
    wait_status(&host, &record.id, "ready").await;
    let rotated = host.rotate(&record.id).await.unwrap();
    assert_ne!(rotated.web_secret, enabled.web_secret);
    assert!(rotated.web_generation > enabled.web_generation);
    assert_eq!(
        rotated.web_secret,
        fixture.store.get(&record.id).unwrap().web_secret
    );
    host.stop(STOP_WITHIN).await;
}

struct FlappableProvider {
    stopped: Arc<std::sync::atomic::AtomicBool>,
    starts: Arc<std::sync::atomic::AtomicUsize>,
    shutdowns: Arc<std::sync::atomic::AtomicUsize>,
}

struct FlappableSession {
    stopped: Arc<std::sync::atomic::AtomicBool>,
    shutdowns: Arc<std::sync::atomic::AtomicUsize>,
    origin: String,
}

impl ProviderSession for FlappableSession {
    fn origin(&self) -> String {
        self.origin.clone()
    }

    fn state_label(&self) -> &'static str {
        if self.stopped.load(std::sync::atomic::Ordering::SeqCst) {
            "unavailable"
        } else {
            "ready"
        }
    }

    fn shutdown(self: Arc<Self>) -> Fut<'static, Result<(), String>> {
        Box::pin(async move {
            self.shutdowns
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        })
    }
}

impl TunnelProvider for FlappableProvider {
    fn start<'a>(
        &'a self,
        _target: SocketAddr,
    ) -> Fut<'a, Result<Arc<dyn ProviderSession>, String>> {
        Box::pin(async move {
            let n = self.starts.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            self.stopped
                .store(false, std::sync::atomic::Ordering::SeqCst);
            Ok(Arc::new(FlappableSession {
                stopped: self.stopped.clone(),
                shutdowns: self.shutdowns.clone(),
                origin: format!("https://flappable-{n}.test"),
            }) as Arc<dyn ProviderSession>)
        })
    }

    fn remove_profile<'a>(&'a self) -> Fut<'a, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stopped_provider_session_hides_dead_origin_and_reattaches_on_refresh() {
    let (fixture, record) = Fixture::new("stoppedsession");
    let stopped = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let starts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let shutdowns = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let provider: Arc<dyn TunnelProvider> = Arc::new(FlappableProvider {
        stopped: stopped.clone(),
        starts: starts.clone(),
        shutdowns: shutdowns.clone(),
    });
    let host = ServiceHost::with_timing(
        fixture.store.clone(),
        fixture.registry.clone(),
        Arc::default(),
        Timing {
            unload_after: Duration::from_millis(300),
            tick: Duration::from_millis(50),
            records_recheck: Duration::from_secs(60),
        },
    );
    host.set_provider_for_test(provider);
    host.set_web_config(fixture.build_config()).await.unwrap();
    host.enable_web(&record.id).await.unwrap();
    host.set_web_tunnel(&record.id, true).await.unwrap();
    assert_eq!(host.view(&record.id).unwrap().web_status, "ready");
    assert_eq!(
        host.tunnel_origin().as_deref(),
        Some("https://flappable-1.test")
    );

    // Simulate the SDK session stopping unexpectedly.
    stopped.store(true, std::sync::atomic::Ordering::SeqCst);
    let view = host.view(&record.id).unwrap();
    assert_eq!(view.web_status, "unavailable");
    assert_eq!(view.web_origin, None);
    assert_eq!(host.tunnel_origin(), None);
    assert!(
        host.web_url(&fixture.store.get(&record.id).unwrap())
            .starts_with("/#v1."),
        "must not hand out a dead https:// origin"
    );

    // Refresh cleans up the stopped session and re-attaches a fresh one.
    host.refresh().await.unwrap();
    assert_eq!(shutdowns.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(starts.load(std::sync::atomic::Ordering::SeqCst), 2);
    assert_eq!(
        host.tunnel_origin().as_deref(),
        Some("https://flappable-2.test")
    );
    assert_eq!(host.view(&record.id).unwrap().web_status, "ready");
    host.stop(STOP_WITHIN).await;
}
