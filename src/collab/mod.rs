//! Zero-setup embedded P2P Live Share (`iroh`) for Crtalo.
//!
//! The host keeps the `.rune-canvas.json` file strictly on its local disk and runs an
//! authoritative room over QUIC (`ALPN = "crtalo/sync/1"`). Guests join via `Open -> External`
//! with a `crtalo://join/...` ticket. Human edits stay calm and non-blocking (cursors + subtle
//! selection outlines), while long-running AI sessions take room-wide `Claims` with live previews.
pub mod client;
pub mod host;
pub mod protocol;
pub mod room;

use crate::ai::Mode as AiMode;
use crate::claims::Area;
use crate::components::{ComponentMaster, DesignToken, NamedStyle};
use crate::scene::{Document, Element, Meta, detach_deleted, required_features, upgrade_on_edit};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};

/// QUIC ALPN identifier for Crtalo Live Share.
pub const ALPN: &[u8] = b"crtalo/sync/1";
pub const PROTOCOL_VERSION: u32 = 1;
pub const LINK_PREFIX: &str = "crtalo://join/";
pub const HOST_PEER_ID: &str = "host";

/// Whether guests in a room can edit or only watch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AccessMode {
    #[default]
    ReadWrite,
    ReadOnly,
}

/// How a peer's QUIC connection is currently routed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LinkTransport {
    #[default]
    Connecting,
    DirectP2p,
    Relayed,
}

impl LinkTransport {
    pub fn label(self) -> &'static str {
        match self {
            LinkTransport::Connecting => "Connecting",
            LinkTransport::DirectP2p => "Direct P2P",
            LinkTransport::Relayed => "Relayed (E2EE)",
        }
    }
}

/// A participant in the live room.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PeerInfo {
    pub id: String,
    pub name: String,
    pub color_index: usize,
    pub is_host: bool,
    pub transport: LinkTransport,
    pub cursor: Option<[f32; 2]>,
    pub selected: Vec<String>,
    pub editing_text: bool,
    pub online: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RemoteJobStatus {
    Queued,
    Running,
    Done { changed: bool },
    Failed,
}

/// An AI job active (or recently settled) anywhere in the room.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoomAiJob {
    pub job_id: String,
    pub peer_id: String,
    pub peer_name: String,
    pub color_index: usize,
    pub mode: AiMode,
    pub label: String,
    pub area: Area,
    pub status: RemoteJobStatus,
    pub started_unix_ms: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub preview_elements: Vec<Element>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub preview_removed: Vec<String>,
}

/// One sequenced operation accepted by the host room.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CommittedOp {
    pub seq: u64,
    pub op_id: String,
    pub author_id: String,
    pub delta: SyncDelta,
}

/// Shareable connection ticket encoded in `crtalo://join/<base64url>`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareTicket {
    pub version: u8,
    pub addr: iroh::EndpointAddr,
    pub secret: [u8; 16],
}

impl ShareTicket {
    pub fn encode(&self) -> Result<String, String> {
        let bytes = serde_json::to_vec(self).map_err(|e| format!("Cannot encode ticket: {e}"))?;
        Ok(format!("{LINK_PREFIX}{}", URL_SAFE_NO_PAD.encode(bytes)))
    }

    pub fn decode(raw: &str) -> Result<Self, String> {
        let trimmed = raw
            .trim()
            .trim_start_matches('<')
            .trim_end_matches('>')
            .trim();
        let encoded = trimmed
            .strip_prefix(LINK_PREFIX)
            .ok_or_else(|| "Share link must start with crtalo://join/".to_owned())?
            .trim_end_matches('=');
        if encoded.is_empty() {
            return Err("Share link is empty".into());
        }
        let bytes = URL_SAFE_NO_PAD
            .decode(encoded)
            .map_err(|_| "Invalid share link encoding".to_owned())?;
        let ticket: Self =
            serde_json::from_slice(&bytes).map_err(|_| "Malformed share link".to_owned())?;
        if ticket.version != 1 {
            return Err(format!("Unsupported share link version {}", ticket.version));
        }
        Ok(ticket)
    }
}

/// Returns true when `text` looks like a Crtalo Live Share link.
pub fn looks_like_share_link(text: &str) -> bool {
    text.trim().trim_start_matches('<').starts_with(LINK_PREFIX)
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LibrarySnapshot {
    pub components: Vec<ComponentMaster>,
    pub tokens: Vec<DesignToken>,
    pub named_styles: Vec<NamedStyle>,
}

/// Minimal element-level delta between two document states. Viewports are never synced.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SyncDelta {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub upserts: Vec<Element>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deletes: Vec<String>,
    /// Full element ID order when z-order changed (new elements not just appended).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z_order: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<Meta>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library: Option<LibrarySnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embed_assets: Option<bool>,
}

impl SyncDelta {
    /// Computes the minimal element-level delta from `before` to `after`.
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

        // Check whether z-order can be represented purely by deleting `deletes` and appending new IDs.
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
            .then(|| LibrarySnapshot {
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

    /// All element IDs added, modified, or deleted by this delta.
    pub fn touched_ids(&self) -> Vec<String> {
        let mut seen = BTreeSet::new();
        for id in &self.deletes {
            seen.insert(id.clone());
        }
        for e in &self.upserts {
            seen.insert(e.id.clone());
        }
        seen.into_iter().collect()
    }

    /// Content-addressed image asset names referenced by elements in `upserts`.
    pub fn referenced_assets(&self) -> Vec<String> {
        let mut names: BTreeSet<String> = BTreeSet::new();
        for e in &self.upserts {
            if let Some(img) = &e.image {
                names.insert(img.asset.clone());
            }
        }
        names.into_iter().collect()
    }

    /// Applies `self` onto `doc`, preserving `doc.viewport`, and validates the result.
    /// When `detach_dangling` is true, any surviving element whose `parent` or connector
    /// binding refers to an element missing after deletes is detached cleanly before validation.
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
            // Preserve any concurrently added elements not mentioned in `order`.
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

/// Per-user undo/redo history while collaborating: each entry stores `(undo_delta, redo_delta)`
/// covering only the elements/fields that this user changed, so `Ctrl+Z` never reverts
/// another participant's concurrent work.
#[derive(Clone, Debug, Default)]
pub struct CollabHistory {
    undo: Vec<(SyncDelta, SyncDelta)>,
    redo: Vec<(SyncDelta, SyncDelta)>,
}

impl CollabHistory {
    const MAX_ENTRIES: usize = 100;

    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }

    pub fn record(&mut self, before: &Document, after: &Document) {
        let forward = SyncDelta::between(before, after);
        if forward.is_empty() {
            return;
        }
        let inverse = SyncDelta::between(after, before);
        self.undo.push((inverse, forward));
        if self.undo.len() > Self::MAX_ENTRIES {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    pub fn pop_undo(&mut self) -> Option<SyncDelta> {
        let (inverse, forward) = self.undo.pop()?;
        self.redo.push((inverse.clone(), forward));
        Some(inverse)
    }

    pub fn pop_redo(&mut self) -> Option<SyncDelta> {
        let (inverse, forward) = self.redo.pop()?;
        self.undo.push((inverse, forward.clone()));
        Some(forward)
    }
}

pub fn unix_now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn default_display_name() -> String {
    for key in ["CRTALO_NAME", "USER", "USERNAME"] {
        if let Ok(val) = std::env::var(key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return trimmed.chars().take(32).collect();
            }
        }
    }
    "Guest".to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Bindings, Element};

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
    fn share_ticket_round_trips_and_tolerates_angle_brackets() {
        let key = iroh::SecretKey::generate();
        let addr =
            iroh::EndpointAddr::new(key.public()).with_ip_addr("127.0.0.1:41234".parse().unwrap());
        let ticket = ShareTicket {
            version: 1,
            addr,
            secret: [7u8; 16],
        };
        let encoded = ticket.encode().expect("encodes");
        assert!(encoded.starts_with(LINK_PREFIX));
        assert!(looks_like_share_link(&encoded));
        let wrapped = format!("  <{encoded}>  ");
        let decoded = ShareTicket::decode(&wrapped).expect("decodes");
        assert_eq!(decoded, ticket);
    }

    #[test]
    fn sync_delta_merges_disjoint_edits_and_preserves_viewport() {
        let mut base = Document::default();
        base.elements.push(rect("a", 0.0, 0.0));
        base.elements.push(rect("b", 200.0, 0.0));

        let mut doc_a = base.clone();
        doc_a.elements[0].x = 50.0;
        doc_a.viewport.pan_x = 999.0;

        let mut doc_b = base.clone();
        doc_b.elements[1].y = 120.0;
        doc_b.elements.push(rect("c", 400.0, 0.0));

        let delta_a = SyncDelta::between(&base, &doc_a);
        let delta_b = SyncDelta::between(&base, &doc_b);
        assert!(delta_a.z_order.is_none());
        assert!(delta_b.z_order.is_none());

        let after_a = delta_a.apply(&base, true).unwrap();
        assert_eq!(after_a.viewport.pan_x, base.viewport.pan_x);
        let merged = delta_b.apply(&after_a, true).unwrap();
        assert_eq!(merged.elements.len(), 3);
        assert_eq!(merged.elements[0].x, 50.0);
        assert_eq!(merged.elements[1].y, 120.0);
        assert_eq!(merged.elements[2].id, "c");
    }

    #[test]
    fn sync_delta_preserves_z_order_changes_and_concurrent_additions() {
        let mut base = Document::default();
        base.elements.push(rect("a", 0.0, 0.0));
        base.elements.push(rect("b", 200.0, 0.0));

        let mut reordered = base.clone();
        reordered.elements.swap(0, 1);
        let delta_order = SyncDelta::between(&base, &reordered);
        assert_eq!(
            delta_order.z_order.as_deref(),
            Some(&["b".to_owned(), "a".to_owned()][..])
        );

        let mut concurrent = base.clone();
        concurrent.elements.push(rect("c", 400.0, 0.0));
        let final_doc = delta_order.apply(&concurrent, true).unwrap();
        let ids: Vec<&str> = final_doc.elements.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, vec!["b", "a", "c"]);
    }

    #[test]
    fn collab_history_undoes_only_local_users_changes() {
        let mut base = Document::default();
        base.elements.push(rect("a", 0.0, 0.0));
        base.elements.push(rect("b", 200.0, 0.0));

        let mut history = CollabHistory::default();
        let mut after_local = base.clone();
        after_local.elements[0].x = 75.0;
        history.record(&base, &after_local);

        // Remote user moves box b concurrently.
        let mut after_remote = after_local.clone();
        after_remote.elements[1].y = 330.0;

        let undo = history.pop_undo().expect("undo entry");
        let undone = undo.apply(&after_remote, true).unwrap();
        assert_eq!(undone.elements[0].x, 0.0, "local change reverted");
        assert_eq!(undone.elements[1].y, 330.0, "remote change preserved");

        let redo = history.pop_redo().expect("redo entry");
        let redone = redo.apply(&undone, true).unwrap();
        assert_eq!(redone.elements[0].x, 75.0);
        assert_eq!(redone.elements[1].y, 330.0);
    }

    #[test]
    fn sync_delta_detaches_dangling_connector_on_concurrent_delete() {
        let mut base = Document::default();
        base.elements.push(rect("a", 0.0, 0.0));
        base.elements.push(rect("b", 300.0, 0.0));

        // Peer 1 deletes b.
        let mut doc_del = base.clone();
        doc_del.elements.pop();
        let delta_del = SyncDelta::between(&base, &doc_del);

        // Peer 2 concurrently adds an arrow bound to a -> b.
        let mut doc_arrow = base.clone();
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "arr1".into();
        arrow.points = vec![[100.0, 40.0], [300.0, 40.0]];
        arrow.bindings = Some(Bindings {
            start_id: Some("a".into()),
            end_id: Some("b".into()),
            ..Default::default()
        });
        doc_arrow.elements.push(arrow);
        let delta_arrow = SyncDelta::between(&base, &doc_arrow);

        let after_del = delta_del.apply(&base, true).unwrap();
        let merged = delta_arrow.apply(&after_del, true).unwrap();
        let arr = merged.elements.iter().find(|e| e.id == "arr1").unwrap();
        let b = arr.bindings.as_ref().unwrap();
        assert_eq!(b.start_id.as_deref(), Some("a"));
        assert_eq!(b.end_id, None, "missing target detached cleanly");
    }

    #[test]
    fn iroh_loopback_multi_peer_sync_assets_and_remote_ai_work() {
        use client::{ClientEvent, GuestSession};
        use host::{HostEvent, HostSession};
        use protocol::ControlMsg;
        use std::sync::{Arc, Mutex};
        use std::time::{Duration, Instant};

        let host_dir = std::env::temp_dir().join(format!(
            "crtalo-collab-host-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let g1_dir = std::env::temp_dir().join(format!(
            "crtalo-collab-g1-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let g2_dir = std::env::temp_dir().join(format!(
            "crtalo-collab-g2-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let _ = std::fs::create_dir_all(&host_dir);
        let _ = std::fs::create_dir_all(&g1_dir);
        let _ = std::fs::create_dir_all(&g2_dir);

        let mut base = Document::default();
        base.meta.title = "Shared Diagram".into();
        base.elements.push(rect("initial", 10.0, 20.0));

        let waker = Arc::new(Mutex::new(None));
        let mut host = HostSession::start_with_online_wait(
            base.clone(),
            "Host".into(),
            vec![host_dir.clone()],
            host_dir.clone(),
            Arc::clone(&waker),
            Duration::from_millis(50),
        )
        .expect("host starts");

        let wait_until = |cond: &mut dyn FnMut() -> bool| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while Instant::now() < deadline {
                if cond() {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            false
        };

        let mut link = String::new();
        assert!(wait_until(&mut || {
            while let Some(ev) = host.try_recv() {
                if let HostEvent::Ready { link: l } = ev {
                    link = l;
                }
            }
            !link.is_empty()
        }));

        let ticket = ShareTicket::decode(&link).expect("ticket decodes");
        let mut g1 = GuestSession::connect(
            ticket.clone(),
            "Alex".into(),
            g1_dir.clone(),
            Arc::clone(&waker),
        )
        .expect("g1 connects");
        let mut g2 =
            GuestSession::connect(ticket, "Sam".into(), g2_dir.clone(), Arc::clone(&waker))
                .expect("g2 connects");

        let mut g1_ready = false;
        let mut g2_ready = false;
        assert!(wait_until(&mut || {
            while let Some(ev) = g1.try_recv() {
                if let ClientEvent::Connected { snapshot, .. } = ev {
                    assert_eq!(snapshot.unwrap().elements.len(), 1);
                    g1_ready = true;
                }
            }
            while let Some(ev) = g2.try_recv() {
                if let ClientEvent::Connected { snapshot, .. } = ev {
                    assert_eq!(snapshot.unwrap().elements.len(), 1);
                    g2_ready = true;
                }
            }
            g1_ready && g2_ready
        }));

        // Guest 1 adds a box + PNG image asset, and sends it with SubmitWithAssets.
        let png_bytes =
            base64::Engine::decode(&base64::engine::general_purpose::STANDARD, "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=")
                .unwrap();
        let asset_name = crate::assets::name_for(&png_bytes, "png");
        let mut img_el = Element::new("image", 300.0, 50.0);
        img_el.id = "img1".into();
        img_el.w = 64.0;
        img_el.h = 64.0;
        img_el.image = Some(crate::scene::ImageData {
            asset: asset_name.clone(),
            natural: [1.0, 1.0],
            crop: None,
            redact: Vec::new(),
            alt: None,
            source: None,
            spotlight: None,
            trace: None,
            colors: Vec::new(),
        });
        let mut next_g1 = base.clone();
        next_g1.elements.push(img_el);
        let delta_g1 = SyncDelta::between(&base, &next_g1);
        g1.send_with_assets(
            vec![(asset_name.clone(), png_bytes)],
            ControlMsg::OpSubmit {
                op_id: "op_img".into(),
                base_seq: 0,
                delta: delta_g1,
            },
        );

        let mut host_got_op = false;
        let mut g2_got_op = false;
        assert!(wait_until(&mut || {
            while let Some(ev) = host.try_recv() {
                if let HostEvent::RemoteOp(op) = ev
                    && op.op_id == "op_img"
                {
                    host_got_op = true;
                }
            }
            while let Some(ev) = g2.try_recv() {
                if let ClientEvent::OpCommit(op) = ev
                    && op.op_id == "op_img"
                {
                    g2_got_op = true;
                }
            }
            host_got_op && g2_got_op
        }));

        // Host has the uploaded image bytes locally, and Guest 2 can fetch them over QUIC.
        assert!(host_dir.join(&asset_name).is_file());
        g2.fetch_asset(asset_name.clone());
        let mut g2_got_asset = false;
        assert!(wait_until(&mut || {
            while let Some(ev) = g2.try_recv() {
                if matches!(ev, ClientEvent::AssetReady) {
                    g2_got_asset = true;
                }
            }
            g2_got_asset
        }));
        assert!(g2_dir.join(&asset_name).is_file());

        // Guest 1 starts a long-running AI session; Guest 2 sees RoomJobUpdate + live preview.
        g1.send(ControlMsg::AiClaimRequest {
            job_id: "ai_1".into(),
            mode: crate::ai::Mode::Draw,
            label: "Sketch box".into(),
            area: crate::claims::Area::Region([0.0, 0.0, 200.0, 200.0]),
        });
        let mut g1_running = false;
        let mut g2_saw_job = false;
        assert!(wait_until(&mut || {
            while let Some(ev) = g1.try_recv() {
                if let ClientEvent::AiClaimState {
                    job_id,
                    state: crate::claims::ClaimState::Running,
                } = ev
                    && job_id == "ai_1"
                {
                    g1_running = true;
                }
            }
            while let Some(ev) = g2.try_recv() {
                if let ClientEvent::RoomJobUpdate(job) = ev
                    && job.job_id == "ai_1"
                {
                    g2_saw_job = true;
                }
            }
            g1_running && g2_saw_job
        }));

        // Guest 1 streams a live AI preview; Guest 2 sees it and queues an overlapping AI claim.
        g1.send(ControlMsg::AiJobPreview {
            job_id: "ai_1".into(),
            elements: vec![rect("preview_box", 20.0, 20.0)],
            removed_ids: Vec::new(),
        });
        g2.send(ControlMsg::AiClaimRequest {
            job_id: "ai_2".into(),
            mode: crate::ai::Mode::Draw,
            label: "Overlap box".into(),
            area: crate::claims::Area::Region([50.0, 50.0, 180.0, 180.0]),
        });
        let mut g2_saw_preview = false;
        let mut g2_queued = false;
        assert!(wait_until(&mut || {
            while let Some(ev) = g2.try_recv() {
                match ev {
                    ClientEvent::RoomJobPreview {
                        job_id, elements, ..
                    } if job_id == "ai_1" && elements.len() == 1 => {
                        g2_saw_preview = true;
                    }
                    ClientEvent::AiClaimState {
                        job_id,
                        state: crate::claims::ClaimState::Queued,
                    } if job_id == "ai_2" => {
                        g2_queued = true;
                    }
                    _ => {}
                }
            }
            g2_saw_preview && g2_queued
        }));

        // Disconnecting Guest 1 releases ai_1 and automatically promotes Guest 2's queued ai_2.
        g1.disconnect();
        let mut g2_promoted = false;
        let mut g1_job_settled = false;
        assert!(wait_until(&mut || {
            while let Some(ev) = g2.try_recv() {
                match ev {
                    ClientEvent::RoomJobSettled { job_id } if job_id == "ai_1" => {
                        g1_job_settled = true;
                    }
                    ClientEvent::AiClaimState {
                        job_id,
                        state: crate::claims::ClaimState::Running,
                    } if job_id == "ai_2" => {
                        g2_promoted = true;
                    }
                    _ => {}
                }
            }
            g1_job_settled && g2_promoted
        }));

        // Guest 2 finishes ai_2 with a committed delta; Host receives it.
        let mut after_ai2 = next_g1.clone();
        after_ai2.elements.push(rect("ai_rect", 80.0, 80.0));
        g2.send(ControlMsg::AiJobFinish {
            job_id: "ai_2".into(),
            base_seq: 1,
            delta: Some(SyncDelta::between(&next_g1, &after_ai2)),
            ok: true,
            message: None,
        });
        let mut host_got_ai2 = false;
        assert!(wait_until(&mut || {
            while let Some(ev) = host.try_recv() {
                if let HostEvent::RemoteOp(op) = ev
                    && op.delta.upserts.iter().any(|el| el.id == "ai_rect")
                {
                    host_got_ai2 = true;
                }
            }
            host_got_ai2
        }));

        g2.disconnect();
        host.stop();
        let _ = std::fs::remove_dir_all(&host_dir);
        let _ = std::fs::remove_dir_all(&g1_dir);
        let _ = std::fs::remove_dir_all(&g2_dir);
    }

    /// A long freehand stroke, large enough that its frame arrives in many QUIC packets.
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

    /// Guest strokes reach the host, and host strokes reach the guest, while the other side keeps
    /// sending presence. A read cancelled by an outgoing message must not lose part of a frame.
    #[test]
    fn large_edits_arrive_in_both_directions_while_cursors_move() {
        use client::{ClientEvent, GuestSession};
        use host::{HostEvent, HostSession};
        use protocol::ControlMsg;
        use std::sync::{Arc, Mutex};
        use std::time::{Duration, Instant};

        let host_dir = std::env::temp_dir().join(format!(
            "crtalo-collab-big-host-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let guest_dir = std::env::temp_dir().join(format!(
            "crtalo-collab-big-guest-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let _ = std::fs::create_dir_all(&host_dir);
        let _ = std::fs::create_dir_all(&guest_dir);

        let base = Document::default();
        let waker = Arc::new(Mutex::new(None));
        let mut host = HostSession::start_with_online_wait(
            base.clone(),
            "Host".into(),
            vec![host_dir.clone()],
            host_dir.clone(),
            Arc::clone(&waker),
            Duration::from_millis(50),
        )
        .expect("host starts");

        let deadline = Instant::now() + Duration::from_secs(10);
        let mut link = String::new();
        while link.is_empty() && Instant::now() < deadline {
            while let Some(ev) = host.try_recv() {
                if let HostEvent::Ready { link: l } = ev {
                    link = l;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!link.is_empty(), "host is ready");

        let ticket = ShareTicket::decode(&link).expect("ticket decodes");
        let mut guest =
            GuestSession::connect(ticket, "Ana".into(), guest_dir.clone(), Arc::clone(&waker))
                .expect("guest connects");
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut guest_id = String::new();
        while guest_id.is_empty() && Instant::now() < deadline {
            while let Some(ev) = guest.try_recv() {
                if let ClientEvent::Connected { peer_id, .. } = ev {
                    guest_id = peer_id;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!guest_id.is_empty(), "guest joined");

        const OPS: usize = 6;
        let mut guest_doc = base.clone();
        for i in 0..OPS {
            let before = guest_doc.clone();
            guest_doc.elements.push(long_stroke(&format!("guest_{i}")));
            guest.send(ControlMsg::OpSubmit {
                op_id: format!("guest_op_{i}"),
                base_seq: 0,
                delta: SyncDelta::between(&before, &guest_doc),
            });
        }

        let mut host_got: HashSet<String> = HashSet::new();
        let mut guest_got: HashSet<String> = HashSet::new();
        let mut host_sent = 0usize;
        let mut guest_dropped = false;
        let mut tick = 0u32;
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            // Both cursors keep moving, so each side always has something to send.
            for _ in 0..8 {
                tick += 1;
                let at = [tick as f32, (tick % 97) as f32];
                host.update_local_presence(Some(at), Vec::new(), false);
                guest.send(ControlMsg::PeerPresence {
                    peer_id: guest_id.clone(),
                    cursor: Some(at),
                    selected: Vec::new(),
                    editing_text: false,
                });
            }
            if host_sent < OPS {
                let id = format!("host_{host_sent}");
                let delta = SyncDelta {
                    upserts: vec![long_stroke(&id)],
                    ..SyncDelta::default()
                };
                host.submit_local_edit(host.seq(), delta)
                    .expect("host edit commits");
                host_sent += 1;
            }
            while let Some(ev) = host.try_recv() {
                if let HostEvent::RemoteOp(op) = ev {
                    host_got.insert(op.op_id);
                }
            }
            while let Some(ev) = guest.try_recv() {
                match ev {
                    ClientEvent::OpCommit(op) => {
                        for e in &op.delta.upserts {
                            guest_got.insert(e.id.clone());
                        }
                    }
                    ClientEvent::Reconnecting { .. } | ClientEvent::SessionEnded { .. } => {
                        guest_dropped = true;
                    }
                    _ => {}
                }
            }
            if host_got.len() == OPS && (0..OPS).all(|i| guest_got.contains(&format!("host_{i}"))) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }

        guest.disconnect();
        host.stop();
        let _ = std::fs::remove_dir_all(&host_dir);
        let _ = std::fs::remove_dir_all(&guest_dir);

        assert!(!guest_dropped, "the link stayed up");
        let mut got: Vec<_> = host_got.into_iter().collect();
        got.sort();
        assert_eq!(got.len(), OPS, "host received every guest edit: {got:?}");
        for i in 0..OPS {
            assert!(
                guest_got.contains(&format!("host_{i}")),
                "guest received host edit {i}"
            );
        }
    }
}
