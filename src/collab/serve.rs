//! The connection half of a Live Share room: what happens once a guest's `Hello` is accepted.
//!
//! Quick share (`host.rs`, a window's room) and persistent links (`service_host.rs`, the service's
//! rooms) both admit guests here. Each connection reads on a task of its own (QUIC `read_exact` is
//! not cancel-safe under `select!`), a resent edit is acknowledged by the normal commit path, and a
//! late-closing connection removes only the sender it registered, so a newer connection of the same
//! peer keeps its place.
use super::host::HostEvent;
use super::protocol::{
    AssetReq, AssetResp, ControlMsg, MAX_ASSET_BYTES, MAX_CONTROL_BYTES, STREAM_ASSET,
    connection_transport, read_json, spawn_control_reader, store_validated_asset, write_json,
};
use super::room::{DisconnectOutcome, HostRoom};
use super::{AccessMode, HOST_PEER_ID, OWNER_EDITING_OFFLINE, RemoteJobStatus, RoomAiJob};
use crate::ai::{SharedWake, wake};
use crate::assets;
use crate::claims::ClaimState;
use crate::scene::KNOWN_FEATURES;
use iroh::endpoint::{Connection, RecvStream, SendStream};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock, mpsc};
use std::time::Duration;
use tokio::sync::mpsc as tokio_mpsc;

/// Each connected peer's outbound channel. The map is what "connected" means in a room.
pub type Peers = Arc<Mutex<HashMap<String, tokio_mpsc::UnboundedSender<ControlMsg>>>>;

/// How long a host waits for a session-end notice to reach each guest when Crtalo quits: the quit
/// waits for it, so it stays short.
pub const SESSION_END_GRACE: Duration = Duration::from_secs(2);
/// How long a host waits for the notice after Stop sharing. Nothing waits for it on the UI thread,
/// so it allows a loaded machine time for the guest to read the notice and close.
pub const SESSION_END_STOP_GRACE: Duration = Duration::from_secs(6);

/// Persistence-backed room policy, for persistent-link rooms only. The owner's window
/// sends `SetAccess` over the room connection just like the owner API does not; routing
/// both through the same `set_access` (store first — epoch bumps and credential rotation
/// included — then room change and broadcast) means a window-driven downgrade/re-enable
/// has exactly the API's semantics, in memory and on disk, across restarts.
///
/// Called with no room/peers lock held. Implementations must persist first and fail
/// without having changed the room: the caller fails closed on `Err` (room unchanged,
/// requester told the current access).
pub trait RoomPolicy: Send + Sync {
    fn set_access(&self, access: AccessMode) -> Result<(), String>;
}

/// Everything a room's connections share: the room, who is connected, the picture folders and
/// where events go. Cloning it clones handles, not the room.
#[derive(Clone)]
pub struct RoomIo {
    pub room: Arc<Mutex<HostRoom>>,
    pub peers: Peers,
    pub asset_folders: Arc<RwLock<Vec<PathBuf>>>,
    pub primary_asset_folder: Arc<RwLock<PathBuf>>,
    pub events: mpsc::Sender<HostEvent>,
    pub waker: SharedWake,
    /// Set when a persistent room is ending or unloading. Nobody is admitted to a closing room.
    pub closing: Arc<AtomicBool>,
    /// Persistent policy hook (service rooms), or `None` for a window's quick room, where
    /// `SetAccess` simply changes the room in memory.
    pub policy: Option<Arc<dyn RoomPolicy>>,
}

/// What the handshake established about a guest, before the room admits it.
pub struct Admission {
    /// The peer id the guest asks for on a reconnect. Empty or absent means a new id.
    pub requested_id: Option<String>,
    pub name: String,
    pub known_features: Vec<String>,
    pub last_seq: Option<u64>,
    /// The guest proved it owns the room (a persistent link's owner).
    pub owner: bool,
    /// The room is a persistent link, reported in `Welcome`.
    pub persistent: bool,
}

/// How a connection's picture requests are checked. A quick-share room checks the link secret on
/// every request. A persistent room's connection was admitted by its `Hello`, so its requests need
/// no second secret.
#[derive(Clone, Copy, Debug)]
pub enum AssetGate {
    Secret([u8; 16]),
    Admitted,
}

/// Shown to a guest who asks to add a picture to a view-only room.
const VIEW_ONLY_ASSET_MESSAGE: &str = "This room is view only: ask the host for edit access.";

/// Serves an admitted guest until it leaves: sends `Welcome`, relays ops, presence and AI jobs,
/// and removes the peer when its connection ends.
pub async fn serve_admitted(
    conn: Connection,
    mut send: SendStream,
    recv: RecvStream,
    admission: Admission,
    io: RoomIo,
    gate: AssetGate,
) {
    let room = &io.room;
    let peers_tx = &io.peers;
    let events_tx = &io.events;
    let waker = &io.waker;

    let transport = connection_transport(&conn);
    let (peer, welcome, all_peers) = {
        let Ok(mut r) = room.lock() else {
            return;
        };
        let requested = admission.requested_id.clone().filter(|id| !id.is_empty());
        let peer = r.register_peer(requested, admission.name.clone(), transport);
        if admission.owner {
            r.owners.insert(peer.id.clone());
        }
        let (snapshot, catchup) = r.catchup_since(admission.last_seq);
        let guest_knows: HashSet<&str> = admission
            .known_features
            .iter()
            .map(String::as_str)
            .collect();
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
            persistent: admission.persistent,
            owner: admission.owner,
        };
        let all_peers = r.peers.clone();
        (peer, welcome, all_peers)
    };

    let (out_tx, mut out_rx) = tokio_mpsc::unbounded_channel::<ControlMsg>();
    // A guest that reconnects reuses its peer id, so the map can already hold the new
    // connection's sender when this one ends; cleanup only removes the sender it registered.
    let own_tx = out_tx.downgrade();
    // Checking the closing flag and registering the sender share the peers lock. A room that ends
    // while this guest is admitted either refuses it here, or ends it once it is registered.
    let registered = match peers_tx.lock() {
        Ok(mut map) if !io.closing.load(Ordering::SeqCst) => {
            // Notify existing peers of the newcomer and register this peer's sender.
            for (id, tx) in map.iter() {
                if id != &peer.id {
                    let _ = tx.send(ControlMsg::PeerJoined(peer.clone()));
                }
            }
            map.insert(peer.id.clone(), out_tx);
            true
        }
        _ => false,
    };
    if !registered {
        leave(&io, &peer.id, &own_tx);
        let _ = write_json(
            &mut send,
            &ControlMsg::Rejected {
                reason: OWNER_EDITING_OFFLINE.into(),
            },
            MAX_CONTROL_BYTES,
        )
        .await;
        let _ = send.finish();
        return;
    }
    if write_json(&mut send, &welcome, MAX_CONTROL_BYTES)
        .await
        .is_err()
    {
        leave(&io, &peer.id, &own_tx);
        return;
    }
    let _ = events_tx.send(HostEvent::PeersChanged(all_peers));
    wake(waker);

    // Concurrent acceptor for the asset streams on this same QUIC connection.
    let asset_conn = conn.clone();
    let asset_task = tokio::spawn({
        let io = io.clone();
        async move {
            while let Ok((s, mut r)) = asset_conn.accept_bi().await {
                let mut b = [0u8; 1];
                if r.read_exact(&mut b).await.is_err() || b[0] != STREAM_ASSET {
                    continue;
                }
                tokio::spawn(handle_asset_stream(s, r, gate, io.clone()));
            }
        }
    });

    let mut path_tick = tokio::time::interval(Duration::from_secs(3));
    path_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let (mut inbound_rx, reader_task) = spawn_control_reader(recv);
    // Set when the host ended the connection with a closing message.
    let mut ended_by_host = false;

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
                    ended_by_host = true;
                    break;
                }
            }
            inbound = inbound_rx.recv() => {
                let Some(Ok(msg)) = inbound else {
                    break;
                };
                handle_peer_message(&peer.id, msg, &io);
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
                    broadcast_map(peers_tx, &ControlMsg::PeerJoined(updated_peer), None);
                    let _ = events_tx.send(HostEvent::PeersChanged(peers));
                    wake(waker);
                }
                if let Ok(map) = peers_tx.lock()
                    && let Some(tx) = map.get(&peer.id)
                {
                    let _ = tx.send(ControlMsg::Ping);
                }
            }
        }
    }

    // The closing message is only delivered if the connection stays open until the guest has read
    // it, so wait for the guest to close (or a limit) BEFORE leaving: a host that is stopping closes
    // its endpoint as soon as no peer is left in the map, which would cut the message off. The
    // reader keeps running meanwhile, so the guest's own writes (presence, pongs) do not fail and
    // make it see a lost connection before it reads the notice.
    if ended_by_host {
        let _ = tokio::time::timeout(SESSION_END_STOP_GRACE, conn.closed()).await;
    }
    asset_task.abort();
    reader_task.abort();
    leave(&io, &peer.id, &own_tx);
}

/// Forgets a peer whose connection has ended. Only the sender this connection registered is removed,
/// so a newer connection of the same peer keeps its place. The room is told only if the peer left.
pub(crate) fn leave(
    io: &RoomIo,
    peer_id: &str,
    own_tx: &tokio_mpsc::WeakUnboundedSender<ControlMsg>,
) {
    let removed = {
        let was_current = io.peers.lock().is_ok_and(|mut map| {
            let current = map
                .get(peer_id)
                .is_some_and(|tx| own_tx.upgrade().is_some_and(|own| own.same_channel(tx)));
            if current {
                map.remove(peer_id);
            }
            current
        });
        // A newer connection for this peer is live: it keeps the peer, its jobs and claims.
        was_current
            .then(|| {
                io.room.lock().ok().and_then(|mut r| {
                    let outcome = r.disconnect_peer(peer_id);
                    if outcome.is_some() {
                        r.owners.remove(peer_id);
                    }
                    outcome
                })
            })
            .flatten()
    };
    if let Some(outcome) = removed {
        notify_peer_disconnected(outcome, io);
    }
}

/// Changes the room's access and tells everyone connected.
pub fn set_room_access(io: &RoomIo, access: AccessMode) {
    if let Ok(mut room) = io.room.lock() {
        if room.access == access {
            return;
        }
        room.access = access;
    }
    broadcast_map(&io.peers, &ControlMsg::AccessChanged { access }, None);
}

/// Removes a connected peer. The peer gets `Kicked` with `reason`; the room forgets it.
pub fn kick_peer(io: &RoomIo, peer_id: &str, reason: &str) {
    if peer_id == HOST_PEER_ID {
        return;
    }
    if let Ok(map) = io.peers.lock()
        && let Some(tx) = map.get(peer_id)
    {
        let _ = tx.send(ControlMsg::Kicked {
            reason: reason.into(),
        });
    }
    let outcome = io.room.lock().ok().and_then(|mut r| {
        r.owners.remove(peer_id);
        r.disconnect_peer(peer_id)
    });
    if let Some(outcome) = outcome {
        if let Ok(mut map) = io.peers.lock() {
            map.remove(peer_id);
        }
        notify_peer_disconnected(outcome, io);
    }
}

/// Asks a peer whether it is still a registered owner, so a control message from a guest is refused.
fn is_owner(io: &RoomIo, peer_id: &str) -> bool {
    io.room
        .lock()
        .map(|r| r.owners.contains(peer_id))
        .unwrap_or(false)
}

/// Reads and answers one peer's relay messages until the peer leaves.
pub(crate) fn handle_peer_message(peer_id: &str, msg: ControlMsg, io: &RoomIo) {
    let room = &io.room;
    let peers_tx = &io.peers;
    let events_tx = &io.events;
    let waker = &io.waker;
    match msg {
        ControlMsg::OpSubmit {
            op_id,
            base_seq: _,
            delta,
        } => {
            // A guest that reconnected resends an edit it never saw confirmed. Answer with the
            // commit it already has, to that guest only, instead of applying the edit twice.
            let known = room
                .lock()
                .ok()
                .and_then(|r| r.committed_op(peer_id, &op_id));
            if let Some(op) = known {
                send_to_peer(peers_tx, peer_id, ControlMsg::OpCommit(op));
                return;
            }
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
            // A duplicate sample (a legacy guest's stationary cursor) changes nothing:
            // neither the broadcast nor the peer-list event goes out.
            let peers = if let Ok(mut r) = room.lock() {
                r.update_presence(peer_id, cursor, selected.clone(), editing_text)
                    .then(|| r.peers.clone())
            } else {
                None
            };
            if let Some(peers) = peers {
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
                let _ = events_tx.send(HostEvent::PeersChanged(peers));
                wake(waker);
            }
        }
        ControlMsg::SetAccess { access } => {
            if is_owner(io, peer_id) {
                // No room/peers lock is held here (`is_owner` dropped it), so the policy
                // callback may take the store and room locks in its own order.
                match &io.policy {
                    Some(policy) => match policy.set_access(access) {
                        // The policy implementation already changed the room and broadcast
                        // the new access to everyone (including the requester).
                        Ok(()) => {}
                        // Fail closed: nothing was persisted or changed; tell the
                        // requester the access that still stands so its UI reconciles.
                        Err(e) => {
                            eprintln!("Crtalo: owner SetAccess was not persisted: {e}");
                            send_to_peer(
                                peers_tx,
                                peer_id,
                                ControlMsg::AccessChanged {
                                    access: room_access(room),
                                },
                            );
                        }
                    },
                    None => set_room_access(io, access),
                }
            }
        }
        ControlMsg::Kick { peer_id: target } => {
            if is_owner(io, peer_id) && target != peer_id {
                kick_peer(io, &target, "Removed by the owner");
            }
        }
        ControlMsg::AiClaimRequest {
            job_id,
            mode,
            label,
            area,
            merge,
        } => {
            let res = room
                .lock()
                .map_err(|_| "Room unavailable".to_owned())
                .and_then(|mut r| {
                    let job = r.request_claim(peer_id, job_id.clone(), mode, label, area, merge)?;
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

/// The room's access as it is now, read when a request arrives, so a switch to view only applies to
/// the next request. A room that cannot be read is treated as view only.
pub fn room_access(room: &Mutex<HostRoom>) -> AccessMode {
    room.lock()
        .map(|r| r.access)
        .unwrap_or(AccessMode::ReadOnly)
}

/// Answers one picture request that is already admitted by its gate.
pub fn answer_gated(
    req: AssetReq,
    gate: AssetGate,
    access: AccessMode,
    folders: &[PathBuf],
    primary: Option<&Path>,
) -> AssetResp {
    let allowed = |given: &[u8; 16]| match gate {
        AssetGate::Admitted => true,
        AssetGate::Secret(secret) => super::links::secrets_match(given, &secret),
    };
    match req {
        AssetReq::Get {
            secret: given,
            name,
        } => {
            if !allowed(&given) {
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
            if !allowed(&given) {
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

/// Answers one asset request with a link secret, as a quick-share room checks it.
#[cfg(test)]
pub fn answer_asset_request(
    req: AssetReq,
    secret: [u8; 16],
    access: AccessMode,
    folders: &[PathBuf],
    primary: Option<&Path>,
) -> AssetResp {
    answer_gated(req, AssetGate::Secret(secret), access, folders, primary)
}

/// Answers one picture request on its own stream.
pub async fn handle_asset_stream(
    mut send: SendStream,
    mut recv: RecvStream,
    gate: AssetGate,
    io: RoomIo,
) {
    let resp = match read_json::<AssetReq>(&mut recv, MAX_ASSET_BYTES).await {
        Ok(req) => {
            let access = room_access(&io.room);
            let folders = io
                .asset_folders
                .read()
                .map(|f| f.clone())
                .unwrap_or_default();
            let primary = io.primary_asset_folder.read().map(|f| f.clone()).ok();
            answer_gated(req, gate, access, &folders, primary.as_deref())
        }
        Err(e) => AssetResp::Error(e),
    };
    if matches!(resp, AssetResp::Ok) {
        let _ = io.events.send(HostEvent::AssetStored);
        wake(&io.waker);
    }
    let _ = write_json(&mut send, &resp, MAX_ASSET_BYTES).await;
    let _ = send.finish();
}

pub fn broadcast_promoted(peers_tx: &Peers, promoted: &[RoomAiJob]) {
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

fn notify_peer_disconnected(outcome: DisconnectOutcome, io: &RoomIo) {
    broadcast_map(
        &io.peers,
        &ControlMsg::PeerLeft {
            peer_id: outcome.peer.id,
        },
        None,
    );
    for job_id in outcome.settled_jobs {
        broadcast_map(
            &io.peers,
            &ControlMsg::RoomJobSettled {
                job_id,
                status: RemoteJobStatus::Failed,
            },
            None,
        );
    }
    broadcast_promoted(&io.peers, &outcome.promoted_jobs);
    if let Ok(r) = io.room.lock() {
        let _ = io.events.send(HostEvent::PeersChanged(r.peers.clone()));
        let _ = io.events.send(HostEvent::RoomJobsChanged(r.active_jobs()));
    }
    wake(&io.waker);
}

pub fn broadcast_map(peers_tx: &Peers, msg: &ControlMsg, exclude: Option<&str>) {
    if let Ok(map) = peers_tx.lock() {
        for (id, tx) in map.iter() {
            if exclude != Some(id.as_str()) {
                let _ = tx.send(msg.clone());
            }
        }
    }
}

pub fn send_to_peer(peers_tx: &Peers, peer_id: &str, msg: ControlMsg) {
    if let Ok(map) = peers_tx.lock()
        && let Some(tx) = map.get(peer_id)
    {
        let _ = tx.send(msg);
    }
}
