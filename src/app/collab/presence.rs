//! Live (Rune) plumbing for Live Share presence: the per-peer cursor offsets the canvas
//! binds, without a view commit per cursor move.
//!
//! A committed view builds one cursor anchor per remote peer and binds it to a
//! PeerCursorLive offset (in camera tile points). A cursor-only poll then just publishes
//! the latest world point into that Live value and returns false, so the frame draws the
//! moved cursor with no view re-run and no commit. The anchor sits inside the camera
//! pan/scale container and counter-scales by the camera inverse scale, so pan and zoom
//! carry a stationary peer correctly while the arrow and name pill keep their screen size.
//! Selection frames and typing badges ride the same container (see view/canvas.rs).
//!
//! The bound flag records whether the currently presented tree actually contains the
//! live-bound anchor: the view sets it on every build (false on the non-tiled screen-space
//! path, whose nodes carry no binding). A cursor poll whose peer is not bound falls back
//! to a structural commit so the view can bind it. tile_zoom changes (zoom settle snap)
//! likewise reach the anchors through the next committed view, which re-syncs each offset
//! from peer state; between live frames the tile zoom never changes, so a deferred
//! live_only check view rebuilds every anchor at the value already on screen.
use crate::collab::PeerInfo;
use rune::Live;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

fn tile_or_one(tile_zoom: f32) -> f32 {
    if tile_zoom.is_finite() && tile_zoom > 0.0 {
        tile_zoom
    } else {
        1.0
    }
}

pub(crate) struct PeerCursorLive {
    offset: Live<[f32; 2]>,
    bound: Cell<bool>,
}

impl PeerCursorLive {
    pub(crate) fn offset(&self) -> &Live<[f32; 2]> {
        &self.offset
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn is_bound(&self) -> bool {
        self.bound.get()
    }
}

#[derive(Default)]
pub(crate) struct PresenceLive {
    cursors: RefCell<HashMap<String, Rc<PeerCursorLive>>>,
}

impl PresenceLive {
    fn entry(&self, peer_id: &str) -> Rc<PeerCursorLive> {
        let mut cursors = self.cursors.borrow_mut();
        Rc::clone(cursors.entry(peer_id.to_owned()).or_insert_with(|| {
            Rc::new(PeerCursorLive {
                offset: Live::new([0.0, 0.0]),
                bound: Cell::new(false),
            })
        }))
    }

    fn existing(&self, peer_id: &str) -> Option<Rc<PeerCursorLive>> {
        self.cursors.borrow().get(peer_id).map(Rc::clone)
    }

    pub(crate) fn clear(&self) {
        self.cursors.borrow_mut().clear();
    }

    /// Drop anchors for peers no longer in the room list.
    pub(crate) fn prune(&self, peers: &[PeerInfo]) {
        let keep: HashSet<&str> = peers.iter().map(|p| p.id.as_str()).collect();
        self.cursors
            .borrow_mut()
            .retain(|id, _| keep.contains(id.as_str()));
    }

    /// Publish a cursor-only move. Returns whether the presented tree binds this peer,
    /// so the caller can fall back to a commit when it does not.
    pub(crate) fn publish(&self, peer_id: &str, world: [f32; 2], tile_zoom: f32) -> bool {
        let entry = self.entry(peer_id);
        let tile = tile_or_one(tile_zoom);
        entry.offset.set([world[0] * tile, world[1] * tile]);
        entry.bound.get()
    }

    /// The view built (or is building) this peer anchor at the given world point: sync
    /// the offset from peer state and mark it bound. Idempotent for a deferred
    /// live_only check view, which rebuilds the same anchor at the same tile zoom.
    pub(crate) fn sync_from_view(
        &self,
        peer_id: &str,
        world: [f32; 2],
        tile_zoom: f32,
    ) -> Rc<PeerCursorLive> {
        let entry = self.entry(peer_id);
        let tile = tile_or_one(tile_zoom);
        entry.offset.set([world[0] * tile, world[1] * tile]);
        entry.bound.set(true);
        entry
    }

    /// The presented tree has no live-bound anchor for this peer (no cursor, or the
    /// screen-space path). The next cursor move must commit structurally.
    pub(crate) fn mark_unbound(&self, peer_id: &str) {
        if let Some(entry) = self.existing(peer_id) {
            entry.bound.set(false);
        }
    }

    /// Whether every remote peer with a cursor has a bound anchor, so a camera gesture
    /// may go through the live camera alone with presence on screen.
    pub(crate) fn ready(&self, peers: &[&PeerInfo]) -> bool {
        let cursors = self.cursors.borrow();
        peers.iter().filter(|p| p.cursor.is_some()).all(|p| {
            cursors
                .get(p.id.as_str())
                .is_some_and(|entry| entry.bound.get())
        })
    }
}

/// How a peers-list change reads against the previously presented one.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct PeerChange {
    /// Anything besides cursor coordinates moved: peer set or order, identity fields,
    /// selection, editing flag, transport, online state, or a cursor appearing or
    /// disappearing. Needs a view commit.
    pub structural: bool,
    /// Peers whose cursor coordinates alone changed (both before and after present).
    /// Latest value wins when the poll publishes.
    pub cursor_dirty: Vec<String>,
}

pub(crate) fn classify_peers(before: &[PeerInfo], after: &[PeerInfo]) -> PeerChange {
    let mut change = PeerChange::default();
    if before.len() != after.len()
        || !before
            .iter()
            .map(|p| p.id.as_str())
            .eq(after.iter().map(|p| p.id.as_str()))
    {
        change.structural = true;
    }
    for peer in after {
        let Some(prev) = before.iter().find(|p| p.id == peer.id) else {
            change.structural = true;
            continue;
        };
        if prev.name != peer.name
            || prev.color_index != peer.color_index
            || prev.is_host != peer.is_host
            || prev.transport != peer.transport
            || prev.online != peer.online
            || prev.selected != peer.selected
            || prev.editing_text != peer.editing_text
        {
            change.structural = true;
        }
        match (prev.cursor, peer.cursor) {
            (Some(a), Some(b)) if a != b => change.cursor_dirty.push(peer.id.clone()),
            (a, b) if a.is_some() != b.is_some() => change.structural = true,
            _ => {}
        }
    }
    change
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::AppState;
    use crate::app::collab::CollabRole;
    use crate::collab::LinkTransport;
    use crate::collab::client::{ClientEvent, GuestSession};
    use crate::collab::host::{HostEvent, HostSession};
    use rune::{Mods, Runtime, WheelEvent};
    use std::time::Instant;

    fn peer(
        id: &str,
        cursor: Option<[f32; 2]>,
        selected: Vec<String>,
        editing_text: bool,
    ) -> PeerInfo {
        PeerInfo {
            id: id.into(),
            name: "Ana".into(),
            color_index: 1,
            is_host: false,
            transport: LinkTransport::DirectP2p,
            cursor,
            selected,
            editing_text,
            online: true,
        }
    }

    fn settle(rt: &mut Runtime<AppState>) {
        for _ in 0..600 {
            if !rt.frame(1.0 / 120.0) && !rt.has_pending_input() {
                return;
            }
        }
        panic!("the window never settled");
    }

    fn quiet(rt: &mut Runtime<AppState>) {
        for _ in 0..10 {
            let before = rt.stats.commits;
            rt.frame(0.3);
            if rt.stats.commits == before {
                return;
            }
        }
        panic!("the window never went quiet");
    }

    fn editor_rt(mut s: AppState) -> Runtime<AppState> {
        s.snapshot_only = false;
        let mut rt = crate::app::tests::rt_for(s);
        rt.poll = Some(crate::app::poll);
        settle(&mut rt);
        rt
    }

    fn rect_of(rt: &Runtime<AppState>, key: &str) -> [f32; 4] {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} is not on screen"))
            .rect
    }

    fn has(rt: &Runtime<AppState>, key: &str) -> bool {
        rt.elements().iter().any(|e| e.key.as_deref() == Some(key))
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1.5
    }

    fn near2(got: [f32; 2], want: [f32; 2]) -> bool {
        near(got[0], want[0]) && near(got[1], want[1])
    }

    #[test]
    fn classifying_peers_separates_cursor_moves_from_structural_changes() {
        let base = peer("p1", Some([10.0, 20.0]), vec!["a".into()], false);
        let moved = peer("p1", Some([30.0, 20.0]), vec!["a".into()], false);
        let change = classify_peers(std::slice::from_ref(&base), std::slice::from_ref(&moved));
        assert!(!change.structural, "a cursor move is not structural");
        assert_eq!(change.cursor_dirty, ["p1"]);

        let appeared = peer("p1", Some([10.0, 20.0]), vec!["a".into()], false);
        let gone = peer("p1", None, vec!["a".into()], false);
        assert!(classify_peers(std::slice::from_ref(&appeared), &[gone]).structural);
        let no_cursor = peer("p1", None, vec!["a".into()], false);
        assert!(classify_peers(&[no_cursor], &[appeared]).structural);

        let reselected = peer("p1", Some([10.0, 20.0]), vec!["b".into()], false);
        assert!(classify_peers(std::slice::from_ref(&base), &[reselected]).structural);
        let typing = peer("p1", Some([10.0, 20.0]), vec!["a".into()], true);
        assert!(classify_peers(std::slice::from_ref(&base), &[typing]).structural);
        let mut renamed = base.clone();
        renamed.name = "Bo".into();
        assert!(classify_peers(std::slice::from_ref(&base), &[renamed]).structural);
        let mut rerouted = base.clone();
        rerouted.transport = LinkTransport::Relayed;
        assert!(classify_peers(std::slice::from_ref(&base), &[rerouted]).structural);

        assert!(
            classify_peers(std::slice::from_ref(&base), &[]).structural,
            "a peer left"
        );
        assert!(
            classify_peers(&[], std::slice::from_ref(&base)).structural,
            "a peer joined"
        );
        let other = peer("p2", None, vec![], false);
        assert!(
            classify_peers(&[base.clone(), other.clone()], &[other, base]).structural,
            "order"
        );
    }

    #[test]
    fn publish_reports_bound_state_and_scales_by_the_tile_zoom() {
        let live = PresenceLive::default();
        assert!(
            !live.publish("p", [10.0, 20.0], 2.0),
            "unbound asks for a commit"
        );
        let entry = live.sync_from_view("p", [10.0, 20.0], 2.0);
        assert!(entry.is_bound());
        assert_eq!(entry.offset().get(), [20.0, 40.0]);
        assert!(live.publish("p", [30.0, 40.0], 2.0), "bound publishes live");
        assert_eq!(entry.offset().get(), [60.0, 80.0]);
        let p = peer("p", Some([30.0, 40.0]), vec![], false);
        assert!(live.ready(&[&p]));
        live.mark_unbound("p");
        assert!(!live.ready(&[&p]));
    }

    #[test]
    fn the_camera_inverse_scale_tracks_scale_snap_and_view() {
        use crate::camera::InteractiveCamera;
        use crate::scene::Viewport;
        let cam = InteractiveCamera::new();
        let v = |pan_x: f32, pan_y: f32, zoom: f32| Viewport { pan_x, pan_y, zoom };
        cam.snap_tile_zoom(&v(0.0, 0.0, 2.0));
        assert!(near(cam.inv_scale().get(), 1.0));
        assert!(!cam.sync_live(&v(10.0, 20.0, 3.4), Instant::now()));
        assert!(near(cam.scale().get(), 1.7));
        assert!(near(cam.inv_scale().get(), 1.0 / 1.7));
        cam.on_view(&v(10.0, 20.0, 3.4));
        assert!(near(cam.inv_scale().get(), 1.0 / 1.7));
        cam.snap_tile_zoom(&v(0.0, 0.0, 0.5));
        assert!(near(cam.scale().get(), 1.0) && near(cam.inv_scale().get(), 1.0));
    }
    fn presence_state(role_peer: PeerInfo) -> AppState {
        let mut s = crate::app::tests::state();
        s.store
            .document
            .elements
            .push(crate::app::tests::rect_at("a", 300.0, 300.0));
        s.collab.peers = vec![role_peer];
        s
    }

    #[test]
    fn guest_cursor_only_events_move_the_cursor_with_no_commit() {
        let (guest, events) = GuestSession::detached_with_events();
        let mut s = presence_state(peer("host1", Some([200.0, 200.0]), vec![], false));
        s.collab.role = Some(CollabRole::Guest(guest));
        s.collab.my_peer_id = "guest1".into();
        let mut rt = editor_rt(s);
        rt.check_live_only(false);
        settle(&mut rt);
        let arrow = rect_of(&rt, "peer-cursor-arrow-host1");
        assert!(near2([arrow[0], arrow[1]], [200.0, 200.0]), "{arrow:?}");

        let commits = rt.stats.commits;
        for [x, y] in [[300.0, 200.0], [400.0, 250.0], [500.0, 300.0]] {
            events
                .send(ClientEvent::PeerPresence {
                    peer_id: "host1".into(),
                    cursor: Some([x, y]),
                    selected: vec![],
                    editing_text: false,
                })
                .unwrap();
        }
        rt.frame(1.0 / 120.0);
        rt.frame(1.0 / 120.0);
        assert_eq!(
            rt.stats.commits, commits,
            "cursor-only poll must not commit"
        );
        let arrow = rect_of(&rt, "peer-cursor-arrow-host1");
        assert!(
            near2([arrow[0], arrow[1]], [500.0, 300.0]),
            "latest coalesced: {arrow:?}"
        );
        assert_eq!(rt.state.collab.peers[0].cursor, Some([500.0, 300.0]));

        // One batch: cursor, then selection and typing, then cursor again. The poll
        // applies them in order and commits once, presenting the latest of each.
        let commits = rt.stats.commits;
        for (cursor, selected, editing_text) in [
            ([510.0, 300.0], vec![], false),
            ([520.0, 310.0], vec!["a".to_string()], true),
            ([530.0, 320.0], vec!["a".to_string()], true),
        ] {
            events
                .send(ClientEvent::PeerPresence {
                    peer_id: "host1".into(),
                    cursor: Some(cursor),
                    selected,
                    editing_text,
                })
                .unwrap();
        }
        rt.frame(1.0 / 120.0);
        assert_eq!(
            rt.stats.commits,
            commits + 1,
            "the structural batch commits once"
        );
        let arrow = rect_of(&rt, "peer-cursor-arrow-host1");
        assert!(near2([arrow[0], arrow[1]], [530.0, 320.0]), "{arrow:?}");
        let sel = rect_of(&rt, "peer-sel-host1-a");
        assert!(near2([sel[0], sel[1]], [296.0, 296.0]), "{sel:?}");
        let typing = rect_of(&rt, "peer-typing-host1");
        assert!(near2([typing[0], typing[1]], [296.0, 274.0]), "{typing:?}");
    }

    #[test]
    fn host_cursor_only_peers_changed_moves_the_cursor_with_no_commit() {
        let mut s = presence_state(peer("guest1", Some([200.0, 200.0]), vec![], false));
        let (host, events) = HostSession::detached_with_events(s.store.document.clone());
        s.collab.role = Some(CollabRole::Host(host));
        s.collab.my_peer_id = "host".into();
        let mut rt = editor_rt(s);
        rt.check_live_only(false);
        settle(&mut rt);

        let commits = rt.stats.commits;
        for [x, y] in [[300.0, 300.0], [500.0, 300.0]] {
            events
                .send(HostEvent::PeersChanged(vec![peer(
                    "guest1",
                    Some([x, y]),
                    vec![],
                    false,
                )]))
                .unwrap();
        }
        rt.frame(1.0 / 120.0);
        rt.frame(1.0 / 120.0);
        assert_eq!(
            rt.stats.commits, commits,
            "cursor-only PeersChanged must not commit"
        );
        let arrow = rect_of(&rt, "peer-cursor-arrow-guest1");
        assert!(near2([arrow[0], arrow[1]], [500.0, 300.0]), "{arrow:?}");

        let commits = rt.stats.commits;
        events.send(HostEvent::PeersChanged(vec![])).unwrap();
        rt.frame(1.0 / 120.0);
        assert_eq!(
            rt.stats.commits,
            commits + 1,
            "a peer leaving is structural"
        );
        assert!(!has(&rt, "peer-cursor-arrow-guest1"));

        events
            .send(HostEvent::PeersChanged(vec![peer(
                "guest1",
                Some([200.0, 200.0]),
                vec!["a".into()],
                false,
            )]))
            .unwrap();
        rt.frame(1.0 / 120.0);
        assert!(has(&rt, "peer-sel-guest1-a") && has(&rt, "peer-cursor-arrow-guest1"));
    }

    #[test]
    fn pan_and_zoom_carry_a_stationary_peer_live_with_correct_sizes() {
        let mut s = presence_state(peer("guest1", Some([700.0, 240.0]), vec!["a".into()], true));
        s.collab.my_peer_id = "host".into();
        let mut rt = editor_rt(s);
        rt.check_live_only(false);
        settle(&mut rt);
        let arrow0 = rect_of(&rt, "peer-cursor-arrow-guest1");
        let sel0 = rect_of(&rt, "peer-sel-guest1-a");
        let typing0 = rect_of(&rt, "peer-typing-guest1");
        let name0 = rect_of(&rt, "peer-cursor-name-guest1");
        assert!(near2([arrow0[0], arrow0[1]], [700.0, 240.0]), "{arrow0:?}");
        assert!(near2([sel0[0], sel0[1]], [296.0, 296.0]), "{sel0:?}");
        assert!(near(sel0[2], 168.0) && near(sel0[3], 108.0), "{sel0:?}");

        let commits = rt.stats.commits;
        rt.wheel_event(WheelEvent::new(-30.0, -20.0).at(600.0, 400.0));
        rt.frame(1.0 / 120.0);
        assert_eq!(
            rt.stats.commits, commits,
            "the pan stays live with a peer present"
        );
        let arrow = rect_of(&rt, "peer-cursor-arrow-guest1");
        assert!(
            near2([arrow[0], arrow[1]], [670.0, 220.0]),
            "pan carries the cursor: {arrow:?}"
        );
        let sel = rect_of(&rt, "peer-sel-guest1-a");
        assert!(near2([sel[0], sel[1]], [266.0, 276.0]), "{sel:?}");

        let mods = Mods {
            ctrl: true,
            ..Default::default()
        };
        let commits = rt.stats.commits;
        rt.wheel_event(WheelEvent::new(0.0, -50.0).at(600.0, 400.0).mods(mods));
        rt.frame(1.0 / 120.0);
        assert_eq!(
            rt.stats.commits, commits,
            "the zoom stays live with a peer present"
        );
        let zoom = rt.state.store.document.viewport.zoom;
        assert!(near(zoom, 0.85), "{zoom}");
        let arrow = rect_of(&rt, "peer-cursor-arrow-guest1");
        assert!(
            near(arrow[2], arrow0[2]) && near(arrow[3], arrow0[3]),
            "cursor size: {arrow:?}"
        );
        let typing = rect_of(&rt, "peer-typing-guest1");
        assert!(
            near(typing[2], typing0[2]) && near(typing[3], typing0[3]),
            "typing size: {typing:?}"
        );
        let name = rect_of(&rt, "peer-cursor-name-guest1");
        assert!(
            near(name[2], name0[2]) && near(name[3], name0[3]),
            "name pill size: {name:?}"
        );
        let sel = rect_of(&rt, "peer-sel-guest1-a");
        assert!(
            near(sel[2], sel0[2] * zoom) && near(sel[3], sel0[3] * zoom),
            "frame scales: {sel:?}"
        );
        // The typing badge still sits above the frame top-left after the zoom.
        assert!(
            typing[1] < sel[1] && near(typing[0], sel[0]),
            "typing follows the frame: {typing:?} vs {sel:?}"
        );

        std::thread::sleep(std::time::Duration::from_millis(200));
        rt.frame(0.02);
        assert!(!rt.state.camera.is_zoom_settling());
        assert!(rt.stats.commits > commits, "the settle commits");
        let sel = rect_of(&rt, "peer-sel-guest1-a");
        assert!(
            near(sel[2], 160.0 * zoom + 8.0) && near(sel[3], 100.0 * zoom + 8.0),
            "settled frame: {sel:?}"
        );
        let arrow = rect_of(&rt, "peer-cursor-arrow-guest1");
        assert!(
            near(arrow[2], arrow0[2]) && near(arrow[3], arrow0[3]),
            "settled cursor size: {arrow:?}"
        );
    }

    #[test]
    fn pan_zoom_and_rigid_frames_with_peer_presence_leave_no_stale_view_warnings() {
        let mut s = presence_state(peer("guest1", Some([700.0, 240.0]), vec!["a".into()], true));
        s.collab.my_peer_id = "host".into();
        s.selected = vec!["a".into()];
        let mut rt = editor_rt(s);
        quiet(&mut rt);
        let commits = rt.stats.commits;
        rt.wheel_event(WheelEvent::new(-12.0, -8.0).at(600.0, 400.0));
        rt.frame(1.0 / 120.0);
        assert_eq!(
            rt.stats.commits > commits,
            cfg!(debug_assertions),
            "only debug builds commit for Rune’s live-only self-check"
        );
        assert!(
            rt.live_only_warnings().is_empty(),
            "{:?}",
            rt.live_only_warnings()
        );

        settle(&mut rt);
        quiet(&mut rt);
        rt.update(|s, _| s.selected.clear());
        settle(&mut rt);
        quiet(&mut rt);
        let mods = Mods {
            ctrl: true,
            ..Default::default()
        };
        let commits = rt.stats.commits;
        rt.wheel_event(WheelEvent::new(0.0, -20.0).at(600.0, 400.0).mods(mods));
        rt.frame(1.0 / 120.0);
        assert_eq!(
            rt.stats.commits > commits,
            cfg!(debug_assertions),
            "only debug builds commit for Rune’s live-only self-check"
        );
        assert!(
            rt.live_only_warnings().is_empty(),
            "{:?}",
            rt.live_only_warnings()
        );

        settle(&mut rt);
        std::thread::sleep(std::time::Duration::from_millis(200));
        rt.frame(0.02);
        settle(&mut rt);
        rt.update(|s, _| s.selected = vec!["a".into()]);
        settle(&mut rt);
        quiet(&mut rt);
        rt.pointer_down(380.0, 350.0);
        settle(&mut rt);
        let sel0 = rect_of(&rt, "peer-sel-guest1-a");
        let arrow0 = rect_of(&rt, "peer-cursor-arrow-guest1");
        quiet(&mut rt);
        let commits = rt.stats.commits;
        rt.pointer_move(423.0, 350.0);
        rt.frame(1.0 / 120.0);
        assert_eq!(
            rt.stats.commits > commits,
            cfg!(debug_assertions),
            "only debug builds commit for Rune’s live-only self-check"
        );
        assert!(
            rt.live_only_warnings().is_empty(),
            "{:?}",
            rt.live_only_warnings()
        );
        let sel = rect_of(&rt, "peer-sel-guest1-a");
        assert!(
            near(sel[0], sel0[0] + 43.0),
            "peer frame rides the drag: {sel:?} vs {sel0:?}"
        );
        let arrow = rect_of(&rt, "peer-cursor-arrow-guest1");
        assert!(
            near2([arrow[0], arrow[1]], [arrow0[0], arrow0[1]]),
            "stationary cursor: {arrow:?}"
        );
        rt.pointer_up(423.0, 350.0);
        settle(&mut rt);
    }

    #[test]
    fn peer_presence_does_not_block_live_camera_but_remote_ai_claims_do() {
        let mut s = presence_state(peer(
            "guest1",
            Some([700.0, 240.0]),
            vec!["a".into()],
            false,
        ));
        s.collab.my_peer_id = "host".into();
        let mut rt = editor_rt(s);
        settle(&mut rt);
        assert!(
            rt.state.can_live_only_pan(),
            "peer presence must not block a live pan"
        );
        assert!(
            rt.state.can_live_only_zoom(),
            "peer presence must not block a live zoom"
        );
        rt.update(|s, _| s.selected = vec!["a".into()]);
        settle(&mut rt);
        assert!(rt.state.can_live_only_pan());
        assert!(
            !rt.state.can_live_only_zoom(),
            "the local selection still blocks zoom"
        );
        rt.update(|s, _| {
            s.selected.clear();
            s.collab.room_jobs.push(crate::collab::RoomAiJob {
                job_id: "ai_guest1_1".into(),
                peer_id: "guest1".into(),
                peer_name: "Ana".into(),
                color_index: 1,
                mode: crate::ai::Mode::Draw,
                label: "Draw box".into(),
                area: crate::claims::Area::Region([80.0, 80.0, 340.0, 300.0]),
                status: crate::collab::RemoteJobStatus::Running,
                started_unix_ms: crate::collab::unix_now_ms(),
                preview_elements: Vec::new(),
                preview_removed: Vec::new(),
                merge: false,
            });
        });
        settle(&mut rt);
        assert!(rt.state.collab.has_screen_overlays());
        assert!(
            !rt.state.can_live_only_pan(),
            "a remote AI claim still blocks"
        );
        assert!(
            !rt.state.can_live_only_zoom(),
            "a remote AI claim still blocks"
        );
    }
}
