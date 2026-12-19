//! Milestone C provider tests: the fake provider drives publish/restart/failure/
//! teardown through the real service host. The real SDK is exercised only locally
//! (profile storage and teardown semantics) — no public connection is made.
use super::*;
use crate::collab::client::{ClientEvent, Dial, GuestSession};
use crate::collab::links::{Lifetime, LinkStore, WebAccess};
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
        let fixture = Self {
            provider_dir: root.join("provider-storage"),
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

    async fn started(
        &self,
        fake: &Arc<FakeProvider>,
        record: &crate::collab::links::LinkRecord,
    ) -> Arc<ServiceHost> {
        let host = self.host(fake);
        host.start().await.unwrap();
        host.enable_web(&record.id, WebAccess::ViewOnly)
            .await
            .unwrap();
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
