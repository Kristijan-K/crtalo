//! Host-side embedded `iroh` QUIC server and room broadcaster for Live Share.
use super::protocol::{
    AssetReq, AssetResp, ControlMsg, MAX_ASSET_BYTES, MAX_CONTROL_BYTES, STREAM_ASSET,
    STREAM_CONTROL, connection_transport, read_json, store_validated_asset, write_json,
};
use super::room::HostRoom;
use super::{
    ALPN, AccessMode, CommittedOp, HOST_PEER_ID, PROTOCOL_VERSION, PeerInfo, RemoteJobStatus,
    RoomAiJob, ShareTicket, SyncDelta,
};
use crate::ai::{Mode as AiMode, SharedWake, wake};
use crate::assets;
use crate::claims::{Area, ClaimState};
use crate::scene::{Document, Element, KNOWN_FEATURES};
use iroh::endpoint::Connection;
use iroh::{Endpoint, SecretKey, endpoint::presets};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock, mpsc};
use std::time::Duration;
use tokio::sync::{mpsc as tokio_mpsc, oneshot};

#[derive(Debug)]
pub enum HostEvent {
    Ready {
        link: String,
    },
    Failed(String),
    RemoteOp(Box<CommittedOp>),
    PeersChanged(Vec<PeerInfo>),
    RoomJobsChanged(Vec<RoomAiJob>),
    RoomJobPreview {
        job_id: String,
        peer_id: String,
        elements: Vec<Element>,
        removed_ids: Vec<String>,
    },
    AssetStored,
}

/// How long a host waits for a session-end notice to reach each guest before closing its endpoint.
const SESSION_END_GRACE: Duration = Duration::from_secs(2);

pub struct HostSession {
    room: Arc<Mutex<HostRoom>>,
    peers_tx: Arc<Mutex<HashMap<String, tokio_mpsc::UnboundedSender<ControlMsg>>>>,
    asset_folders: Arc<RwLock<Vec<PathBuf>>>,
    primary_asset_folder: Arc<RwLock<PathBuf>>,
    events_rx: mpsc::Receiver<HostEvent>,
    events_tx: mpsc::Sender<HostEvent>,
    waker: SharedWake,
    shutdown_tx: Option<oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl HostSession {
    /// Spawns the background `iroh::Endpoint` host without blocking the UI thread.
    /// Emits `HostEvent::Ready { link }` (or `HostEvent::Failed`) once bound.
    pub fn start(
        doc: Document,
        host_name: String,
        asset_folders: Vec<PathBuf>,
        primary_asset_folder: PathBuf,
        waker: SharedWake,
    ) -> Result<Self, String> {
        Self::start_with_online_wait(
            doc,
            host_name,
            asset_folders,
            primary_asset_folder,
            waker,
            Duration::from_secs(3),
        )
    }

    pub fn start_with_online_wait(
        doc: Document,
        host_name: String,
        asset_folders: Vec<PathBuf>,
        primary_asset_folder: PathBuf,
        waker: SharedWake,
        online_wait: Duration,
    ) -> Result<Self, String> {
        let room = Arc::new(Mutex::new(HostRoom::new(doc, host_name)));
        let peers_tx: Arc<Mutex<HashMap<String, tokio_mpsc::UnboundedSender<ControlMsg>>>> =
            Arc::default();
        let asset_folders = Arc::new(RwLock::new(asset_folders));
        let primary_asset_folder = Arc::new(RwLock::new(primary_asset_folder));
        let (events_tx, events_rx) = mpsc::channel();
        let secret = *uuid::Uuid::new_v4().as_bytes();

        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();

        let thread = std::thread::Builder::new()
            .name("crtalo-collab-host".into())
            .spawn({
                let room = Arc::clone(&room);
                let peers_tx = Arc::clone(&peers_tx);
                let asset_folders = Arc::clone(&asset_folders);
                let primary_asset_folder = Arc::clone(&primary_asset_folder);
                let events_tx = events_tx.clone();
                let waker = Arc::clone(&waker);
                move || {
                    let runtime = match tokio::runtime::Builder::new_multi_thread()
                        .enable_all()
                        .worker_threads(2)
                        .build()
                    {
                        Ok(rt) => rt,
                        Err(e) => {
                            let _ = events_tx
                                .send(HostEvent::Failed(format!("Collab runtime error: {e}")));
                            wake(&waker);
                            return;
                        }
                    };
                    runtime.block_on(run_host(
                        secret,
                        room,
                        peers_tx,
                        asset_folders,
                        primary_asset_folder,
                        events_tx,
                        waker,
                        shutdown_rx,
                        online_wait,
                    ));
                }
            })
            .map_err(|e| format!("Cannot start Live Share thread: {e}"))?;

        Ok(Self {
            room,
            peers_tx,
            asset_folders,
            primary_asset_folder,
            events_rx,
            events_tx,
            waker,
            shutdown_tx: Some(shutdown_tx),
            thread: Some(thread),
        })
    }

    pub fn try_recv(&self) -> Option<HostEvent> {
        self.events_rx.try_recv().ok()
    }

    pub fn update_asset_paths(&self, folders: Vec<PathBuf>, primary: PathBuf) {
        if let Ok(mut slot) = self.asset_folders.write() {
            *slot = folders;
        }
        if let Ok(mut slot) = self.primary_asset_folder.write() {
            *slot = primary;
        }
    }

    pub fn set_access(&self, access: AccessMode) {
        if let Ok(mut room) = self.room.lock() {
            if room.access == access {
                return;
            }
            room.access = access;
        }
        self.broadcast_all(&ControlMsg::AccessChanged { access }, None);
    }

    pub fn peers(&self) -> Vec<PeerInfo> {
        self.room
            .lock()
            .map(|r| r.peers.clone())
            .unwrap_or_default()
    }

    pub fn seq(&self) -> u64 {
        self.room.lock().map(|r| r.seq).unwrap_or(0)
    }

    pub fn room_doc(&self) -> Option<Document> {
        self.room.lock().ok().map(|r| r.doc.clone())
    }

    pub fn active_jobs(&self) -> Vec<RoomAiJob> {
        self.room
            .lock()
            .map(|r| r.active_jobs())
            .unwrap_or_default()
    }

    /// Commits a local edit from the Host UI against `base_seq`, returning any remote ops that
    /// landed after `base_seq` (so the Host UI stays synchronized) plus the new `seq`.
    pub fn submit_local_edit(
        &self,
        base_seq: u64,
        delta: SyncDelta,
    ) -> Result<(u64, Vec<CommittedOp>), String> {
        if delta.is_empty() {
            let seq = self.seq();
            return Ok((seq, Vec::new()));
        }
        let op_id = format!("op_{}", uuid::Uuid::new_v4().simple());
        let (op, missed) = {
            let mut room = self.room.lock().map_err(|_| "Room lock poisoned")?;
            let (_, missed) = room.catchup_since(Some(base_seq));
            let op = room.submit_op(HOST_PEER_ID, op_id, delta, true)?;
            (op, missed)
        };
        self.broadcast_all(&ControlMsg::OpCommit(op.clone()), None);
        Ok((op.seq, missed))
    }

    /// Replaces the room document after an external disk reload on the host.
    pub fn submit_external_reload(&self, doc: Document) {
        let maybe_op = {
            let Ok(mut room) = self.room.lock() else {
                return;
            };
            let delta = SyncDelta::between(&room.doc, &doc);
            if delta.is_empty() {
                None
            } else {
                room.submit_op(
                    HOST_PEER_ID,
                    format!("ext_{}", uuid::Uuid::new_v4().simple()),
                    delta,
                    true,
                )
                .ok()
            }
        };
        if let Some(op) = maybe_op {
            self.broadcast_all(&ControlMsg::OpCommit(op), None);
        }
    }

    pub fn update_local_presence(
        &self,
        cursor: Option<[f32; 2]>,
        selected: Vec<String>,
        editing_text: bool,
    ) {
        if let Ok(mut room) = self.room.lock() {
            room.update_presence(HOST_PEER_ID, cursor, selected.clone(), editing_text);
        }
        self.broadcast_all(
            &ControlMsg::PeerPresence {
                peer_id: HOST_PEER_ID.to_owned(),
                cursor,
                selected,
                editing_text,
            },
            None,
        );
    }

    pub fn request_local_ai_claim(
        &self,
        job_id: String,
        mode: AiMode,
        label: String,
        area: Area,
    ) -> Result<RoomAiJob, String> {
        let (job, jobs) = {
            let mut room = self.room.lock().map_err(|_| "Room lock poisoned")?;
            let job = room.request_ai_claim(HOST_PEER_ID, job_id, mode, label, area)?;
            (job, room.active_jobs())
        };
        self.broadcast_all(&ControlMsg::RoomJobUpdate(job.clone()), None);
        let _ = self.events_tx.send(HostEvent::RoomJobsChanged(jobs));
        Ok(job)
    }

    pub fn send_local_ai_preview(
        &self,
        job_id: &str,
        elements: Vec<Element>,
        removed_ids: Vec<String>,
    ) {
        let updated = self
            .room
            .lock()
            .map(|mut r| {
                r.update_ai_preview(HOST_PEER_ID, job_id, elements.clone(), removed_ids.clone())
            })
            .unwrap_or(false);
        if updated {
            self.broadcast_all(
                &ControlMsg::RoomJobPreview {
                    job_id: job_id.to_owned(),
                    peer_id: HOST_PEER_ID.to_owned(),
                    elements,
                    removed_ids,
                },
                None,
            );
        }
    }

    pub fn finish_local_ai_job(
        &self,
        base_seq: u64,
        job_id: &str,
        delta: Option<SyncDelta>,
        ok: bool,
    ) -> Result<(Option<u64>, Vec<CommittedOp>), String> {
        let (outcome, missed, jobs) = {
            let mut room = self.room.lock().map_err(|_| "Room lock poisoned")?;
            let (_, missed) = room.catchup_since(Some(base_seq));
            let outcome = room.finish_ai_job(HOST_PEER_ID, job_id, delta, ok)?;
            (outcome, missed, room.active_jobs())
        };
        let new_seq = outcome.committed.as_ref().map(|op| op.seq);
        if let Some(op) = &outcome.committed {
            self.broadcast_all(&ControlMsg::OpCommit(op.clone()), None);
        }
        self.broadcast_all(
            &ControlMsg::RoomJobSettled {
                job_id: job_id.to_owned(),
                status: outcome.status,
            },
            None,
        );
        self.notify_promoted(&outcome.promoted_jobs);
        let _ = self.events_tx.send(HostEvent::RoomJobsChanged(jobs));
        Ok((new_seq, missed))
    }

    pub fn cancel_ai_job(&self, job_id: &str, allow_host_override: bool) {
        let (result, jobs) = {
            let Ok(mut room) = self.room.lock() else {
                return;
            };
            let res = room.cancel_ai_job(HOST_PEER_ID, job_id, allow_host_override);
            (res, room.active_jobs())
        };
        if let Some((promoted, status)) = result {
            self.broadcast_all(
                &ControlMsg::RoomJobSettled {
                    job_id: job_id.to_owned(),
                    status,
                },
                None,
            );
            self.notify_promoted(&promoted);
            let _ = self.events_tx.send(HostEvent::RoomJobsChanged(jobs));
            wake(&self.waker);
        }
    }

    pub fn kick_peer(&self, peer_id: &str) {
        if peer_id == HOST_PEER_ID {
            return;
        }
        if let Ok(map) = self.peers_tx.lock()
            && let Some(tx) = map.get(peer_id)
        {
            let _ = tx.send(ControlMsg::Kicked {
                reason: "Removed by host".into(),
            });
        }
        let outcome = self
            .room
            .lock()
            .ok()
            .and_then(|mut r| r.disconnect_peer(peer_id));
        if let Some(outcome) = outcome {
            if let Ok(mut map) = self.peers_tx.lock() {
                map.remove(peer_id);
            }
            self.broadcast_after_disconnect(outcome);
        }
    }

    /// Ends the session for every guest and returns at once: the UI thread never waits here. The
    /// host's thread sends the notice, waits for it to reach each guest (see `run_host`), and
    /// closes. Only the first call does anything.
    pub fn stop(&mut self) {
        self.end(false);
    }

    fn end(&mut self, wait_for_close: bool) {
        let Some(tx) = self.shutdown_tx.take() else {
            return;
        };
        self.broadcast_all(
            &ControlMsg::SessionEnded {
                reason: "Host stopped sharing".into(),
            },
            None,
        );
        let _ = tx.send(());
        match self.thread.take() {
            // Quit: bounded by run_host's grace. Dropping the handle otherwise detaches the thread.
            Some(handle) if wait_for_close => {
                let _ = handle.join();
            }
            _ => {}
        }
    }

    fn broadcast_all(&self, msg: &ControlMsg, exclude_peer: Option<&str>) {
        if let Ok(map) = self.peers_tx.lock() {
            for (id, tx) in map.iter() {
                if exclude_peer != Some(id.as_str()) {
                    let _ = tx.send(msg.clone());
                }
            }
        }
    }

    fn notify_promoted(&self, promoted: &[RoomAiJob]) {
        broadcast_promoted(&self.peers_tx, promoted);
    }

    fn broadcast_after_disconnect(&self, outcome: super::room::DisconnectOutcome) {
        notify_peer_disconnected(
            outcome,
            &self.room,
            &self.peers_tx,
            &self.events_tx,
            &self.waker,
        );
    }
}

impl Drop for HostSession {
    fn drop(&mut self) {
        // Dropping the session is how a clean quit ends it, so this is the one place that waits
        // (for at most SESSION_END_GRACE) for the notice to reach the guests. An explicit stop
        // has already signalled, so the drop returns at once.
        self.end(true);
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_host(
    secret: [u8; 16],
    room: Arc<Mutex<HostRoom>>,
    peers_tx: Arc<Mutex<HashMap<String, tokio_mpsc::UnboundedSender<ControlMsg>>>>,
    asset_folders: Arc<RwLock<Vec<PathBuf>>>,
    primary_asset_folder: Arc<RwLock<PathBuf>>,
    events_tx: mpsc::Sender<HostEvent>,
    waker: SharedWake,
    mut shutdown_rx: oneshot::Receiver<()>,
    online_wait: Duration,
) {
    let key = SecretKey::generate();
    let endpoint = match Endpoint::builder(presets::N0)
        .secret_key(key)
        .alpns(vec![ALPN.to_vec()])
        .bind()
        .await
    {
        Ok(ep) => ep,
        Err(e) => {
            let _ = events_tx.send(HostEvent::Failed(format!("Cannot bind P2P endpoint: {e}")));
            wake(&waker);
            return;
        }
    };

    if !online_wait.is_zero() {
        let _ = tokio::time::timeout(online_wait, endpoint.online()).await;
    }
    let ticket = ShareTicket {
        version: 1,
        addr: endpoint.addr(),
        secret,
    };
    match ticket.encode() {
        Ok(link) => {
            let _ = events_tx.send(HostEvent::Ready { link });
            wake(&waker);
        }
        Err(e) => {
            let _ = events_tx.send(HostEvent::Failed(e));
            wake(&waker);
            endpoint.close().await;
            return;
        }
    }

    loop {
        tokio::select! {
            _ = &mut shutdown_rx => {
                break;
            }
            incoming = endpoint.accept() => {
                let Some(incoming) = incoming else {
                    break;
                };
                let room = Arc::clone(&room);
                let peers_tx = Arc::clone(&peers_tx);
                let asset_folders = Arc::clone(&asset_folders);
                let primary_asset_folder = Arc::clone(&primary_asset_folder);
                let events_tx = events_tx.clone();
                let waker = Arc::clone(&waker);
                tokio::spawn(async move {
                    if let Ok(conn) = incoming.await {
                        handle_connection(
                            conn,
                            secret,
                            room,
                            peers_tx,
                            asset_folders,
                            primary_asset_folder,
                            events_tx,
                            waker,
                        )
                        .await;
                    }
                });
            }
        }
    }
    // Give each peer task time to send the session-end notice and close its connection; the
    // peers leave the map when they do. The wait is bounded, and the UI thread never waits for it.
    let deadline = tokio::time::Instant::now() + SESSION_END_GRACE;
    while tokio::time::Instant::now() < deadline && peers_tx.lock().is_ok_and(|map| !map.is_empty())
    {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    endpoint.close().await;
}

#[allow(clippy::too_many_arguments)]
async fn handle_connection(
    conn: Connection,
    secret: [u8; 16],
    room: Arc<Mutex<HostRoom>>,
    peers_tx: Arc<Mutex<HashMap<String, tokio_mpsc::UnboundedSender<ControlMsg>>>>,
    asset_folders: Arc<RwLock<Vec<PathBuf>>>,
    primary_asset_folder: Arc<RwLock<PathBuf>>,
    events_tx: mpsc::Sender<HostEvent>,
    waker: SharedWake,
) {
    // First stream must be control or asset; wait for the initial control handshake stream.
    let (mut send, mut recv) = match conn.accept_bi().await {
        Ok(pair) => pair,
        Err(_) => return,
    };
    let mut kind = [0u8; 1];
    if recv.read_exact(&mut kind).await.is_err() {
        return;
    }
    if kind[0] == STREAM_ASSET {
        handle_asset_stream(
            send,
            recv,
            secret,
            Arc::clone(&room),
            asset_folders,
            primary_asset_folder,
            events_tx,
            waker,
        )
        .await;
        return;
    }
    if kind[0] != STREAM_CONTROL {
        return;
    }

    let hello = match read_json::<ControlMsg>(&mut recv, MAX_CONTROL_BYTES).await {
        Ok(ControlMsg::Hello {
            protocol_ver,
            secret: given,
            peer_id,
            name,
            known_features,
            last_seq,
            ..
        }) => (protocol_ver, given, peer_id, name, known_features, last_seq),
        _ => return,
    };
    let (protocol_ver, given_secret, req_peer_id, name, known_features, last_seq) = hello;
    if protocol_ver != PROTOCOL_VERSION {
        let _ = write_json(
            &mut send,
            &ControlMsg::Rejected {
                reason: format!(
                    "Protocol version mismatch (host v{PROTOCOL_VERSION}, guest v{protocol_ver})"
                ),
            },
            MAX_CONTROL_BYTES,
        )
        .await;
        let _ = send.finish();
        return;
    }
    if given_secret != secret {
        let _ = write_json(
            &mut send,
            &ControlMsg::Rejected {
                reason: "Invalid share link secret".into(),
            },
            MAX_CONTROL_BYTES,
        )
        .await;
        let _ = send.finish();
        return;
    }

    let transport = connection_transport(&conn);
    let (peer, welcome, all_peers) = {
        let Ok(mut r) = room.lock() else {
            return;
        };
        let requested = (!req_peer_id.is_empty()).then_some(req_peer_id);
        let peer = r.register_peer(requested, name, transport);
        let (snapshot, catchup) = r.catchup_since(last_seq);
        let guest_knows: std::collections::HashSet<&str> =
            known_features.iter().map(String::as_str).collect();
        let missing: Vec<String> = r
            .doc
            .requires
            .iter()
            .filter(|tag| {
                !guest_knows.contains(tag.as_str()) && KNOWN_FEATURES.contains(&tag.as_str())
            })
            .cloned()
            .collect();
        let read_only_reason = if !missing.is_empty() {
            Some(format!(
                "Update Crtalo to edit this drawing (needs: {}). Viewing still works.",
                missing.join(", ")
            ))
        } else {
            crate::scene::read_only_refusal(&r.doc)
        };
        let welcome = ControlMsg::Welcome {
            peer_id: peer.id.clone(),
            color_index: peer.color_index,
            seq: r.seq,
            access: r.access,
            read_only_reason,
            snapshot,
            catchup,
            peers: r.peers.clone(),
            jobs: r.active_jobs(),
        };
        let all_peers = r.peers.clone();
        (peer, welcome, all_peers)
    };

    if write_json(&mut send, &welcome, MAX_CONTROL_BYTES)
        .await
        .is_err()
    {
        if let Ok(mut r) = room.lock() {
            r.disconnect_peer(&peer.id);
        }
        return;
    }

    let (out_tx, mut out_rx) = tokio_mpsc::unbounded_channel::<ControlMsg>();
    // A guest that reconnects reuses its peer id, so the map can already hold the new
    // connection's sender when this one ends; cleanup only removes the sender it registered.
    let own_tx = out_tx.downgrade();
    {
        if let Ok(mut map) = peers_tx.lock() {
            // Notify existing peers of the newcomer and register this peer's sender.
            for (id, tx) in map.iter() {
                if id != &peer.id {
                    let _ = tx.send(ControlMsg::PeerJoined(peer.clone()));
                }
            }
            map.insert(peer.id.clone(), out_tx);
        }
    }
    let _ = events_tx.send(HostEvent::PeersChanged(all_peers));
    wake(&waker);

    // Spawn concurrent acceptor for parallel asset streams on the same QUIC connection.
    let asset_conn = conn.clone();
    let asset_task = tokio::spawn({
        let room = Arc::clone(&room);
        let asset_folders = Arc::clone(&asset_folders);
        let primary_asset_folder = Arc::clone(&primary_asset_folder);
        let events_tx = events_tx.clone();
        let waker = Arc::clone(&waker);
        async move {
            while let Ok((s, mut r)) = asset_conn.accept_bi().await {
                let mut b = [0u8; 1];
                if r.read_exact(&mut b).await.is_err() || b[0] != STREAM_ASSET {
                    continue;
                }
                let room = Arc::clone(&room);
                let asset_folders = Arc::clone(&asset_folders);
                let primary_asset_folder = Arc::clone(&primary_asset_folder);
                let events_tx = events_tx.clone();
                let waker = Arc::clone(&waker);
                tokio::spawn(handle_asset_stream(
                    s,
                    r,
                    secret,
                    room,
                    asset_folders,
                    primary_asset_folder,
                    events_tx,
                    waker,
                ));
            }
        }
    });

    let mut path_tick = tokio::time::interval(Duration::from_secs(3));
    path_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let (mut inbound_rx, reader_task) = super::protocol::spawn_control_reader(recv);

    loop {
        tokio::select! {
            outbound = out_rx.recv() => {
                let Some(msg) = outbound else {
                    break;
                };
                let closing = matches!(msg, ControlMsg::Kicked { .. } | ControlMsg::SessionEnded { .. });
                if write_json(&mut send, &msg, MAX_CONTROL_BYTES).await.is_err() {
                    break;
                }
                if closing {
                    let _ = send.finish();
                    // Keep the connection open until the guest closes it, so the notice reaches it
                    // before the endpoint shuts down (see `HostSession::stop`).
                    let _ = tokio::time::timeout(SESSION_END_GRACE, conn.closed()).await;
                    break;
                }
            }
            inbound = inbound_rx.recv() => {
                let Some(Ok(msg)) = inbound else {
                    break;
                };
                handle_peer_message(
                    &peer.id,
                    msg,
                    &room,
                    &peers_tx,
                    &events_tx,
                    &waker,
                );
            }
            _ = path_tick.tick() => {
                let current = connection_transport(&conn);
                let updated = room
                    .lock()
                    .ok()
                    .and_then(|mut r| {
                        let p = r.update_transport(&peer.id, current)?;
                        Some((p, r.peers.clone()))
                    });
                if let Some((updated_peer, peers)) = updated {
                    broadcast_map(&peers_tx, &ControlMsg::PeerJoined(updated_peer), None);
                    let _ = events_tx.send(HostEvent::PeersChanged(peers));
                    wake(&waker);
                }
                if let Ok(map) = peers_tx.lock()
                    && let Some(tx) = map.get(&peer.id)
                {
                    let _ = tx.send(ControlMsg::Ping);
                }
            }
        }
    }

    asset_task.abort();
    reader_task.abort();
    let removed = {
        let was_current = peers_tx.lock().is_ok_and(|mut map| {
            let current = map
                .get(&peer.id)
                .is_some_and(|tx| own_tx.upgrade().is_some_and(|own| own.same_channel(tx)));
            if current {
                map.remove(&peer.id);
            }
            current
        });
        // A newer connection for this peer is live: it keeps the peer, its jobs and claims.
        was_current
            .then(|| {
                room.lock()
                    .ok()
                    .and_then(|mut r| r.disconnect_peer(&peer.id))
            })
            .flatten()
    };
    if let Some(outcome) = removed {
        notify_peer_disconnected(outcome, &room, &peers_tx, &events_tx, &waker);
    }
    let _ = transport;
}

fn handle_peer_message(
    peer_id: &str,
    msg: ControlMsg,
    room: &Arc<Mutex<HostRoom>>,
    peers_tx: &Arc<Mutex<HashMap<String, tokio_mpsc::UnboundedSender<ControlMsg>>>>,
    events_tx: &mpsc::Sender<HostEvent>,
    waker: &SharedWake,
) {
    match msg {
        ControlMsg::OpSubmit {
            op_id,
            base_seq: _,
            delta,
        } => {
            let res = room
                .lock()
                .map_err(|_| "Room unavailable".to_owned())
                .and_then(|mut r| r.submit_op(peer_id, op_id.clone(), delta, false));
            match res {
                Ok(op) => {
                    broadcast_map(peers_tx, &ControlMsg::OpCommit(op.clone()), None);
                    let _ = events_tx.send(HostEvent::RemoteOp(Box::new(op)));
                    wake(waker);
                }
                Err(reason) => {
                    send_to_peer(peers_tx, peer_id, ControlMsg::OpReject { op_id, reason });
                }
            }
        }
        ControlMsg::PeerPresence {
            cursor,
            selected,
            editing_text,
            ..
        } => {
            let peers = if let Ok(mut r) = room.lock() {
                r.update_presence(peer_id, cursor, selected.clone(), editing_text);
                Some(r.peers.clone())
            } else {
                None
            };
            broadcast_map(
                peers_tx,
                &ControlMsg::PeerPresence {
                    peer_id: peer_id.to_owned(),
                    cursor,
                    selected,
                    editing_text,
                },
                Some(peer_id),
            );
            if let Some(peers) = peers {
                let _ = events_tx.send(HostEvent::PeersChanged(peers));
                wake(waker);
            }
        }
        ControlMsg::AiClaimRequest {
            job_id,
            mode,
            label,
            area,
        } => {
            let res = room
                .lock()
                .map_err(|_| "Room unavailable".to_owned())
                .and_then(|mut r| {
                    let job = r.request_ai_claim(peer_id, job_id.clone(), mode, label, area)?;
                    Ok((job, r.active_jobs()))
                });
            match res {
                Ok((job, jobs)) => {
                    let state = match job.status {
                        RemoteJobStatus::Running => ClaimState::Running,
                        _ => ClaimState::Queued,
                    };
                    send_to_peer(
                        peers_tx,
                        peer_id,
                        ControlMsg::AiClaimState {
                            job_id: job.job_id.clone(),
                            state,
                        },
                    );
                    broadcast_map(peers_tx, &ControlMsg::RoomJobUpdate(job), None);
                    let _ = events_tx.send(HostEvent::RoomJobsChanged(jobs));
                    wake(waker);
                }
                Err(reason) => {
                    send_to_peer(
                        peers_tx,
                        peer_id,
                        ControlMsg::AiClaimRejected { job_id, reason },
                    );
                }
            }
        }
        ControlMsg::AiJobPreview {
            job_id,
            elements,
            removed_ids,
        } => {
            let ok = room
                .lock()
                .map(|mut r| {
                    r.update_ai_preview(peer_id, &job_id, elements.clone(), removed_ids.clone())
                })
                .unwrap_or(false);
            if ok {
                broadcast_map(
                    peers_tx,
                    &ControlMsg::RoomJobPreview {
                        job_id: job_id.clone(),
                        peer_id: peer_id.to_owned(),
                        elements: elements.clone(),
                        removed_ids: removed_ids.clone(),
                    },
                    Some(peer_id),
                );
                let _ = events_tx.send(HostEvent::RoomJobPreview {
                    job_id,
                    peer_id: peer_id.to_owned(),
                    elements,
                    removed_ids,
                });
                wake(waker);
            }
        }
        ControlMsg::AiJobFinish {
            job_id,
            base_seq: _,
            delta,
            ok,
            message: _,
        } => {
            let res = room
                .lock()
                .map_err(|_| "Room unavailable".to_owned())
                .and_then(|mut r| {
                    let outcome = r.finish_ai_job(peer_id, &job_id, delta, ok)?;
                    Ok((outcome, r.active_jobs()))
                });
            if let Ok((outcome, jobs)) = res {
                if let Some(op) = &outcome.committed {
                    broadcast_map(peers_tx, &ControlMsg::OpCommit(op.clone()), None);
                    let _ = events_tx.send(HostEvent::RemoteOp(Box::new(op.clone())));
                }
                broadcast_map(
                    peers_tx,
                    &ControlMsg::RoomJobSettled {
                        job_id,
                        status: outcome.status,
                    },
                    None,
                );
                broadcast_promoted(peers_tx, &outcome.promoted_jobs);
                let _ = events_tx.send(HostEvent::RoomJobsChanged(jobs));
                wake(waker);
            }
        }
        ControlMsg::AiJobCancel { job_id } => {
            let res = room.lock().ok().and_then(|mut r| {
                let out = r.cancel_ai_job(peer_id, &job_id, false)?;
                Some((out, r.active_jobs()))
            });
            if let Some(((promoted, status), jobs)) = res {
                broadcast_map(
                    peers_tx,
                    &ControlMsg::RoomJobSettled { job_id, status },
                    None,
                );
                broadcast_promoted(peers_tx, &promoted);
                let _ = events_tx.send(HostEvent::RoomJobsChanged(jobs));
                wake(waker);
            }
        }
        ControlMsg::Ping => {
            send_to_peer(peers_tx, peer_id, ControlMsg::Pong);
        }
        ControlMsg::Pong => {}
        _ => {}
    }
}

/// What a view-only room tells a guest who tries to add a file.
const VIEW_ONLY_ASSET_MESSAGE: &str = "This room is view only: ask the host for edit access.";

/// The room's access as it is now, read when a request arrives, so a switch to view only applies to
/// the next request. A room that cannot be read is treated as view only.
fn room_access(room: &Mutex<HostRoom>) -> AccessMode {
    room.lock()
        .map(|r| r.access)
        .unwrap_or(AccessMode::ReadOnly)
}

/// Answers one asset request. Both kinds need the link's secret. A `Get` reads from the asset
/// folders. A `Put` also needs a room that is not view only, and stores the file in the primary
/// folder only when the bytes match their name; a refused `Put` writes nothing.
fn answer_asset_request(
    req: AssetReq,
    secret: [u8; 16],
    access: AccessMode,
    folders: &[PathBuf],
    primary: Option<&Path>,
) -> AssetResp {
    match req {
        AssetReq::Get {
            secret: given,
            name,
        } => {
            if given != secret {
                return AssetResp::Error("Unauthorized".into());
            }
            match assets::load_from(folders, &name) {
                Ok(bytes) => AssetResp::Data(bytes),
                Err(e) => AssetResp::Error(e),
            }
        }
        AssetReq::Put {
            secret: given,
            name,
            bytes,
        } => {
            if given != secret {
                return AssetResp::Error("Unauthorized".into());
            }
            if access == AccessMode::ReadOnly {
                return AssetResp::Error(VIEW_ONLY_ASSET_MESSAGE.into());
            }
            let Some(folder) = primary else {
                return AssetResp::Error("Asset folder unavailable".into());
            };
            match store_validated_asset(folder, &name, &bytes) {
                Ok(()) => AssetResp::Ok,
                Err(e) => AssetResp::Error(e),
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn handle_asset_stream(
    mut send: iroh::endpoint::SendStream,
    mut recv: iroh::endpoint::RecvStream,
    secret: [u8; 16],
    room: Arc<Mutex<HostRoom>>,
    asset_folders: Arc<RwLock<Vec<PathBuf>>>,
    primary_asset_folder: Arc<RwLock<PathBuf>>,
    events_tx: mpsc::Sender<HostEvent>,
    waker: SharedWake,
) {
    let resp = match read_json::<AssetReq>(&mut recv, MAX_ASSET_BYTES).await {
        Ok(req) => {
            let access = room_access(&room);
            let folders = asset_folders.read().map(|f| f.clone()).unwrap_or_default();
            let primary = primary_asset_folder.read().map(|f| f.clone()).ok();
            answer_asset_request(req, secret, access, &folders, primary.as_deref())
        }
        Err(e) => AssetResp::Error(e),
    };
    if matches!(resp, AssetResp::Ok) {
        let _ = events_tx.send(HostEvent::AssetStored);
        wake(&waker);
    }
    let _ = write_json(&mut send, &resp, MAX_ASSET_BYTES).await;
    let _ = send.finish();
}

fn broadcast_promoted(
    peers_tx: &Arc<Mutex<HashMap<String, tokio_mpsc::UnboundedSender<ControlMsg>>>>,
    promoted: &[RoomAiJob],
) {
    if promoted.is_empty() {
        return;
    }
    if let Ok(map) = peers_tx.lock() {
        for job in promoted {
            if let Some(tx) = map.get(&job.peer_id) {
                let _ = tx.send(ControlMsg::AiClaimState {
                    job_id: job.job_id.clone(),
                    state: ClaimState::Running,
                });
            }
            for tx in map.values() {
                let _ = tx.send(ControlMsg::RoomJobUpdate(job.clone()));
            }
        }
    }
}

fn notify_peer_disconnected(
    outcome: super::room::DisconnectOutcome,
    room: &Arc<Mutex<HostRoom>>,
    peers_tx: &Arc<Mutex<HashMap<String, tokio_mpsc::UnboundedSender<ControlMsg>>>>,
    events_tx: &mpsc::Sender<HostEvent>,
    waker: &SharedWake,
) {
    broadcast_map(
        peers_tx,
        &ControlMsg::PeerLeft {
            peer_id: outcome.peer.id,
        },
        None,
    );
    for job_id in outcome.settled_jobs {
        broadcast_map(
            peers_tx,
            &ControlMsg::RoomJobSettled {
                job_id,
                status: RemoteJobStatus::Failed,
            },
            None,
        );
    }
    broadcast_promoted(peers_tx, &outcome.promoted_jobs);
    if let Ok(r) = room.lock() {
        let _ = events_tx.send(HostEvent::PeersChanged(r.peers.clone()));
        let _ = events_tx.send(HostEvent::RoomJobsChanged(r.active_jobs()));
    }
    wake(waker);
}

fn broadcast_map(
    peers_tx: &Arc<Mutex<HashMap<String, tokio_mpsc::UnboundedSender<ControlMsg>>>>,
    msg: &ControlMsg,
    exclude: Option<&str>,
) {
    if let Ok(map) = peers_tx.lock() {
        for (id, tx) in map.iter() {
            if exclude != Some(id.as_str()) {
                let _ = tx.send(msg.clone());
            }
        }
    }
}

fn send_to_peer(
    peers_tx: &Arc<Mutex<HashMap<String, tokio_mpsc::UnboundedSender<ControlMsg>>>>,
    peer_id: &str,
    msg: ControlMsg,
) {
    if let Ok(map) = peers_tx.lock()
        && let Some(tx) = map.get(peer_id)
    {
        let _ = tx.send(msg);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Document;
    use base64::{Engine as _, engine::general_purpose::STANDARD};

    /// A 1x1 PNG, the same bytes the room test uses for its picture.
    fn png() -> Vec<u8> {
        STANDARD
            .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=")
            .unwrap()
    }

    /// A scratch folder for one test, removed when the guard drops.
    struct ScratchDir(PathBuf);

    impl ScratchDir {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!(
                "crtalo-asset-test-{}",
                uuid::Uuid::new_v4().simple()
            ));
            Self(dir)
        }
    }

    impl Drop for ScratchDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn put(secret: [u8; 16], bytes: Vec<u8>) -> (AssetReq, String) {
        let name = assets::name_for(&bytes, "png");
        (
            AssetReq::Put {
                secret,
                name: name.clone(),
                bytes,
            },
            name,
        )
    }

    fn folder_is_empty(folder: &Path) -> bool {
        std::fs::read_dir(folder).map_or(true, |mut d| d.next().is_none())
    }

    #[test]
    fn a_put_in_a_view_only_room_is_refused_and_writes_nothing() {
        let scratch = ScratchDir::new();
        let folder = scratch.0.join("assets");
        let secret = [7u8; 16];
        let (req, name) = put(secret, png());

        let resp = answer_asset_request(req, secret, AccessMode::ReadOnly, &[], Some(&folder));

        match resp {
            AssetResp::Error(message) => assert!(message.contains("view only"), "{message}"),
            other => panic!("expected a refusal, got {other:?}"),
        }
        assert!(!folder.join(&name).exists());
        assert!(folder_is_empty(&folder));
    }

    #[test]
    fn a_put_in_a_read_write_room_with_the_secret_is_stored() {
        let scratch = ScratchDir::new();
        let folder = scratch.0.join("assets");
        let secret = [7u8; 16];
        let bytes = png();
        let (req, name) = put(secret, bytes.clone());

        let resp = answer_asset_request(req, secret, AccessMode::ReadWrite, &[], Some(&folder));

        assert!(matches!(resp, AssetResp::Ok), "{resp:?}");
        let stored = assets::load_from(std::slice::from_ref(&folder), &name).unwrap();
        assert_eq!(stored, bytes);
    }

    #[test]
    fn a_put_with_the_wrong_secret_is_refused_in_either_mode() {
        let scratch = ScratchDir::new();
        let folder = scratch.0.join("assets");
        let (req, _) = put([9u8; 16], png());

        for access in [AccessMode::ReadWrite, AccessMode::ReadOnly] {
            let resp = answer_asset_request(req.clone(), [7u8; 16], access, &[], Some(&folder));
            assert!(
                matches!(resp, AssetResp::Error(ref m) if m == "Unauthorized"),
                "{resp:?}"
            );
        }
        assert!(folder_is_empty(&folder));
    }

    #[test]
    fn a_get_is_still_answered_in_a_view_only_room() {
        let scratch = ScratchDir::new();
        let folder = scratch.0.join("assets");
        let secret = [7u8; 16];
        let bytes = png();
        let (req, name) = put(secret, bytes.clone());
        assert!(matches!(
            answer_asset_request(req, secret, AccessMode::ReadWrite, &[], Some(&folder)),
            AssetResp::Ok
        ));

        let get = AssetReq::Get {
            secret,
            name: name.clone(),
        };
        let resp = answer_asset_request(
            get,
            secret,
            AccessMode::ReadOnly,
            std::slice::from_ref(&folder),
            None,
        );
        match resp {
            AssetResp::Data(read) => assert_eq!(read, bytes),
            other => panic!("expected the file, got {other:?}"),
        }
    }

    #[test]
    fn room_access_follows_a_switch_made_after_the_room_was_built() {
        let room = Mutex::new(HostRoom::new(Document::default(), "Host".into()));
        assert_eq!(room_access(&room), AccessMode::ReadWrite);
        room.lock().unwrap().access = AccessMode::ReadOnly;
        assert_eq!(room_access(&room), AccessMode::ReadOnly);
        room.lock().unwrap().access = AccessMode::ReadWrite;
        assert_eq!(room_access(&room), AccessMode::ReadWrite);
    }
}
