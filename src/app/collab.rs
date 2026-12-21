//! Editor integration for Live Share (`src/collab/`): Share link creation, Open -> External
//! joining, optimistic guest sync/rebasing, per-user undo, calm presence, and room-wide AI claims.
use super::jobs::changed_ids;
use super::{AppState, Modal, Popover, Tool, UNSAVED_STATUS};
use crate::assets::{self, Assets};
use crate::claims::{Area, ClaimState, Holder};
use crate::collab::client::{ClientEvent, GuestSession};
use crate::collab::host::{HostEvent, HostSession};
use crate::collab::protocol::ControlMsg;
use crate::collab::{
    AccessMode, CollabHistory, CommittedOp, HOST_PEER_ID, JoinTicket, LinkTransport, PeerInfo,
    RemoteJobStatus, RoomAiJob, SyncDelta, default_display_name,
};
use crate::scene::{Document, Element, Store};
use rune::{ClipboardContent, Tx};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant};

mod presence;

use presence::{PresenceLive, classify_peers};

const PRESENCE_INTERVAL: Duration = Duration::from_millis(60);
const AI_PREVIEW_INTERVAL: Duration = Duration::from_millis(150);
/// First retry delay for a missing asset whose download failed, doubling to the cap below.
const ASSET_RETRY_BASE: Duration = Duration::from_millis(250);
const ASSET_RETRY_MAX: Duration = Duration::from_secs(30);

#[cfg(test)]
mod traffic_tests;

/// Refusal for an edit in a window whose Live Share session ended: it keeps the last synced
/// drawing read-only until a local copy is saved. It is also the window's status while ended.
pub const SESSION_ENDED_REFUSAL: &str = "Session ended · Save a local copy to keep editing";

type SentPresence = (Option<[f32; 2]>, Vec<String>, bool, Instant);
type PendingPresence = (Option<[f32; 2]>, Vec<String>, bool);

/// One missing asset's fetch backoff: how many downloads were tried and when the next is due.
#[derive(Clone, Copy)]
pub struct AssetRetry {
    pub attempts: u32,
    pub next_at: Instant,
}

/// Bounded exponential backoff for a missing asset: 250ms, 500ms, 1s, ... capped at 30s.
fn asset_retry_delay(attempts: u32) -> Duration {
    let shift = attempts.saturating_sub(1).min(7);
    (ASSET_RETRY_BASE * (1u32 << shift)).min(ASSET_RETRY_MAX)
}

pub enum CollabRole {
    Host(HostSession),
    Guest(GuestSession),
}

#[derive(Default)]
pub struct CollabState {
    pub role: Option<CollabRole>,
    pub link: Option<String>,
    pub copy_on_ready: bool,
    pub confirmed_doc: Option<Document>,
    pub seq: u64,
    pub my_peer_id: String,
    pub my_color_index: usize,
    pub access: AccessMode,
    pub read_only_reason: Option<String>,
    pub transport: LinkTransport,
    pub peers: Vec<PeerInfo>,
    pub room_jobs: Vec<RoomAiJob>,
    /// Unacknowledged local edits sent by a guest (`(op_id, delta)`).
    pub pending_ops: VecDeque<(String, SyncDelta)>,
    /// Remote ops deferred until an active pointer gesture or inline text edit settles.
    pub deferred_ops: Vec<CommittedOp>,
    /// Per-user inverse undo/redo deltas while collaborating.
    pub history: CollabHistory,
    /// Maps local `Job.claim` ID -> room `job_id` for AI jobs coordinated through the room.
    pub local_job_ids: HashMap<u64, String>,
    pub last_presence: Option<SentPresence>,
    /// Latest presence sample held back by the throttle; a wake is scheduled to send it.
    pub pending_presence: Option<PendingPresence>,
    /// Referenced assets and folders at the last missing-asset scan.
    pub asset_refs: HashSet<String>,
    pub asset_folders: Vec<PathBuf>,
    pub asset_primary_folder: PathBuf,
    pub asset_scan_revision: Option<u64>,
    /// Assets the last scan found missing.
    pub asset_missing: Vec<String>,
    /// Per-asset fetch backoff for assets still missing.
    pub asset_retries: HashMap<String, AssetRetry>,
    /// Join/reconnect sets this: the next missing-asset check rescans and retries at once.
    pub asset_scan_dirty: bool,
    pub last_ai_preview: HashMap<String, Instant>,
    pub connecting: bool,
    pub disconnected_reason: Option<String>,
    pub external_error: Option<String>,
    /// Cached link ticket for reconnecting a dropped guest session.
    pub last_ticket: Option<String>,
    /// Temporary assets folder prepared for an in-flight guest connection before `Connected` swaps it in.
    pub staging_assets: Option<Assets>,
    /// Why the guest's session ended (the host stopped, kicked it, ...). The window keeps the last
    /// synced drawing, read-only, until it saves a local copy. See `read_only_refusal`.
    pub ended: Option<String>,
    /// A local copy a live guest just saved, waiting on the "Open the local copy" choice.
    pub copy_path: Option<PathBuf>,
    /// This window owns a linked drawing: it joined the service's room, which writes the drawing.
    pub owner: bool,
    /// Per-peer live cursor offsets bound by the presented presence anchors. A
    /// cursor-only poll publishes here instead of committing the view.
    pub(crate) presence_live: PresenceLive,
}

impl CollabState {
    pub fn is_active(&self) -> bool {
        self.role.is_some()
    }

    pub fn is_host(&self) -> bool {
        matches!(self.role, Some(CollabRole::Host(_)))
    }

    pub fn is_guest(&self) -> bool {
        matches!(self.role, Some(CollabRole::Guest(_)))
    }

    /// A window that joined someone else's drawing: live, or ended and kept read-only. Its saves
    /// to a new file are local copies, separate from the shared drawing.
    pub fn is_guest_window(&self) -> bool {
        self.is_guest() || self.ended.is_some()
    }

    pub fn is_owner(&self) -> bool {
        self.owner
    }

    pub fn is_ended(&self) -> bool {
        self.ended.is_some()
    }

    pub fn peer_count(&self) -> usize {
        self.peers.len().max(usize::from(self.is_active()))
    }

    pub fn share_link(&self) -> Option<&str> {
        self.link.as_deref()
    }

    pub fn remote_working_jobs(&self) -> Vec<&RoomAiJob> {
        self.room_jobs
            .iter()
            .filter(|j| {
                j.peer_id != self.my_peer_id
                    && matches!(j.status, RemoteJobStatus::Queued | RemoteJobStatus::Running)
            })
            .collect()
    }

    pub fn remote_peers(&self) -> Vec<&PeerInfo> {
        self.peers
            .iter()
            .filter(|p| p.id != self.my_peer_id && p.online)
            .collect()
    }

    /// Whether remote overlays that cannot ride the live camera are on screen. A remote
    /// AI job claim frame is laid out in screen space (dashed box and caption sized for the
    /// window), so it still blocks live pan, zoom and rigid moves; peer cursor and selection
    /// presence now rides the camera pan, scale and inverse-scale Lives (see presence.rs
    /// and view/canvas.rs remote_presence) and no longer blocks them.
    pub fn has_screen_overlays(&self) -> bool {
        !self.remote_working_jobs().is_empty()
    }

    /// Whether every remote peer cursor on screen is bound to its live anchor, so the
    /// live camera can carry presence without a commit. False until a committed view has
    /// built the anchors (a newly appeared cursor, or the non-tiled path).
    pub fn presence_live_ready(&self) -> bool {
        let peers = self.remote_peers();
        self.presence_live.ready(&peers)
    }

    pub fn read_only_refusal(&self) -> Option<String> {
        if self.ended.is_some() {
            return Some(SESSION_ENDED_REFUSAL.into());
        }
        if self.owner {
            // The owner's window is live through the service: it refuses edits only until it is joined.
            return self
                .confirmed_doc
                .is_none()
                .then(|| "Connecting to the Crtalo service…".to_owned());
        }
        if !self.is_guest() {
            return None;
        }
        if let Some(reason) = &self.read_only_reason {
            return Some(reason.clone());
        }
        if self.access == AccessMode::ReadOnly {
            return Some("View-only live session: ask the host for edit access.".into());
        }
        None
    }

    fn reset(&mut self) {
        self.role = None;
        self.link = None;
        self.copy_on_ready = false;
        self.confirmed_doc = None;
        self.seq = 0;
        self.my_peer_id.clear();
        self.my_color_index = 0;
        self.access = AccessMode::ReadWrite;
        self.read_only_reason = None;
        self.transport = LinkTransport::Connecting;
        self.peers.clear();
        self.room_jobs.clear();
        self.pending_ops.clear();
        self.deferred_ops.clear();
        self.history.clear();
        self.local_job_ids.clear();
        self.last_presence = None;
        self.pending_presence = None;
        self.asset_refs.clear();
        self.asset_folders.clear();
        self.asset_primary_folder.clear();
        self.asset_scan_revision = None;
        self.asset_missing.clear();
        self.asset_retries.clear();
        self.asset_scan_dirty = false;
        self.last_ai_preview.clear();
        self.connecting = false;
        self.disconnected_reason = None;
        self.external_error = None;
        self.staging_assets = None;
        self.ended = None;
        self.copy_path = None;
        self.owner = false;
        self.presence_live.clear();
    }
}

/// What the presence throttle decides for one sample: send it now, drop it as a repeat of
/// the last sent sample, or hold the latest sample until the interval elapses.
enum PresenceDecision {
    Send,
    Unchanged,
    Defer(Duration),
}

fn presence_decision(
    last: Option<&SentPresence>,
    cursor: Option<[f32; 2]>,
    selected: &[String],
    editing_text: bool,
    now: Instant,
) -> PresenceDecision {
    let Some((last_cursor, last_selected, last_editing, at)) = last else {
        return PresenceDecision::Send;
    };
    if *last_cursor == cursor
        && last_selected.as_slice() == selected
        && *last_editing == editing_text
    {
        return PresenceDecision::Unchanged;
    }
    let elapsed = now.saturating_duration_since(*at);
    if elapsed >= PRESENCE_INTERVAL {
        PresenceDecision::Send
    } else {
        PresenceDecision::Defer(PRESENCE_INTERVAL - elapsed)
    }
}

impl AppState {
    pub fn is_collab_active(&self) -> bool {
        self.collab.is_active()
    }

    pub fn is_collab_host(&self) -> bool {
        self.collab.is_host()
    }

    pub fn is_collab_guest(&self) -> bool {
        self.collab.is_guest()
    }

    pub fn collab_display_name(&self) -> String {
        let trimmed = self.settings.display_name.trim();
        if trimmed.is_empty() {
            default_display_name()
        } else {
            trimmed.chars().take(32).collect()
        }
    }

    /// Starts hosting a Live Share session on the open drawing and copies the `crtalo://join/...`
    /// link to the clipboard. If already hosting, opens the Share popover and re-copies the link.
    /// The Share button. With no session yet it offers the chooser (quick or persistent link);
    /// with a session it does what it always did. See share_links.rs.
    pub fn start_share(&mut self, tx: &mut Tx) {
        if self.gesture.is_some() {
            return;
        }
        if self.collab.is_guest_window()
            || self.collab.is_host()
            || self.collab.share_link().is_some()
        {
            self.start_quick_share(tx);
            return;
        }
        self.open_share_chooser();
    }

    /// Starts a quick Live Share session on the open drawing: one window, one link, as in 0.13.
    pub fn start_quick_share(&mut self, tx: &mut Tx) {
        if self.gesture.is_some() {
            return;
        }
        // An ended window is a guest window too: its edits wait for a local copy, not a new room.
        if self.collab.is_guest_window() {
            self.popover = Some(Popover::Share);
            return;
        }
        if let Some(link) = self.collab.share_link().map(str::to_owned) {
            tx.copy_rich(ClipboardContent::new(link));
            self.status = "Share link copied".into();
            self.popover = Some(Popover::Share);
            return;
        }
        if self.collab.is_host() {
            self.collab.copy_on_ready = true;
            self.popover = Some(Popover::Share);
            return;
        }
        let host_name = self.collab_display_name();
        // A drawing keeps its id from the first share on, so a copy made from the room can merge back.
        crate::merge::lineage::ensure_drawing_id(&mut self.store.document);
        let doc = self.store.document.clone();
        match HostSession::start(
            doc.clone(),
            host_name,
            self.assets.folders(),
            self.assets.folder().to_path_buf(),
            self.waker.clone(),
        ) {
            Ok(host) => {
                self.collab.reset();
                self.collab.my_peer_id = HOST_PEER_ID.to_owned();
                self.collab.my_color_index = 0;
                self.collab.confirmed_doc = Some(doc);
                self.collab.peers = host.peers();
                self.collab.room_jobs = host.active_jobs();
                self.collab.transport = LinkTransport::DirectP2p;
                self.collab.copy_on_ready = true;
                self.collab.role = Some(CollabRole::Host(host));
                self.error = None;
                self.status = "Starting Live Share…".into();
                self.popover = Some(Popover::Share);
            }
            Err(e) => {
                self.error = Some(e);
            }
        }
    }

    pub fn copy_share_link(&mut self, tx: &mut Tx) {
        if let Some(link) = self.collab.share_link().map(str::to_owned) {
            tx.copy_rich(ClipboardContent::new(link));
            self.status = "Share link copied".into();
        }
    }

    pub fn set_collab_access(&mut self, access: AccessMode) {
        if self.collab.owner {
            if let Some(CollabRole::Guest(guest)) = &self.collab.role {
                guest.send(ControlMsg::SetAccess { access });
                self.collab.access = access;
                self.status = if access == AccessMode::ReadWrite {
                    "Guests can edit".into()
                } else {
                    "Guests are view-only".into()
                };
            }
            return;
        }
        if let Some(CollabRole::Host(host)) = &self.collab.role {
            host.set_access(access);
            self.collab.access = access;
            self.status = match access {
                AccessMode::ReadWrite => "Guests can edit".into(),
                AccessMode::ReadOnly => "Guests are view-only".into(),
            };
        }
    }

    pub fn kick_collab_peer(&mut self, peer_id: &str) {
        if self.collab.owner {
            if let Some(CollabRole::Guest(guest)) = &self.collab.role {
                guest.send(ControlMsg::Kick {
                    peer_id: peer_id.to_owned(),
                });
            }
            return;
        }
        if let Some(CollabRole::Host(host)) = &self.collab.role {
            host.kick_peer(peer_id);
        }
    }

    pub fn kick_or_release_room_job(&mut self, job_id: &str) {
        if let Some(CollabRole::Host(host)) = &self.collab.role {
            host.cancel_ai_job(job_id, true);
        }
    }

    /// Stops hosting or disconnects from a Live Share session cleanly.
    pub fn stop_collab(&mut self) {
        let was_host = self.collab.is_host();
        let was_guest = self.collab.is_guest();
        match self.collab.role.take() {
            Some(CollabRole::Host(mut host)) => host.stop(),
            Some(CollabRole::Guest(mut guest)) => guest.disconnect(),
            None => {}
        }
        self.end_merge_with_session();
        self.release_remote_ai_claims();
        self.collab.reset();
        if self.popover == Some(Popover::Share) {
            self.popover = None;
        }
        if was_host {
            self.status = if self.file.is_some() {
                "Stopped sharing · Saved locally".into()
            } else {
                "Stopped sharing".into()
            };
        } else if was_guest {
            self.status = UNSAVED_STATUS.into();
        }
    }

    /// Joins an external Live Share link from Open -> External, Ctrl+L, or CLI launch.
    pub fn join_external_link(&mut self, raw_link: &str, display_name: Option<String>) {
        // Joining replaces the drawing in this window, so an ended window's copy comes first.
        if self.collab.ended.is_some() {
            let msg = "Save a local copy before joining another session.".to_owned();
            if let Some(d) = &mut self.files {
                d.error = Some(msg);
            } else {
                self.error = Some(msg);
            }
            return;
        }
        let decoded = JoinTicket::decode(raw_link);
        let ticket = match decoded {
            Ok(t) => t,
            Err(e) => {
                self.collab.external_error = Some(e.clone());
                if let Some(d) = &mut self.files {
                    d.error = Some(e);
                } else {
                    self.error = Some(e);
                }
                return;
            }
        };

        let name = display_name
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.collab_display_name());
        if !name.is_empty() && name != self.settings.display_name {
            self.settings.display_name = name.clone();
            if !(self.snapshot_only || self.canvas_only)
                && let Ok(updated) = crate::ai::Settings::update(|s| s.display_name = name.clone())
            {
                self.settings = updated;
            }
        }

        // Flush any open local file before replacing the window with the remote room.
        if let Some(p) = &self.persistence
            && let Err(e) = p.flush()
        {
            let msg = format!("Save the current drawing before joining: {e}");
            self.collab.external_error = Some(msg.clone());
            if let Some(d) = &mut self.files {
                d.error = Some(msg);
            } else {
                self.error = Some(msg);
            }
            return;
        }

        self.stop_collab();
        self.collab.last_ticket = Some(raw_link.trim().to_owned());

        let guest_assets = Assets::untitled().with_waker_of(&self.assets);
        let primary_folder = guest_assets.folder().to_path_buf();
        let connected = match &ticket {
            JoinTicket::Quick(ticket) => {
                GuestSession::connect(ticket.clone(), name, primary_folder, self.waker.clone())
            }
            JoinTicket::Persistent(ticket) => {
                GuestSession::connect_persistent(ticket, name, primary_folder, self.waker.clone())
            }
        };
        match connected {
            Ok(guest) => {
                self.collab.role = Some(CollabRole::Guest(guest));
                self.collab.connecting = true;
                self.collab.external_error = None;
                self.collab.disconnected_reason = None;
                self.collab.staging_assets = Some(guest_assets);
            }
            Err(e) => {
                self.collab.connecting = false;
                self.collab.external_error = Some(e.clone());
                if let Some(d) = &mut self.files {
                    d.error = Some(e);
                } else {
                    self.error = Some(e);
                }
            }
        }
    }

    /// Reconnects a dropped Guest session using its last share link.
    pub fn reconnect_collab(&mut self) {
        if let Some(link) = self.collab.last_ticket.clone() {
            self.join_external_link(&link, None);
        }
    }

    /// Updates `self.assets` folder paths registered with the active Host or Guest worker.
    pub(super) fn collab_refresh_asset_paths(&self) {
        match &self.collab.role {
            Some(CollabRole::Host(host)) => {
                host.update_asset_paths(self.assets.folders(), self.assets.folder().to_path_buf());
            }
            Some(CollabRole::Guest(guest)) => {
                guest.update_primary_asset_folder(self.assets.folder().to_path_buf());
            }
            None => {}
        }
    }

    /// Notifies the active room of a committed local edit (from `AppState::commit` or AI commit).
    pub(super) fn collab_after_commit(
        &mut self,
        before: &Document,
        after: &Document,
        record_history: bool,
    ) {
        if !self.collab.is_active() {
            return;
        }
        let delta = SyncDelta::between(before, after);
        if delta.is_empty() {
            return;
        }
        if record_history {
            self.collab.history.record(before, after);
        }
        match &self.collab.role {
            Some(CollabRole::Host(host)) => {
                self.collab_refresh_asset_paths();
                let res = host.submit_local_edit(self.collab.seq, delta);
                let room_doc = host.room_doc();
                match res {
                    Ok((new_seq, missed)) => {
                        self.apply_host_commit_sync(new_seq, missed, room_doc);
                    }
                    Err(reason) => {
                        self.error = Some(reason);
                        if let Some(mut doc) = room_doc {
                            doc.viewport = self.store.document.viewport.clone();
                            self.commit_without_save(doc);
                        }
                    }
                }
            }
            Some(CollabRole::Guest(guest)) => {
                let op_id = format!("op_{}", uuid::Uuid::new_v4().simple());
                // A view-only guest's edit is refused by the host, so its pictures are not sent.
                let assets = if self.collab.read_only_refusal().is_some() {
                    Vec::new()
                } else {
                    self.collect_delta_assets(&delta)
                };
                self.collab
                    .pending_ops
                    .push_back((op_id.clone(), delta.clone()));
                guest.send_with_assets(
                    assets,
                    ControlMsg::OpSubmit {
                        op_id,
                        base_seq: self.collab.seq,
                        delta,
                    },
                );
            }
            None => {}
        }
    }

    fn apply_host_commit_sync(
        &mut self,
        new_seq: u64,
        missed: Vec<CommittedOp>,
        room_doc: Option<Document>,
    ) {
        self.collab.seq = new_seq;
        if !missed.is_empty() {
            let mut merged = self.store.document.clone();
            for op in missed {
                if let Ok(next) = op.delta.apply(&merged, true) {
                    merged = next;
                }
            }
            self.commit_without_save(merged);
        }
        self.collab.confirmed_doc = room_doc;
    }

    /// Collects bytes for any content-addressed images referenced by `delta` so a guest can upload
    /// them before its `OpSubmit` broadcasts to the room.
    fn collect_delta_assets(&self, delta: &SyncDelta) -> Vec<(String, Vec<u8>)> {
        let folders = self.assets.folders();
        let mut out = Vec::new();
        for name in delta.referenced_assets() {
            if let Ok(bytes) = assets::load_from(&folders, &name) {
                out.push((name, bytes));
            }
        }
        out
    }

    /// Per-user undo/redo while in a Live Share room.
    pub(super) fn collab_undo(&mut self, redo: bool) -> bool {
        // An ended window has no room, but it is still read-only: refuse before the room check.
        if let Some(reason) = self.collab.read_only_refusal() {
            self.status = reason;
            return true;
        }
        if !self.collab.is_active() {
            return false;
        }
        let delta = if redo {
            self.collab.history.pop_redo()
        } else {
            self.collab.history.pop_undo()
        };
        let Some(delta) = delta else {
            return true;
        };
        let before = self.store.document.clone();
        match delta.apply(&before, true) {
            Ok(mut next) => {
                next.viewport = before.viewport.clone();
                if let Some(message) = self.claim_refusal(&before, &next) {
                    self.error = Some(message);
                    // Put the delta back on the opposite side since it wasn't applied.
                    if redo {
                        let _ = self.collab.history.pop_undo();
                    } else {
                        let _ = self.collab.history.pop_redo();
                    }
                    return true;
                }
                self.commit_without_save(next.clone());
                self.selected.clear();
                self.preview = None;
                self.collab_after_commit(&before, &next, false);
                if self.is_collab_host() {
                    self.queue_save();
                }
            }
            Err(e) => {
                self.error = Some(e);
            }
        }
        true
    }

    /// Drains Host or Guest network events, syncs room-wide AI claims, downloads missing assets,
    /// and sends throttled presence and live AI stroke previews. Cursor-only presence updates
    /// publish into the live anchors and return false (no view commit); every other event is
    /// structural and returns true. Events apply in order; cursor publishes coalesce to the
    /// latest position per peer at the end of the batch.
    pub(super) fn collab_poll(&mut self, tx: &mut Tx) -> bool {
        let mut changed = false;
        let mut cursor_dirty: Vec<String> = Vec::new();
        if let Some(CollabRole::Host(host)) = &self.collab.role {
            let mut events = Vec::new();
            while let Some(ev) = host.try_recv() {
                events.push(ev);
            }
            for ev in events {
                let mut structural = true;
                match ev {
                    HostEvent::Ready { link } => {
                        self.collab.link = Some(link.clone());
                        if std::mem::take(&mut self.collab.copy_on_ready) {
                            tx.copy_rich(ClipboardContent::new(link));
                            self.status = "Share link copied".into();
                        }
                    }
                    HostEvent::Failed(reason) => {
                        self.stop_collab();
                        self.error = Some(reason);
                    }
                    HostEvent::RemoteOp(op) => {
                        let op = *op;
                        self.collab.seq = self.collab.seq.max(op.seq);
                        if let Some(doc) = &self.collab.confirmed_doc
                            && let Ok(next) = op.delta.apply(doc, true)
                        {
                            self.collab.confirmed_doc = Some(next);
                        }
                        self.queue_or_apply_remote_op(op);
                    }
                    HostEvent::PeersChanged(peers) => {
                        let change = classify_peers(&self.collab.peers, &peers);
                        structural = change.structural;
                        for id in change.cursor_dirty {
                            if !cursor_dirty.contains(&id) {
                                cursor_dirty.push(id);
                            }
                        }
                        self.collab.peers = peers;
                    }
                    HostEvent::RoomJobsChanged(jobs) => {
                        self.collab.room_jobs = jobs;
                        self.sync_remote_ai_claims();
                        self.promote_waiting_local_jobs();
                        self.rebuild_preview();
                    }
                    HostEvent::RoomJobPreview {
                        job_id,
                        peer_id,
                        elements,
                        removed_ids,
                    } => {
                        if let Some(job) = self
                            .collab
                            .room_jobs
                            .iter_mut()
                            .find(|j| j.job_id == job_id && j.peer_id == peer_id)
                        {
                            job.preview_elements = elements;
                            job.preview_removed = removed_ids;
                            if self.gesture.is_none() {
                                self.rebuild_preview();
                            }
                        }
                    }
                    HostEvent::AssetStored => {
                        self.preview_revision = None;
                    }
                }
                changed |= structural;
            }
        } else if let Some(CollabRole::Guest(guest)) = &self.collab.role {
            let mut events = Vec::new();
            while let Some(ev) = guest.try_recv() {
                events.push(ev);
            }
            for ev in events {
                changed |= self.handle_guest_event(ev, tx, &mut cursor_dirty);
            }
        }

        if self.gesture.is_none()
            && self.modal != Modal::Text
            && !self.collab.deferred_ops.is_empty()
        {
            let ops = std::mem::take(&mut self.collab.deferred_ops);
            for op in ops {
                self.apply_remote_op_now(op);
            }
            changed = true;
        }

        // Cursor-only updates publish into the live anchors and need no commit; anything
        // structural in this batch already asked for one, and the view re-syncs anchors
        // from the same latest peer state. Only the latest cursor per peer is published,
        // after every event (and deferred edit) in the batch has been applied in order.
        if self.publish_cursor_dirty(&cursor_dirty) {
            changed = true;
        }
        if changed {
            self.collab.presence_live.prune(&self.collab.peers);
        }

        if self.collab.is_active() {
            self.collab_tick_presence(tx);
            self.collab_tick_ai_previews();
            if self.collab.is_guest() {
                self.collab_request_missing_assets();
                if let Some(wait) = self.collab_asset_retry_wait() {
                    tx.wake_after(wait);
                }
            }
        }

        changed
    }

    /// Publishes the latest cursor position of each dirty peer into its live anchor.
    /// Returns true when a peer has no bound anchor yet, so the caller commits and the
    /// view binds it (first appearance is structural and already classified as such).
    fn publish_cursor_dirty(&mut self, dirty: &[String]) -> bool {
        if dirty.is_empty() {
            return false;
        }
        let tile_zoom = self.camera.tile_zoom();
        let mut structural = false;
        for peer_id in dirty {
            if peer_id == &self.collab.my_peer_id {
                continue;
            }
            let cursor = self
                .collab
                .peers
                .iter()
                .find(|p| &p.id == peer_id)
                .and_then(|p| p.cursor);
            let Some(cursor) = cursor else { continue };
            if !self
                .collab
                .presence_live
                .publish(peer_id, cursor, tile_zoom)
            {
                structural = true;
            }
        }
        structural
    }

    fn handle_guest_event(
        &mut self,
        ev: ClientEvent,
        _tx: &mut Tx,
        cursor_dirty: &mut Vec<String>,
    ) -> bool {
        if let ClientEvent::PeerPresence {
            peer_id,
            cursor,
            selected,
            editing_text,
        } = &ev
        {
            return self.apply_peer_presence(
                peer_id,
                *cursor,
                selected.clone(),
                *editing_text,
                cursor_dirty,
            );
        }
        match ev {
            ClientEvent::Connected {
                peer_id,
                color_index,
                seq,
                access,
                read_only_reason,
                snapshot,
                catchup,
                peers,
                jobs,
                transport,
            } => {
                // The owner resumed a paused link: the window is live and editable again.
                if self.collab.ended.as_deref() == Some(crate::collab::LINK_PAUSED) {
                    self.collab.ended = None;
                }
                self.collab.connecting = false;
                self.collab.disconnected_reason = None;
                self.collab.external_error = None;
                // Fresh presence and asset discovery on this (re)connection: samples sent on
                // the dead connection may never have arrived, so do not suppress as duplicates.
                self.collab.last_presence = None;
                self.collab.pending_presence = None;
                self.collab.asset_scan_dirty = true;
                self.collab.my_peer_id = peer_id;
                self.collab.my_color_index = color_index;
                self.collab.seq = seq;
                self.collab.access = access;
                self.collab.read_only_reason = read_only_reason;
                self.collab.peers = peers;
                self.collab.room_jobs = jobs;
                self.collab.transport = transport;

                let is_initial_join = self.collab.confirmed_doc.is_none();
                if is_initial_join {
                    self.adopt_external_document(snapshot.unwrap_or_default());
                    self.close_files();
                    self.popover = None;
                } else {
                    self.resume_after_reconnect(snapshot, catchup);
                }
                self.sync_remote_ai_claims();
                self.collab_request_missing_assets();
                self.rebuild_preview();
            }
            ClientEvent::Reconnecting { reason } => {
                // A paused persistent link is read-only until the owner resumes it, while the client
                // keeps retrying quietly. Any other retry keeps the window live. See persistent-share-links.md, section 7.
                let paused =
                    reason.starts_with(crate::collab::LINK_PAUSED) && self.collab.is_guest();
                if paused {
                    self.collab.ended = Some(crate::collab::LINK_PAUSED.to_owned());
                }
                self.collab.disconnected_reason = Some(reason.clone());
                self.status = if paused {
                    SESSION_ENDED_REFUSAL.into()
                } else {
                    reason
                };
            }
            ClientEvent::Rejected { reason } => {
                self.collab.connecting = false;
                self.collab.external_error = Some(reason.clone());
                self.collab.role = None;
                if let Some(d) = &mut self.files {
                    d.error = Some(reason);
                } else {
                    self.error = Some(reason);
                }
            }
            ClientEvent::SessionEnded { reason } => {
                // The window keeps its last synced drawing, read-only, until a local copy is saved.
                self.collab.role = None;
                self.collab.connecting = false;
                self.collab.ended = Some(reason.clone());
                self.collab.disconnected_reason = Some(reason);
                self.collab.pending_ops.clear();
                self.release_remote_ai_claims();
                self.collab.room_jobs.clear();
                self.collab.peers.clear();
                self.end_merge_with_session();
                self.status = SESSION_ENDED_REFUSAL.into();
                // A copy waiting on the live-session choice opens now: there is no session left.
                if self.modal == Modal::CopyChoice {
                    self.open_copy_from_choice();
                }
            }
            ClientEvent::OpCommit(op) => {
                self.collab.seq = self.collab.seq.max(op.seq);
                self.handle_guest_op_commit(op);
                self.collab_request_missing_assets();
            }
            ClientEvent::OpReject { op_id, reason } => {
                self.collab.pending_ops.retain(|(id, _)| id != &op_id);
                self.reconcile_guest_document();
                self.error = Some(reason);
            }
            ClientEvent::AccessChanged(access) => {
                self.collab.access = access;
                self.status = match access {
                    AccessMode::ReadWrite => "Host enabled editing".into(),
                    AccessMode::ReadOnly => "Host switched room to view-only".into(),
                };
            }
            ClientEvent::PeerJoined(peer) => {
                if let Some(slot) = self.collab.peers.iter_mut().find(|p| p.id == peer.id) {
                    *slot = peer;
                } else {
                    self.collab.peers.push(peer);
                }
            }
            ClientEvent::PeerLeft { peer_id } => {
                self.collab.peers.retain(|p| p.id != peer_id);
                self.collab.room_jobs.retain(|j| j.peer_id != peer_id);
                self.sync_remote_ai_claims();
                self.rebuild_preview();
            }
            ClientEvent::PeerPresence { .. } => {
                // Handled above, before the match.
            }
            ClientEvent::TransportChanged(transport) => {
                self.collab.transport = transport;
            }
            ClientEvent::AiClaimState { job_id, state } => {
                self.handle_guest_ai_claim_state(&job_id, state);
            }
            ClientEvent::AiClaimRejected { job_id, reason } => {
                self.handle_guest_ai_claim_rejected(&job_id, reason);
            }
            ClientEvent::RoomJobUpdate(job) => {
                if let Some(slot) = self
                    .collab
                    .room_jobs
                    .iter_mut()
                    .find(|j| j.job_id == job.job_id)
                {
                    *slot = job;
                } else {
                    self.collab.room_jobs.push(job);
                }
                self.sync_remote_ai_claims();
                self.rebuild_preview();
            }
            ClientEvent::RoomJobPreview {
                job_id,
                peer_id,
                elements,
                removed_ids,
            } => {
                if let Some(job) = self
                    .collab
                    .room_jobs
                    .iter_mut()
                    .find(|j| j.job_id == job_id && j.peer_id == peer_id)
                {
                    job.preview_elements = elements;
                    job.preview_removed = removed_ids;
                    if self.gesture.is_none() {
                        self.rebuild_preview();
                    }
                }
            }
            ClientEvent::RoomJobSettled { job_id, .. } => {
                self.collab.room_jobs.retain(|j| j.job_id != job_id);
                self.sync_remote_ai_claims();
                self.rebuild_preview();
            }
            ClientEvent::AssetReady => {
                self.preview_revision = None;
            }
        }
        true
    }

    /// Applies one PeerPresence update. Returns whether it changed anything the
    /// committed view built (selection, typing flag, or a cursor appearing or
    /// disappearing); a coordinates-only move just records the peer as cursor-dirty
    /// for the poll to publish into its live anchor. A presence for an unknown peer
    /// changes nothing.
    fn apply_peer_presence(
        &mut self,
        peer_id: &str,
        cursor: Option<[f32; 2]>,
        selected: Vec<String>,
        editing_text: bool,
        cursor_dirty: &mut Vec<String>,
    ) -> bool {
        let Some(peer) = self.collab.peers.iter_mut().find(|p| p.id == peer_id) else {
            return false;
        };
        let mut structural = peer.selected != selected || peer.editing_text != editing_text;
        match (peer.cursor, cursor) {
            (Some(a), Some(b)) if a != b => {
                if !cursor_dirty.iter().any(|id| id == peer_id) {
                    cursor_dirty.push(peer_id.to_owned());
                }
            }
            (a, b) if a.is_some() != b.is_some() => structural = true,
            _ => {}
        }
        peer.cursor = cursor;
        peer.selected = selected;
        peer.editing_text = editing_text;
        structural
    }

    /// Sends again every edit the host has not acknowledged, after a reconnect. The old
    /// connection may have died with them in flight; the host applies each delta to its current
    /// document, so an edit that did arrive is applied again unchanged.
    fn resend_pending_ops(&self) {
        let Some(CollabRole::Guest(guest)) = &self.collab.role else {
            return;
        };
        if self.collab.read_only_refusal().is_some() {
            return;
        }
        // An AI job's unacknowledged edit goes as a plain edit: the room settled the job when the
        // old connection dropped. Its op id is kept, so the host's commit still acknowledges it.
        for (op_id, delta) in &self.collab.pending_ops {
            guest.send_with_assets(
                self.collect_delta_assets(delta),
                ControlMsg::OpSubmit {
                    op_id: op_id.clone(),
                    base_seq: self.collab.seq,
                    delta: delta.clone(),
                },
            );
        }
    }

    /// A guest reconnected to a room it was editing. If the room changed an element that the guest's
    /// unconfirmed edits also touch, the guest does not resend them blindly: its window opens the merge
    /// review (ours = the room, theirs = the guest's drawing, base = the last confirmed drawing), titled
    /// "Your changes while reconnecting". Otherwise the edits are resent as they always were.
    fn resume_after_reconnect(&mut self, snapshot: Option<Document>, catchup: Vec<CommittedOp>) {
        let base = self.collab.confirmed_doc.clone();
        // The guest's drawing as the drop left it: the last confirmed state with its unconfirmed edits on top.
        let local = self.store.document.clone();
        // An edit the host committed before the drop comes back in the catch-up under its op id: confirmed.
        let committed: HashSet<String> = catchup.iter().map(|op| op.op_id.clone()).collect();
        self.collab
            .pending_ops
            .retain(|(id, _)| !committed.contains(id));
        let unconfirmed = self.collab.pending_ops.len();
        let ours_touched: HashSet<String> = self
            .collab
            .pending_ops
            .iter()
            .flat_map(|(_, delta)| delta.touched_ids())
            .collect();
        let mut room_touched: HashSet<String> = HashSet::new();
        if let (Some(base), Some(room)) = (&base, &snapshot) {
            room_touched.extend(changed_ids(base, room));
        }
        for op in &catchup {
            room_touched.extend(op.delta.touched_ids());
        }
        let overlap = !ours_touched.is_disjoint(&room_touched);

        if let Some(doc) = snapshot {
            self.collab.confirmed_doc = Some(doc);
        }
        // Catch-up brings the confirmed drawing up to the room's.
        for op in catchup {
            self.handle_guest_op_commit(op);
        }
        let can_review = overlap
            && unconfirmed > 0
            && self.gesture.is_none()
            && self.modal != Modal::Text
            && self.merge.is_none()
            && self.collab.read_only_refusal().is_none();
        if let Some(base) = base.filter(|_| can_review)
            && self.open_reconnect_review(base, local, unconfirmed)
        {
            return;
        }
        self.resend_pending_ops();
        if self.gesture.is_none() && self.modal != Modal::Text {
            self.reconcile_guest_document();
        }
        self.status = "Reconnected live".into();
    }

    fn adopt_external_document(&mut self, document: Document) {
        self.forget_recovery();
        self.cancel_ai();
        self.release_lease();
        self.persistence = None;
        if !self.collab.owner {
            self.file = None;
        }
        self.paste_choice = None;
        self.collab.history.clear();
        self.collab.pending_ops.clear();
        self.collab.deferred_ops.clear();
        self.collab.confirmed_doc = Some(document.clone());

        let file_viewport = document.viewport.clone();
        if let Ok(next) = Store::new(document) {
            self.store = next;
            self.file_viewport = file_viewport;
            self.camera.snap_tile_zoom(&self.store.document.viewport);
            self.fit_pending = self.fits_opened_drawings;
        }
        self.assets = self
            .collab
            .staging_assets
            .take()
            .unwrap_or_else(|| Assets::untitled().with_waker_of(&self.assets));
        if let Some(CollabRole::Guest(guest)) = &self.collab.role {
            guest.update_primary_asset_folder(self.assets.folder().to_path_buf());
        }
        self.selected.clear();
        self.region = None;
        self.tool = Tool::Select;
        self.cursor = None;
        self.preview = None;
        self.versions.preview = None;
        self.versions.renaming = None;
        self.saving = false;
        self.error = None;
        self.status = if self.collab.owner {
            "Live via the Crtalo service".into()
        } else {
            "Connected live".into()
        };
    }

    fn handle_guest_op_commit(&mut self, op: CommittedOp) {
        let Some(confirmed) = &self.collab.confirmed_doc else {
            return;
        };
        let Ok(next_confirmed) = op.delta.apply(confirmed, true) else {
            return;
        };
        self.collab.confirmed_doc = Some(next_confirmed);
        if op.author_id == self.collab.my_peer_id
            && self
                .collab
                .pending_ops
                .front()
                .is_some_and(|(id, _)| id == &op.op_id)
        {
            self.collab.pending_ops.pop_front();
            if self.collab.pending_ops.is_empty()
                && self.gesture.is_none()
                && self.modal != Modal::Text
            {
                let mut synced = self.collab.confirmed_doc.clone().unwrap();
                synced.viewport = self.store.document.viewport.clone();
                self.commit_without_save(synced);
            }
            return;
        }
        if self.gesture.is_some() || self.modal == Modal::Text {
            self.collab.deferred_ops.push(op);
        } else {
            self.reconcile_guest_document();
        }
    }

    fn reconcile_guest_document(&mut self) {
        let Some(mut doc) = self.collab.confirmed_doc.clone() else {
            return;
        };
        for (_, delta) in &self.collab.pending_ops {
            if let Ok(next) = delta.apply(&doc, true) {
                doc = next;
            }
        }
        doc.viewport = self.store.document.viewport.clone();
        self.commit_without_save(doc);
        let present: HashSet<&str> = self
            .store
            .document
            .elements
            .iter()
            .map(|e| e.id.as_str())
            .collect();
        self.selected.retain(|id| present.contains(id.as_str()));
        self.preview_revision = None;
    }

    fn queue_or_apply_remote_op(&mut self, op: CommittedOp) {
        if self.gesture.is_some() || self.modal == Modal::Text {
            self.collab.deferred_ops.push(op);
        } else {
            self.apply_remote_op_now(op);
        }
    }

    fn apply_remote_op_now(&mut self, op: CommittedOp) {
        if self.collab.is_guest() {
            self.reconcile_guest_document();
            return;
        }
        let mut base = self.store.document.clone();
        if let Ok(mut next) = op.delta.apply(&base, true) {
            next.viewport = base.viewport.clone();
            base = next;
            self.commit_without_save(base);
            let present: HashSet<&str> = self
                .store
                .document
                .elements
                .iter()
                .map(|e| e.id.as_str())
                .collect();
            self.selected.retain(|id| present.contains(id.as_str()));
            self.preview_revision = None;
            if self.is_collab_host() {
                self.queue_save();
            }
        }
    }

    /// Fetch assets the drawing references but this window does not have, without scanning
    /// the folders on every poll: a scan (the filesystem stats in missing_in) runs only when
    /// the referenced set or the folders changed since the last scan, on join/reconnect, after
    /// a deferred op lands (it changes the document, so the revision moves), or when a failed
    /// download's bounded backoff comes due — that scan also notices an asset that arrived
    /// meanwhile and drops it instead of fetching it again.
    fn collab_request_missing_assets(&mut self) {
        if !self.collab.is_guest() {
            return;
        }
        let now = Instant::now();
        let dirty = self.collab.asset_scan_dirty;
        let primary_changed = self.assets.folder() != self.collab.asset_primary_folder.as_path();
        let revision_changed = self.collab.asset_scan_revision != Some(self.store.revision);
        let retry_due = self
            .collab
            .asset_retries
            .values()
            .any(|retry| retry.next_at <= now);
        if !dirty && !primary_changed && !revision_changed && !retry_due {
            return;
        }
        let folders = self.assets.folders();
        let refs: HashSet<String> = assets::referenced(&self.store.document)
            .into_iter()
            .map(str::to_owned)
            .collect();
        let folders_changed = folders != self.collab.asset_folders;
        if !dirty && !folders_changed && refs == self.collab.asset_refs && !retry_due {
            // An edit that kept the same pictures: remember the revision and stop. No stats.
            self.collab.asset_scan_revision = Some(self.store.revision);
            self.collab.asset_scan_dirty = false;
            return;
        }
        if dirty || folders_changed {
            self.collab.asset_retries.clear();
        }
        let missing: Vec<String> = assets::missing_in(&self.store.document, &folders)
            .into_iter()
            .map(str::to_owned)
            .collect();
        self.collab
            .asset_retries
            .retain(|name, _| missing.contains(name));
        let mut due: Vec<String> = Vec::new();
        for name in &missing {
            let retry = self
                .collab
                .asset_retries
                .entry(name.clone())
                .or_insert(AssetRetry {
                    attempts: 0,
                    next_at: now,
                });
            if retry.next_at <= now {
                retry.attempts = retry.attempts.saturating_add(1);
                retry.next_at = now + asset_retry_delay(retry.attempts);
                due.push(name.clone());
            }
        }
        self.collab.asset_missing = missing;
        self.collab.asset_refs = refs;
        self.collab.asset_folders = folders;
        self.collab.asset_primary_folder = self.assets.folder().to_path_buf();
        self.collab.asset_scan_revision = Some(self.store.revision);
        self.collab.asset_scan_dirty = false;
        if let Some(CollabRole::Guest(guest)) = &self.collab.role {
            for name in due {
                guest.fetch_asset(name);
            }
        }
    }

    /// How long until the earliest missing-asset retry, so collab_poll can wake for it.
    fn collab_asset_retry_wait(&self) -> Option<Duration> {
        self.collab
            .asset_retries
            .values()
            .map(|retry| retry.next_at)
            .min()
            .map(|at| at.saturating_duration_since(Instant::now()))
    }

    fn collab_tick_presence(&mut self, tx: &mut Tx) {
        let cursor = self.cursor.map(|[sx, sy]| self.screen_to_world(sx, sy));
        let editing_text = self.modal == Modal::Text;
        let now = Instant::now();
        match presence_decision(
            self.collab.last_presence.as_ref(),
            cursor,
            &self.selected,
            editing_text,
            now,
        ) {
            PresenceDecision::Unchanged => {
                self.collab.pending_presence = None;
            }
            PresenceDecision::Defer(wait) => {
                // Throttled: keep the latest sample and wake when the interval elapses, so
                // the last sample is sent even if the pointer then stops moving. The clone
                // is skipped while the kept sample already is this one.
                let kept = matches!(
                    &self.collab.pending_presence,
                    Some((kept_cursor, kept_selected, kept_editing))
                        if *kept_cursor == cursor
                            && kept_selected.as_slice() == self.selected.as_slice()
                            && *kept_editing == editing_text
                );
                if !kept {
                    self.collab.pending_presence =
                        Some((cursor, self.selected.clone(), editing_text));
                }
                tx.wake_after(wait);
            }
            PresenceDecision::Send => {
                let selected = self.selected.clone();
                self.collab.pending_presence = None;
                self.collab.last_presence = Some((cursor, selected.clone(), editing_text, now));
                match &self.collab.role {
                    Some(CollabRole::Host(host)) => {
                        host.update_local_presence(cursor, selected, editing_text);
                    }
                    Some(CollabRole::Guest(guest)) => {
                        guest.send(ControlMsg::PeerPresence {
                            peer_id: self.collab.my_peer_id.clone(),
                            cursor,
                            selected,
                            editing_text,
                        });
                    }
                    None => {}
                }
            }
        }
    }

    fn collab_tick_ai_previews(&mut self) {
        let now = Instant::now();
        let updates: Vec<(String, Vec<Element>, Vec<String>)> =
            self.jobs
                .iter()
                .filter(|j| j.running())
                .filter_map(|j| {
                    let job_id = self
                        .collab
                        .local_job_ids
                        .get(&j.claim)
                        .cloned()
                        .or_else(|| j.session.clone())?;
                    let due =
                        self.collab.last_ai_preview.get(&job_id).is_none_or(|at| {
                            now.saturating_duration_since(*at) >= AI_PREVIEW_INTERVAL
                        });
                    if !due {
                        return None;
                    }
                    let elements = match &j.preview_patch {
                        Some(p) => p.upsert_elements.clone(),
                        None => j.run.staged.clone(),
                    };
                    let removed = match &j.preview_patch {
                        Some(p) => p.delete_ids.clone(),
                        None => j.run.removed.clone(),
                    };
                    if elements.is_empty() && removed.is_empty() {
                        return None;
                    }
                    Some((job_id, elements, removed))
                })
                .collect();

        for (job_id, elements, removed_ids) in updates {
            self.collab.last_ai_preview.insert(job_id.clone(), now);
            match &self.collab.role {
                Some(CollabRole::Host(host)) => {
                    host.send_local_ai_preview(&job_id, elements, removed_ids);
                }
                Some(CollabRole::Guest(guest)) => {
                    guest.send(ControlMsg::AiJobPreview {
                        job_id,
                        elements,
                        removed_ids,
                    });
                }
                None => {}
            }
        }
    }

    /// Keeps `self.claims` synchronized with active remote AI jobs in the room so `claim_refusal`
    /// and `claim_message_at` enforce room-wide AI claims automatically.
    pub(super) fn sync_remote_ai_claims(&mut self) {
        let active_remote: Vec<RoomAiJob> = self
            .collab
            .room_jobs
            .iter()
            .filter(|j| {
                j.peer_id != self.collab.my_peer_id
                    && matches!(j.status, RemoteJobStatus::Queued | RemoteJobStatus::Running)
            })
            .cloned()
            .collect();
        let active_ids: HashSet<&str> = active_remote.iter().map(|j| j.job_id.as_str()).collect();
        self.claims.release_matching(|c| {
            matches!(&c.holder, Holder::RemoteAi { job_id, .. } if !active_ids.contains(job_id.as_str()))
        });
        for job in &active_remote {
            let holder = Holder::RemoteAi {
                peer_id: job.peer_id.clone(),
                peer_name: job.peer_name.clone(),
                job_id: job.job_id.clone(),
                color_index: job.color_index,
                merge: job.merge,
            };
            if self.claims.by_holder(&holder).is_empty() {
                let _ = self.claims.request(
                    &self.store.document,
                    holder,
                    job.area.clone(),
                    &job.label,
                    true,
                );
            }
        }
        self.drop_claimed_selection();
    }

    fn promote_waiting_local_jobs(&mut self) {
        let ready: Vec<u64> = self
            .collab
            .local_job_ids
            .iter()
            .filter_map(|(&claim, job_id)| {
                let is_running = self
                    .collab
                    .room_jobs
                    .iter()
                    .any(|j| j.job_id == *job_id && j.status == RemoteJobStatus::Running);
                let is_queued = self
                    .job_by_claim(claim)
                    .is_some_and(|j| j.state == super::jobs::JobState::Queued);
                (is_running && is_queued).then_some(claim)
            })
            .collect();
        for claim in ready {
            self.start_job(claim);
        }
    }

    fn release_remote_ai_claims(&mut self) {
        self.claims
            .release_matching(|c| matches!(c.holder, Holder::RemoteAi { .. }));
    }

    /// Registers a newly queued local AI job with the Host room (if collaborating).
    /// Returns `Some(true)` if handled by a remote Host room (so caller waits for `AiClaimState`),
    /// `Some(false)` if rejected, or `None` when not in a Guest session.
    pub(super) fn collab_register_local_job(
        &mut self,
        claim: u64,
        mode: crate::ai::Mode,
        label: String,
        area: Area,
        merge: bool,
    ) {
        let job_id = format!("ai_{}", uuid::Uuid::new_v4().simple());
        self.collab.local_job_ids.insert(claim, job_id.clone());
        match &self.collab.role {
            Some(CollabRole::Host(host)) => {
                let _ = host.request_local_ai_claim(job_id, mode, label, area, merge);
            }
            Some(CollabRole::Guest(guest)) => {
                guest.send(ControlMsg::AiClaimRequest {
                    job_id,
                    mode,
                    label,
                    area,
                    merge,
                });
            }
            None => {}
        }
    }

    pub(super) fn collab_finish_local_job(
        &mut self,
        claim: u64,
        before: &Document,
        after: &Document,
        ok: bool,
    ) {
        let Some(job_id) = self.collab.local_job_ids.remove(&claim) else {
            return;
        };
        self.collab.last_ai_preview.remove(&job_id);
        let delta = SyncDelta::between(before, after);
        let delta_opt = (!delta.is_empty()).then_some(delta);
        if ok && let Some(ref d) = delta_opt {
            self.collab.history.record(before, after);
            let _ = d;
        }
        match &self.collab.role {
            Some(CollabRole::Host(host)) => {
                self.collab_refresh_asset_paths();
                let res = host.finish_local_ai_job(self.collab.seq, &job_id, delta_opt, ok);
                let room_doc = host.room_doc();
                if let Ok((new_seq, missed)) = res {
                    let seq = new_seq.unwrap_or(self.collab.seq);
                    self.apply_host_commit_sync(seq, missed, room_doc);
                }
            }
            Some(CollabRole::Guest(guest)) => {
                let assets = match &delta_opt {
                    Some(d) if self.collab.read_only_refusal().is_none() => {
                        self.collect_delta_assets(d)
                    }
                    _ => Vec::new(),
                };
                if let Some(ref d) = delta_opt {
                    self.collab
                        .pending_ops
                        .push_back((format!("ai_{job_id}"), d.clone()));
                }
                guest.send_with_assets(
                    assets,
                    ControlMsg::AiJobFinish {
                        job_id,
                        base_seq: self.collab.seq,
                        delta: delta_opt,
                        ok,
                        message: None,
                    },
                );
            }
            None => {}
        }
    }

    pub(super) fn collab_cancel_local_job(&mut self, claim: u64) {
        let Some(job_id) = self.collab.local_job_ids.remove(&claim) else {
            return;
        };
        self.collab.last_ai_preview.remove(&job_id);
        match &self.collab.role {
            Some(CollabRole::Host(host)) => {
                host.cancel_ai_job(&job_id, false);
            }
            Some(CollabRole::Guest(guest)) => {
                guest.send(ControlMsg::AiJobCancel { job_id });
            }
            None => {}
        }
    }

    fn handle_guest_ai_claim_state(&mut self, job_id: &str, state: ClaimState) {
        let Some((&claim, _)) = self
            .collab
            .local_job_ids
            .iter()
            .find(|(_, jid)| jid.as_str() == job_id)
        else {
            return;
        };
        if state == ClaimState::Running
            && let Some(job) = self.job_by_claim(claim)
            && job.state == super::jobs::JobState::Queued
        {
            self.start_job(claim);
        }
    }

    fn handle_guest_ai_claim_rejected(&mut self, job_id: &str, reason: String) {
        let Some(claim) = self
            .collab
            .local_job_ids
            .iter()
            .find(|(_, jid)| jid.as_str() == job_id)
            .map(|(&c, _)| c)
        else {
            return;
        };
        self.collab.local_job_ids.remove(&claim);
        self.error = Some(reason.clone());
        self.end_job(
            claim,
            super::jobs::JobState::Failed {
                at: Instant::now(),
                message: reason,
            },
        );
        self.merge_claim_refused(claim);
    }

    /// Saves a standalone local copy of the current live drawing without leaving the room.
    pub fn save_collab_copy(&mut self, tx: &mut Tx) {
        self.popover = None;
        self.save_as(tx);
    }

    /// Called once a guest window has written a local copy to a new file. While the session is
    /// live the copy waits on the "Open the local copy" choice; once it has ended, the copy opens.
    pub(super) fn local_copy_saved(&mut self, path: PathBuf) {
        if self.collab.is_guest() {
            self.collab.copy_path = Some(path);
            self.modal = Modal::CopyChoice;
        } else {
            self.open_local_copy(path);
        }
    }

    /// Opens a saved local copy as this window's own editable drawing. A live session is left
    /// first (`perform_document_action` disconnects); the shared drawing is not touched.
    pub(super) fn open_local_copy(&mut self, path: PathBuf) {
        self.collab.copy_path = None;
        let action = match self.read_for_open(&path) {
            Ok(action) => action,
            Err(e) => {
                self.error = Some(e);
                return;
            }
        };
        match self.perform_document_action(action) {
            Ok(()) => self.status = "Opened local copy".into(),
            Err(e) => self.error = Some(e),
        }
    }

    /// "Open the local copy" in the choice: leave the live session and continue in the copy.
    pub fn open_copy_from_choice(&mut self) {
        let path = self.collab.copy_path.clone();
        self.modal = Modal::None;
        match path {
            Some(path) => self.open_local_copy(path),
            None => self.collab.copy_path = None,
        }
    }

    /// "Stay in the live session" in the choice: the copy is saved and left alone.
    pub fn stay_in_live_session(&mut self) {
        self.collab.copy_path = None;
        self.modal = Modal::None;
    }
}

#[cfg(test)]
mod tests {
    use crate::app::tests::rt_for;
    use crate::app::{AppState, Modal, collab::SESSION_ENDED_REFUSAL};
    use crate::persistence;
    use crate::scene::Element;
    use std::time::{Duration, Instant};

    fn rect(id: &str, x: f32, y: f32) -> Element {
        let mut e = Element::new("rect", x, y);
        e.id = id.into();
        e.x = x;
        e.y = y;
        e.w = 100.0;
        e.h = 80.0;
        e
    }

    #[test]
    fn host_and_guest_app_states_sync_bidirectionally_and_keep_file_local() {
        let dir = std::env::temp_dir().join(format!(
            "crtalo-app-collab-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file_path = dir.join("shared.rune-canvas.json");

        let mut initial = crate::app::document::new_drawing();
        initial.meta.title = "Local Shared".into();
        initial.elements.push(rect("host_box", 40.0, 40.0));
        persistence::create_new(&file_path, &initial).unwrap();

        let host_state = crate::app::tests::state();
        let mut host_rt = rt_for(host_state);
        host_rt.poll = Some(crate::app::poll);
        host_rt.state.files_open(file_path.clone());
        assert_eq!(host_rt.state.file.as_ref(), Some(&file_path));

        // Ensure `persistence` is running for the opened file in test state too.
        let (_, bytes) = persistence::load(&file_path).unwrap();
        host_rt.state.persistence = Some(persistence::Persistence::start(
            file_path.clone(),
            bytes,
            host_rt.state.waker.clone(),
        ));

        let clipboard = rune::clipboard::memory();
        host_rt.use_clipboard(&clipboard);
        host_rt.update(|s, tx| s.start_quick_share(tx));
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline && host_rt.state.collab.share_link().is_none() {
            host_rt.frame(0.02);
            std::thread::sleep(Duration::from_millis(20));
        }
        let link = clipboard.text().expect("share copied link");
        assert!(host_rt.state.is_collab_host());

        let mut guest_rt = rt_for(crate::app::tests::state());
        guest_rt.poll = Some(crate::app::poll);
        guest_rt.update(|s, _| s.join_external_link(&link, Some("Alex".into())));

        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            host_rt.frame(0.02);
            guest_rt.frame(0.02);
            if guest_rt.state.is_collab_guest()
                && !guest_rt.state.collab.connecting
                && guest_rt.state.store.document.elements.len() == 1
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(guest_rt.state.is_collab_guest());
        assert!(!guest_rt.state.collab.connecting);
        assert_eq!(guest_rt.state.store.document.elements.len(), 1);
        assert!(
            guest_rt.state.file.is_none(),
            "guest has no local file bound"
        );

        // Guest adds a box and commits -> Host sees it and autosaves to its local file!
        let mut guest_next = guest_rt.state.store.document.clone();
        guest_next.elements.push(rect("guest_box", 300.0, 120.0));
        assert!(guest_rt.state.commit(guest_next));

        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            host_rt.frame(0.02);
            guest_rt.frame(0.02);
            if host_rt
                .state
                .store
                .document
                .elements
                .iter()
                .any(|e| e.id == "guest_box")
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            host_rt
                .state
                .store
                .document
                .elements
                .iter()
                .any(|e| e.id == "guest_box")
        );

        // Flush host persistence and verify the local file on disk has Guest's box.
        host_rt.state.persistence.as_ref().unwrap().flush().unwrap();
        let (on_disk, _) = persistence::load(&file_path).unwrap();
        assert!(on_disk.elements.iter().any(|e| e.id == "guest_box"));

        // Host adds another box -> Guest receives it!
        let mut host_next = host_rt.state.store.document.clone();
        host_next.elements.push(rect("host_box_2", 520.0, 120.0));
        assert!(host_rt.state.commit(host_next));

        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            host_rt.frame(0.02);
            guest_rt.frame(0.02);
            if guest_rt
                .state
                .store
                .document
                .elements
                .iter()
                .any(|e| e.id == "host_box_2")
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(guest_rt.state.store.document.elements.len(), 3);

        // Guest presses Undo -> only Guest's box goes away, Host's two boxes remain!
        guest_rt.state.undo(false);
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            host_rt.frame(0.02);
            guest_rt.frame(0.02);
            if !host_rt
                .state
                .store
                .document
                .elements
                .iter()
                .any(|e| e.id == "guest_box")
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let host_ids: Vec<&str> = host_rt
            .state
            .store
            .document
            .elements
            .iter()
            .map(|e| e.id.as_str())
            .collect();
        assert_eq!(host_ids, vec!["host_box", "host_box_2"]);

        guest_rt.state.stop_collab();
        host_rt.state.stop_collab();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An edit that died with the old connection reaches the host once the guest reconnects.
    #[test]
    fn a_reconnected_guest_resends_edits_the_host_never_acknowledged() {
        use crate::collab::SyncDelta;
        use crate::collab::client::ClientEvent;

        let host_state = crate::app::tests::state();
        let mut host_rt = rt_for(host_state);
        host_rt.poll = Some(crate::app::poll);
        let clipboard = rune::clipboard::memory();
        host_rt.use_clipboard(&clipboard);
        host_rt.update(|s, tx| s.start_quick_share(tx));
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline && host_rt.state.collab.share_link().is_none() {
            host_rt.frame(0.02);
            std::thread::sleep(Duration::from_millis(20));
        }
        let link = clipboard.text().expect("share copied link");

        let mut guest_rt = rt_for(crate::app::tests::state());
        guest_rt.poll = Some(crate::app::poll);
        guest_rt.update(|s, _| s.join_external_link(&link, Some("Ana".into())));
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline
            && (guest_rt.state.collab.connecting || guest_rt.state.collab.my_peer_id.is_empty())
        {
            host_rt.frame(0.02);
            guest_rt.frame(0.02);
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(guest_rt.state.is_collab_guest() && !guest_rt.state.collab.connecting);

        // The stroke was drawn and queued, but the connection carrying it died: the host never
        // saw it, and the guest still shows it.
        let before = guest_rt.state.store.document.clone();
        let mut after = before.clone();
        after.elements.push(rect("lost_stroke", 200.0, 200.0));
        let delta = SyncDelta::between(&before, &after);
        guest_rt.state.commit_without_save(after);
        guest_rt
            .state
            .collab
            .pending_ops
            .push_back(("op_lost".into(), delta));

        // The client reconnects; the host has nothing new since the guest's last seq.
        let peer_id = guest_rt.state.collab.my_peer_id.clone();
        let seq = guest_rt.state.collab.seq;
        let peers = guest_rt.state.collab.peers.clone();
        guest_rt.update(|s, tx| {
            s.handle_guest_event(
                ClientEvent::Connected {
                    peer_id,
                    color_index: 1,
                    seq,
                    access: crate::collab::AccessMode::ReadWrite,
                    read_only_reason: None,
                    snapshot: None,
                    catchup: Vec::new(),
                    peers,
                    jobs: Vec::new(),
                    transport: crate::collab::LinkTransport::DirectP2p,
                },
                tx,
                &mut Vec::new(),
            );
        });
        assert!(
            guest_rt
                .state
                .store
                .document
                .elements
                .iter()
                .any(|e| e.id == "lost_stroke"),
            "the guest keeps its own stroke while it is resent"
        );

        let has = |doc: &crate::scene::Document| doc.elements.iter().any(|e| e.id == "lost_stroke");
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline
            && !(has(&host_rt.state.store.document) && guest_rt.state.collab.pending_ops.is_empty())
        {
            host_rt.frame(0.02);
            guest_rt.frame(0.02);
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            has(&host_rt.state.store.document),
            "the host got the stroke"
        );
        assert!(
            guest_rt.state.collab.pending_ops.is_empty(),
            "the host's commit acknowledged the resent edit"
        );

        guest_rt.state.stop_collab();
        host_rt.state.stop_collab();
    }

    #[test]
    fn stopping_a_share_returns_at_once_and_the_guest_still_gets_the_notice() {
        let (mut host_rt, mut guest_rt) = live_pair();
        // The guest is connected but not being polled, so it cannot answer the notice in time.
        let started = Instant::now();
        host_rt.state.stop_collab();
        let took = started.elapsed();
        assert!(
            // Well under the 2 s session-end grace the old code waited on this thread, with room
            // for a loaded test machine.
            took < Duration::from_secs(1),
            "stopping the share waited {took:?}; the UI thread must not wait"
        );
        settle(&mut host_rt, &mut guest_rt, |g| g.state.collab.is_ended());
        assert_eq!(
            guest_rt.state.collab.ended.as_deref(),
            Some("Host stopped sharing")
        );
        guest_rt.state.stop_collab();
    }

    #[test]
    fn an_ai_result_for_an_ended_window_is_refused_and_the_drawing_stays() {
        use crate::claims::Area;
        use crate::scene::Patch;

        let (mut host_rt, mut guest_rt) = live_pair();
        // A job the guest started before the session ended, as a person's run would be.
        let claim = crate::app::tests::start_job_in(&mut guest_rt.state, "ses_ai", Area::Whole);
        host_rt.state.stop_collab();
        settle(&mut host_rt, &mut guest_rt, |g| g.state.collab.is_ended());
        let before = element_ids(&guest_rt.state.store.document);

        let patch = Patch {
            base_revision: 0,
            operation_id: "ai_after_end".into(),
            summary: "AI result".into(),
            delete_ids: vec![],
            upsert_elements: vec![rect("ai_after_end", 300.0, 120.0)],
            components: None,
            tokens: None,
            named_styles: None,
            lineage: None,
        };
        guest_rt
            .state
            .tx
            .send(crate::ai::Event::Finished {
                session_id: "ses_ai".into(),
                patch: Some(patch),
            })
            .unwrap();
        guest_rt.update(|s, tx| {
            s.poll(tx);
        });

        assert_eq!(
            guest_rt.state.error.as_deref(),
            Some(SESSION_ENDED_REFUSAL),
            "the result is refused with the ended message"
        );
        assert_eq!(element_ids(&guest_rt.state.store.document), before);
        assert!(
            !guest_rt
                .state
                .jobs
                .iter()
                .any(|j| j.claim == claim && j.running()),
            "the refused job is no longer running"
        );
        guest_rt.state.stop_collab();
    }

    #[test]
    fn a_paused_link_makes_the_guest_read_only_until_the_owner_resumes_it() {
        use crate::collab::client::ClientEvent;

        let (mut host_rt, mut guest_rt) = live_pair();
        let peer = guest_rt.state.collab.my_peer_id.clone();
        let seq = guest_rt.state.collab.seq;
        guest_rt.update(|s, tx| {
            s.handle_guest_event(
                ClientEvent::Reconnecting {
                    reason: format!("{} — retrying…", crate::collab::LINK_PAUSED),
                },
                tx,
                &mut Vec::new(),
            );
        });
        assert!(
            guest_rt.state.collab.is_ended(),
            "a paused link ends editing"
        );
        let mut paused_edit = guest_rt.state.store.document.clone();
        paused_edit
            .elements
            .push(rect("while_paused", 300.0, 120.0));
        assert!(
            !guest_rt.state.commit(paused_edit),
            "edits are refused while paused"
        );

        guest_rt.update(|s, tx| {
            s.handle_guest_event(
                ClientEvent::Connected {
                    peer_id: peer,
                    color_index: 1,
                    seq,
                    access: crate::collab::AccessMode::ReadWrite,
                    read_only_reason: None,
                    snapshot: None,
                    catchup: Vec::new(),
                    peers: Vec::new(),
                    jobs: Vec::new(),
                    transport: crate::collab::LinkTransport::DirectP2p,
                },
                tx,
                &mut Vec::new(),
            );
        });
        assert!(
            !guest_rt.state.collab.is_ended(),
            "a resumed link is live again"
        );
        let mut resumed_edit = guest_rt.state.store.document.clone();
        resumed_edit
            .elements
            .push(rect("after_resume", 300.0, 120.0));
        assert!(
            guest_rt.state.commit(resumed_edit),
            "editing returns after the resume"
        );

        host_rt.state.stop_collab();
        guest_rt.state.stop_collab();
    }

    #[test]
    fn a_revoked_link_ends_the_guest_for_good() {
        use crate::collab::client::ClientEvent;

        let (mut host_rt, mut guest_rt) = live_pair();
        guest_rt.update(|s, tx| {
            s.handle_guest_event(
                ClientEvent::SessionEnded {
                    reason: crate::collab::service_host::REASON_REVOKED.to_owned(),
                },
                tx,
                &mut Vec::new(),
            );
        });
        assert_eq!(
            guest_rt.state.collab.ended.as_deref(),
            Some(crate::collab::service_host::REASON_REVOKED)
        );
        let mut next = guest_rt.state.store.document.clone();
        next.elements.push(rect("after_revoke", 300.0, 120.0));
        assert!(
            !guest_rt.state.commit(next),
            "a revoked guest stays read-only"
        );

        host_rt.state.stop_collab();
        guest_rt.state.stop_collab();
    }

    /// A host with a room, and a guest joined to it and connected.
    // Keep two full editor runtimes off the test thread’s limited debug stack.
    type TestWindow = Box<rune::Runtime<AppState>>;

    fn live_pair() -> (TestWindow, TestWindow) {
        let mut host_rt = Box::new(rt_for(crate::app::tests::state()));
        host_rt.poll = Some(crate::app::poll);
        let clipboard = rune::clipboard::memory();
        host_rt.use_clipboard(&clipboard);
        host_rt.update(|s, tx| s.start_quick_share(tx));
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline && host_rt.state.collab.share_link().is_none() {
            host_rt.frame(0.02);
            std::thread::sleep(Duration::from_millis(20));
        }
        let link = clipboard.text().expect("share copied link");

        let mut guest_rt = Box::new(rt_for(crate::app::tests::state()));
        guest_rt.poll = Some(crate::app::poll);
        guest_rt.update(|s, _| s.join_external_link(&link, Some("Ana".into())));
        settle(&mut host_rt, &mut guest_rt, |g| {
            g.state.is_collab_guest()
                && !g.state.collab.connecting
                && !g.state.collab.my_peer_id.is_empty()
        });
        assert!(guest_rt.state.is_collab_guest(), "the guest connected");
        (host_rt, guest_rt)
    }

    /// Runs both windows until `done` holds for the guest, or ten seconds pass.
    fn settle(
        host_rt: &mut rune::Runtime<AppState>,
        guest_rt: &mut rune::Runtime<AppState>,
        done: impl Fn(&rune::Runtime<AppState>) -> bool,
    ) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline && !done(guest_rt) {
            host_rt.frame(0.02);
            guest_rt.frame(0.02);
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Saves the guest window's drawing to a new file in `dir` through the Save dialog.
    fn save_guest_copy(
        rt: &mut rune::Runtime<AppState>,
        dir: &std::path::Path,
    ) -> std::path::PathBuf {
        rt.update(|s, tx| s.save_collab_copy(tx));
        let dialog = rt.state.files.as_mut().expect("the Save dialog opens");
        dialog.folder = dir.to_path_buf();
        dialog.name = rune::TextEdit::new("local-copy");
        let path = dialog.target().expect("a file name");
        rt.update(|s, _| s.files_save());
        path
    }

    fn element_ids(doc: &crate::scene::Document) -> Vec<String> {
        doc.elements.iter().map(|e| e.id.clone()).collect()
    }

    #[test]
    fn a_guest_edit_after_the_host_stops_is_refused_and_the_drawing_stays() {
        let (mut host_rt, mut guest_rt) = live_pair();
        host_rt.state.stop_collab();
        settle(&mut host_rt, &mut guest_rt, |g| g.state.collab.is_ended());
        assert_eq!(
            guest_rt.state.collab.ended.as_deref(),
            Some("Host stopped sharing")
        );
        assert!(!guest_rt.state.is_collab_guest());
        let before = element_ids(&guest_rt.state.store.document);

        let mut next = guest_rt.state.store.document.clone();
        next.elements.push(rect("after_end", 300.0, 120.0));
        assert!(
            !guest_rt.state.commit(next),
            "an ended window refuses edits"
        );
        assert_eq!(guest_rt.state.status, SESSION_ENDED_REFUSAL);
        guest_rt.update(|s, _| s.undo(false));
        assert_eq!(element_ids(&guest_rt.state.store.document), before);
        assert!(guest_rt.state.collab.pending_ops.is_empty());

        host_rt.state.stop_collab();
        guest_rt.state.stop_collab();
    }

    #[test]
    fn a_dropped_guest_keeps_editing_while_it_reconnects() {
        use crate::collab::client::ClientEvent;

        let (mut host_rt, mut guest_rt) = live_pair();
        guest_rt.update(|s, tx| {
            s.handle_guest_event(
                ClientEvent::Reconnecting {
                    reason: "Connection lost — retrying…".into(),
                },
                tx,
                &mut Vec::new(),
            );
        });
        assert!(!guest_rt.state.collab.is_ended(), "a drop is not an end");
        assert!(guest_rt.state.collab.read_only_refusal().is_none());

        let mut next = guest_rt.state.store.document.clone();
        next.elements.push(rect("dropped_edit", 300.0, 120.0));
        assert!(
            guest_rt.state.commit(next),
            "edits are kept while reconnecting"
        );
        assert_eq!(guest_rt.state.collab.pending_ops.len(), 1);

        host_rt.state.stop_collab();
        guest_rt.state.stop_collab();
    }

    #[test]
    fn a_live_guest_copy_offers_a_choice_and_opening_it_leaves_the_session() {
        let dir = std::env::temp_dir().join(format!(
            "crtalo-copy-open-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let (mut host_rt, mut guest_rt) = live_pair();
        let mut next = guest_rt.state.store.document.clone();
        next.elements.push(rect("copy_box", 300.0, 120.0));
        assert!(guest_rt.state.commit(next));

        let copy = save_guest_copy(&mut guest_rt, &dir);
        assert!(copy.exists(), "the copy is a file of its own");
        assert_eq!(guest_rt.state.modal, Modal::CopyChoice);
        assert!(
            guest_rt.state.is_collab_guest(),
            "the session goes on until a choice"
        );
        assert!(
            guest_rt.state.file.is_none(),
            "the shared drawing has no file here"
        );

        guest_rt.update(|s, _| s.open_copy_from_choice());
        assert!(
            !guest_rt.state.is_collab_guest(),
            "opening the copy leaves the session"
        );
        assert!(!guest_rt.state.collab.is_ended());
        assert_eq!(guest_rt.state.modal, Modal::None);
        assert_eq!(guest_rt.state.file.as_ref(), Some(&copy));
        assert!(
            guest_rt
                .state
                .store
                .document
                .elements
                .iter()
                .any(|e| e.id == "copy_box")
        );

        let mut edited = guest_rt.state.store.document.clone();
        edited.elements.push(rect("after_open", 500.0, 120.0));
        assert!(guest_rt.state.commit(edited), "the copy is editable");
        guest_rt
            .state
            .persistence
            .as_ref()
            .unwrap()
            .flush()
            .unwrap();
        let (on_disk, _) = persistence::load(&copy).unwrap();
        assert!(on_disk.elements.iter().any(|e| e.id == "after_open"));
        assert!(
            host_rt.state.is_collab_host(),
            "the host's room is unaffected"
        );

        host_rt.state.stop_collab();
        guest_rt.state.stop_collab();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn staying_in_the_live_session_keeps_the_copy_as_its_own_file() {
        let dir = std::env::temp_dir().join(format!(
            "crtalo-copy-stay-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let (mut host_rt, mut guest_rt) = live_pair();

        let copy = save_guest_copy(&mut guest_rt, &dir);
        assert_eq!(guest_rt.state.modal, Modal::CopyChoice);
        guest_rt.update(|s, _| s.stay_in_live_session());
        assert_eq!(guest_rt.state.modal, Modal::None);
        assert!(copy.exists());
        assert!(
            guest_rt.state.is_collab_guest(),
            "the window stays in the session"
        );
        assert!(guest_rt.state.file.is_none());
        assert!(guest_rt.state.collab.copy_path.is_none());

        let mut next = guest_rt.state.store.document.clone();
        next.elements.push(rect("stay_box", 300.0, 120.0));
        assert!(guest_rt.state.commit(next));
        // The guest's edit is acknowledged, then the host applies it to its own drawing.
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline
            && !host_rt
                .state
                .store
                .document
                .elements
                .iter()
                .any(|e| e.id == "stay_box")
        {
            host_rt.frame(0.02);
            guest_rt.frame(0.02);
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            host_rt
                .state
                .store
                .document
                .elements
                .iter()
                .any(|e| e.id == "stay_box"),
            "the live session still takes edits"
        );

        host_rt.state.stop_collab();
        guest_rt.state.stop_collab();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn saving_a_copy_after_the_session_ended_opens_it_directly() {
        let dir = std::env::temp_dir().join(format!(
            "crtalo-copy-ended-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let (mut host_rt, mut guest_rt) = live_pair();
        host_rt.state.stop_collab();
        settle(&mut host_rt, &mut guest_rt, |g| g.state.collab.is_ended());

        let copy = save_guest_copy(&mut guest_rt, &dir);
        assert!(copy.exists());
        assert_eq!(guest_rt.state.modal, Modal::None, "no question once ended");
        assert_eq!(guest_rt.state.file.as_ref(), Some(&copy));
        assert!(
            !guest_rt.state.collab.is_ended(),
            "the copy is editable again"
        );
        assert!(guest_rt.state.collab.read_only_refusal().is_none());

        let mut edited = guest_rt.state.store.document.clone();
        edited.elements.push(rect("copy_after_end", 300.0, 120.0));
        assert!(guest_rt.state.commit(edited));

        guest_rt.state.stop_collab();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A copy of `host` (a fork, so it merges back against it) with one element added.
    fn copy_with_added(
        host: &crate::scene::Document,
        id: &str,
        x: f32,
        y: f32,
    ) -> crate::scene::Document {
        let mut source = host.clone();
        let mut copy = crate::merge::lineage::fork(
            &mut source,
            crate::merge::lineage::ForkHow::LiveCopy,
            "Ana",
            crate::merge::lineage::now_ms(),
        );
        copy.meta.title = "Ana's copy".into();
        copy.elements.push(rect(id, x, y));
        copy
    }

    /// Runs both windows for a fixed number of frames (for checks that wait on nothing).
    fn run_frames(
        host_rt: &mut rune::Runtime<AppState>,
        guest_rt: &mut rune::Runtime<AppState>,
        n: usize,
    ) {
        for _ in 0..n {
            host_rt.frame(0.02);
            guest_rt.frame(0.02);
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn has_element(rt: &rune::Runtime<AppState>, id: &str) -> bool {
        rt.state.store.document.elements.iter().any(|e| e.id == id)
    }

    fn element_x(rt: &rune::Runtime<AppState>, id: &str) -> Option<f32> {
        rt.state
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == id)
            .map(|e| e.x)
    }

    #[test]
    fn a_merge_holds_the_room_claim_until_it_is_cancelled() {
        let (mut host_rt, mut guest_rt) = live_pair();
        host_rt.update(|s, _| {
            let mut doc = s.store.document.clone();
            doc.elements.push(rect("shared_box", 40.0, 40.0));
            s.commit_without_save(doc);
        });
        let theirs = copy_with_added(&host_rt.state.store.document, "copy_box", 400.0, 40.0);
        // Modify an existing element on both sides so the merge requires review and holds a room claim.
        let mut theirs = theirs;
        theirs.elements[0].y += 50.0;
        host_rt.update(|s, _| {
            let mut doc = s.store.document.clone();
            doc.elements[0].x += 50.0;
            s.commit_without_save(doc);
        });
        host_rt
            .update(|s, _| s.begin_merge(theirs, None, false, crate::app::merge::Stage::Reviewing));
        assert!(host_rt.state.merge.is_some(), "{:?}", host_rt.state.error);
        assert!(host_rt.state.merge.as_ref().unwrap().claim.is_some());

        settle(&mut host_rt, &mut guest_rt, |g| {
            !g.state.collab.remote_working_jobs().is_empty()
        });
        let job = guest_rt.state.collab.remote_working_jobs()[0].clone();
        assert!(job.merge, "the room sees a merge, not an AI job");
        assert_eq!(job.label, "Merging Ana's copy");
        assert!(
            guest_rt
                .state
                .claims
                .iter()
                .any(|c| c.label == "Merging Ana's copy"),
            "the guest holds the frame locally too"
        );

        host_rt.update(|s, _| s.cancel_merge());
        assert!(host_rt.state.merge.is_none());
        settle(&mut host_rt, &mut guest_rt, |g| {
            g.state.collab.remote_working_jobs().is_empty()
        });
        assert!(
            guest_rt.state.collab.remote_working_jobs().is_empty(),
            "Cancel releases the claim"
        );
        assert!(
            !guest_rt
                .state
                .claims
                .iter()
                .any(|c| c.label.starts_with("Merging"))
        );
        assert!(
            !has_element(&guest_rt, "copy_box"),
            "Cancel applies nothing"
        );

        host_rt.state.stop_collab();
        guest_rt.state.stop_collab();
    }

    #[test]
    fn applying_a_merge_sends_one_op_and_releases_the_claim() {
        let (mut host_rt, mut guest_rt) = live_pair();
        host_rt.update(|s, _| {
            let mut doc = s.store.document.clone();
            doc.elements.push(rect("shared_box", 40.0, 40.0));
            s.commit_without_save(doc);
        });
        let theirs = copy_with_added(&host_rt.state.store.document, "copy_box", 400.0, 40.0);
        // Modify an existing element on both sides so the merge requires review and holds a room claim.
        let mut theirs = theirs;
        theirs.elements[0].y += 50.0;
        host_rt.update(|s, _| {
            let mut doc = s.store.document.clone();
            doc.elements[0].x += 50.0;
            s.commit_without_save(doc);
        });
        host_rt
            .update(|s, _| s.begin_merge(theirs, None, false, crate::app::merge::Stage::Reviewing));
        settle(&mut host_rt, &mut guest_rt, |g| {
            !g.state.collab.remote_working_jobs().is_empty()
        });

        host_rt.update(|s, _| s.apply_merge(true));
        assert!(host_rt.state.merge.is_none(), "{:?}", host_rt.state.error);
        assert!(has_element(&host_rt, "copy_box"));
        settle(&mut host_rt, &mut guest_rt, |g| {
            g.state
                .store
                .document
                .elements
                .iter()
                .any(|e| e.id == "copy_box")
                && g.state.collab.remote_working_jobs().is_empty()
        });
        assert!(
            has_element(&guest_rt, "copy_box"),
            "the room received the result"
        );
        assert!(
            guest_rt.state.collab.remote_working_jobs().is_empty(),
            "Apply releases the claim"
        );

        host_rt.state.stop_collab();
        guest_rt.state.stop_collab();
    }

    #[test]
    fn a_peer_edit_inside_the_merge_claim_is_refused() {
        let (mut host_rt, mut guest_rt) = live_pair();
        host_rt.update(|s, _| {
            let mut doc = s.store.document.clone();
            doc.elements.push(rect("shared_box", 40.0, 40.0));
            s.commit_without_save(doc);
        });
        let theirs = copy_with_added(&host_rt.state.store.document, "copy_box", 400.0, 40.0);
        // Modify an existing element on both sides so the merge requires review and holds a room claim.
        let mut theirs = theirs;
        theirs.elements[0].y += 50.0;
        host_rt.update(|s, _| {
            let mut doc = s.store.document.clone();
            doc.elements[0].x += 50.0;
            s.commit_without_save(doc);
        });
        host_rt
            .update(|s, _| s.begin_merge(theirs, None, false, crate::app::merge::Stage::Reviewing));
        settle(&mut host_rt, &mut guest_rt, |g| {
            !g.state.collab.remote_working_jobs().is_empty()
        });

        let mut inside = guest_rt.state.store.document.clone();
        inside.elements.push(rect("guest_inside", 420.0, 60.0));
        assert!(
            !guest_rt.state.commit(inside),
            "an edit inside the merge's area is refused"
        );
        let message = guest_rt.state.error.clone().unwrap_or_default();
        assert!(
            message.contains("merging a copy"),
            "the refusal says why: {message}"
        );
        assert!(!has_element(&guest_rt, "guest_inside"));

        let mut outside = guest_rt.state.store.document.clone();
        outside.elements.push(rect("guest_outside", 900.0, 600.0));
        assert!(
            guest_rt.state.commit(outside),
            "edits outside the claim go ahead"
        );

        host_rt.update(|s, _| s.cancel_merge());
        host_rt.state.stop_collab();
        guest_rt.state.stop_collab();
    }

    #[test]
    fn a_merge_is_refused_in_a_view_only_or_ended_window() {
        use crate::collab::AccessMode;
        let (mut host_rt, mut guest_rt) = live_pair();
        host_rt.update(|s, _| s.set_collab_access(AccessMode::ReadOnly));
        settle(&mut host_rt, &mut guest_rt, |g| {
            g.state.collab.access == AccessMode::ReadOnly
        });
        let theirs = copy_with_added(&host_rt.state.store.document, "copy_box", 400.0, 40.0);

        guest_rt.update(|s, _| {
            s.begin_merge(
                theirs.clone(),
                None,
                false,
                crate::app::merge::Stage::Reviewing,
            )
        });
        assert!(
            guest_rt.state.merge.is_none(),
            "a view-only window cannot merge"
        );
        assert!(
            guest_rt
                .state
                .error
                .clone()
                .unwrap_or_default()
                .contains("View-only"),
            "{:?}",
            guest_rt.state.error
        );
        guest_rt.update(|s, _| {
            s.begin_merge(
                theirs.clone(),
                None,
                true,
                crate::app::merge::Stage::Reviewing,
            )
        });
        assert!(
            guest_rt
                .state
                .merge
                .as_ref()
                .is_some_and(|r| r.compare && r.claim.is_none()),
            "Compare only reads, so it takes no claim"
        );
        guest_rt.update(|s, _| s.cancel_merge());

        host_rt.update(|s, _| s.set_collab_access(AccessMode::ReadWrite));
        host_rt.update(|s, _| s.stop_collab());
        settle(&mut host_rt, &mut guest_rt, |g| g.state.collab.is_ended());
        assert!(guest_rt.state.collab.is_ended());
        guest_rt
            .update(|s, _| s.begin_merge(theirs, None, false, crate::app::merge::Stage::Reviewing));
        assert!(
            guest_rt.state.merge.is_none(),
            "an ended window cannot merge"
        );
        assert_eq!(guest_rt.state.error.as_deref(), Some(SESSION_ENDED_REFUSAL));
        guest_rt.state.stop_collab();
    }

    #[test]
    fn a_live_copy_records_the_room_state_and_merges_back_three_way() {
        let dir = std::env::temp_dir().join(format!(
            "crtalo-copy-base-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let (mut host_rt, mut guest_rt) = live_pair();
        let mut with_room = host_rt.state.store.document.clone();
        with_room.elements.push(rect("room_box", 40.0, 40.0));
        assert!(host_rt.state.commit(with_room));
        settle(&mut host_rt, &mut guest_rt, |g| has_element(g, "room_box"));

        // The guest's window holds an element the room does not have yet.
        let mut local = guest_rt.state.store.document.clone();
        local.elements.push(rect("guest_only", 300.0, 120.0));
        guest_rt.state.commit_without_save(local);

        let copy = save_guest_copy(&mut guest_rt, &dir);
        let (copy_doc, _) = persistence::load(&copy).unwrap();
        let lineage = copy_doc
            .meta
            .lineage
            .as_ref()
            .expect("the copy has lineage");
        let fork = lineage.fork.as_ref().expect("the copy is a fork");
        assert_eq!(fork.how, crate::merge::lineage::ForkHow::LiveCopy);
        let base = crate::merge::lineage::base_snapshot(lineage).expect("the copy has a base");
        let room_ids = element_ids(&host_rt.state.store.document);
        assert_eq!(
            element_ids(&base),
            room_ids,
            "the base is the room's state, not the guest's own edits"
        );
        assert!(
            copy_doc.elements.iter().any(|e| e.id == "guest_only"),
            "the copy keeps its edits"
        );

        let mut opened = Ok(());
        host_rt.update(|s, _| opened = s.merge_file(copy.clone(), false));
        opened.expect("the copy merges into the room's drawing");
        assert!(
            host_rt.state.merge.is_none(),
            "clean three-way merge auto-applies without review"
        );
        assert!(has_element(&host_rt, "guest_only"));
        host_rt.state.stop_collab();
        guest_rt.state.stop_collab();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The host shares `shared` (at x 40); the guest's window has moved it to x 300 while the connection
    /// was down, unconfirmed, and the room has moved it to x 10 meanwhile.
    fn reconnect_setup(extra_guest_box: bool) -> (TestWindow, TestWindow) {
        let (mut host_rt, mut guest_rt) = live_pair();
        let mut with_shared = host_rt.state.store.document.clone();
        with_shared.elements.push(rect("shared", 40.0, 40.0));
        assert!(host_rt.state.commit(with_shared));
        settle(&mut host_rt, &mut guest_rt, |g| has_element(g, "shared"));
        let before = guest_rt.state.store.document.clone();
        let mut moved = before.clone();
        if extra_guest_box {
            moved.elements.push(rect("guest_box", 600.0, 300.0));
        } else {
            moved
                .elements
                .iter_mut()
                .find(|e| e.id == "shared")
                .unwrap()
                .x = 300.0;
        }
        let delta = crate::collab::SyncDelta::between(&before, &moved);
        guest_rt.state.commit_without_save(moved);
        guest_rt
            .state
            .collab
            .pending_ops
            .push_back(("op_unconfirmed".into(), delta));
        (host_rt, guest_rt)
    }

    /// The guest's connection comes back with the room's `snapshot` (the room moved on meanwhile).
    fn reconnect(guest_rt: &mut rune::Runtime<AppState>, snapshot: crate::scene::Document) {
        use crate::collab::client::ClientEvent;
        let peer_id = guest_rt.state.collab.my_peer_id.clone();
        let seq = guest_rt.state.collab.seq;
        let peers = guest_rt.state.collab.peers.clone();
        guest_rt.update(|s, tx| {
            s.handle_guest_event(
                ClientEvent::Connected {
                    peer_id,
                    color_index: 1,
                    seq,
                    access: crate::collab::AccessMode::ReadWrite,
                    read_only_reason: None,
                    snapshot: Some(snapshot),
                    catchup: Vec::new(),
                    peers,
                    jobs: Vec::new(),
                    transport: crate::collab::LinkTransport::DirectP2p,
                },
                tx,
                &mut Vec::new(),
            );
        });
    }

    #[test]
    fn a_reconnect_with_overlapping_edits_opens_the_review_and_does_not_resend() {
        let (mut host_rt, mut guest_rt) = reconnect_setup(false);
        let mut room = guest_rt.state.collab.confirmed_doc.clone().unwrap();
        room.elements
            .iter_mut()
            .find(|e| e.id == "shared")
            .unwrap()
            .x = 10.0;
        reconnect(&mut guest_rt, room);

        let review = guest_rt
            .state
            .merge
            .as_ref()
            .expect("the reconnect opens the review");
        assert_eq!(review.name, crate::app::merge::RECONNECT_TITLE);
        assert_eq!(review.reconnect, Some(1));
        assert_eq!(
            review.conflicts(),
            1,
            "the same element moved on both sides"
        );
        assert!(
            guest_rt.state.collab.pending_ops.is_empty(),
            "the edit is not resent"
        );
        assert_eq!(
            element_x(&guest_rt, "shared"),
            Some(10.0),
            "the window shows the room's drawing as ours"
        );

        run_frames(&mut host_rt, &mut guest_rt, 40);
        assert_eq!(
            element_x(&host_rt, "shared"),
            Some(40.0),
            "the room never got the unconfirmed edit"
        );

        guest_rt.update(|s, _| s.request_cancel_merge());
        assert_eq!(
            guest_rt.state.modal,
            Modal::DiscardEdits,
            "Cancel asks before it drops edits"
        );
        assert!(guest_rt.state.merge.is_some());
        guest_rt.update(|s, _| s.keep_reviewing());
        assert!(guest_rt.state.merge.is_some(), "Keep reviewing goes on");
        guest_rt.update(|s, _| s.request_cancel_merge());
        guest_rt.update(|s, _| s.discard_reconnect_edits());
        assert!(guest_rt.state.merge.is_none());
        assert_eq!(element_x(&guest_rt, "shared"), Some(10.0));
        assert!(!has_element(&host_rt, "guest_box"));

        host_rt.state.stop_collab();
        guest_rt.state.stop_collab();
    }

    #[test]
    fn a_reconnect_without_overlap_resends_the_unconfirmed_edits() {
        let (mut host_rt, mut guest_rt) = reconnect_setup(true);
        let mut room = guest_rt.state.collab.confirmed_doc.clone().unwrap();
        room.elements
            .iter_mut()
            .find(|e| e.id == "shared")
            .unwrap()
            .x = 10.0;
        reconnect(&mut guest_rt, room);

        assert!(
            guest_rt.state.merge.is_none(),
            "nothing overlaps, so there is no review"
        );
        assert_eq!(
            guest_rt.state.collab.pending_ops.len(),
            1,
            "the edit waits for the room's ack"
        );
        // The host stores the edit on its next frame, after the guest's ack: wait for both.
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline
            && !(has_element(&host_rt, "guest_box") && guest_rt.state.collab.pending_ops.is_empty())
        {
            host_rt.frame(0.02);
            guest_rt.frame(0.02);
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            has_element(&host_rt, "guest_box"),
            "the room got the resent edit"
        );
        assert!(guest_rt.state.collab.pending_ops.is_empty());

        host_rt.state.stop_collab();
        guest_rt.state.stop_collab();
    }

    #[test]
    fn merge_a_copy_opens_the_file_chooser_then_the_review() {
        let dir = std::env::temp_dir().join(format!(
            "crtalo-merge-copy-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let ours_path = dir.join("ours.rune-canvas.json");
        let copy_path = dir.join("copy.rune-canvas.json");
        let mut ours = crate::app::document::new_drawing();
        ours.meta.title = "Ours".into();
        ours.elements.push(rect("ours_box", 40.0, 40.0));
        crate::merge::lineage::ensure_drawing_id(&mut ours);
        let mut copy = copy_with_added(&ours, "copy_box", 400.0, 40.0);
        copy.elements[0].y += 50.0;
        ours.elements[0].x += 50.0;
        persistence::create_new(&ours_path, &ours).unwrap();
        persistence::create_new(&copy_path, &copy).unwrap();

        let mut rt = rt_for(crate::app::tests::state());
        rt.state.files_open(ours_path.clone());
        rt.update(|s, tx| s.merge_a_copy_into_link(tx, ours_path.clone()));
        assert_eq!(
            rt.state.files.as_ref().and_then(|d| d.merge_compare),
            Some(false),
            "the file chooser opens to merge"
        );
        rt.update(|s, _| s.files_open(copy_path.clone()));
        let review = rt.state.merge.as_ref().expect("the copy's review opens");
        assert_eq!(review.stage, crate::app::merge::Stage::Choosing);
        rt.update(|s, _| s.review_merge());
        assert_eq!(
            rt.state.merge.as_ref().unwrap().stage,
            crate::app::merge::Stage::Reviewing
        );

        rt.update(|s, _| s.cancel_merge());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
