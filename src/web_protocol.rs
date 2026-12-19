//! Browser live-room protocol (milestones B–D, `docs/next/web-share.md`).
//!
//! The wire contract the browser speaks to the service's `/v1/live` WebSocket:
//! internally tagged JSON (`type` in PascalCase, snake_case fields), small frames
//! first. This module is the browser-side mirror of that contract, kept outside
//! `crate::collab` so the wasm build links no tokio/iroh: the delta shape is the same
//! JSON `collab::SyncDelta` carries (upserts/deletes/z_order/meta/library/embed_assets),
//! and `apply`/`between` mirror its logic using the shared `scene` helpers
//! (`detach_deleted`, `upgrade_on_edit`) exactly as the native side does. If the
//! service's delta gains a field, add it in both places.
//!
//! `LiveClient` is the pure session state machine (no sockets, no Rune): the wasm
//! shell feeds it decoded frames and acts on its effects (send this text, fetch this
//! asset, redraw). Server state (`server_doc` at `server_seq`) is kept apart from the
//! optimistic `pending` edits so a reject or a reconnect snapshot can recompute the
//! visible document exactly, and unsent edits survive a reconnect for explicit
//! reconciliation instead of being silently replayed or dropped.

use crate::scene::{Document, Element, Meta, detach_deleted, required_features, upgrade_on_edit};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};

/// The largest control frame the client accepts, mirroring the service's bound family.
pub const MAX_CONTROL_BYTES: usize = 24 * 1024 * 1024;
/// The largest asset (base64 inflates by a third, plus envelope headroom).
pub const MAX_ASSET_BYTES: usize = (crate::assets::MAX_BYTES as usize) + 64 * 1024;

/// What a web guest may do in the room. The strings are the wire values.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WebAccess {
    #[serde(rename = "view_only")]
    ViewOnly,
    #[serde(rename = "can_edit")]
    CanEdit,
}

impl WebAccess {
    pub fn can_edit(self) -> bool {
        self == WebAccess::CanEdit
    }
}

/// The element-level delta on the wire: JSON-identical to `collab::SyncDelta`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WebSyncDelta {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub upserts: Vec<Element>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deletes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z_order: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<Meta>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library: Option<WebLibrarySnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embed_assets: Option<bool>,
}

/// The component/token/style library riding in a delta (`collab::LibrarySnapshot`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WebLibrarySnapshot {
    pub components: Vec<crate::components::ComponentMaster>,
    pub tokens: Vec<crate::components::DesignToken>,
    pub named_styles: Vec<crate::components::NamedStyle>,
}

impl WebSyncDelta {
    /// The minimal delta from `before` to `after` (the native `between`, mirrored).
    pub fn between(before: &Document, after: &Document) -> Self {
        let old_map: HashMap<&str, &Element> =
            before.elements.iter().map(|e| (e.id.as_str(), e)).collect();
        let new_ids: HashSet<&str> = after.elements.iter().map(|e| e.id.as_str()).collect();

        let upserts: Vec<Element> = after
            .elements
            .iter()
            .filter(|e| old_map.get(e.id.as_str()) != Some(e))
            .cloned()
            .collect();
        let deletes: Vec<String> = before
            .elements
            .iter()
            .filter(|e| !new_ids.contains(e.id.as_str()))
            .map(|e| e.id.clone())
            .collect();

        let expected_ids: Vec<&str> = before
            .elements
            .iter()
            .map(|e| e.id.as_str())
            .filter(|id| new_ids.contains(id))
            .chain(
                after
                    .elements
                    .iter()
                    .map(|e| e.id.as_str())
                    .filter(|id| !old_map.contains_key(id)),
            )
            .collect();
        let actual_ids: Vec<&str> = after.elements.iter().map(|e| e.id.as_str()).collect();
        let z_order = (expected_ids != actual_ids)
            .then(|| after.elements.iter().map(|e| e.id.clone()).collect());

        let meta = (before.meta != after.meta).then(|| after.meta.clone());
        let library = (before.components != after.components
            || before.tokens != after.tokens
            || before.named_styles != after.named_styles)
            .then(|| WebLibrarySnapshot {
                components: after.components.clone(),
                tokens: after.tokens.clone(),
                named_styles: after.named_styles.clone(),
            });
        let embed_assets =
            (before.embed_assets != after.embed_assets).then_some(after.embed_assets);

        Self {
            upserts,
            deletes,
            z_order,
            meta,
            library,
            embed_assets,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.upserts.is_empty()
            && self.deletes.is_empty()
            && self.z_order.is_none()
            && self.meta.is_none()
            && self.library.is_none()
            && self.embed_assets.is_none()
    }

    /// Applies this delta onto `doc`, preserving `doc.viewport`, and validates the
    /// result — the native `SyncDelta::apply`, mirrored field for field.
    pub fn apply(&self, doc: &Document, detach_dangling: bool) -> Result<Document, String> {
        let mut next = doc.clone();
        if !self.deletes.is_empty() {
            let deleted: HashSet<&str> = self.deletes.iter().map(String::as_str).collect();
            next.elements.retain(|e| !deleted.contains(e.id.as_str()));
        }
        if !self.upserts.is_empty() {
            let mut positions: HashMap<String, usize> = next
                .elements
                .iter()
                .enumerate()
                .map(|(i, e)| (e.id.clone(), i))
                .collect();
            for element in &self.upserts {
                if let Some(&idx) = positions.get(&element.id) {
                    next.elements[idx] = element.clone();
                } else {
                    positions.insert(element.id.clone(), next.elements.len());
                    next.elements.push(element.clone());
                }
            }
        }
        if let Some(order) = &self.z_order {
            let mut by_id: HashMap<String, Element> =
                next.elements.drain(..).map(|e| (e.id.clone(), e)).collect();
            for id in order {
                if let Some(element) = by_id.remove(id) {
                    next.elements.push(element);
                }
            }
            if !by_id.is_empty() {
                let mut rest: Vec<Element> = by_id.into_values().collect();
                rest.sort_by(|a, b| a.id.cmp(&b.id));
                next.elements.extend(rest);
            }
        }
        if let Some(meta) = &self.meta {
            next.meta = meta.clone();
        }
        if let Some(lib) = &self.library {
            next.components = lib.components.clone();
            next.tokens = lib.tokens.clone();
            next.named_styles = lib.named_styles.clone();
        }
        if let Some(embed) = self.embed_assets {
            next.embed_assets = embed;
        }
        if detach_dangling {
            let present: HashSet<&str> = next.elements.iter().map(|e| e.id.as_str()).collect();
            let missing_ids: HashSet<String> = next
                .elements
                .iter()
                .flat_map(|e| {
                    let mut refs = Vec::new();
                    if let Some(p) = &e.parent
                        && !present.contains(p.as_str())
                    {
                        refs.push(p.clone());
                    }
                    if let Some(b) = &e.bindings {
                        for target in [&b.start_id, &b.end_id].into_iter().flatten() {
                            if !present.contains(target.as_str()) {
                                refs.push(target.clone());
                            }
                        }
                    }
                    refs
                })
                .collect();
            if !missing_ids.is_empty() {
                let missing_refs: HashSet<&str> = missing_ids.iter().map(String::as_str).collect();
                let snapshot = next.clone();
                for e in &mut next.elements {
                    detach_deleted(&snapshot, e, &missing_refs)?;
                }
            }
        }
        upgrade_on_edit(doc, &mut next);
        next.requires = required_features(&next);
        next.validate()?;
        Ok(next)
    }
}

/// One framed text message between browser and service.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum WebMsg {
    Join {
        version: u32,
        link: String,
        secret: String,
        name: String,
        features: Vec<String>,
    },
    Welcome {
        peer_id: String,
        access: WebAccess,
        seq: u64,
        instance: String,
        snapshot: Document,
    },
    Commit {
        seq: u64,
        author_id: String,
        op_id: String,
        delta: WebSyncDelta,
    },
    OpSubmit {
        op_id: String,
        base_seq: u64,
        delta: WebSyncDelta,
    },
    OpReject {
        op_id: String,
        reason: String,
    },
    AccessChanged {
        access: WebAccess,
    },
    Ended {
        reason: String,
    },
    Rejected {
        reason: String,
    },
    Presence {
        /// Set on frames the service relays from another guest; absent on ours.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        peer_id: Option<String>,
        cursor: Option<[f32; 2]>,
        selected: Vec<String>,
    },
    AssetGet {
        name: String,
    },
    Asset {
        name: String,
        /// Base64 (standard alphabet) image bytes.
        data: String,
    },
}

impl WebMsg {
    /// Parses one control frame. Unknown `type`s are ignored by the caller checking
    /// `Unknown`, per the contract; malformed JSON is an `Err`.
    pub fn parse(text: &str) -> Result<Option<WebMsg>, String> {
        if text.len() > MAX_CONTROL_BYTES {
            return Err("The message is too large".to_string());
        }
        let head: serde_json::Value =
            serde_json::from_str(text).map_err(|e| format!("Bad message: {e}"))?;
        let Some(kind) = head.get("type").and_then(|v| v.as_str()) else {
            return Err("A message needs a type".to_string());
        };
        const KNOWN: &[&str] = &[
            "Join",
            "Welcome",
            "Commit",
            "OpSubmit",
            "OpReject",
            "AccessChanged",
            "Ended",
            "Rejected",
            "Presence",
            "AssetGet",
            "Asset",
        ];
        if !KNOWN.contains(&kind) {
            return Ok(None);
        }
        serde_json::from_str(text)
            .map(Some)
            .map_err(|e| format!("Bad {kind} message: {e}"))
    }

    pub fn to_text(&self) -> String {
        serde_json::to_string(self).expect("a web message always serializes")
    }
}

/// The invitation in the page fragment: `#v1.<link-id>.<base64url-secret>`.
/// Extracted once at startup; the page clears it from the URL immediately after.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invitation {
    pub link: String,
    pub secret: String,
}

pub fn parse_invitation(fragment: &str) -> Option<Invitation> {
    let body = fragment.strip_prefix('#')?;
    let rest = body.strip_prefix("v1.")?;
    let (link, secret) = rest.split_once('.')?;
    if link.is_empty() || secret.is_empty() || secret.contains('.') {
        return None;
    }
    // The secret is a 32-byte value, base64url without padding.
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    let decoded = URL_SAFE_NO_PAD.decode(secret).ok()?;
    if decoded.len() != 32 {
        return None;
    }
    Some(Invitation {
        link: link.to_string(),
        secret: secret.to_string(),
    })
}

/// One local edit submitted (or awaiting reconciliation) against the server sequence.
#[derive(Clone, Debug)]
pub struct PendingOp {
    pub op_id: String,
    pub base_seq: u64,
    pub delta: WebSyncDelta,
}

/// Where the live session stands, for the status line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LiveStatus {
    /// No invitation: the local-file viewer.
    Local,
    Connecting,
    Live {
        access: WebAccess,
    },
    Reconnecting {
        attempt: u32,
    },
    Ended {
        reason: String,
    },
    Rejected {
        reason: String,
    },
}

/// One peer's last presence frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RemotePresence {
    pub cursor: Option<[f32; 2]>,
    pub selected: Vec<String>,
}

/// The pure live-session client. Feed it frames and transport events; it returns the
/// JSON texts to send and keeps the visible document exact.
#[derive(Clone, Debug)]
pub struct LiveClient {
    pub status: LiveStatus,
    invitation: Option<Invitation>,
    name: String,
    peer_id: Option<String>,
    instance: Option<String>,
    server_doc: Option<Document>,
    server_seq: u64,
    pending: Vec<PendingOp>,
    /// Unacked edits survived a reconnect: resend explicitly or discard, never either silently.
    needs_reconciliation: bool,
    last_reject: Option<String>,
    /// The op_id of the one submitted-but-unacked edit, if any. The service requires
    /// `base_seq` to equal its current sequence, so edits transmit one at a time:
    /// later edits queue behind the in-flight one and go out on its ack.
    in_flight: Option<String>,
    /// Latest presence per peer id, as relayed by the service.
    peers: std::collections::BTreeMap<String, RemotePresence>,
    /// Asset names already requested and not yet received, in request order.
    wanted_assets: Vec<String>,
    /// Asset names the shell has registered into its image store.
    pub held_assets: BTreeSet<String>,
}

impl Default for LiveClient {
    fn default() -> Self {
        Self::new(None, "Web guest")
    }
}

impl LiveClient {
    pub fn new(invitation: Option<Invitation>, name: &str) -> Self {
        Self {
            status: if invitation.is_some() {
                LiveStatus::Connecting
            } else {
                LiveStatus::Local
            },
            invitation,
            name: name.to_string(),
            peer_id: None,
            instance: None,
            server_doc: None,
            server_seq: 0,
            pending: Vec::new(),
            needs_reconciliation: false,
            last_reject: None,
            in_flight: None,
            peers: std::collections::BTreeMap::new(),
            wanted_assets: Vec::new(),
            held_assets: BTreeSet::new(),
        }
    }

    pub fn is_live(&self) -> bool {
        matches!(self.status, LiveStatus::Live { .. })
    }

    pub fn access(&self) -> Option<WebAccess> {
        match self.status {
            LiveStatus::Live { access } => Some(access),
            _ => None,
        }
    }

    pub fn can_edit_document(&self) -> bool {
        self.access().is_some_and(|a| a.can_edit())
    }

    /// The document to show: the server state with every pending edit folded over it.
    pub fn visible_document(&self) -> Option<Document> {
        let mut doc = self.server_doc.clone()?;
        for op in &self.pending {
            match op.delta.apply(&doc, true) {
                Ok(next) => doc = next,
                // A pending edit that no longer applies (its base moved) stays queued for
                // the server's reject; showing the last good fold keeps the view sane.
                Err(_) => break,
            }
        }
        Some(doc)
    }

    /// The sequence a new local edit is based on: everything acknowledged plus our own
    /// unacked edits already folded into the visible document.
    pub fn base_seq(&self) -> u64 {
        self.server_seq + self.pending.len() as u64
    }

    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }

    pub fn needs_reconciliation(&self) -> bool {
        self.needs_reconciliation
    }

    pub fn last_reject(&self) -> Option<&str> {
        self.last_reject.as_deref()
    }

    /// The Join frame to send on a fresh socket, if this client has an invitation.
    pub fn join_text(&self) -> Option<String> {
        let invitation = self.invitation.as_ref()?;
        Some(
            WebMsg::Join {
                version: 1,
                link: invitation.link.clone(),
                secret: invitation.secret.clone(),
                name: self.name.clone(),
                features: Vec::new(),
            }
            .to_text(),
        )
    }

    /// The socket opened (or reopened): status moves, and the caller sends `join_text`.
    /// A rejoin after a welcome keeps pending edits and flags them for reconciliation
    /// once the new snapshot lands.
    pub fn on_connected(&mut self) {
        if self.invitation.is_none() {
            return;
        }
        self.status = match self.status {
            LiveStatus::Reconnecting { attempt } => LiveStatus::Reconnecting { attempt },
            _ => LiveStatus::Connecting,
        };
    }

    /// The socket closed. Returns `true` when the shell should reconnect (any state but
    /// terminal/ended/rejected/local).
    pub fn on_disconnected(&mut self) -> bool {
        match self.status {
            LiveStatus::Local | LiveStatus::Ended { .. } | LiveStatus::Rejected { .. } => false,
            LiveStatus::Reconnecting { attempt } => {
                self.status = LiveStatus::Reconnecting {
                    attempt: attempt + 1,
                };
                true
            }
            LiveStatus::Connecting | LiveStatus::Live { .. } => {
                self.status = LiveStatus::Reconnecting { attempt: 1 };
                true
            }
        }
    }

    /// Handles one server frame. Returns texts to send back (usually none, or asset
    /// requests). Unknown types never reach here (`WebMsg::parse` filters them).
    pub fn on_message(&mut self, msg: WebMsg) -> Vec<String> {
        match msg {
            WebMsg::Welcome {
                peer_id,
                access,
                seq,
                instance,
                snapshot,
            } => {
                // A rejoin (including after a sequence gap cleared the server doc)
                // is any welcome after we already held a peer identity.
                let rejoined = self.peer_id.is_some();
                self.peer_id = Some(peer_id);
                self.instance = Some(instance);
                self.server_doc = Some(snapshot);
                self.server_seq = seq;
                self.status = LiveStatus::Live { access };
                self.in_flight = None;
                self.last_reject = None;
                // Pending edits from before a reconnect are preserved, not resent:
                // the user reconciles them explicitly against this snapshot.
                self.needs_reconciliation = rejoined && !self.pending.is_empty();
                self.asset_requests()
            }
            WebMsg::Commit {
                seq,
                author_id: _,
                op_id,
                delta,
            } => {
                if seq != self.server_seq + 1 {
                    self.in_flight = None;
                    // A gap: the fold can no longer be trusted. The shell resyncs by
                    // rejoining for a full snapshot (see `needs_resync` callers).
                    self.status = LiveStatus::Reconnecting { attempt: 1 };
                    self.server_doc = None;
                    return vec!["\u{1}resync".to_string()];
                }
                if let Some(doc) = &self.server_doc
                    && let Ok(next) = delta.apply(doc, true)
                {
                    self.server_doc = Some(next);
                    self.server_seq = seq;
                }
                if let Some(pos) = self.pending.iter().position(|p| p.op_id == op_id) {
                    self.pending.remove(pos);
                }
                if self.in_flight.as_deref() == Some(op_id.as_str()) {
                    self.in_flight = None;
                }
                let mut sends = self.asset_requests();
                sends.extend(self.try_transmit());
                sends
            }
            WebMsg::OpReject { op_id, reason } => {
                self.pending.retain(|p| p.op_id != op_id);
                if self.in_flight.as_deref() == Some(op_id.as_str()) {
                    self.in_flight = None;
                }
                self.last_reject = Some(reason);
                self.try_transmit()
            }
            WebMsg::AccessChanged { access } => {
                if self.is_live() {
                    // A downgrade invalidates outstanding edit grants: pending edits are
                    // dropped back to the server document, never silently kept.
                    if !access.can_edit() {
                        self.pending.clear();
                        self.in_flight = None;
                        self.needs_reconciliation = false;
                    }
                    self.status = LiveStatus::Live { access };
                }
                Vec::new()
            }
            WebMsg::Ended { reason } => {
                self.pending.clear();
                self.in_flight = None;
                self.needs_reconciliation = false;
                self.status = LiveStatus::Ended { reason };
                Vec::new()
            }
            WebMsg::Rejected { reason } => {
                self.pending.clear();
                self.in_flight = None;
                self.needs_reconciliation = false;
                self.status = LiveStatus::Rejected { reason };
                Vec::new()
            }
            WebMsg::Presence {
                peer_id,
                cursor,
                selected,
            } => {
                if let Some(peer) = peer_id {
                    self.peers.insert(peer, RemotePresence { cursor, selected });
                }
                Vec::new()
            }
            // Frames a guest never receives: nothing to fold.
            WebMsg::Join { .. }
            | WebMsg::OpSubmit { .. }
            | WebMsg::AssetGet { .. }
            | WebMsg::Asset { .. } => Vec::new(),
        }
    }

    /// Queues one local edit (already applied by the caller to its working document).
    /// Returns the OpSubmit text to send when this edit is the one in flight; edits
    /// behind an unacked op queue silently and transmit on its ack (the service
    /// requires `base_seq` to equal its current sequence, so parallel submits with
    /// guessed bases would be refused). `op_id` carries the caller's unique id.
    pub fn submit(&mut self, op_id: String, delta: WebSyncDelta) -> Option<String> {
        if !self.can_edit_document() || delta.is_empty() {
            return None;
        }
        self.pending.push(PendingOp {
            op_id,
            base_seq: self.server_seq,
            delta,
        });
        self.try_transmit().pop()
    }

    /// Sends the head pending op if none is in flight, stamping it with the current
    /// server sequence. Returns the texts to send (at most one).
    fn try_transmit(&mut self) -> Vec<String> {
        if self.in_flight.is_some() || !self.is_live() || self.needs_reconciliation {
            return Vec::new();
        }
        let Some(op) = self.pending.first_mut() else {
            return Vec::new();
        };
        op.base_seq = self.server_seq;
        self.in_flight = Some(op.op_id.clone());
        vec![
            WebMsg::OpSubmit {
                op_id: op.op_id.clone(),
                base_seq: op.base_seq,
                delta: op.delta.clone(),
            }
            .to_text(),
        ]
    }

    /// Latest presence by peer id (peers that stopped sending stay until pruned by
    /// the shell's clock; see `prune_peers`).
    pub fn peers(&self) -> &std::collections::BTreeMap<String, RemotePresence> {
        &self.peers
    }

    /// Drops peers whose ids are not in `fresh` (the shell's staleness set).
    pub fn prune_peers(&mut self, fresh: &HashSet<String>) {
        self.peers.retain(|id, _| fresh.contains(id));
    }

    /// Resends every preserved pending edit against the current server sequence, in
    /// order. Returns the OpSubmit texts. Only valid after a re-welcome flagged
    /// reconciliation; the edits keep their op_ids (the server dedupes by author+op).
    pub fn resend_pending(&mut self) -> Vec<String> {
        self.needs_reconciliation = false;
        self.in_flight = None;
        // One at a time: each ack transmits the next at the then-current sequence.
        self.try_transmit()
    }

    /// Drops every pending edit; the visible document falls back to the server state.
    pub fn discard_pending(&mut self) {
        self.pending.clear();
        self.in_flight = None;
        self.needs_reconciliation = false;
    }

    /// Asset names the visible document references that `have` does not hold and that
    /// were not already requested. The shell sends an AssetGet per name and registers
    /// each `Asset` reply into its image store; `note_asset` clears the want.
    pub fn asset_requests(&mut self) -> Vec<String> {
        let Some(doc) = self.visible_document() else {
            return Vec::new();
        };
        let mut wanted = BTreeSet::new();
        for e in &doc.elements {
            if let Some(image) = &e.image {
                wanted.insert(image.asset.clone());
            }
        }
        // Components can reference pictures too (their masters' elements).
        for master in &doc.components {
            for e in &master.elements {
                if let Some(image) = &e.image {
                    wanted.insert(image.asset.clone());
                }
            }
        }
        wanted
            .retain(|name| !self.wanted_assets.contains(name) && !self.held_assets.contains(name));
        self.wanted_assets.extend(wanted.iter().cloned());
        wanted
            .into_iter()
            .map(|name| WebMsg::AssetGet { name: name.clone() }.to_text())
            .collect()
    }

    /// Records a received asset so it is not requested again.
    pub fn note_asset(&mut self, name: &str) {
        self.held_assets.insert(name.to_string());
        self.wanted_assets.retain(|n| n != name);
    }

    pub fn presence_text(cursor: Option<[f32; 2]>, selected: Vec<String>) -> String {
        WebMsg::Presence {
            peer_id: None,
            cursor,
            selected,
        }
        .to_text()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(id: &str, x: f32, label: &str) -> Element {
        let mut e = Element::new("rect", x, 0.0);
        e.id = id.to_string();
        e.x = x;
        e.y = 0.0;
        e.w = 100.0;
        e.h = 60.0;
        e.label = Some(label.to_string());
        e
    }

    fn doc(elements: Vec<Element>) -> Document {
        Document {
            elements,
            ..Default::default()
        }
    }

    fn welcome(seq: u64, access: WebAccess, snapshot: Document) -> WebMsg {
        WebMsg::Welcome {
            peer_id: "peer-1".to_string(),
            access,
            seq,
            instance: "inst-1".to_string(),
            snapshot,
        }
    }

    #[test]
    fn invitation_parsing_is_strict() {
        use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
        let secret = URL_SAFE_NO_PAD.encode([7u8; 32]);
        let inv = parse_invitation(&format!("#v1.lnk_abc123.{secret}")).expect("valid");
        assert_eq!(inv.link, "lnk_abc123");
        assert_eq!(inv.secret, secret);
        assert!(parse_invitation("").is_none());
        assert!(parse_invitation("#v1.lnk_x").is_none());
        assert!(parse_invitation("#v2.lnk_x.aaaa").is_none());
        assert!(parse_invitation("#v1.lnk_x.").is_none());
        assert!(parse_invitation(&format!("#v1.lnk_x.{secret}.extra")).is_none());
        assert!(parse_invitation("#v1.lnk_x.tooshort").is_none());
    }

    #[test]
    fn wire_shapes_match_the_contract() {
        let join = WebMsg::Join {
            version: 1,
            link: "lnk_1".to_string(),
            secret: "s3cr3t".to_string(),
            name: "Ana".to_string(),
            features: vec![],
        }
        .to_text();
        let value: serde_json::Value = serde_json::from_str(&join).unwrap();
        assert_eq!(value["type"], "Join");
        assert_eq!(value["version"], 1);
        assert_eq!(value["link"], "lnk_1");
        assert_eq!(value["features"], serde_json::json!([]));

        let welcome = welcome(3, WebAccess::CanEdit, doc(vec![rect("a", 0.0, "A")]));
        let text = welcome.to_text();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["type"], "Welcome");
        assert_eq!(value["access"], "can_edit");
        assert_eq!(value["seq"], 3);
        assert!(value["snapshot"]["elements"].is_array());

        // Unknown message types parse to None (ignored), known ones round-trip.
        assert!(
            WebMsg::parse(r#"{"type":"SomethingElse","x":1}"#)
                .unwrap()
                .is_none()
        );
        let parsed = WebMsg::parse(&text).unwrap().expect("known");
        assert!(matches!(parsed, WebMsg::Welcome { seq: 3, .. }));

        let commit = WebMsg::Commit {
            seq: 4,
            author_id: "peer-1".to_string(),
            op_id: "op-1".to_string(),
            delta: WebSyncDelta {
                upserts: vec![rect("b", 10.0, "B")],
                ..Default::default()
            },
        };
        let value: serde_json::Value = serde_json::from_str(&commit.to_text()).unwrap();
        assert_eq!(value["type"], "Commit");
        assert_eq!(value["delta"]["upserts"][0]["id"], "b");
    }

    #[test]
    fn delta_between_and_apply_round_trip() {
        let before = doc(vec![rect("a", 0.0, "A"), rect("b", 120.0, "B")]);
        let mut after = before.clone();
        after.elements[0].label = Some("A2".to_string());
        after.elements[1].x += 30.0;
        after.elements.push(rect("c", 240.0, "C"));
        let delta = WebSyncDelta::between(&before, &after);
        assert_eq!(delta.deletes.len(), 0);
        assert_eq!(delta.upserts.len(), 3);
        let applied = delta.apply(&before, true).expect("applies");
        let ids = |d: &Document| d.elements.iter().map(|e| e.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&applied), ids(&after));
        assert_eq!(applied.elements[0].label.as_deref(), Some("A2"));

        let mut shrunk = after.clone();
        shrunk.elements.retain(|e| e.id != "b");
        let delta = WebSyncDelta::between(&after, &shrunk);
        assert_eq!(delta.deletes, vec!["b".to_string()]);
        let applied = delta.apply(&after, true).expect("applies");
        assert_eq!(ids(&applied), ids(&shrunk));
    }

    #[test]
    fn session_fold_submit_ack_reject_and_resync() {
        let secret = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
        let inv = Invitation {
            link: "lnk_1".to_string(),
            secret: secret.to_string(),
        };
        let mut client = LiveClient::new(Some(inv), "Guest");
        assert_eq!(client.status, LiveStatus::Connecting);
        assert!(
            client
                .join_text()
                .expect("join")
                .contains("\"type\":\"Join\"")
        );

        let base = doc(vec![rect("a", 0.0, "A")]);
        client.on_message(welcome(1, WebAccess::CanEdit, base.clone()));
        assert!(client.is_live());
        assert!(client.can_edit_document());

        // A local edit folds optimistically over the server doc.
        let mut edited = client.visible_document().expect("visible");
        edited.elements[0].x += 50.0;
        let delta = WebSyncDelta::between(&base, &edited);
        let text = client.submit("op-1".to_string(), delta).expect("submits");
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["base_seq"], 1);
        assert_eq!(client.visible_document().unwrap().elements[0].x, 50.0);
        assert_eq!(client.base_seq(), 2);

        // The server's commit for our op acknowledges it; the fold is unchanged.
        let server_delta = WebSyncDelta::between(&base, &edited);
        client.on_message(WebMsg::Commit {
            seq: 2,
            author_id: "peer-1".to_string(),
            op_id: "op-1".to_string(),
            delta: server_delta,
        });
        assert_eq!(client.pending_count(), 0);
        assert_eq!(client.visible_document().unwrap().elements[0].x, 50.0);

        // A rejected op rolls the visible doc back to the server state.
        let mut edited2 = client.visible_document().unwrap();
        edited2.elements[0].x += 10.0;
        let server_now = client.visible_document().unwrap();
        let delta2 = WebSyncDelta::between(&server_now, &edited2);
        client.submit("op-2".to_string(), delta2).expect("submits");
        assert_eq!(client.visible_document().unwrap().elements[0].x, 60.0);
        client.on_message(WebMsg::OpReject {
            op_id: "op-2".to_string(),
            reason: "view-only now".to_string(),
        });
        assert_eq!(client.visible_document().unwrap().elements[0].x, 50.0);
        assert_eq!(client.last_reject(), Some("view-only now"));

        // A sequence gap forces a full-snapshot resync and keeps pending edits flagged.
        let mut edited3 = client.visible_document().unwrap();
        edited3.elements[0].x += 5.0;
        let delta3 = WebSyncDelta::between(&client.visible_document().unwrap(), &edited3);
        client.submit("op-3".to_string(), delta3).expect("submits");
        let sends = client.on_message(WebMsg::Commit {
            seq: 9,
            author_id: "other".to_string(),
            op_id: "op-x".to_string(),
            delta: WebSyncDelta::default(),
        });
        assert_eq!(sends, vec!["\u{1}resync".to_string()]);
        assert!(matches!(client.status, LiveStatus::Reconnecting { .. }));
        // The fresh snapshot arrives (rejoin): pending preserved for reconciliation.
        client.on_message(welcome(9, WebAccess::CanEdit, edited3.clone()));
        assert!(client.needs_reconciliation());
        assert_eq!(client.pending_count(), 1);
        let resends = client.resend_pending();
        assert_eq!(resends.len(), 1);
        let value: serde_json::Value = serde_json::from_str(&resends[0]).unwrap();
        assert_eq!(value["base_seq"], 9);
        assert_eq!(value["op_id"], "op-3");
        assert!(!client.needs_reconciliation());
    }

    #[test]
    fn submits_serialize_one_in_flight_with_current_base() {
        let inv = Invitation {
            link: "lnk_1".to_string(),
            secret: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".to_string(),
        };
        let mut client = LiveClient::new(Some(inv), "Guest");
        let base = doc(vec![rect("a", 0.0, "A")]);
        client.on_message(welcome(5, WebAccess::CanEdit, base.clone()));
        let mut e1 = base.clone();
        e1.elements[0].x += 10.0;
        let d1 = WebSyncDelta::between(&base, &e1);
        let first = client
            .submit("op-1".to_string(), d1.clone())
            .expect("head transmits");
        let v: serde_json::Value = serde_json::from_str(&first).unwrap();
        assert_eq!(v["base_seq"], 5);
        // Second edit queues behind the unacked first.
        let mut e2 = e1.clone();
        e2.elements[0].x += 10.0;
        let d2 = WebSyncDelta::between(&e1, &e2);
        assert!(client.submit("op-2".to_string(), d2).is_none());
        assert_eq!(client.pending_count(), 2);
        // Acking the first transmits the second at the new sequence.
        let sends = client.on_message(WebMsg::Commit {
            seq: 6,
            author_id: "peer-1".to_string(),
            op_id: "op-1".to_string(),
            delta: d1,
        });
        assert_eq!(sends.len(), 1);
        let v: serde_json::Value = serde_json::from_str(&sends[0]).unwrap();
        assert_eq!(v["op_id"], "op-2");
        assert_eq!(v["base_seq"], 6);
        // Presence from a peer is stored under its id; ours carries none.
        client.on_message(WebMsg::Presence {
            peer_id: Some("peer-9".to_string()),
            cursor: Some([12.0, 34.0]),
            selected: vec!["a".to_string()],
        });
        let peer = client.peers().get("peer-9").expect("peer stored");
        assert_eq!(peer.cursor, Some([12.0, 34.0]));
        assert_eq!(peer.selected, vec!["a".to_string()]);
        let ours = LiveClient::presence_text(None, vec![]);
        assert!(!ours.contains("peer_id"));
    }

    #[test]
    fn downgrade_drops_pending_and_view_only_cannot_submit() {
        let inv = Invitation {
            link: "lnk_1".to_string(),
            secret: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".to_string(),
        };
        let mut client = LiveClient::new(Some(inv), "Guest");
        let base = doc(vec![rect("a", 0.0, "A")]);
        client.on_message(welcome(1, WebAccess::ViewOnly, base.clone()));
        assert!(!client.can_edit_document());
        let delta = WebSyncDelta::between(&base, &doc(vec![rect("a", 5.0, "A")]));
        assert!(client.submit("op-1".to_string(), delta).is_none());

        client.on_message(welcome(1, WebAccess::CanEdit, base.clone()));
        let mut edited = base.clone();
        edited.elements[0].x += 9.0;
        let delta = WebSyncDelta::between(&base, &edited);
        assert!(client.submit("op-9".to_string(), delta).is_some());
        client.on_message(WebMsg::AccessChanged {
            access: WebAccess::ViewOnly,
        });
        assert_eq!(client.pending_count(), 0);
        assert_eq!(client.visible_document().unwrap().elements[0].x, 0.0);
        assert!(!client.can_edit_document());
    }

    #[test]
    fn asset_requests_cover_elements_and_components_once() {
        let inv = Invitation {
            link: "lnk_1".to_string(),
            secret: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".to_string(),
        };
        let mut client = LiveClient::new(Some(inv), "Guest");
        let mut e = rect("a", 0.0, "A");
        e.image = Some(crate::scene::ImageData {
            asset: "sha256-x.png".to_string(),
            natural: [8.0, 8.0],
            ..Default::default()
        });
        let requests = client.on_message(welcome(1, WebAccess::ViewOnly, doc(vec![e])));
        assert_eq!(requests.len(), 1);
        let value: serde_json::Value = serde_json::from_str(&requests[0]).unwrap();
        assert_eq!(value["type"], "AssetGet");
        assert_eq!(value["name"], "sha256-x.png");
        // Not requested twice; held after registration.
        assert!(client.asset_requests().is_empty());
        client.note_asset("sha256-x.png");
        assert!(client.asset_requests().is_empty());
    }
}
