//! In-process tests for the service's persistent rooms. Each one uses its own temporary folder and
//! its own endpoints; none touches the real data folder or the running service.
use crate::collab::client::{ClientEvent, Dial, GuestSession};
use crate::collab::links::{Lifetime, LinkRecord, LinkState, LinkStore};
use crate::collab::protocol::{
    ControlMsg, MAX_CONTROL_BYTES, STREAM_CONTROL, read_json, write_json,
};
use crate::collab::service_host::{ServiceHost, Timing};
use crate::collab::{ALPN, AccessMode, PROTOCOL_VERSION, SyncDelta, unix_now_ms};
use crate::file_lease::{Holder, Registry};
use crate::persistence;
use crate::scene::{Document, Element, KNOWN_FEATURES};
use iroh::{Endpoint, EndpointAddr, endpoint::presets};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// A link test's own folders, removed when the test ends.
struct Fixture {
    root: PathBuf,
    drawing: PathBuf,
    store: LinkStore,
    registry: Registry,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "crtalo-share-{name}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let fixture = Self {
            drawing: root.join("arch.rune-canvas.json"),
            store: LinkStore::at(root.join("data")),
            registry: Registry::at(root.join("leases")),
            root,
        };
        fixture.write_drawing(&[]);
        fixture
    }

    fn write_drawing(&self, elements: &[Element]) {
        let doc = Document {
            elements: elements.to_vec(),
            ..Default::default()
        };
        persistence::write_private(&self.drawing, &doc).unwrap();
    }

    fn link(&self, max_guests: u32) -> LinkRecord {
        self.store
            .create(
                &self.drawing,
                "Review",
                AccessMode::ReadWrite,
                Lifetime::OneDay,
                max_guests,
                unix_now_ms(),
            )
            .unwrap()
    }

    fn host(&self) -> Arc<ServiceHost> {
        self.host_with(self.store.clone(), self.registry.clone())
    }

    fn host_with(&self, store: LinkStore, registry: Registry) -> Arc<ServiceHost> {
        ServiceHost::with_timing(
            store,
            registry,
            Arc::default(),
            Timing {
                unload_after: Duration::from_millis(300),
                tick: Duration::from_millis(50),
            },
        )
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn shape(id: &str) -> Element {
    let mut e = Element::new("rect", 10.0, 10.0);
    e.id = id.into();
    e.w = 40.0;
    e.h = 30.0;
    e
}

/// A long freehand stroke, big enough that its frame arrives in many QUIC packets.
fn long_stroke(id: &str) -> Element {
    let mut e = Element::new("freehand", 0.0, 0.0);
    e.id = id.into();
    e.points = (0..6000)
        .map(|i| [i as f32 * 0.137, (i as f32 * 0.071).sin() * 40.0])
        .collect();
    e.w = 830.0;
    e.h = 80.0;
    e
}

fn dial(host: &ServiceHost, record: &LinkRecord, owner: bool) -> Dial {
    Dial {
        addr: host.endpoint_addr().expect("the endpoint is bound"),
        secret: [0; 16],
        link: Some(record.id.clone()),
        secret32: Some(record.secret),
        owner_proof: owner.then_some(record.owner_secret),
        persistent: true,
    }
}

fn guest(host: &ServiceHost, record: &LinkRecord, name: &str) -> GuestSession {
    GuestSession::connect_dial(
        dial(host, record, false),
        name.into(),
        std::env::temp_dir(),
        Arc::new(Mutex::new(None)),
    )
    .expect("the guest starts")
}

fn owner(host: &ServiceHost, record: &LinkRecord) -> GuestSession {
    GuestSession::connect_dial(
        dial(host, record, true),
        "Owner".into(),
        std::env::temp_dir(),
        Arc::new(Mutex::new(None)),
    )
    .expect("the owner starts")
}

/// The next event the guest reports that `want` accepts, or None when the time runs out.
async fn next_event(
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

async fn connected(guest: &GuestSession) -> Option<ClientEvent> {
    next_event(guest, Duration::from_secs(15), |e| {
        matches!(e, ClientEvent::Connected { .. })
    })
    .await
}

fn hello(link: &str, secret32: [u8; 32], owner_proof: Option<[u8; 32]>) -> ControlMsg {
    ControlMsg::Hello {
        protocol_ver: PROTOCOL_VERSION,
        secret: [0; 16],
        peer_id: String::new(),
        name: "Raw".into(),
        known_features: KNOWN_FEATURES.iter().map(|s| (*s).to_owned()).collect(),
        last_seq: None,
        link: Some(link.into()),
        owner_proof,
        secret32: Some(secret32),
    }
}

/// Sends one Hello from `ep` and returns the service's first reply.
async fn raw_hello(
    ep: &Endpoint,
    addr: EndpointAddr,
    message: ControlMsg,
) -> Result<ControlMsg, String> {
    let conn = ep.connect(addr, ALPN).await.map_err(|e| e.to_string())?;
    let (mut send, mut recv) = conn.open_bi().await.map_err(|e| e.to_string())?;
    send.write_all(&[STREAM_CONTROL])
        .await
        .map_err(|e| e.to_string())?;
    write_json(&mut send, &message, MAX_CONTROL_BYTES).await?;
    read_json::<ControlMsg>(&mut recv, MAX_CONTROL_BYTES).await
}

async fn client_endpoint() -> Endpoint {
    Endpoint::bind(presets::N0)
        .await
        .expect("a test endpoint binds")
}

fn rejected_reason(reply: &Result<ControlMsg, String>) -> Option<String> {
    match reply {
        Ok(ControlMsg::Rejected { reason }) => Some(reason.clone()),
        _ => None,
    }
}

/// Waits until `done` holds, or fails the test after a few seconds.
async fn eventually(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    while !done() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting: {what}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_minted_link_joins_and_serves_the_saved_drawing() {
    let fixture = Fixture::new("join");
    fixture.write_drawing(&[shape("saved")]);
    let record = fixture.link(8);
    let host = fixture.host();
    host.start().await.unwrap();

    let mut ana = guest(&host, &record, "Ana");
    let Some(ClientEvent::Connected { snapshot, .. }) = connected(&ana).await else {
        panic!("the guest joins with its link");
    };
    let doc = snapshot.expect("a new guest gets the whole drawing");
    assert!(
        doc.elements.iter().any(|e| e.id == "saved"),
        "the saved shape arrives"
    );
    ana.disconnect();
    host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_guest_edit_is_in_the_file_after_the_room_unloads() {
    let fixture = Fixture::new("unload");
    let record = fixture.link(8);
    let host = fixture.host();
    host.start().await.unwrap();

    let mut ana = guest(&host, &record, "Ana");
    assert!(matches!(
        connected(&ana).await,
        Some(ClientEvent::Connected { .. })
    ));
    let mut doc = Document::default();
    let before = doc.clone();
    doc.elements.push(shape("guest-edit"));
    ana.send(ControlMsg::OpSubmit {
        op_id: "edit-1".into(),
        base_seq: 0,
        delta: SyncDelta::between(&before, &doc),
    });
    let committed = next_event(&ana, Duration::from_secs(10), |e| {
        matches!(e, ClientEvent::OpCommit(op) if op.delta.upserts.iter().any(|u| u.id == "guest-edit"))
    })
    .await;
    assert!(committed.is_some(), "the edit is committed");

    ana.disconnect();
    eventually("the room unloads", || host.live_room(&record.id).is_none()).await;
    let (saved, _) = persistence::load(&fixture.drawing).unwrap();
    assert!(
        saved.elements.iter().any(|e| e.id == "guest-edit"),
        "the edit is saved"
    );
    host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_same_link_joins_a_restarted_service_with_the_saved_drawing() {
    let fixture = Fixture::new("restart");
    let record = fixture.link(8);
    let first = fixture.host();
    first.start().await.unwrap();
    let id_before = first.endpoint_id().unwrap();

    let mut ana = guest(&first, &record, "Ana");
    assert!(matches!(
        connected(&ana).await,
        Some(ClientEvent::Connected { .. })
    ));
    let mut doc = Document::default();
    let before = doc.clone();
    doc.elements.push(shape("before-restart"));
    ana.send(ControlMsg::OpSubmit {
        op_id: "edit-1".into(),
        base_seq: 0,
        delta: SyncDelta::between(&before, &doc),
    });
    assert!(
        next_event(&ana, Duration::from_secs(10), |e| matches!(
            e,
            ClientEvent::OpCommit(_)
        ))
        .await
        .is_some()
    );
    ana.disconnect();
    first.shutdown().await;
    eventually("the first service lets go of the drawing", || {
        first.live_room(&record.id).is_none()
    })
    .await;

    let second = fixture.host();
    second.start().await.unwrap();
    assert_eq!(
        second.endpoint_id().unwrap(),
        id_before,
        "the endpoint key is kept"
    );
    let mut again = guest(&second, &record, "Ana");
    let Some(ClientEvent::Connected { snapshot, .. }) = connected(&again).await else {
        panic!("the same link joins the restarted service");
    };
    let doc = snapshot.expect("the whole drawing");
    assert!(doc.elements.iter().any(|e| e.id == "before-restart"));
    again.disconnect();
    second.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn revoking_a_link_drops_its_connected_guest_with_link_revoked() {
    let fixture = Fixture::new("revoke");
    let record = fixture.link(8);
    let host = fixture.host();
    host.start().await.unwrap();
    let mut ana = guest(&host, &record, "Ana");
    assert!(matches!(
        connected(&ana).await,
        Some(ClientEvent::Connected { .. })
    ));

    host.revoke(&record.id).await.unwrap();

    let ended = next_event(&ana, Duration::from_secs(10), |e| {
        matches!(e, ClientEvent::SessionEnded { .. })
    })
    .await;
    assert!(
        matches!(ended, Some(ClientEvent::SessionEnded { reason }) if reason == "Link revoked")
    );
    assert!(fixture.store.get(&record.id).is_err(), "the record is gone");
    ana.disconnect();
    host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_paused_record_is_refused_at_the_next_hello() {
    let fixture = Fixture::new("paused");
    let record = fixture.link(8);
    let host = fixture.host();
    host.start().await.unwrap();
    // The record is changed on disk, as the dialog does while the service is not running.
    fixture
        .store
        .set_state(&record.id, LinkState::Paused)
        .unwrap();

    let ep = client_endpoint().await;
    let reply = raw_hello(
        &ep,
        host.endpoint_addr().unwrap(),
        hello(&record.id, record.secret, None),
    )
    .await;
    assert_eq!(
        rejected_reason(&reply).as_deref(),
        Some("Link paused"),
        "{reply:?}"
    );
    host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_expired_link_is_refused() {
    let fixture = Fixture::new("expired");
    let record = fixture.link(8);
    fixture
        .store
        .set_expires_for_test(&record.id, unix_now_ms() - 1_000)
        .unwrap();
    // An active link keeps the endpoint bound; the expired one is only refused.
    let _bystander = fixture.link(8);
    let host = fixture.host();
    host.start().await.unwrap();

    let ep = client_endpoint().await;
    let reply = raw_hello(
        &ep,
        host.endpoint_addr().unwrap(),
        hello(&record.id, record.secret, None),
    )
    .await;
    assert_eq!(
        rejected_reason(&reply).as_deref(),
        Some("Link expired"),
        "{reply:?}"
    );
    host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_link_that_expires_while_guests_are_in_it_ends_them() {
    let fixture = Fixture::new("expiry");
    let record = fixture.link(8);
    fixture
        .store
        .set_expires_for_test(&record.id, unix_now_ms() + 3_000)
        .unwrap();
    let host = fixture.host();
    host.start().await.unwrap();
    let mut ana = guest(&host, &record, "Ana");
    assert!(matches!(
        connected(&ana).await,
        Some(ClientEvent::Connected { .. })
    ));

    let ended = next_event(&ana, Duration::from_secs(10), |e| {
        matches!(e, ClientEvent::SessionEnded { .. })
    })
    .await;
    assert!(
        matches!(ended, Some(ClientEvent::SessionEnded { reason }) if reason == "Link expired")
    );
    ana.disconnect();
    host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wrong_secret_is_refused_and_repeated_failures_are_refused_without_a_reply() {
    let fixture = Fixture::new("secret");
    let record = fixture.link(8);
    let host = fixture.host();
    host.start().await.unwrap();
    let addr = host.endpoint_addr().unwrap();
    let ep = client_endpoint().await;

    for _ in 0..5 {
        let reply = raw_hello(&ep, addr.clone(), hello(&record.id, [9; 32], None)).await;
        assert_eq!(
            rejected_reason(&reply).as_deref(),
            Some("Invalid share link secret"),
            "{reply:?}"
        );
    }
    // The sixth attempt from the same endpoint is refused without a reply, even with the right secret.
    let sixth = raw_hello(&ep, addr, hello(&record.id, record.secret, None)).await;
    assert!(
        !matches!(sixth, Ok(ControlMsg::Welcome { .. })) && rejected_reason(&sixth).is_none(),
        "the sixth handshake is refused without a reply: {sixth:?}"
    );
    host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_full_room_refuses_another_guest() {
    let fixture = Fixture::new("full");
    let record = fixture.link(1);
    let host = fixture.host();
    host.start().await.unwrap();

    let mut ana = guest(&host, &record, "Ana");
    assert!(matches!(
        connected(&ana).await,
        Some(ClientEvent::Connected { .. })
    ));
    let mut ben = guest(&host, &record, "Ben");
    let refused = next_event(&ben, Duration::from_secs(10), |e| {
        matches!(e, ClientEvent::Rejected { .. })
    })
    .await;
    assert!(matches!(refused, Some(ClientEvent::Rejected { reason }) if reason == "Room is full"));
    ana.disconnect();
    ben.disconnect();
    host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_window_holding_the_drawing_refuses_guests_until_it_lets_go() {
    let fixture = Fixture::new("window");
    let record = fixture.link(8);
    let host = fixture.host();
    host.start().await.unwrap();
    let ep = client_endpoint().await;
    let addr = host.endpoint_addr().unwrap();

    let window = fixture
        .registry
        .acquire(&fixture.drawing, Holder::Window, "Plan")
        .expect("the window takes the drawing");
    let busy = raw_hello(&ep, addr.clone(), hello(&record.id, record.secret, None)).await;
    assert_eq!(
        rejected_reason(&busy).as_deref(),
        Some("The owner is editing offline — retrying"),
        "{busy:?}"
    );

    drop(window);
    let free = raw_hello(&ep, addr, hello(&record.id, record.secret, None)).await;
    assert!(matches!(free, Ok(ControlMsg::Welcome { .. })), "{free:?}");
    host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_paused_link_keeps_a_connected_guest_retrying_until_it_resumes() {
    let fixture = Fixture::new("pause");
    let record = fixture.link(8);
    // A second active link keeps the endpoint bound while the first is paused, so the guest's
    // address stays the same.
    let _bystander = fixture.link(8);
    let host = fixture.host();
    host.start().await.unwrap();
    let mut ana = guest(&host, &record, "Ana");
    assert!(matches!(
        connected(&ana).await,
        Some(ClientEvent::Connected { .. })
    ));

    host.pause(&record.id).await.unwrap();
    let waiting = next_event(
        &ana,
        Duration::from_secs(10),
        |e| matches!(e, ClientEvent::Reconnecting { reason } if reason.contains("Link paused")),
    )
    .await;
    assert!(waiting.is_some(), "the guest waits instead of leaving");

    host.resume(&record.id).await.unwrap();
    assert!(matches!(
        connected(&ana).await,
        Some(ClientEvent::Connected { .. })
    ));
    ana.disconnect();
    host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_owner_may_change_access_or_kick() {
    let fixture = Fixture::new("owner");
    let record = fixture.link(8);
    let host = fixture.host();
    host.start().await.unwrap();
    let mut boss = owner(&host, &record);
    assert!(matches!(
        connected(&boss).await,
        Some(ClientEvent::Connected { .. })
    ));
    let mut ana = guest(&host, &record, "Ana");
    let Some(ClientEvent::Connected { .. }) = connected(&ana).await else {
        panic!("Ana joins");
    };
    let mut ben = guest(&host, &record, "Ben");
    let Some(ClientEvent::Connected {
        peer_id: ben_id, ..
    }) = connected(&ben).await
    else {
        panic!("Ben joins");
    };
    let room = host.live_room(&record.id).expect("the room is loaded");

    // A guest's SetAccess is ignored.
    ana.send(ControlMsg::SetAccess {
        access: AccessMode::ReadOnly,
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(room.io.room.lock().unwrap().access, AccessMode::ReadWrite);

    // The owner's is applied and everyone hears it.
    boss.send(ControlMsg::SetAccess {
        access: AccessMode::ReadOnly,
    });
    let heard = next_event(&ana, Duration::from_secs(10), |e| {
        matches!(e, ClientEvent::AccessChanged(AccessMode::ReadOnly))
    })
    .await;
    assert!(heard.is_some());
    assert_eq!(room.io.room.lock().unwrap().access, AccessMode::ReadOnly);

    // A guest's Kick is ignored; the owner's removes Ben.
    ana.send(ControlMsg::Kick {
        peer_id: ben_id.clone(),
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        next_event(&ben, Duration::from_millis(100), |e| matches!(
            e,
            ClientEvent::SessionEnded { .. }
        ))
        .await
        .is_none()
    );
    boss.send(ControlMsg::Kick { peer_id: ben_id });
    let removed = next_event(&ben, Duration::from_secs(10), |e| {
        matches!(e, ClientEvent::SessionEnded { .. })
    })
    .await;
    assert!(
        matches!(removed, Some(ClientEvent::SessionEnded { reason }) if reason == "Removed by the owner")
    );

    boss.disconnect();
    ana.disconnect();
    ben.disconnect();
    host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unused_service_binds_nothing_and_a_link_binds_it() {
    let fixture = Fixture::new("bind");
    let host = fixture.host();
    host.start().await.unwrap();
    assert!(host.endpoint_addr().is_none(), "no link, no endpoint");
    let record = fixture.link(8);
    host.refresh().await.unwrap();
    assert!(
        host.endpoint_addr().is_some(),
        "an active link binds the endpoint"
    );
    host.revoke(&record.id).await.unwrap();
    assert!(
        host.endpoint_addr().is_none(),
        "revoking the last link unbinds it"
    );
    host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn joins_are_logged_with_the_guest_and_the_time() {
    let fixture = Fixture::new("log");
    let record = fixture.link(8);
    let host = fixture.host();
    host.start().await.unwrap();
    let mut ana = guest(&host, &record, "Ana\tTab");
    assert!(matches!(
        connected(&ana).await,
        Some(ClientEvent::Connected { .. })
    ));
    ana.disconnect();

    let stored = fixture.store.get(&record.id).unwrap();
    assert!(
        stored.last_join_unix_ms.is_some(),
        "the last join is recorded"
    );
    let log = std::fs::read_to_string(
        fixture
            .root
            .join(format!("data/share/links/{}.log", record.id)),
    )
    .unwrap();
    let line = log.lines().last().expect("a log line");
    let fields: Vec<&str> = line.split('\t').collect();
    assert_eq!(fields.len(), 4, "time, name, endpoint and route: {line}");
    assert_eq!(fields[1], "Ana Tab", "tabs in a name are replaced");
    host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn large_edits_arrive_in_both_directions_while_cursors_move_on_a_service_room() {
    use std::collections::HashSet;
    let fixture = Fixture::new("big");
    let record = fixture.link(8);
    let host = fixture.host();
    host.start().await.unwrap();

    let mut boss = owner(&host, &record);
    assert!(matches!(
        connected(&boss).await,
        Some(ClientEvent::Connected { .. })
    ));
    let mut ana = guest(&host, &record, "Ana");
    let Some(ClientEvent::Connected {
        peer_id: ana_id, ..
    }) = connected(&ana).await
    else {
        panic!("Ana joins");
    };

    const OPS: usize = 6;
    let mut ana_doc = Document::default();
    for i in 0..OPS {
        let before = ana_doc.clone();
        ana_doc.elements.push(long_stroke(&format!("guest_{i}")));
        ana.send(ControlMsg::OpSubmit {
            op_id: format!("guest_op_{i}"),
            base_seq: 0,
            delta: SyncDelta::between(&before, &ana_doc),
        });
    }
    let mut boss_doc = Document::default();
    let mut boss_sent = 0usize;
    let mut owner_got: HashSet<String> = HashSet::new();
    let mut guest_got: HashSet<String> = HashSet::new();
    let mut dropped = false;
    let mut tick = 0u32;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(25);
    while tokio::time::Instant::now() < deadline {
        for _ in 0..8 {
            tick += 1;
            let at = [tick as f32, (tick % 97) as f32];
            boss.send(ControlMsg::PeerPresence {
                peer_id: String::new(),
                cursor: Some(at),
                selected: Vec::new(),
                editing_text: false,
            });
            ana.send(ControlMsg::PeerPresence {
                peer_id: ana_id.clone(),
                cursor: Some(at),
                selected: Vec::new(),
                editing_text: false,
            });
        }
        if boss_sent < OPS {
            let before = boss_doc.clone();
            boss_doc
                .elements
                .push(long_stroke(&format!("owner_{boss_sent}")));
            boss.send(ControlMsg::OpSubmit {
                op_id: format!("owner_op_{boss_sent}"),
                base_seq: 0,
                delta: SyncDelta::between(&before, &boss_doc),
            });
            boss_sent += 1;
        }
        while let Some(event) = boss.try_recv() {
            if let ClientEvent::OpCommit(op) = event {
                // The owner also hears its own commits back; only the guest's edits count here.
                for e in op
                    .delta
                    .upserts
                    .iter()
                    .filter(|e| e.id.starts_with("guest_"))
                {
                    owner_got.insert(e.id.clone());
                }
            }
        }
        while let Some(event) = ana.try_recv() {
            match event {
                ClientEvent::OpCommit(op) => {
                    for e in &op.delta.upserts {
                        guest_got.insert(e.id.clone());
                    }
                }
                ClientEvent::Reconnecting { .. } | ClientEvent::SessionEnded { .. } => {
                    dropped = true
                }
                _ => {}
            }
        }
        if owner_got.len() >= OPS && (0..OPS).all(|i| guest_got.contains(&format!("owner_{i}"))) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    boss.disconnect();
    ana.disconnect();
    host.shutdown().await;

    assert!(!dropped, "the link stayed up");
    assert_eq!(owner_got.len(), OPS, "the owner received every guest edit");
    for i in 0..OPS {
        assert!(
            guest_got.contains(&format!("owner_{i}")),
            "the guest received owner edit {i}"
        );
    }
}

#[test]
fn repeated_failed_handshakes_block_a_remote_for_ten_minutes() {
    use crate::collab::service_host::FailureLog;
    let remote = iroh::SecretKey::generate().public();
    let start = std::time::Instant::now();
    let mut log = FailureLog::default();
    for i in 0..4 {
        log.failed(remote, start + Duration::from_millis(i));
    }
    assert!(
        !log.blocked(remote, start + Duration::from_secs(1)),
        "four are allowed"
    );
    log.failed(remote, start + Duration::from_secs(4));
    assert!(
        log.blocked(remote, start + Duration::from_secs(5)),
        "the fifth blocks"
    );
    assert!(log.blocked(remote, start + Duration::from_secs(9 * 60)));
    assert!(
        !log.blocked(remote, start + Duration::from_secs(11 * 60)),
        "then it is lifted"
    );

    // Failures spread over more than a minute do not add up.
    let other = iroh::SecretKey::generate().public();
    let mut slow = FailureLog::default();
    for i in 0..10 {
        slow.failed(other, start + Duration::from_secs(i * 61));
    }
    assert!(!slow.blocked(other, start + Duration::from_secs(700)));
}
