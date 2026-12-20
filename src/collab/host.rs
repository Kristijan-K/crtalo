//! Host-side embedded `iroh` QUIC server for quick share: one window's room, ended when the
//! window stops sharing. The per-connection serving lives in serve.rs, which the service's persistent
//! rooms share.
use super::protocol::STREAM_ASSET;
use super::protocol::{ControlMsg, MAX_CONTROL_BYTES, STREAM_CONTROL, read_json, write_json};
use super::room::HostRoom;
use super::serve::{self, Admission, AssetGate, RoomIo};
use super::{
    ALPN, AccessMode, CommittedOp, HOST_PEER_ID, PROTOCOL_VERSION, PeerInfo, RoomAiJob,
    ShareTicket, SyncDelta,
};
use crate::ai::{Mode as AiMode, SharedWake, wake};
use crate::claims::Area;
use crate::scene::{Document, Element};
use iroh::endpoint::Connection;
use iroh::{Endpoint, SecretKey, endpoint::presets};
use std::collections::HashMap;
use std::path::PathBuf;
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

pub struct HostSession {
    room: Arc<Mutex<HostRoom>>,
    peers_tx: Arc<Mutex<HashMap<String, tokio_mpsc::UnboundedSender<ControlMsg>>>>,
    asset_folders: Arc<RwLock<Vec<PathBuf>>>,
    primary_asset_folder: Arc<RwLock<PathBuf>>,
    events_rx: mpsc::Receiver<HostEvent>,
    events_tx: mpsc::Sender<HostEvent>,
    waker: SharedWake,
    /// Ends the room; carries how long the host thread may wait for guests to read the notice.
    shutdown_tx: Option<oneshot::Sender<Duration>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

#[cfg(test)]
impl HostSession {
    /// A session with no network behind it, plus the sender for its event channel, so
    /// window tests can drive HostEvents through the real poll without a network.
    pub(crate) fn detached_with_events(doc: Document) -> (Self, mpsc::Sender<HostEvent>) {
        let (events_tx, events_rx) = mpsc::channel();
        (
            Self {
                room: Arc::new(Mutex::new(HostRoom::new(doc, "Host".to_owned()))),
                peers_tx: Arc::default(),
                asset_folders: Arc::new(RwLock::new(Vec::new())),
                primary_asset_folder: Arc::new(RwLock::new(PathBuf::new())),
                events_rx,
                events_tx: events_tx.clone(),
                waker: Arc::default(),
                shutdown_tx: None,
                thread: None,
            },
            events_tx,
        )
    }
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

        let (shutdown_tx, shutdown_rx) = oneshot::channel::<Duration>();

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
        serve::set_room_access(&self.io(), access);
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
        let changed = self.room.lock().is_ok_and(|mut room| {
            room.update_presence(HOST_PEER_ID, cursor, selected.clone(), editing_text)
        });
        if changed {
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
    }

    /// The host's own AI job, or (`merge`) its merge review, takes a room claim.
    pub fn request_local_ai_claim(
        &self,
        job_id: String,
        mode: AiMode,
        label: String,
        area: Area,
        merge: bool,
    ) -> Result<RoomAiJob, String> {
        let (job, jobs) = {
            let mut room = self.room.lock().map_err(|_| "Room lock poisoned")?;
            let job = room.request_claim(HOST_PEER_ID, job_id, mode, label, area, merge)?;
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
        serve::kick_peer(&self.io(), peer_id, "Removed by host");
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
        // Quit waits on this thread, so it keeps the short grace; Stop sharing never waits here.
        let grace = if wait_for_close {
            serve::SESSION_END_GRACE
        } else {
            serve::SESSION_END_STOP_GRACE
        };
        let _ = tx.send(grace);
        match self.thread.take() {
            // Quit: bounded by run_host's grace. Dropping the handle otherwise detaches the thread.
            Some(handle) if wait_for_close => {
                let _ = handle.join();
            }
            _ => {}
        }
    }

    /// The room's shared handles, as the connection code in serve.rs uses them.
    fn io(&self) -> RoomIo {
        RoomIo {
            room: Arc::clone(&self.room),
            peers: Arc::clone(&self.peers_tx),
            asset_folders: Arc::clone(&self.asset_folders),
            primary_asset_folder: Arc::clone(&self.primary_asset_folder),
            events: self.events_tx.clone(),
            waker: Arc::clone(&self.waker),
            closing: Arc::default(),
            policy: None,
        }
    }

    fn broadcast_all(&self, msg: &ControlMsg, exclude_peer: Option<&str>) {
        serve::broadcast_map(&self.peers_tx, msg, exclude_peer);
    }

    fn notify_promoted(&self, promoted: &[RoomAiJob]) {
        serve::broadcast_promoted(&self.peers_tx, promoted);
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
    mut shutdown_rx: oneshot::Receiver<Duration>,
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

    let io = RoomIo {
        room,
        peers: peers_tx,
        asset_folders,
        primary_asset_folder,
        events: events_tx,
        waker,
        closing: Arc::default(),
        policy: None,
    };
    let mut grace = serve::SESSION_END_GRACE;
    loop {
        tokio::select! {
            ended = &mut shutdown_rx => {
                if let Ok(wait) = ended {
                    grace = wait;
                }
                break;
            }
            incoming = endpoint.accept() => {
                let Some(incoming) = incoming else {
                    break;
                };
                let io = io.clone();
                tokio::spawn(async move {
                    if let Ok(conn) = incoming.await {
                        handle_connection(conn, secret, io).await;
                    }
                });
            }
        }
    }
    // Give each peer task time to send the session-end notice and close its connection; the
    // peers leave the map when they do. The wait is bounded, and the UI thread never waits for it.
    let deadline = tokio::time::Instant::now() + grace;
    while tokio::time::Instant::now() < deadline && io.peers.lock().is_ok_and(|map| !map.is_empty())
    {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    endpoint.close().await;
}

/// Checks a quick-share guest's `Hello` against the window's secret, then serves it.
async fn handle_connection(conn: Connection, secret: [u8; 16], io: RoomIo) {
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
        serve::handle_asset_stream(send, recv, AssetGate::Secret(secret), io).await;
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

    let admission = Admission {
        requested_id: Some(req_peer_id),
        name,
        known_features,
        last_seq,
        owner: false,
        persistent: false,
    };
    serve::serve_admitted(conn, send, recv, admission, io, AssetGate::Secret(secret)).await;
}

impl Drop for HostSession {
    fn drop(&mut self) {
        // Dropping the session is how a clean quit ends it, so this is the one place that waits
        // (for at most SESSION_END_GRACE) for the notice to reach the guests. An explicit stop
        // has already signalled, so the drop returns at once.
        self.end(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets;
    use crate::collab::protocol::{AssetReq, AssetResp};
    use crate::collab::serve::{answer_asset_request, room_access};
    use crate::scene::Document;
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use std::path::Path;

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
