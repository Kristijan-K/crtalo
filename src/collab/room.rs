//! Authoritative in-memory room state machine for Live Share.
//!
//! Pure, synchronous, and free of network I/O so `collab/host.rs` can hold the lock for
//! microseconds to order edits, check room-wide AI `Claims`, and compute catch-up slices.
use super::{
    AccessMode, CommittedOp, HOST_PEER_ID, LinkTransport, PeerInfo, RemoteJobStatus, RoomAiJob,
    SyncDelta, unix_now_ms,
};
use crate::ai::Mode as AiMode;
use crate::app::jobs::PALETTE_SIZE;
use crate::canvas_api::geometry::element_bounds;
use crate::claims::{Area, Claim, ClaimState, Claims, Holder};
use crate::scene::Document;
use std::collections::{HashMap, HashSet, VecDeque};

const MAX_OP_LOG: usize = 500;

pub struct HostRoom {
    pub doc: Document,
    pub seq: u64,
    pub access: AccessMode,
    op_log: VecDeque<CommittedOp>,
    pub claims: Claims,
    pub peers: Vec<PeerInfo>,
    next_color: usize,
    pub jobs: HashMap<String, RoomAiJob>,
    claim_to_job: HashMap<u64, String>,
    job_to_claim: HashMap<String, u64>,
    /// Peers that proved ownership of a persistent link. Only these may change access or kick.
    pub owners: HashSet<String>,
}

pub struct DisconnectOutcome {
    pub peer: PeerInfo,
    pub settled_jobs: Vec<String>,
    pub promoted_jobs: Vec<RoomAiJob>,
}

pub struct AiFinishOutcome {
    pub committed: Option<CommittedOp>,
    pub status: RemoteJobStatus,
    pub promoted_jobs: Vec<RoomAiJob>,
}

impl HostRoom {
    pub fn new(doc: Document, host_name: String) -> Self {
        let host = PeerInfo {
            id: HOST_PEER_ID.to_owned(),
            name: host_name,
            color_index: 0,
            is_host: true,
            transport: LinkTransport::DirectP2p,
            cursor: None,
            selected: Vec::new(),
            editing_text: false,
            online: true,
        };
        Self {
            doc,
            seq: 0,
            access: AccessMode::ReadWrite,
            op_log: VecDeque::new(),
            claims: Claims::default(),
            peers: vec![host],
            next_color: 1,
            jobs: HashMap::new(),
            claim_to_job: HashMap::new(),
            job_to_claim: HashMap::new(),
            owners: HashSet::new(),
        }
    }

    pub fn register_peer(
        &mut self,
        requested_id: Option<String>,
        name: String,
        transport: LinkTransport,
    ) -> PeerInfo {
        let clean_name = sanitize_name(&name);
        if let Some(id) = requested_id
            && !id.is_empty()
            && id != HOST_PEER_ID
        {
            if let Some(existing) = self.peers.iter_mut().find(|p| p.id == id) {
                existing.name = clean_name;
                existing.transport = transport;
                existing.online = true;
                return existing.clone();
            }
            let peer = self.new_guest(id, clean_name, transport);
            self.peers.push(peer.clone());
            return peer;
        }
        let id = format!("peer_{}", uuid::Uuid::new_v4().simple());
        let peer = self.new_guest(id, clean_name, transport);
        self.peers.push(peer.clone());
        peer
    }

    fn new_guest(&mut self, id: String, name: String, transport: LinkTransport) -> PeerInfo {
        let color_index = self.next_color % PALETTE_SIZE.max(1);
        self.next_color = self.next_color.wrapping_add(1);
        PeerInfo {
            id,
            name,
            color_index,
            is_host: false,
            transport,
            cursor: None,
            selected: Vec::new(),
            editing_text: false,
            online: true,
        }
    }

    pub fn peer(&self, peer_id: &str) -> Option<&PeerInfo> {
        self.peers.iter().find(|p| p.id == peer_id)
    }

    pub fn update_transport(
        &mut self,
        peer_id: &str,
        transport: LinkTransport,
    ) -> Option<PeerInfo> {
        let peer = self.peers.iter_mut().find(|p| p.id == peer_id)?;
        if peer.transport != transport {
            peer.transport = transport;
            Some(peer.clone())
        } else {
            None
        }
    }

    /// Records a peer's presence and returns whether it changed. An unchanged sample (a
    /// legacy guest resending a stationary cursor) is a duplicate: callers skip the
    /// broadcast and the peer-list event it would otherwise fan out to the whole room.
    pub fn update_presence(
        &mut self,
        peer_id: &str,
        cursor: Option<[f32; 2]>,
        selected: Vec<String>,
        editing_text: bool,
    ) -> bool {
        let Some(peer) = self.peers.iter_mut().find(|p| p.id == peer_id) else {
            return false;
        };
        if peer.cursor == cursor && peer.selected == selected && peer.editing_text == editing_text {
            return false;
        }
        peer.cursor = cursor;
        peer.selected = selected;
        peer.editing_text = editing_text;
        true
    }

    pub fn disconnect_peer(&mut self, peer_id: &str) -> Option<DisconnectOutcome> {
        let idx = self
            .peers
            .iter()
            .position(|p| p.id == peer_id && !p.is_host)?;
        let peer = self.peers.remove(idx);

        let settled_jobs: Vec<String> = self
            .jobs
            .values()
            .filter(|j| j.peer_id == peer_id)
            .map(|j| j.job_id.clone())
            .collect();
        let mut released_claims = Vec::new();
        for job_id in &settled_jobs {
            self.jobs.remove(job_id);
            if let Some(cid) = self.job_to_claim.remove(job_id) {
                self.claim_to_job.remove(&cid);
                released_claims.push(cid);
            }
        }
        let promoted_ids = if released_claims.is_empty() {
            Vec::new()
        } else {
            self.claims
                .release_matching(|c| released_claims.contains(&c.id))
        };
        let promoted_jobs = self.promote_jobs(promoted_ids);
        Some(DisconnectOutcome {
            peer,
            settled_jobs,
            promoted_jobs,
        })
    }

    /// Returns either `(None, catchup_ops)` if `last_seq` is covered by the ring buffer, or
    /// `(Some(full_doc), [])` when a full snapshot is required.
    pub fn catchup_since(&self, last_seq: Option<u64>) -> (Option<Document>, Vec<CommittedOp>) {
        if let Some(since) = last_seq
            && since <= self.seq
        {
            if since == self.seq {
                return (None, Vec::new());
            }
            if let Some(first) = self.op_log.front()
                && first.seq <= since + 1
            {
                let ops = self
                    .op_log
                    .iter()
                    .filter(|op| op.seq > since)
                    .cloned()
                    .collect();
                return (None, ops);
            }
        }
        (Some(self.doc.clone()), Vec::new())
    }

    /// Applies a human edit delta from `author_id`, checking room access and active AI claims.
    pub fn submit_op(
        &mut self,
        author_id: &str,
        op_id: String,
        delta: SyncDelta,
        is_host: bool,
    ) -> Result<CommittedOp, String> {
        if !is_host && self.access != AccessMode::ReadWrite {
            return Err("View-only session: ask the host for edit access.".into());
        }
        if let Some(reason) = self.claim_conflict(&delta, None) {
            return Err(reason);
        }
        self.commit_delta(author_id, op_id, delta)
    }

    /// The commit a peer's op id already has, if the room still remembers it. A resent edit is
    /// answered with this commit instead of being applied again.
    pub fn committed_op(&self, author_id: &str, op_id: &str) -> Option<CommittedOp> {
        self.op_log
            .iter()
            .rev()
            .find(|op| op.op_id == op_id && op.author_id == author_id)
            .cloned()
    }

    fn commit_delta(
        &mut self,
        author_id: &str,
        op_id: String,
        delta: SyncDelta,
    ) -> Result<CommittedOp, String> {
        if delta.is_empty() {
            return Err("Empty change".into());
        }
        let next = delta.apply(&self.doc, true)?;
        let canonical = SyncDelta::between(&self.doc, &next);
        self.doc = next;
        self.seq = self.seq.saturating_add(1);
        let op = CommittedOp {
            seq: self.seq,
            op_id,
            author_id: author_id.to_owned(),
            delta: canonical,
        };
        self.op_log.push_back(op.clone());
        while self.op_log.len() > MAX_OP_LOG {
            self.op_log.pop_front();
        }
        Ok(op)
    }

    /// Checks whether `delta` collides with any active AI claim (optionally excluding `own_claim`).
    fn claim_conflict(&self, delta: &SyncDelta, own_claim: Option<u64>) -> Option<String> {
        let mut active = self
            .claims
            .iter()
            .filter(|c| Some(c.id) != own_claim)
            .peekable();
        active.peek()?;

        let touched = delta.touched_ids();
        let meta_changed = delta.meta.is_some();
        let library_changed = delta.library.is_some();

        for claim in self.claims.iter().filter(|c| Some(c.id) != own_claim) {
            if claim.area.is_whole() && (meta_changed || library_changed || !touched.is_empty()) {
                return Some(claim_message(claim));
            }
            if touched.iter().any(|id| claim.ids.contains(id)) {
                return Some(claim_message(claim));
            }
            if let Some(area_rect) = claim.area.rect() {
                for element in &delta.upserts {
                    let [x, y, w, h] = element_bounds(&self.doc, element);
                    if crate::claims::touches(area_rect, [x, y, x + w, y + h]) {
                        return Some(claim_message(claim));
                    }
                }
            }
        }
        None
    }

    /// Requests a room-wide AI claim for a host or guest AI job (the tests' shorthand).
    #[cfg(test)]
    pub fn request_ai_claim(
        &mut self,
        peer_id: &str,
        job_id: String,
        mode: AiMode,
        label: String,
        area: Area,
    ) -> Result<RoomAiJob, String> {
        self.request_claim(peer_id, job_id, mode, label, area, false)
    }

    /// Requests a room-wide claim: an AI job, or (`merge`) a merge review that holds its area while the
    /// person decides. Both queue, promote and release the same way.
    pub fn request_claim(
        &mut self,
        peer_id: &str,
        job_id: String,
        mode: AiMode,
        label: String,
        area: Area,
        merge: bool,
    ) -> Result<RoomAiJob, String> {
        let is_host = peer_id == HOST_PEER_ID;
        if !is_host && self.access != AccessMode::ReadWrite {
            return Err("View-only session: ask the host for edit access.".into());
        }
        if self.jobs.contains_key(&job_id) {
            return Err("Duplicate AI job ID".into());
        }
        let (peer_name, color_index) = self
            .peer(peer_id)
            .map(|p| (p.name.clone(), p.color_index))
            .unwrap_or_else(|| ("Peer".to_owned(), 0));
        // A host's AI job is the host's own run; a host's merge is held like a peer's, under its name.
        let holder = if is_host && !merge {
            Holder::Run {
                session: job_id.clone(),
            }
        } else {
            Holder::RemoteAi {
                peer_id: peer_id.to_owned(),
                peer_name: peer_name.clone(),
                job_id: job_id.clone(),
                color_index,
                merge,
            }
        };
        let claim_id = self
            .claims
            .request(&self.doc, holder, area.clone(), &label, true)
            .map_err(|_| "Cannot claim area for AI".to_owned())?;
        let claim_state = self
            .claims
            .get(claim_id)
            .map(|c| c.state)
            .unwrap_or(ClaimState::Queued);
        let job = RoomAiJob {
            job_id: job_id.clone(),
            peer_id: peer_id.to_owned(),
            peer_name,
            color_index,
            mode,
            label,
            area,
            status: match claim_state {
                ClaimState::Queued => RemoteJobStatus::Queued,
                ClaimState::Running => RemoteJobStatus::Running,
            },
            started_unix_ms: unix_now_ms(),
            preview_elements: Vec::new(),
            preview_removed: Vec::new(),
            merge,
        };
        self.jobs.insert(job_id.clone(), job.clone());
        self.claim_to_job.insert(claim_id, job_id.clone());
        self.job_to_claim.insert(job_id, claim_id);
        Ok(job)
    }

    /// Updates live streamed preview elements for an active AI job. Returns false when the
    /// job is not this peer's, or the preview is identical to the one already held (a
    /// duplicate from a legacy sender): callers broadcast only on true.
    pub fn update_ai_preview(
        &mut self,
        peer_id: &str,
        job_id: &str,
        elements: Vec<crate::scene::Element>,
        removed_ids: Vec<String>,
    ) -> bool {
        let Some(job) = self.jobs.get_mut(job_id) else {
            return false;
        };
        if job.peer_id != peer_id {
            return false;
        }
        if job.preview_elements == elements && job.preview_removed == removed_ids {
            return false;
        }
        job.preview_elements = elements;
        job.preview_removed = removed_ids;
        true
    }

    /// Finishes an AI job, commits its optional delta, releases its claim, and promotes queued jobs.
    pub fn finish_ai_job(
        &mut self,
        peer_id: &str,
        job_id: &str,
        delta: Option<SyncDelta>,
        ok: bool,
    ) -> Result<AiFinishOutcome, String> {
        let Some(job) = self.jobs.get(job_id) else {
            return Err("Unknown AI job".into());
        };
        if job.peer_id != peer_id {
            return Err("AI job belongs to another participant".into());
        }
        let own_claim = self.job_to_claim.get(job_id).copied();

        let mut committed = None;
        let mut final_ok = ok;
        let mut error_reason = None;
        if let Some(delta) = delta
            && !delta.is_empty()
        {
            if let Some(reason) = self.claim_conflict(&delta, own_claim) {
                final_ok = false;
                error_reason = Some(reason);
            } else {
                match self.commit_delta(peer_id, format!("ai_{job_id}"), delta) {
                    Ok(op) => committed = Some(op),
                    Err(reason) => {
                        final_ok = false;
                        error_reason = Some(reason);
                    }
                }
            }
        }

        let cid = self.release_job_claim(job_id);
        let promoted_ids = cid.map(|id| self.claims.release(id)).unwrap_or_default();
        let promoted_jobs = self.promote_jobs(promoted_ids);
        let status = if final_ok {
            RemoteJobStatus::Done {
                changed: committed.is_some(),
            }
        } else {
            RemoteJobStatus::Failed
        };
        let _ = error_reason;
        Ok(AiFinishOutcome {
            committed,
            status,
            promoted_jobs,
        })
    }

    /// Cancels or force-releases an AI job and promotes any waiting jobs.
    pub fn cancel_ai_job(
        &mut self,
        peer_id: &str,
        job_id: &str,
        allow_host_override: bool,
    ) -> Option<(Vec<RoomAiJob>, RemoteJobStatus)> {
        let job = self.jobs.get(job_id)?;
        if !allow_host_override && job.peer_id != peer_id {
            return None;
        }
        let cid = self.release_job_claim(job_id);
        let promoted_ids = cid.map(|id| self.claims.release(id)).unwrap_or_default();
        let promoted_jobs = self.promote_jobs(promoted_ids);
        Some((promoted_jobs, RemoteJobStatus::Failed))
    }

    fn release_job_claim(&mut self, job_id: &str) -> Option<u64> {
        self.jobs.remove(job_id);
        if let Some(cid) = self.job_to_claim.remove(job_id) {
            self.claim_to_job.remove(&cid);
            Some(cid)
        } else {
            None
        }
    }

    fn promote_jobs(&mut self, promoted_claims: Vec<u64>) -> Vec<RoomAiJob> {
        let mut out = Vec::new();
        for cid in promoted_claims {
            if let Some(job_id) = self.claim_to_job.get(&cid)
                && let Some(job) = self.jobs.get_mut(job_id)
            {
                job.status = RemoteJobStatus::Running;
                job.started_unix_ms = unix_now_ms();
                out.push(job.clone());
            }
        }
        out
    }

    pub fn active_jobs(&self) -> Vec<RoomAiJob> {
        let mut jobs: Vec<RoomAiJob> = self.jobs.values().cloned().collect();
        jobs.sort_by_key(|j| j.started_unix_ms);
        jobs
    }
}

fn claim_message(claim: &Claim) -> String {
    match &claim.holder {
        Holder::RemoteAi {
            peer_name,
            merge: true,
            ..
        } => format!("{peer_name} is merging a copy there — wait for it to finish."),
        Holder::RemoteAi { peer_name, .. } => {
            format!("{peer_name}'s AI is working there — wait for it to finish.")
        }
        Holder::Headless { job } => format!(
            "Workspace {} holds this area: wait for it to finish.",
            crate::service::window_leases::short_id(job)
        ),
        Holder::Run { .. } | Holder::Chat { .. } | Holder::Merge { .. } => {
            "Host AI is working there — wait for it to finish.".to_owned()
        }
    }
}

fn sanitize_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        "Guest".to_owned()
    } else {
        trimmed.chars().take(32).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Element;

    fn rect(id: &str, x: f32, y: f32) -> Element {
        let mut e = Element::new("rect", x, y);
        e.id = id.into();
        e.x = x;
        e.y = y;
        e.w = 100.0;
        e.h = 100.0;
        e
    }

    #[test]
    fn multi_peer_disjoint_edits_and_catchup_work() {
        let mut base = Document::default();
        base.elements.push(rect("a", 0.0, 0.0));
        base.elements.push(rect("b", 500.0, 0.0));
        let mut room = HostRoom::new(base.clone(), "Host".into());
        let p1 = room.register_peer(None, "Alex".into(), LinkTransport::DirectP2p);
        let p2 = room.register_peer(None, "Sam".into(), LinkTransport::Relayed);
        assert_eq!(room.peers.len(), 3);
        assert_ne!(p1.color_index, p2.color_index);

        let mut d1 = base.clone();
        d1.elements[0].x = 40.0;
        let op1 = room
            .submit_op(&p1.id, "op1".into(), SyncDelta::between(&base, &d1), false)
            .unwrap();
        assert_eq!(op1.seq, 1);

        let mut d2 = base.clone();
        d2.elements[1].y = 80.0;
        let op2 = room
            .submit_op(&p2.id, "op2".into(), SyncDelta::between(&base, &d2), false)
            .unwrap();
        assert_eq!(op2.seq, 2);

        assert_eq!(room.doc.elements[0].x, 40.0);
        assert_eq!(room.doc.elements[1].y, 80.0);

        let (snap, catchup) = room.catchup_since(Some(1));
        assert!(snap.is_none());
        assert_eq!(catchup.len(), 1);
        assert_eq!(catchup[0].seq, 2);
    }

    #[test]
    fn room_ai_claims_queue_overlapping_jobs_and_release_on_disconnect() {
        let mut base = Document::default();
        base.elements.push(rect("a", 0.0, 0.0));
        base.elements.push(rect("b", 800.0, 0.0));
        let mut room = HostRoom::new(base.clone(), "Host".into());
        let alex = room.register_peer(None, "Alex".into(), LinkTransport::DirectP2p);
        let sam = room.register_peer(None, "Sam".into(), LinkTransport::DirectP2p);

        // Alex starts AI on left region.
        let j1 = room
            .request_ai_claim(
                &alex.id,
                "job_alex".into(),
                AiMode::Draw,
                "Draw flow".into(),
                Area::Region([-50.0, -50.0, 200.0, 200.0]),
            )
            .unwrap();
        assert_eq!(j1.status, RemoteJobStatus::Running);

        // Sam starts AI on right region (disjoint -> also Running immediately!).
        let j2 = room
            .request_ai_claim(
                &sam.id,
                "job_sam".into(),
                AiMode::Diagram,
                "Tidy right".into(),
                Area::Region([750.0, -50.0, 950.0, 200.0]),
            )
            .unwrap();
        assert_eq!(j2.status, RemoteJobStatus::Running);

        // Host starts AI overlapping Alex's region -> Queued!
        let j_host = room
            .request_ai_claim(
                HOST_PEER_ID,
                "job_host".into(),
                AiMode::Tidy,
                "Tidy left".into(),
                Area::Region([0.0, 0.0, 150.0, 150.0]),
            )
            .unwrap();
        assert_eq!(j_host.status, RemoteJobStatus::Queued);

        // Sam cannot edit element "a" while Alex's AI holds it.
        let mut bad = room.doc.clone();
        bad.elements[0].x = 99.0;
        let err = room
            .submit_op(
                &sam.id,
                "op_bad".into(),
                SyncDelta::between(&room.doc, &bad),
                false,
            )
            .unwrap_err();
        assert!(err.contains("Alex's AI"));

        // Alex disconnects -> Alex's claim releases and Host's queued job promotes to Running!
        let outcome = room.disconnect_peer(&alex.id).unwrap();
        assert_eq!(outcome.settled_jobs, vec!["job_alex"]);
        assert_eq!(outcome.promoted_jobs.len(), 1);
        assert_eq!(outcome.promoted_jobs[0].job_id, "job_host");
        assert_eq!(outcome.promoted_jobs[0].status, RemoteJobStatus::Running);
    }

    #[test]
    fn read_only_mode_blocks_guest_edits_and_ai_claims() {
        let mut room = HostRoom::new(Document::default(), "Host".into());
        room.access = AccessMode::ReadOnly;
        let alex = room.register_peer(None, "Alex".into(), LinkTransport::DirectP2p);

        let mut next = room.doc.clone();
        next.elements.push(rect("a", 0.0, 0.0));
        let err = room
            .submit_op(
                &alex.id,
                "op1".into(),
                SyncDelta::between(&room.doc, &next),
                false,
            )
            .unwrap_err();
        assert!(err.contains("View-only"));

        let ai_err = room
            .request_ai_claim(
                &alex.id,
                "j1".into(),
                AiMode::Draw,
                "Draw".into(),
                Area::Whole,
            )
            .unwrap_err();
        assert!(ai_err.contains("View-only"));
    }

    #[test]
    fn duplicate_presence_and_preview_samples_are_not_changes() {
        let mut room = HostRoom::new(Document::default(), "Host".into());
        let alex = room.register_peer(None, "Alex".into(), LinkTransport::DirectP2p);

        // First sample, then the same sample again (a legacy stationary cursor): only the
        // first is a change the room should broadcast.
        assert!(room.update_presence(&alex.id, Some([10.0, 20.0]), vec!["a".into()], false));
        assert!(!room.update_presence(&alex.id, Some([10.0, 20.0]), vec!["a".into()], false));
        // Each field changing is a change; leaving (cursor None) is one too, once.
        assert!(room.update_presence(&alex.id, Some([11.0, 20.0]), vec!["a".into()], false));
        assert!(room.update_presence(&alex.id, Some([11.0, 20.0]), vec![], false));
        assert!(room.update_presence(&alex.id, Some([11.0, 20.0]), vec![], true));
        assert!(room.update_presence(&alex.id, None, vec![], true));
        assert!(!room.update_presence(&alex.id, None, vec![], true));
        assert_eq!(room.peer(&alex.id).unwrap().cursor, None);
        assert!(!room.update_presence("nobody", Some([0.0, 0.0]), vec![], false));

        // AI previews likewise: identical resends are dropped, real updates go through,
        // and another peer's preview never applies.
        let job = room
            .request_ai_claim(
                &alex.id,
                "job_dup".into(),
                AiMode::Draw,
                "Draw".into(),
                Area::Whole,
            )
            .unwrap();
        assert!(room.update_ai_preview(&alex.id, &job.job_id, vec![rect("p", 0.0, 0.0)], vec![]));
        assert!(!room.update_ai_preview(&alex.id, &job.job_id, vec![rect("p", 0.0, 0.0)], vec![]));
        assert!(room.update_ai_preview(&alex.id, &job.job_id, vec![rect("p", 5.0, 0.0)], vec![]));
        assert!(!room.update_ai_preview(
            HOST_PEER_ID,
            &job.job_id,
            vec![rect("q", 9.0, 9.0)],
            vec![]
        ));
    }
}
