//! Browser live-room protocol, read-only (milestones B/C client, `docs/next/web-share.md`).
//!
//! The wire contract the browser speaks to the service's `/v1/live` WebSocket:
//! internally tagged JSON (`type` in PascalCase, snake_case fields), small frames
//! first. The browser client is view-only by design: it joins, applies the
//! snapshot and sequenced commits, fetches referenced images, and sends presence.
//! It never submits edits.
//!
//! The delta shape mirrors `collab::SyncDelta` JSON-identically (upserts/deletes/
//! z_order/meta/library/embed_assets), outside `crate::collab` so the wasm build
//! links no tokio/iroh; `apply` mirrors the native logic using the shared `scene`
//! helpers (`detach_deleted`, `upgrade_on_edit`). If the service's delta gains a
//! field, add it in both places.
//!
//! `LiveClient` is the pure session state machine (no sockets, no Rune): the wasm
//! shell feeds it decoded frames and acts on its effects (send this text, fetch
//! this asset, redraw). A sequence gap forces a full-snapshot resync (rejoin):
//! the shell closes and reopens the socket, and the next Welcome replaces the
//! document wholesale.

use crate::scene::{Document, Element, Meta, detach_deleted, required_features, upgrade_on_edit};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// The largest control frame the client accepts, mirroring the service's bound family.
pub const MAX_CONTROL_BYTES: usize = 24 * 1024 * 1024;
/// The largest asset (base64 inflates by a third, plus envelope headroom).
pub const MAX_ASSET_BYTES: usize = (crate::assets::MAX_BYTES as usize) + 64 * 1024;

/// The room access the service reports. The browser client is view-only; legacy
/// `"can_edit"` payloads deserialize as `ViewOnly` so older peers never fail.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub enum WebAccess {
    #[default]
    #[serde(rename = "view_only")]
    ViewOnly,
}

impl<'de> Deserialize<'de> for WebAccess {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let text = String::deserialize(deserializer)?;
        match text.as_str() {
            "view_only" | "can_edit" => Ok(WebAccess::ViewOnly),
            other => Err(serde::de::Error::unknown_variant(other, &["view_only"])),
        }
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
    /// Applies this delta onto `doc`, preserving `doc.viewport`, and validates the
    /// result \u{2014} the native `SyncDelta::apply`, mirrored field for field.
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

/// One framed text message between browser and service. The read-only client sends
/// only `Join` and presence/asset requests; there is no edit submission message.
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
    /// `None`, per the contract; malformed JSON is an `Err`.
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

/// One peer's last presence frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RemotePresence {
    pub cursor: Option<[f32; 2]>,
    pub selected: Vec<String>,
}

/// Where the live session stands, for the status line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LiveStatus {
    /// No invitation: the local-file viewer.
    Local,
    Connecting,
    Live,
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

/// The pure live-session client. Feed it frames and transport events; it returns
/// the JSON texts to send and keeps the visible document exact. Read-only: the
/// visible document is always the server document at the current sequence.
#[derive(Clone, Debug)]
pub struct LiveClient {
    pub status: LiveStatus,
    invitation: Option<Invitation>,
    name: String,
    peer_id: Option<String>,
    instance: Option<String>,
    server_doc: Option<Document>,
    server_seq: u64,
    /// Latest presence per peer id, as relayed by the service.
    peers: BTreeMap<String, RemotePresence>,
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
            peers: BTreeMap::new(),
            wanted_assets: Vec::new(),
            held_assets: BTreeSet::new(),
        }
    }

    pub fn is_live(&self) -> bool {
        matches!(self.status, LiveStatus::Live)
    }

    /// The current server sequence (0 before the first Welcome).
    pub fn seq(&self) -> u64 {
        self.server_seq
    }

    /// The document to show: the server document at the current sequence.
    pub fn visible_document(&self) -> Option<Document> {
        self.server_doc.clone()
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

    /// The socket opened (or reopened): the caller sends `join_text`.
    pub fn on_connected(&mut self) {
        if self.invitation.is_none() {
            return;
        }
        self.status = match self.status {
            LiveStatus::Reconnecting { attempt } => LiveStatus::Reconnecting { attempt },
            _ => LiveStatus::Connecting,
        };
    }

    /// The socket closed. Returns `true` when the shell should reconnect (any state
    /// but terminal/ended/rejected/local).
    pub fn on_disconnected(&mut self) -> bool {
        match self.status {
            LiveStatus::Local | LiveStatus::Ended { .. } | LiveStatus::Rejected { .. } => false,
            LiveStatus::Reconnecting { attempt } => {
                self.status = LiveStatus::Reconnecting {
                    attempt: attempt + 1,
                };
                true
            }
            LiveStatus::Connecting | LiveStatus::Live => {
                self.status = LiveStatus::Reconnecting { attempt: 1 };
                true
            }
        }
    }

    /// Handles one server frame. Returns texts to send back (asset requests after a
    /// document change, or the internal resync sentinel on a sequence gap or invalid delta).
    /// Unknown types never reach here (`WebMsg::parse` filters them).
    pub fn on_message(&mut self, msg: WebMsg) -> Vec<String> {
        match msg {
            WebMsg::Welcome {
                peer_id,
                access: _,
                seq,
                instance,
                snapshot,
            } => {
                self.peer_id = Some(peer_id);
                self.instance = Some(instance);
                self.server_doc = Some(snapshot);
                self.server_seq = seq;
                self.status = LiveStatus::Live;
                self.asset_requests()
            }
            WebMsg::Commit { seq, .. } if seq != self.server_seq + 1 => {
                // A gap: the document can no longer be trusted. The shell resyncs by
                // rejoining for a full snapshot (see the resync sentinel).
                self.status = LiveStatus::Reconnecting { attempt: 1 };
                self.server_doc = None;
                self.server_seq = 0;
                vec!["\u{1}resync".to_string()]
            }
            WebMsg::Commit { seq, delta, .. } => {
                let Some(doc) = &self.server_doc else {
                    self.status = LiveStatus::Reconnecting { attempt: 1 };
                    self.server_seq = 0;
                    return vec!["\u{1}resync".to_string()];
                };
                match delta.apply(doc, true) {
                    Ok(next) => {
                        self.server_doc = Some(next);
                        self.server_seq = seq;
                        self.asset_requests()
                    }
                    Err(_) => {
                        // A corrupt or incompatible delta leaves local state untrusted;
                        // force a full-snapshot resync instead of freezing on stale state.
                        self.status = LiveStatus::Reconnecting { attempt: 1 };
                        self.server_doc = None;
                        self.server_seq = 0;
                        vec!["\u{1}resync".to_string()]
                    }
                }
            }
            WebMsg::AccessChanged { .. } => Vec::new(),
            WebMsg::Ended { reason } => {
                self.status = LiveStatus::Ended { reason };
                Vec::new()
            }
            WebMsg::Rejected { reason } => {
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
            // Frames a guest never receives, or rejects for ops it never sends.
            WebMsg::Join { .. }
            | WebMsg::OpReject { .. }
            | WebMsg::AssetGet { .. }
            | WebMsg::Asset { .. } => Vec::new(),
        }
    }

    /// Asset names the visible document references that the shell does not hold and
    /// that were not already requested. The shell sends an AssetGet per name and
    /// registers each `Asset` reply into its image store; `note_asset` clears the want.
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
            .map(|name| WebMsg::AssetGet { name }.to_text())
            .collect()
    }

    /// Records a received asset so it is not requested again.
    pub fn note_asset(&mut self, name: &str) {
        self.held_assets.insert(name.to_string());
        self.wanted_assets.retain(|n| n != name);
    }

    /// Latest presence by peer id.
    pub fn peers(&self) -> &BTreeMap<String, RemotePresence> {
        &self.peers
    }

    /// Drops peers whose ids are not in `fresh` (the shell's staleness set).
    pub fn prune_peers(&mut self, fresh: &HashSet<String>) {
        self.peers.retain(|id, _| fresh.contains(id));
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

        let w = welcome(3, WebAccess::ViewOnly, doc(vec![rect("a", 0.0, "A")]));
        let text = w.to_text();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["type"], "Welcome");
        assert_eq!(value["access"], "view_only");
        assert_eq!(value["seq"], 3);
        assert!(value["snapshot"]["elements"].is_array());

        // Legacy "can_edit" payloads still deserialize cleanly as ViewOnly.
        let legacy = text.replace(r#""view_only""#, r#""can_edit""#);
        let parsed_legacy = WebMsg::parse(&legacy).unwrap().expect("legacy known");
        assert!(matches!(
            parsed_legacy,
            WebMsg::Welcome {
                access: WebAccess::ViewOnly,
                seq: 3,
                ..
            }
        ));

        // Unknown message types parse to None (ignored), known ones round-trip.
        // The read-only client has no OpSubmit: that frame type is unknown to it.
        assert!(
            WebMsg::parse(r#"{"type":"SomethingElse","x":1}"#)
                .unwrap()
                .is_none()
        );
        assert!(
            WebMsg::parse(r#"{"type":"OpSubmit","op_id":"o","base_seq":0,"delta":{}}"#)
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
    fn delta_apply_upserts_and_deletes() {
        let before = doc(vec![rect("a", 0.0, "A"), rect("b", 120.0, "B")]);
        let mut moved = rect("a", 30.0, "A");
        moved.label = Some("A2".to_string());
        let delta = WebSyncDelta {
            upserts: vec![moved, rect("c", 240.0, "C")],
            deletes: vec!["b".to_string()],
            ..Default::default()
        };
        let applied = delta.apply(&before, true).expect("applies");
        let ids: Vec<&str> = applied.elements.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, vec!["a", "c"]);
        assert_eq!(applied.elements[0].label.as_deref(), Some("A2"));
        assert_eq!(applied.elements[0].x, 30.0);
    }

    #[test]
    fn session_welcome_commit_gap_and_rejoin() {
        let inv = Invitation {
            link: "lnk_1".to_string(),
            secret: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".to_string(),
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
        client.on_message(welcome(1, WebAccess::ViewOnly, base.clone()));
        assert!(client.is_live());
        assert_eq!(client.seq(), 1);
        assert_eq!(client.visible_document().unwrap().elements.len(), 1);

        // An in-order commit applies and advances the sequence.
        let delta = WebSyncDelta {
            upserts: vec![rect("b", 120.0, "B")],
            ..Default::default()
        };
        client.on_message(WebMsg::Commit {
            seq: 2,
            author_id: "peer-2".to_string(),
            op_id: "op-9".to_string(),
            delta,
        });
        assert_eq!(client.seq(), 2);
        assert_eq!(client.visible_document().unwrap().elements.len(), 2);

        // A sequence gap forces a full-snapshot resync.
        let sends = client.on_message(WebMsg::Commit {
            seq: 9,
            author_id: "peer-2".to_string(),
            op_id: "op-x".to_string(),
            delta: WebSyncDelta::default(),
        });
        assert_eq!(sends, vec!["\u{1}resync".to_string()]);
        assert!(matches!(client.status, LiveStatus::Reconnecting { .. }));
        assert!(client.visible_document().is_none());

        // The fresh snapshot after rejoin replaces the document wholesale.
        let fresh = doc(vec![rect("z", 0.0, "Z")]);
        client.on_message(welcome(9, WebAccess::ViewOnly, fresh));
        assert!(client.is_live());
        assert_eq!(client.seq(), 9);
        assert_eq!(client.visible_document().unwrap().elements[0].id, "z");
    }

    #[test]
    fn invalid_commit_delta_forces_resync() {
        let inv = Invitation {
            link: "lnk_1".to_string(),
            secret: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".to_string(),
        };
        let mut client = LiveClient::new(Some(inv), "Guest");
        let base = doc(vec![rect("a", 0.0, "A")]);
        client.on_message(welcome(1, WebAccess::ViewOnly, base));

        // An invalid element (negative width or duplicate id? Use unknown kind / bad rect)
        // triggers `validate()` failure inside `WebSyncDelta::apply`.
        let mut bad = rect("bad", 0.0, "Bad");
        bad.w = -10.0;
        let sends = client.on_message(WebMsg::Commit {
            seq: 2,
            author_id: "peer-2".to_string(),
            op_id: "op-bad".to_string(),
            delta: WebSyncDelta {
                upserts: vec![bad],
                ..Default::default()
            },
        });
        assert_eq!(sends, vec!["\u{1}resync".to_string()]);
        assert!(matches!(client.status, LiveStatus::Reconnecting { .. }));
        assert!(client.visible_document().is_none());
        assert_eq!(client.seq(), 0);
    }

    #[test]
    fn access_changes_keep_session_view_only() {
        let inv = Invitation {
            link: "lnk_1".to_string(),
            secret: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".to_string(),
        };
        let mut client = LiveClient::new(Some(inv), "Guest");
        let base = doc(vec![rect("a", 0.0, "A")]);
        client.on_message(welcome(1, WebAccess::ViewOnly, base));
        assert!(client.is_live());
        client.on_message(WebMsg::AccessChanged {
            access: WebAccess::ViewOnly,
        });
        assert!(client.is_live());
        client.on_message(WebMsg::Ended {
            reason: "rotated".to_string(),
        });
        assert_eq!(
            client.status,
            LiveStatus::Ended {
                reason: "rotated".to_string()
            }
        );
        assert!(!client.on_disconnected());
    }

    #[test]
    fn presence_is_stored_per_peer() {
        let inv = Invitation {
            link: "lnk_1".to_string(),
            secret: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".to_string(),
        };
        let mut client = LiveClient::new(Some(inv), "Guest");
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
        client.prune_peers(&HashSet::new());
        assert!(client.peers().is_empty());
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
        assert!(client.asset_requests().is_empty());
        client.note_asset("sha256-x.png");
        assert!(client.asset_requests().is_empty());
    }
}
