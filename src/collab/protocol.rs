//! Wire framing and protocol messages for Live Share over iroh QUIC streams.
use super::{AccessMode, CommittedOp, PeerInfo, RemoteJobStatus, RoomAiJob, SyncDelta, is_false};
use crate::ai::Mode as AiMode;
use crate::assets;
use crate::claims::{Area, ClaimState};
use crate::scene::{Document, Element, valid_asset};
use iroh::endpoint::{Connection, RecvStream, SendStream};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Stream type byte sent at the start of every QUIC bidirectional stream.
pub const STREAM_CONTROL: u8 = 0x01;
pub const STREAM_ASSET: u8 = 0x02;

/// Maximum JSON control message size (24 MiB, matching the local MCP endpoint).
pub const MAX_CONTROL_BYTES: usize = 24 * 1024 * 1024;
/// Maximum asset frame size (32 MiB image + small envelope).
pub const MAX_ASSET_BYTES: usize = (crate::assets::MAX_BYTES as usize) + 64 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ControlMsg {
    /// Sent first by the joining guest on the control stream.
    Hello {
        protocol_ver: u32,
        secret: [u8; 16],
        peer_id: String,
        name: String,
        known_features: Vec<String>,
        last_seq: Option<u64>,
        /// The persistent link this guest joins. Quick share and older guests leave it out.
        #[serde(default)]
        link: Option<String>,
        /// Proves the sender owns a persistent link (the owner's window). Guests leave it out.
        #[serde(default)]
        owner_proof: Option<[u8; 32]>,
        /// The 32-byte secret of a persistent link (ticket version 2). `secret` stays for quick share.
        #[serde(default)]
        secret32: Option<[u8; 32]>,
    },
    /// Host accepts the guest and sends either catch-up ops or a full document snapshot.
    Welcome {
        peer_id: String,
        color_index: usize,
        seq: u64,
        access: AccessMode,
        read_only_reason: Option<String>,
        snapshot: Option<Document>,
        catchup: Vec<CommittedOp>,
        peers: Vec<PeerInfo>,
        jobs: Vec<RoomAiJob>,
        /// The room is a persistent link served by the Crtalo service.
        #[serde(default)]
        persistent: bool,
        /// This guest proved it owns the persistent link (it may change access and kick).
        #[serde(default)]
        owner: bool,
    },
    /// Host rejects the handshake (wrong secret, protocol mismatch, etc.).
    Rejected {
        reason: String,
    },

    /// Guest submits a local edit delta against `base_seq`.
    OpSubmit {
        op_id: String,
        base_seq: u64,
        delta: SyncDelta,
    },
    /// Host broadcasts an accepted commit (to every guest, including the author).
    OpCommit(CommittedOp),
    /// Host rejects a guest's op (e.g. view-only session, AI claim conflict, invalid scene).
    OpReject {
        op_id: String,
        reason: String,
    },

    /// Host changed the room's edit policy.
    AccessChanged {
        access: AccessMode,
    },
    /// A peer joined or updated metadata.
    PeerJoined(PeerInfo),
    /// A peer left or was kicked.
    PeerLeft {
        peer_id: String,
    },
    /// Ephemeral pointer, selection and inline-text indicator.
    PeerPresence {
        peer_id: String,
        cursor: Option<[f32; 2]>,
        selected: Vec<String>,
        editing_text: bool,
    },

    /// Guest asks the room's Claims arbiter to reserve an area for a long-running AI job.
    AiClaimRequest {
        job_id: String,
        mode: AiMode,
        label: String,
        area: Area,
        /// A merge review's claim (see `RoomAiJob.merge`). Older hosts ignore it.
        #[serde(default, skip_serializing_if = "is_false")]
        merge: bool,
    },
    /// Host tells the requesting guest whether its AI job is Running or Queued (or later promoted).
    AiClaimState {
        job_id: String,
        state: ClaimState,
    },
    /// Host rejected the AI claim request (e.g. view-only).
    AiClaimRejected {
        job_id: String,
        reason: String,
    },
    /// Guest streams throttled AI preview strokes to the room while its AI job is running.
    AiJobPreview {
        job_id: String,
        elements: Vec<Element>,
        removed_ids: Vec<String>,
    },
    /// Guest finishes (or fails) its AI job and optionally commits a rebased delta.
    AiJobFinish {
        job_id: String,
        base_seq: u64,
        delta: Option<SyncDelta>,
        ok: bool,
        message: Option<String>,
    },
    /// Guest cancels or stops its AI job.
    AiJobCancel {
        job_id: String,
    },

    /// Host broadcasts any AI job's creation/promotion/state change across the room.
    RoomJobUpdate(RoomAiJob),
    /// Host fans out live AI preview elements across the room.
    RoomJobPreview {
        job_id: String,
        peer_id: String,
        elements: Vec<Element>,
        removed_ids: Vec<String>,
    },
    /// Host broadcasts that an AI job finished, failed or was stopped.
    RoomJobSettled {
        job_id: String,
        status: RemoteJobStatus,
    },

    /// The owner changes the room's access. The host ignores it from anyone else.
    SetAccess {
        access: AccessMode,
    },
    /// The owner removes a guest. The host ignores it from anyone else.
    Kick {
        peer_id: String,
    },

    /// Host kicked this guest.
    Kicked {
        reason: String,
    },
    /// Host stopped sharing.
    SessionEnded {
        reason: String,
    },

    Ping,
    Pong,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum AssetReq {
    Get {
        secret: [u8; 16],
        name: String,
    },
    Put {
        secret: [u8; 16],
        name: String,
        bytes: Vec<u8>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum AssetResp {
    Ok,
    Data(Vec<u8>),
    Error(String),
}

/// Writes one length-prefixed JSON message onto a QUIC send stream.
pub async fn write_json<T: Serialize>(
    send: &mut SendStream,
    value: &T,
    max_bytes: usize,
) -> Result<(), String> {
    let payload = serde_json::to_vec(value).map_err(|e| format!("Encode error: {e}"))?;
    write_frame(send, &payload, max_bytes).await
}

/// Reads one length-prefixed JSON message from a QUIC receive stream.
pub async fn read_json<T: for<'de> Deserialize<'de>>(
    recv: &mut RecvStream,
    max_bytes: usize,
) -> Result<T, String> {
    let payload = read_frame(recv, max_bytes).await?;
    serde_json::from_slice(&payload).map_err(|e| format!("Decode error: {e}"))
}

async fn write_frame(
    send: &mut SendStream,
    payload: &[u8],
    max_bytes: usize,
) -> Result<(), String> {
    if payload.len() > max_bytes {
        return Err(format!("Frame exceeds {max_bytes} byte limit"));
    }
    let len = (payload.len() as u32).to_be_bytes();
    send.write_all(&len)
        .await
        .map_err(|e| format!("Stream write failed: {e}"))?;
    send.write_all(payload)
        .await
        .map_err(|e| format!("Stream write failed: {e}"))?;
    Ok(())
}

async fn read_frame(recv: &mut RecvStream, max_bytes: usize) -> Result<Vec<u8>, String> {
    let mut len_buf = [0u8; 4];
    recv.read_exact(&mut len_buf)
        .await
        .map_err(|e| format!("Stream closed: {e}"))?;
    let len = u32::from_be_bytes(len_buf) as usize;
    if len > max_bytes {
        return Err(format!("Incoming frame ({len} bytes) exceeds limit"));
    }
    let mut buf = vec![0u8; len];
    recv.read_exact(&mut buf)
        .await
        .map_err(|e| format!("Stream read failed: {e}"))?;
    Ok(buf)
}

/// Reads control messages from `recv` on a task of its own and hands each one over a channel.
///
/// `read_exact` on a QUIC stream is not cancel-safe: a `select!` that drops a half-finished read
/// to send something loses the bytes already read, and the next read starts in the middle of a
/// frame. Large frames (a long stroke) arrive in many packets, so a busy link (cursors moving)
/// cut them every time. Receiving from the channel is cancel-safe. The channel yields one `Err`
/// and closes when the stream ends; abort the returned task to stop reading early.
pub fn spawn_control_reader(
    mut recv: RecvStream,
) -> (
    tokio::sync::mpsc::UnboundedReceiver<Result<ControlMsg, String>>,
    tokio::task::JoinHandle<()>,
) {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let task = tokio::spawn(async move {
        loop {
            let msg = read_json::<ControlMsg>(&mut recv, MAX_CONTROL_BYTES).await;
            let failed = msg.is_err();
            if tx.send(msg).is_err() || failed {
                break;
            }
        }
    });
    (rx, task)
}

/// Reports whether a QUIC connection is currently routed directly over IP or through a relay.
pub fn connection_transport(conn: &Connection) -> super::LinkTransport {
    let paths = conn.paths();
    if let Some(selected) = paths.iter().find(|p| p.is_selected()) {
        if selected.is_ip() {
            return super::LinkTransport::DirectP2p;
        }
        if selected.is_relay() {
            return super::LinkTransport::Relayed;
        }
    }
    if paths.iter().any(|p| p.is_ip()) {
        super::LinkTransport::DirectP2p
    } else if paths.iter().any(|p| p.is_relay()) {
        super::LinkTransport::Relayed
    } else {
        super::LinkTransport::Connecting
    }
}

/// Verifies `name` is a valid content-addressed asset matching `bytes` and stores it in `folder`.
pub fn store_validated_asset(folder: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    if !valid_asset(name) {
        return Err("Invalid asset name".into());
    }
    if !assets::matches_name(name, bytes) {
        return Err("Asset bytes do not match content hash".into());
    }
    assets::sniff(bytes)?;
    assets::keep_embedded(folder, name, bytes)
}

#[cfg(test)]
mod tests {
    use super::ControlMsg;

    fn hello_json(extra: serde_json::Value) -> serde_json::Value {
        let mut hello = serde_json::json!({
            "protocol_ver": 1,
            "secret": vec![0u8; 16],
            "peer_id": "guest-1",
            "name": "Ana",
            "known_features": [],
            "last_seq": null,
        });
        if let (Some(base), Some(more)) = (hello.as_object_mut(), extra.as_object()) {
            base.extend(more.clone());
        }
        serde_json::json!({ "Hello": hello })
    }

    #[test]
    fn hello_without_the_link_fields_still_reads() {
        let msg: ControlMsg = serde_json::from_value(hello_json(serde_json::json!({}))).unwrap();
        match msg {
            ControlMsg::Hello {
                link,
                owner_proof,
                peer_id,
                ..
            } => {
                assert_eq!(peer_id, "guest-1");
                assert!(link.is_none());
                assert!(owner_proof.is_none());
            }
            other => panic!("expected Hello, got {other:?}"),
        }
    }

    #[test]
    fn hello_with_the_link_fields_round_trips() {
        let msg: ControlMsg = serde_json::from_value(hello_json(serde_json::json!({
            "link": "lnk_ab12cd34ef56",
            "owner_proof": vec![5u8; 32],
        })))
        .unwrap();
        let back: ControlMsg = serde_json::from_str(&serde_json::to_string(&msg).unwrap()).unwrap();
        match back {
            ControlMsg::Hello {
                link, owner_proof, ..
            } => {
                assert_eq!(link.as_deref(), Some("lnk_ab12cd34ef56"));
                assert_eq!(owner_proof, Some([5u8; 32]));
            }
            other => panic!("expected Hello, got {other:?}"),
        }
    }
}
