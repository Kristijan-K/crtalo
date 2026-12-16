// Regression tests for the Live Share traffic track: changed-only presence with a
// trailing throttled send, cursor clearing on canvas leave, fresh presence on reconnect,
// and missing-asset discovery gated on reference/folder changes with bounded backoff.
use super::{CollabRole, PresenceDecision, SentPresence, asset_retry_delay, presence_decision};
use crate::app::AppState;
use crate::app::tests::{rt_for, state};
use crate::assets::Assets;
use crate::collab::client::{ClientEvent, GuestSession};
use crate::collab::{AccessMode, CommittedOp, LinkTransport, SyncDelta};
use crate::scene::{Element, ImageData};
use std::time::{Duration, Instant};

fn guest_state() -> AppState {
    let mut s = state();
    s.collab.role = Some(CollabRole::Guest(GuestSession::detached()));
    s.collab.my_peer_id = "me".into();
    s
}

fn png_bytes(side: u32) -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(side, side)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

/// Store an image, then delete it everywhere it may live, so the drawing references a
/// genuinely missing asset. Returns the asset name.
fn missing_asset_name(s: &AppState, side: u32) -> String {
    let added = s.assets.add_bytes(&png_bytes(side)).unwrap();
    for folder in s.assets.folders() {
        let _ = std::fs::remove_file(folder.join(&added.name));
    }
    added.name
}

fn image_element(asset: &str) -> Element {
    let mut e = Element::new("image", 100.0, 100.0);
    e.image = Some(ImageData {
        asset: asset.to_owned(),
        natural: [8.0, 8.0],
        ..Default::default()
    });
    e
}

#[test]
fn presence_decision_sends_only_changes_and_defers_the_latest() {
    let t0 = Instant::now();
    let sent: SentPresence = (Some([1.0, 2.0]), vec!["a".to_owned()], false, t0);
    // Nothing sent yet: always send.
    assert!(matches!(
        presence_decision(None, Some([1.0, 2.0]), &["a".to_owned()], false, t0),
        PresenceDecision::Send
    ));
    // Unchanged: never sent again, however much time passes.
    assert!(matches!(
        presence_decision(
            Some(&sent),
            Some([1.0, 2.0]),
            &["a".to_owned()],
            false,
            t0 + Duration::from_secs(10)
        ),
        PresenceDecision::Unchanged
    ));
    // Changed inside the interval: deferred until the interval elapses (trailing send).
    match presence_decision(
        Some(&sent),
        Some([3.0, 2.0]),
        &["a".to_owned()],
        false,
        t0 + Duration::from_millis(10),
    ) {
        PresenceDecision::Defer(wait) => {
            assert!(wait <= Duration::from_millis(50), "wait {wait:?}");
            assert!(wait > Duration::from_millis(40), "wait {wait:?}");
        }
        _ => panic!("a changed sample inside the interval must defer, not drop"),
    }
    // Changed after the interval (including a leave, cursor None): send now.
    for (cursor, selected, editing) in [
        (Some([3.0, 2.0]), vec!["a".to_owned()], false),
        (Some([1.0, 2.0]), Vec::new(), false),
        (Some([1.0, 2.0]), vec!["a".to_owned()], true),
        (None, vec!["a".to_owned()], false),
    ] {
        assert!(matches!(
            presence_decision(
                Some(&sent),
                cursor,
                &selected,
                editing,
                t0 + Duration::from_millis(61)
            ),
            PresenceDecision::Send
        ));
    }
}

#[test]
fn asset_retry_delay_doubles_and_is_bounded() {
    assert_eq!(asset_retry_delay(0), Duration::from_millis(250));
    assert_eq!(asset_retry_delay(1), Duration::from_millis(250));
    assert_eq!(asset_retry_delay(2), Duration::from_millis(500));
    assert_eq!(asset_retry_delay(3), Duration::from_secs(1));
    let mut previous = Duration::ZERO;
    for attempts in 1..40 {
        let delay = asset_retry_delay(attempts);
        assert!(delay >= previous, "attempts {attempts}");
        assert!(delay <= Duration::from_secs(30), "attempts {attempts}");
        previous = delay;
    }
    assert_eq!(asset_retry_delay(39), Duration::from_secs(30));
}

#[test]
fn a_throttled_presence_sample_is_kept_and_sent_when_the_interval_elapses() {
    let mut rt = rt_for(guest_state());
    rt.state.cursor = Some([500.0, 350.0]);
    rt.update(|s, tx| s.collab_tick_presence(tx));
    let first = rt
        .state
        .collab
        .last_presence
        .clone()
        .expect("first sample sent");
    assert!(rt.state.collab.pending_presence.is_none());

    // Move again at once: throttled, but the latest sample is kept, not dropped.
    rt.state.cursor = Some([520.0, 350.0]);
    let world = rt.state.screen_to_world(520.0, 350.0);
    rt.update(|s, tx| s.collab_tick_presence(tx));
    assert_eq!(rt.state.collab.last_presence, Some(first.clone()));
    assert_eq!(
        rt.state.collab.pending_presence,
        Some((Some(world), Vec::new(), false))
    );

    // An unchanged tick sends nothing and keeps the pending latest sample.
    rt.update(|s, tx| s.collab_tick_presence(tx));
    assert_eq!(rt.state.collab.last_presence, Some(first));
    assert!(rt.state.collab.pending_presence.is_some());

    // Once the interval has elapsed the kept latest position goes out.
    rt.state.cursor = Some([540.0, 350.0]);
    let world = rt.state.screen_to_world(540.0, 350.0);
    if let Some((_, _, _, at)) = &mut rt.state.collab.last_presence {
        *at = Instant::now() - Duration::from_millis(61);
    }
    rt.update(|s, tx| s.collab_tick_presence(tx));
    assert!(rt.state.collab.pending_presence.is_none());
    assert_eq!(
        rt.state.collab.last_presence.as_ref().map(|s| s.0),
        Some(Some(world))
    );
}

#[test]
fn presence_is_fresh_on_reconnect_even_when_unchanged() {
    let mut rt = rt_for(guest_state());
    let doc = rt.state.store.document.clone();
    rt.state.collab.confirmed_doc = Some(doc.clone());
    rt.state.cursor = Some([500.0, 350.0]);
    rt.update(|s, tx| s.collab_tick_presence(tx));
    assert!(rt.state.collab.last_presence.is_some());

    // The connection drops and comes back with the same drawing and the pointer unmoved:
    // the sample sent on the dead connection must not suppress a fresh one.
    rt.update(|s, tx| {
        s.handle_guest_event(
            ClientEvent::Connected {
                peer_id: "me".into(),
                color_index: 1,
                seq: 0,
                access: AccessMode::ReadWrite,
                read_only_reason: None,
                snapshot: Some(doc.clone()),
                catchup: Vec::new(),
                peers: Vec::new(),
                jobs: Vec::new(),
                transport: LinkTransport::DirectP2p,
            },
            tx,
            &mut Vec::new(),
        );
    });
    assert!(
        rt.state.collab.last_presence.is_none(),
        "reconnect forgets the sent sample"
    );
    assert!(rt.state.collab.pending_presence.is_none());
    rt.update(|s, tx| s.collab_tick_presence(tx));
    let world = rt.state.screen_to_world(500.0, 350.0);
    assert_eq!(
        rt.state.collab.last_presence.as_ref().map(|s| s.0),
        Some(Some(world)),
        "the unchanged cursor is sent again on the new connection"
    );
}

#[test]
fn leaving_the_canvas_clears_the_cursor_and_its_presence() {
    let mut rt = rt_for(guest_state());
    rt.pointer_move(500.0, 350.0);
    rt.frame(0.016);
    assert_eq!(rt.state.cursor, Some([500.0, 350.0]));
    rt.update(|s, tx| s.collab_tick_presence(tx));
    assert_eq!(
        rt.state.collab.last_presence.as_ref().map(|s| s.0),
        Some(Some(rt.state.screen_to_world(500.0, 350.0)))
    );

    rt.pointer_leave();
    rt.frame(0.016);
    rt.frame(0.016);
    assert_eq!(
        rt.state.cursor, None,
        "pointer leave clears the tracked cursor"
    );

    if let Some((_, _, _, at)) = &mut rt.state.collab.last_presence {
        *at = Instant::now() - Duration::from_millis(61);
    }
    rt.update(|s, tx| s.collab_tick_presence(tx));
    assert_eq!(
        rt.state.collab.last_presence.as_ref().map(|s| s.0),
        Some(None),
        "peers are told the cursor left"
    );
}

#[test]
fn missing_assets_are_not_rescanned_per_poll_and_retry_with_backoff() {
    let mut s = guest_state();
    let name = missing_asset_name(&s, 71);
    let mut next = s.store.document.clone();
    next.elements.push(image_element(&name));
    s.commit_without_save(next);

    s.collab_request_missing_assets();
    assert_eq!(s.collab.asset_missing, vec![name.clone()]);
    let retry = s.collab.asset_retries[&name];
    assert_eq!(retry.attempts, 1);
    assert!(
        retry.next_at > Instant::now(),
        "first retry is backed off, not immediate"
    );
    let wait = s.collab_asset_retry_wait().expect("a retry wake is owed");
    assert!(wait <= Duration::from_millis(250), "wait {wait:?}");

    // The asset arrives locally (a download landed) with no document or folder change:
    // the next polls must not rescan the folders, so it stays listed until the retry.
    let arrived = s.assets.add_bytes(&png_bytes(71)).unwrap();
    assert_eq!(arrived.name, name);
    s.collab_request_missing_assets();
    s.collab_request_missing_assets();
    assert_eq!(
        s.collab.asset_missing,
        vec![name.clone()],
        "no per-poll rescan"
    );
    assert_eq!(
        s.collab.asset_retries[&name].attempts, 1,
        "no refetch before the retry"
    );

    // At the retry the scan notices the arrival and stops fetching.
    s.collab.asset_retries.get_mut(&name).unwrap().next_at =
        Instant::now() - Duration::from_secs(1);
    s.collab_request_missing_assets();
    assert!(s.collab.asset_missing.is_empty());
    assert!(s.collab.asset_retries.is_empty());
    assert!(s.collab_asset_retry_wait().is_none());
}

#[test]
fn missing_assets_are_discovered_on_reference_and_folder_changes() {
    let mut s = guest_state();
    s.collab_request_missing_assets();
    assert!(s.collab.asset_missing.is_empty());

    // A new reference (here via a commit) is discovered promptly, in the same check.
    let name = missing_asset_name(&s, 72);
    let mut next = s.store.document.clone();
    next.elements.push(image_element(&name));
    s.commit_without_save(next);
    s.collab_request_missing_assets();
    assert_eq!(s.collab.asset_missing, vec![name.clone()]);
    assert_eq!(s.collab.asset_retries[&name].attempts, 1);

    // Exhaust the backoff, then point the window at another folder: prompt retry there.
    {
        let retry = s.collab.asset_retries.get_mut(&name).unwrap();
        retry.attempts = 9;
        retry.next_at = Instant::now() + Duration::from_secs(30);
    }
    let dir = std::env::temp_dir().join(format!(
        "crtalo-traffic-folder-{}",
        uuid::Uuid::new_v4().simple()
    ));
    s.assets = Assets::for_document(&dir.join("other.json"), false).with_waker_of(&s.assets);
    s.collab_request_missing_assets();
    assert_eq!(s.collab.asset_missing, vec![name.clone()]);
    assert_eq!(
        s.collab.asset_retries[&name].attempts, 1,
        "a folder change resets the backoff and retries promptly"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_deferred_op_discovers_its_missing_asset_in_the_same_poll() {
    let mut rt = rt_for(guest_state());
    let name = missing_asset_name(&rt.state, 73);
    let mut with_image = rt.state.store.document.clone();
    with_image.elements.push(image_element(&name));
    // The room confirmed the picture; this window still shows the drawing without it, and
    // the op waits in the deferred queue behind a gesture.
    rt.state.collab.confirmed_doc = Some(with_image.clone());
    let delta = SyncDelta::between(&rt.state.store.document, &with_image);
    rt.state.collab.deferred_ops.push(CommittedOp {
        seq: 1,
        op_id: "remote-picture".into(),
        author_id: "peer-two".into(),
        delta,
    });
    assert!(
        rt.state
            .store
            .document
            .elements
            .iter()
            .all(|e| e.image.as_ref().map(|i| i.asset.as_str()) != Some(name.as_str()))
    );

    // One poll flushes the deferred op and, in its sender section, discovers the asset.
    rt.update(|s, tx| {
        s.collab_poll(tx);
    });
    assert!(
        rt.state
            .store
            .document
            .elements
            .iter()
            .any(|e| e.image.as_ref().is_some_and(|i| i.asset == name))
    );
    assert_eq!(rt.state.collab.asset_missing, vec![name]);
}
