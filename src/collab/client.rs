//! Guest-side embedded `iroh` QUIC client for Live Share.
use super::protocol::{
    AssetReq, AssetResp, ControlMsg, MAX_ASSET_BYTES, MAX_CONTROL_BYTES, STREAM_ASSET,
    STREAM_CONTROL, connection_transport, read_json, spawn_control_reader, store_validated_asset,
    write_json,
};
use super::{
    ALPN, AccessMode, CommittedOp, LINK_PAUSED, LinkTransport, OWNER_EDITING_OFFLINE,
    PROTOCOL_VERSION, PeerInfo, PersistentTicket, RoomAiJob, ShareTicket,
};
use crate::ai::SharedWake;
use crate::claims::ClaimState;
use crate::scene::{Document, Element, KNOWN_FEATURES};
use iroh::endpoint::Connection;
use iroh::{Endpoint, endpoint::presets};
use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex, RwLock, mpsc};
use std::time::{Duration, Instant};
use tokio::sync::mpsc as tokio_mpsc;

#[derive(Debug)]
pub enum ClientEvent {
    Connected {
        peer_id: String,
        color_index: usize,
        seq: u64,
        access: AccessMode,
        read_only_reason: Option<String>,
        snapshot: Option<Document>,
        catchup: Vec<CommittedOp>,
        peers: Vec<PeerInfo>,
        jobs: Vec<RoomAiJob>,
        transport: LinkTransport,
    },
    Reconnecting {
        reason: String,
    },
    Rejected {
        reason: String,
    },
    SessionEnded {
        reason: String,
    },
    OpCommit(CommittedOp),
    OpReject {
        op_id: String,
        reason: String,
    },
    AccessChanged(AccessMode),
    PeerJoined(PeerInfo),
    PeerLeft {
        peer_id: String,
    },
    PeerPresence {
        peer_id: String,
        cursor: Option<[f32; 2]>,
        selected: Vec<String>,
        editing_text: bool,
    },
    TransportChanged(LinkTransport),
    AiClaimState {
        job_id: String,
        state: ClaimState,
    },
    AiClaimRejected {
        job_id: String,
        reason: String,
    },
    RoomJobUpdate(RoomAiJob),
    RoomJobPreview {
        job_id: String,
        peer_id: String,
        elements: Vec<Element>,
        removed_ids: Vec<String>,
    },
    RoomJobSettled {
        job_id: String,
    },
    /// A fetched asset was written to the primary folder.
    AssetReady,
}

enum ClientCmd {
    Control(ControlMsg),
    SubmitWithAssets {
        assets: Vec<(String, Vec<u8>)>,
        msg: ControlMsg,
    },
    FetchAsset(String),
    Disconnect,
}

/// Where a guest connects and what it proves. A quick-share link carries `secret`; a persistent
/// link carries the link id and `secret32` (and `secret` is zeros, since the service admits the
/// connection by its `Hello`). `owner_proof` is set only by the owner's window.
#[derive(Clone, Debug)]
pub struct Dial {
    pub addr: iroh::EndpointAddr,
    pub secret: [u8; 16],
    pub link: Option<String>,
    pub secret32: Option<[u8; 32]>,
    pub owner_proof: Option<[u8; 32]>,
    pub persistent: bool,
}

impl Dial {
    fn quick(ticket: ShareTicket) -> Self {
        Self {
            addr: ticket.addr,
            secret: ticket.secret,
            link: None,
            secret32: None,
            owner_proof: None,
            persistent: false,
        }
    }

    /// A persistent link as the service serves it, dialled through its endpoint id.
    pub fn persistent(ticket: &PersistentTicket) -> Self {
        Self {
            addr: ticket.endpoint_addr(),
            secret: [0; 16],
            link: Some(ticket.link.clone()),
            secret32: Some(ticket.secret),
            owner_proof: None,
            persistent: true,
        }
    }
}

/// The reason a refused guest keeps trying: the link is paused, or the owner is editing offline.
fn is_retryable(reason: &str) -> bool {
    reason == LINK_PAUSED || reason == OWNER_EDITING_OFFLINE
}

/// What the person sees while a guest waits to try again.
fn retry_message(reason: &str) -> String {
    if reason == LINK_PAUSED {
        "Link paused — retrying…".into()
    } else {
        reason.to_owned()
    }
}

pub struct GuestSession {
    cmd_tx: tokio_mpsc::UnboundedSender<ClientCmd>,
    events_rx: mpsc::Receiver<ClientEvent>,
    /// Events that `wait_for_join` read ahead of `try_recv`, oldest first. They are handed out first.
    read_ahead: Mutex<VecDeque<ClientEvent>>,
    primary_asset_folder: Arc<RwLock<PathBuf>>,
    in_flight_assets: Arc<Mutex<HashSet<String>>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl GuestSession {
    pub fn connect(
        ticket: ShareTicket,
        name: String,
        primary_asset_folder: PathBuf,
        waker: SharedWake,
    ) -> Result<Self, String> {
        Self::connect_dial(Dial::quick(ticket), name, primary_asset_folder, waker)
    }

    /// Joins a persistent link. It keeps trying while the link is paused or the owner is offline.
    pub fn connect_persistent(
        ticket: &PersistentTicket,
        name: String,
        primary_asset_folder: PathBuf,
        waker: SharedWake,
    ) -> Result<Self, String> {
        Self::connect_dial(Dial::persistent(ticket), name, primary_asset_folder, waker)
    }

    pub fn connect_dial(
        dial: Dial,
        name: String,
        primary_asset_folder: PathBuf,
        waker: SharedWake,
    ) -> Result<Self, String> {
        let (cmd_tx, cmd_rx) = tokio_mpsc::unbounded_channel();
        let (events_tx, events_rx) = mpsc::channel();
        let primary_asset_folder = Arc::new(RwLock::new(primary_asset_folder));
        let in_flight_assets: Arc<Mutex<HashSet<String>>> = Arc::default();

        let thread = std::thread::Builder::new()
            .name("crtalo-collab-guest".into())
            .spawn({
                let primary_asset_folder = Arc::clone(&primary_asset_folder);
                let in_flight_assets = Arc::clone(&in_flight_assets);
                move || {
                    let runtime = match tokio::runtime::Builder::new_multi_thread()
                        .enable_all()
                        .worker_threads(2)
                        .build()
                    {
                        Ok(rt) => rt,
                        Err(e) => {
                            let _ = events_tx.send(ClientEvent::Rejected {
                                reason: format!("Collab runtime error: {e}"),
                            });
                            crate::ai::wake(&waker);
                            return;
                        }
                    };
                    runtime.block_on(run_guest(
                        dial,
                        name,
                        cmd_rx,
                        events_tx,
                        primary_asset_folder,
                        in_flight_assets,
                        waker,
                    ));
                }
            })
            .map_err(|e| format!("Cannot start Live Share client: {e}"))?;

        Ok(Self {
            cmd_tx,
            events_rx,
            read_ahead: Mutex::default(),
            primary_asset_folder,
            in_flight_assets,
            thread: Some(thread),
        })
    }

    pub fn try_recv(&self) -> Option<ClientEvent> {
        let ahead = self
            .read_ahead
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .pop_front();
        ahead.or_else(|| self.events_rx.try_recv().ok())
    }

    /// Waits up to `timeout` for the room to answer the join: `Ok` once it is `Connected`, `Err` with
    /// the reason when it is `Rejected` or the session ends first, and `Err` when nothing comes in time.
    /// Every event read on the way, including the answer, stays queued for `try_recv`, in order, so the
    /// window handles it exactly as if it had been read in its own frame.
    pub fn wait_for_join(&self, timeout: Duration) -> Result<(), String> {
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(format!(
                    "The room did not answer within {} s. Check the link, and that the Crtalo service is running.",
                    timeout.as_secs_f32()
                ));
            }
            let event = match self.events_rx.recv_timeout(remaining) {
                Ok(event) => event,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => {
                    return Err("The join ended before the room answered.".into());
                }
            };
            let verdict = match &event {
                ClientEvent::Connected { .. } => Some(Ok(())),
                ClientEvent::Rejected { reason } | ClientEvent::SessionEnded { reason } => {
                    Some(Err(reason.clone()))
                }
                _ => None,
            };
            self.read_ahead
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push_back(event);
            if let Some(verdict) = verdict {
                return verdict;
            }
        }
    }

    pub fn update_primary_asset_folder(&self, folder: PathBuf) {
        if let Ok(mut slot) = self.primary_asset_folder.write() {
            *slot = folder;
        }
    }

    pub fn send(&self, msg: ControlMsg) {
        let _ = self.cmd_tx.send(ClientCmd::Control(msg));
    }

    pub fn send_with_assets(&self, assets: Vec<(String, Vec<u8>)>, msg: ControlMsg) {
        if assets.is_empty() {
            self.send(msg);
        } else {
            let _ = self
                .cmd_tx
                .send(ClientCmd::SubmitWithAssets { assets, msg });
        }
    }

    pub fn fetch_asset(&self, name: String) {
        if let Ok(mut set) = self.in_flight_assets.lock()
            && !set.insert(name.clone())
        {
            return;
        }
        if self
            .cmd_tx
            .send(ClientCmd::FetchAsset(name.clone()))
            .is_err()
            && let Ok(mut set) = self.in_flight_assets.lock()
        {
            // The command never reached the session loop: unmark the asset or no later
            // retry could ever fetch it.
            set.remove(&name);
        }
    }

    pub fn disconnect(&mut self) {
        let _ = self.cmd_tx.send(ClientCmd::Disconnect);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for GuestSession {
    fn drop(&mut self) {
        self.disconnect();
    }
}

async fn run_guest(
    dial: Dial,
    name: String,
    mut cmd_rx: tokio_mpsc::UnboundedReceiver<ClientCmd>,
    events_tx: mpsc::Sender<ClientEvent>,
    primary_asset_folder: Arc<RwLock<PathBuf>>,
    in_flight_assets: Arc<Mutex<HashSet<String>>>,
    waker: SharedWake,
) {
    let endpoint = match Endpoint::bind(presets::N0).await {
        Ok(ep) => ep,
        Err(e) => {
            let _ = events_tx.send(ClientEvent::Rejected {
                reason: format!("Cannot bind P2P endpoint: {e}"),
            });
            crate::ai::wake(&waker);
            return;
        }
    };

    let mut peer_id = String::new();
    let mut last_seq: Option<u64> = None;
    let mut attempt: u32 = 0;

    'reconnect: loop {
        attempt += 1;
        let conn = match tokio::time::timeout(
            Duration::from_secs(12),
            endpoint.connect(dial.addr.clone(), ALPN),
        )
        .await
        {
            Ok(Ok(conn)) => conn,
            Ok(Err(e)) => {
                if attempt == 1 && !dial.persistent {
                    let _ = events_tx.send(ClientEvent::Rejected {
                        reason: format!("Cannot reach host: {e}"),
                    });
                    crate::ai::wake(&waker);
                    break;
                }
                let _ = events_tx.send(ClientEvent::Reconnecting {
                    reason: format!("Host unreachable ({e}) — retrying…"),
                });
                crate::ai::wake(&waker);
                if wait_or_disconnect(&mut cmd_rx, backoff(attempt)).await {
                    break;
                }
                continue;
            }
            Err(_) => {
                if attempt == 1 && !dial.persistent {
                    let _ = events_tx.send(ClientEvent::Rejected {
                        reason: "Timed out connecting to host".into(),
                    });
                    crate::ai::wake(&waker);
                    break;
                }
                let _ = events_tx.send(ClientEvent::Reconnecting {
                    reason: "Connection timed out — retrying…".into(),
                });
                crate::ai::wake(&waker);
                if wait_or_disconnect(&mut cmd_rx, backoff(attempt)).await {
                    break;
                }
                continue;
            }
        };

        let Ok((mut send, mut recv)) = conn.open_bi().await else {
            if attempt == 1 {
                let _ = events_tx.send(ClientEvent::Rejected {
                    reason: "Host closed the connection".into(),
                });
                crate::ai::wake(&waker);
                break;
            }
            if wait_or_disconnect(&mut cmd_rx, backoff(attempt)).await {
                break;
            }
            continue;
        };

        if send.write_all(&[STREAM_CONTROL]).await.is_err() {
            continue;
        }
        let hello = ControlMsg::Hello {
            protocol_ver: PROTOCOL_VERSION,
            secret: dial.secret,
            peer_id: peer_id.clone(),
            name: name.clone(),
            known_features: KNOWN_FEATURES.iter().map(|s| (*s).to_owned()).collect(),
            last_seq,
            link: dial.link.clone(),
            owner_proof: dial.owner_proof,
            secret32: dial.secret32,
        };
        if write_json(&mut send, &hello, MAX_CONTROL_BYTES)
            .await
            .is_err()
        {
            continue;
        }

        match read_json::<ControlMsg>(&mut recv, MAX_CONTROL_BYTES).await {
            Ok(ControlMsg::Welcome {
                peer_id: assigned_id,
                color_index,
                seq,
                access,
                read_only_reason,
                snapshot,
                catchup,
                peers,
                jobs,
                ..
            }) => {
                peer_id = assigned_id.clone();
                last_seq = Some(seq);
                attempt = 0;
                let transport = connection_transport(&conn);
                let _ = events_tx.send(ClientEvent::Connected {
                    peer_id: assigned_id,
                    color_index,
                    seq,
                    access,
                    read_only_reason,
                    snapshot,
                    catchup,
                    peers,
                    jobs,
                    transport,
                });
                crate::ai::wake(&waker);
            }
            Ok(ControlMsg::Rejected { reason }) if is_retryable(&reason) => {
                let _ = events_tx.send(ClientEvent::Reconnecting {
                    reason: retry_message(&reason),
                });
                crate::ai::wake(&waker);
                if wait_or_disconnect(&mut cmd_rx, backoff(attempt)).await {
                    break;
                }
                continue;
            }
            Ok(ControlMsg::Rejected { reason }) => {
                let _ = events_tx.send(ClientEvent::Rejected { reason });
                crate::ai::wake(&waker);
                break;
            }
            _ => {
                if attempt == 1 {
                    let _ = events_tx.send(ClientEvent::Rejected {
                        reason: "Handshake failed".into(),
                    });
                    crate::ai::wake(&waker);
                    break;
                }
                if wait_or_disconnect(&mut cmd_rx, backoff(attempt)).await {
                    break;
                }
                continue;
            }
        }

        let (internal_tx, mut internal_rx) = tokio_mpsc::unbounded_channel::<ControlMsg>();
        let mut last_transport = connection_transport(&conn);
        let mut tick = tokio::time::interval(Duration::from_secs(3));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let (mut inbound_rx, reader_task) = spawn_control_reader(recv);
        // Stops the reader however this connection's loop ends, including `break 'reconnect`.
        let _reader = AbortOnDrop(reader_task);

        let disconnected_reason: Option<String> = loop {
            tokio::select! {
                cmd = cmd_rx.recv() => {
                    match cmd {
                        None | Some(ClientCmd::Disconnect) => {
                            conn.close(0u32.into(), b"bye");
                            break 'reconnect;
                        }
                        Some(ClientCmd::Control(msg)) => {
                            if write_json(&mut send, &msg, MAX_CONTROL_BYTES).await.is_err() {
                                break Some("Connection lost".into());
                            }
                        }
                        Some(ClientCmd::SubmitWithAssets { assets, msg }) => {
                            let conn = conn.clone();
                            let secret = dial.secret;
                            let internal_tx = internal_tx.clone();
                            tokio::spawn(async move {
                                for (asset_name, bytes) in assets {
                                    let _ = upload_asset(&conn, secret, asset_name, bytes).await;
                                }
                                let _ = internal_tx.send(msg);
                            });
                        }
                        Some(ClientCmd::FetchAsset(asset_name)) => {
                            let conn = conn.clone();
                            let secret = dial.secret;
                            let folder = primary_asset_folder.read().map(|f| f.clone()).ok();
                            let events_tx = events_tx.clone();
                            let in_flight = Arc::clone(&in_flight_assets);
                            let waker = Arc::clone(&waker);
                            tokio::spawn(async move {
                                if let Some(folder) = folder
                                    && download_asset(&conn, secret, &folder, &asset_name)
                                        .await
                                        .is_ok()
                                {
                                    let _ = events_tx.send(ClientEvent::AssetReady);
                                    crate::ai::wake(&waker);
                                }
                                if let Ok(mut set) = in_flight.lock() {
                                    set.remove(&asset_name);
                                }
                            });
                        }
                    }
                }
                delayed = internal_rx.recv() => {
                    if let Some(msg) = delayed
                        && write_json(&mut send, &msg, MAX_CONTROL_BYTES).await.is_err()
                    {
                        break Some("Connection lost".into());
                    }
                }
                inbound = inbound_rx.recv() => {
                    let inbound = inbound.unwrap_or_else(|| Err("Stream closed".into()));
                    match inbound {
                        Ok(ControlMsg::Ping) => {
                            let _ = write_json(&mut send, &ControlMsg::Pong, MAX_CONTROL_BYTES).await;
                        }
                        Ok(ControlMsg::Pong) => {}
                        // A paused link is not over: the guest waits on its retry loop until it resumes.
                        Ok(ControlMsg::SessionEnded { reason }) if reason == LINK_PAUSED => {
                            break Some(reason);
                        }
                        Ok(ControlMsg::Kicked { reason }) | Ok(ControlMsg::SessionEnded { reason }) => {
                            let _ = events_tx.send(ClientEvent::SessionEnded { reason });
                            crate::ai::wake(&waker);
                            break 'reconnect;
                        }
                        Ok(msg) => {
                            if let ControlMsg::OpCommit(ref op) = msg {
                                last_seq = Some(op.seq);
                            }
                            if let Some(ev) = map_inbound(msg) {
                                let _ = events_tx.send(ev);
                                crate::ai::wake(&waker);
                            }
                        }
                        Err(_) => {
                            break Some("Disconnected from host".into());
                        }
                    }
                }
                _ = tick.tick() => {
                    let current = connection_transport(&conn);
                    if current != last_transport {
                        last_transport = current;
                        let _ = events_tx.send(ClientEvent::TransportChanged(current));
                        crate::ai::wake(&waker);
                    }
                }
            }
        };

        // A failed write can win the race against a session-end notice the reader has already
        // read (select! picks among ready branches at random), so read what is still queued
        // before treating the drop as a disconnect.
        let mut disconnected_reason = disconnected_reason;
        if disconnected_reason.is_some() {
            while let Ok(Some(queued)) =
                tokio::time::timeout(Duration::from_millis(500), inbound_rx.recv()).await
            {
                match queued {
                    Ok(ControlMsg::SessionEnded { reason }) if reason == LINK_PAUSED => {
                        disconnected_reason = Some(reason);
                        break;
                    }
                    Ok(ControlMsg::Kicked { reason }) | Ok(ControlMsg::SessionEnded { reason }) => {
                        let _ = events_tx.send(ClientEvent::SessionEnded { reason });
                        crate::ai::wake(&waker);
                        break 'reconnect;
                    }
                    Ok(msg) => {
                        if let ControlMsg::OpCommit(ref op) = msg {
                            last_seq = Some(op.seq);
                        }
                        if let Some(ev) = map_inbound(msg) {
                            let _ = events_tx.send(ev);
                            crate::ai::wake(&waker);
                        }
                    }
                    Err(_) => break,
                }
            }
        }

        if let Some(reason) = disconnected_reason {
            let _ = events_tx.send(ClientEvent::Reconnecting {
                reason: retry_message(&reason),
            });
            crate::ai::wake(&waker);
            if wait_or_disconnect(&mut cmd_rx, backoff(attempt)).await {
                break;
            }
        }
    }

    endpoint.close().await;
}

fn map_inbound(msg: ControlMsg) -> Option<ClientEvent> {
    Some(match msg {
        ControlMsg::OpCommit(op) => ClientEvent::OpCommit(op),
        ControlMsg::OpReject { op_id, reason } => ClientEvent::OpReject { op_id, reason },
        ControlMsg::AccessChanged { access } => ClientEvent::AccessChanged(access),
        ControlMsg::PeerJoined(peer) => ClientEvent::PeerJoined(peer),
        ControlMsg::PeerLeft { peer_id } => ClientEvent::PeerLeft { peer_id },
        ControlMsg::PeerPresence {
            peer_id,
            cursor,
            selected,
            editing_text,
        } => ClientEvent::PeerPresence {
            peer_id,
            cursor,
            selected,
            editing_text,
        },
        ControlMsg::AiClaimState { job_id, state } => ClientEvent::AiClaimState { job_id, state },
        ControlMsg::AiClaimRejected { job_id, reason } => {
            ClientEvent::AiClaimRejected { job_id, reason }
        }
        ControlMsg::RoomJobUpdate(job) => ClientEvent::RoomJobUpdate(job),
        ControlMsg::RoomJobPreview {
            job_id,
            peer_id,
            elements,
            removed_ids,
        } => ClientEvent::RoomJobPreview {
            job_id,
            peer_id,
            elements,
            removed_ids,
        },
        ControlMsg::RoomJobSettled { job_id, .. } => ClientEvent::RoomJobSettled { job_id },
        _ => return None,
    })
}

async fn upload_asset(
    conn: &Connection,
    secret: [u8; 16],
    name: String,
    bytes: Vec<u8>,
) -> Result<(), String> {
    let (mut send, mut recv) = conn
        .open_bi()
        .await
        .map_err(|e| format!("Asset stream failed: {e}"))?;
    send.write_all(&[STREAM_ASSET])
        .await
        .map_err(|e| format!("Asset stream header failed: {e}"))?;
    write_json(
        &mut send,
        &AssetReq::Put {
            secret,
            name,
            bytes,
        },
        MAX_ASSET_BYTES,
    )
    .await?;
    send.finish().map_err(|e| e.to_string())?;
    match read_json::<AssetResp>(&mut recv, MAX_ASSET_BYTES).await? {
        AssetResp::Ok => Ok(()),
        AssetResp::Error(e) => Err(e),
        AssetResp::Data(_) => Err("Unexpected asset response".into()),
    }
}

async fn download_asset(
    conn: &Connection,
    secret: [u8; 16],
    folder: &std::path::Path,
    name: &str,
) -> Result<(), String> {
    let (mut send, mut recv) = conn
        .open_bi()
        .await
        .map_err(|e| format!("Asset stream failed: {e}"))?;
    send.write_all(&[STREAM_ASSET])
        .await
        .map_err(|e| format!("Asset stream header failed: {e}"))?;
    write_json(
        &mut send,
        &AssetReq::Get {
            secret,
            name: name.to_owned(),
        },
        MAX_ASSET_BYTES,
    )
    .await?;
    send.finish().map_err(|e| e.to_string())?;
    match read_json::<AssetResp>(&mut recv, MAX_ASSET_BYTES).await? {
        AssetResp::Data(bytes) => store_validated_asset(folder, name, &bytes),
        AssetResp::Error(e) => Err(e),
        AssetResp::Ok => Err("Unexpected asset response".into()),
    }
}

/// Aborts a spawned task when dropped.
struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn backoff(attempt: u32) -> Duration {
    let secs = (1u64 << attempt.min(3)).min(5);
    Duration::from_secs(secs)
}

async fn wait_or_disconnect(
    cmd_rx: &mut tokio_mpsc::UnboundedReceiver<ClientCmd>,
    delay: Duration,
) -> bool {
    let sleep = tokio::time::sleep(delay);
    tokio::pin!(sleep);
    loop {
        tokio::select! {
            _ = &mut sleep => return false,
            cmd = cmd_rx.recv() => {
                if matches!(cmd, None | Some(ClientCmd::Disconnect)) {
                    return true;
                }
            }
        }
    }
}

#[cfg(test)]
impl GuestSession {
    /// A session with no network behind it, for window tests. It never answers, and nothing is read.
    pub(crate) fn detached() -> Self {
        let (cmd_tx, _cmd_rx) = tokio_mpsc::unbounded_channel();
        let (_events_tx, events_rx) = mpsc::channel();
        Self {
            cmd_tx,
            events_rx,
            read_ahead: Mutex::default(),
            primary_asset_folder: Arc::new(RwLock::new(PathBuf::new())),
            in_flight_assets: Arc::default(),
            thread: None,
        }
    }

    /// A detached session plus the sender for its event channel, so window tests can
    /// drive ClientEvents through the real poll without a network.
    pub(crate) fn detached_with_events() -> (Self, mpsc::Sender<ClientEvent>) {
        let (cmd_tx, _cmd_rx) = tokio_mpsc::unbounded_channel();
        let (events_tx, events_rx) = mpsc::channel();
        (
            Self {
                cmd_tx,
                events_rx,
                read_ahead: Mutex::default(),
                primary_asset_folder: Arc::new(RwLock::new(PathBuf::new())),
                in_flight_assets: Arc::default(),
                thread: None,
            },
            events_tx,
        )
    }
}

#[cfg(test)]
mod join_tests {
    use super::*;

    /// A session with no network behind it: the test sends the events itself.
    fn session() -> (GuestSession, mpsc::Sender<ClientEvent>) {
        let (cmd_tx, _cmd_rx) = tokio_mpsc::unbounded_channel();
        let (events_tx, events_rx) = mpsc::channel();
        let guest = GuestSession {
            cmd_tx,
            events_rx,
            read_ahead: Mutex::default(),
            primary_asset_folder: Arc::new(RwLock::new(PathBuf::new())),
            in_flight_assets: Arc::default(),
            thread: None,
        };
        (guest, events_tx)
    }

    fn connected() -> ClientEvent {
        ClientEvent::Connected {
            peer_id: "peer".into(),
            color_index: 0,
            seq: 0,
            access: AccessMode::ReadWrite,
            read_only_reason: None,
            snapshot: None,
            catchup: Vec::new(),
            peers: Vec::new(),
            jobs: Vec::new(),
            transport: LinkTransport::Connecting,
        }
    }

    #[test]
    fn a_connected_answer_ends_the_wait_and_every_event_read_on_the_way_is_kept_in_order() {
        let (guest, events) = session();
        events
            .send(ClientEvent::Reconnecting {
                reason: "first try".into(),
            })
            .unwrap();
        events.send(connected()).unwrap();
        assert_eq!(guest.wait_for_join(Duration::from_secs(5)), Ok(()));
        assert!(matches!(
            guest.try_recv(),
            Some(ClientEvent::Reconnecting { .. })
        ));
        assert!(matches!(
            guest.try_recv(),
            Some(ClientEvent::Connected { .. })
        ));
        assert!(guest.try_recv().is_none());
    }

    #[test]
    fn a_rejection_ends_the_wait_with_its_reason_and_the_window_still_receives_it() {
        let (guest, events) = session();
        events
            .send(ClientEvent::Rejected {
                reason: "Wrong link".into(),
            })
            .unwrap();
        assert_eq!(
            guest.wait_for_join(Duration::from_secs(5)),
            Err("Wrong link".into())
        );
        assert!(matches!(
            guest.try_recv(),
            Some(ClientEvent::Rejected { .. })
        ));
    }

    #[test]
    fn silence_past_the_limit_is_a_clear_error_that_names_the_wait() {
        let (guest, _events) = session();
        let error = guest.wait_for_join(Duration::from_millis(30)).unwrap_err();
        assert!(error.contains("did not answer within 0.03 s"), "{error}");
    }

    #[test]
    fn a_fetch_that_never_reaches_the_session_loop_is_not_stuck_in_flight() {
        // session()'s command receiver is already dropped, so every send fails: the asset
        // must not stay marked in flight, or no later retry could ever fetch it.
        let (guest, _events) = session();
        guest.fetch_asset("asset-a".into());
        assert!(guest.in_flight_assets.lock().unwrap().is_empty());
        guest.fetch_asset("asset-a".into());
        assert!(guest.in_flight_assets.lock().unwrap().is_empty());
    }

    #[test]
    fn a_session_that_closes_before_answering_says_so() {
        let (guest, events) = session();
        drop(events);
        assert_eq!(
            guest.wait_for_join(Duration::from_secs(5)).unwrap_err(),
            "The join ended before the room answered."
        );
    }
}
