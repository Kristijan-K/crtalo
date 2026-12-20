//! The Crtalo service's persistent rooms (design: docs/next/persistent-share-links.md, section 6).
//!
//! One iroh endpoint, keyed by the service's `endpoint.key`, serves every active link. A guest's
//! `Hello` names its link; the link's record is read from disk for every Hello, so a pause or a
//! revocation written while the service was down still applies. A room is loaded by its first
//! participant, holds the drawing under a `Headless` writer lease, saves when it changes, and is
//! unloaded two minutes after its last participant left.
use super::host::HostEvent;
use super::links::{LinkRecord, LinkState, LinkStatus, LinkStore, secrets_match, valid_id};
use super::protocol::{
    ControlMsg, MAX_CONTROL_BYTES, STREAM_CONTROL, connection_transport, read_json, write_json,
};
use super::room::HostRoom;
use super::serve::{self, Admission, AssetGate, RoomIo};
use super::{
    ALPN, AccessMode, LINK_PAUSED, LinkTransport, OWNER_EDITING_OFFLINE, PROTOCOL_VERSION,
    unix_now_ms,
};
use crate::ai::SharedWake;
use crate::file_lease::{Holder, Lease, Refusal, Registry};
use crate::persistence::{self as drawings, Event as SaveEvent, Persistence};
use iroh::endpoint::Connection;
use iroh::{Endpoint, EndpointId, endpoint::presets};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock, mpsc};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

/// The reason a wrong, unknown or malformed link gets. It says nothing about which links exist.
pub const REASON_UNKNOWN_SECRET: &str = "Invalid share link secret";
pub const REASON_DRAWING: &str = "The shared drawing is not available";
pub const REASON_FULL: &str = "Room is full";
pub const REASON_EXPIRED: &str = "Link expired";
pub const REASON_REVOKED: &str = "Link revoked";
pub const REASON_ROTATED: &str = "Link rotated";

const HEARTBEAT: Duration = Duration::from_secs(10);
const FAILURES_PER_MINUTE: u32 = 5;
const FAILURE_BLOCK: Duration = Duration::from_secs(10 * 60);
const MAX_WEB_ATTEMPTS: usize = 4096;

/// When a room is loaded, saved and unloaded. Tests shorten these; the service uses the defaults.
#[derive(Clone, Copy, Debug)]
pub struct Timing {
    /// How long a room stays loaded after its last participant left.
    pub unload_after: Duration,
    /// How often a room checks for changes to save and for expiry.
    pub tick: Duration,
    /// How often the service reads the link records again (see `ServiceHost::start`).
    pub records_recheck: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            unload_after: Duration::from_secs(120),
            tick: Duration::from_secs(1),
            records_recheck: Duration::from_secs(15),
        }
    }
}

/// Refused handshakes per remote endpoint: five in a minute, then refused for ten minutes.
#[derive(Default)]
pub struct FailureLog {
    entries: HashMap<EndpointId, Strikes>,
    last_prune: Option<Instant>,
}

#[derive(Clone, Copy)]
struct Strikes {
    window_start: Instant,
    count: u32,
    blocked_until: Option<Instant>,
}

impl FailureLog {
    /// Whether this remote is refused without a reply right now.
    pub fn blocked(&mut self, remote: EndpointId, now: Instant) -> bool {
        let until = self.entries.get(&remote).and_then(|s| s.blocked_until);
        match until {
            Some(until) if now < until => true,
            Some(_) => {
                self.entries.remove(&remote);
                false
            }
            None => false,
        }
    }

    /// Forgets remotes whose refusal has lifted and whose failures are older than their window. Runs
    /// at most once a minute, so the map stays the size of the recent failures.
    fn prune(&mut self, now: Instant) {
        self.last_prune = Some(now);
        self.entries.retain(|_, strikes| {
            strikes.blocked_until.is_some_and(|until| now < until)
                || now.duration_since(strikes.window_start) <= Duration::from_secs(60)
        });
    }

    /// Counts one failed handshake from `remote`.
    pub fn failed(&mut self, remote: EndpointId, now: Instant) {
        if self
            .last_prune
            .is_none_or(|at| now.duration_since(at) >= Duration::from_secs(60))
        {
            self.prune(now);
        }
        let entry = self.entries.entry(remote).or_insert(Strikes {
            window_start: now,
            count: 0,
            blocked_until: None,
        });
        if now.duration_since(entry.window_start) > Duration::from_secs(60) {
            entry.window_start = now;
            entry.count = 0;
        }
        entry.count += 1;
        if entry.count >= FAILURES_PER_MINUTE {
            entry.blocked_until = Some(now + FAILURE_BLOCK);
        }
    }
}

/// A drawing that persistent guests are connected to, loaded and saved by one task.
pub struct LiveRoom {
    pub link: String,
    pub io: RoomIo,
    /// Identifies this loading of the room. A browser `Welcome` carries it, and a reconnect
    /// that lands on a different loading (the room unloaded and reloaded) must take a fresh
    /// snapshot rather than trusting what it held.
    pub instance: String,
    /// Connected browser guests (peer ids), so the owner list can label them `web` without
    /// putting a web transport on the native wire format.
    pub web_peers: Mutex<HashSet<String>>,
    expires_unix_ms: AtomicU64,
    /// Set once the room has decided to end or unload. Nobody new joins a closing room. Shared with
    /// the room's `RoomIo`, which checks it when a guest is registered.
    closing: Arc<AtomicBool>,
    /// Admitted guests and owners, counting a guest from its admission until it leaves.
    claims: AtomicUsize,
    stop: Notify,
}

impl LiveRoom {
    pub fn expires_unix_ms(&self) -> u64 {
        self.expires_unix_ms.load(Ordering::SeqCst)
    }

    /// Ends every connection with `reason` and wakes the room task to save and unload.
    fn end(&self, reason: &str) {
        if let Ok(mut map) = self.io.peers.lock() {
            for tx in map.values() {
                let _ = tx.send(ControlMsg::SessionEnded {
                    reason: reason.into(),
                });
            }
            // Dropping the senders closes each connection after its last message.
            map.clear();
        }
        self.stop.notify_one();
    }

    /// The connected participants other than the host placeholder, for the Live connections list.
    pub fn participants(&self) -> Vec<ParticipantView> {
        let connected: HashSet<String> = self
            .io
            .peers
            .lock()
            .map(|map| map.keys().cloned().collect())
            .unwrap_or_default();
        let web: HashSet<String> = self
            .web_peers
            .lock()
            .map(|set| set.clone())
            .unwrap_or_default();
        self.io
            .room
            .lock()
            .map(|room| {
                room.peers
                    .iter()
                    .filter(|p| !p.is_host && connected.contains(&p.id))
                    .map(|p| ParticipantView {
                        id: p.id.clone(),
                        name: p.name.clone(),
                        transport: p.transport,
                        owner: room.owners.contains(&p.id),
                        web: web.contains(&p.id),
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// One connected participant, as the owner's list shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParticipantView {
    pub id: String,
    pub name: String,
    pub transport: LinkTransport,
    pub owner: bool,
    /// A browser guest (`/v1/live`), as opposed to a native QUIC guest.
    pub web: bool,
}

/// A link's record with what the service knows about it now.
#[derive(Clone, Debug)]
pub struct LinkView {
    pub record: LinkRecord,
    pub status: LinkStatus,
    pub participants: Vec<ParticipantView>,
    /// The browser listener's loopback address when bound (`127.0.0.1:<port>`), for the
    /// owner API and a tunnel provider. Never the web secret or URL.
    pub web_listener: Option<String>,
    /// Browser publishing state for this record: `off`, `loopback`, `starting`, `ready`
    /// or `unavailable` (see `web_status_for`).
    pub web_status: String,
    /// The tunnel origin when published and ready (`https://<route>.<host>`), else None.
    pub web_origin: Option<String>,
}

/// The guest's `Hello`, as the admission rules read it.
pub struct Hello {
    pub protocol_ver: u32,
    pub peer_id: String,
    pub name: String,
    pub known_features: Vec<String>,
    pub last_seq: Option<u64>,
    pub link: Option<String>,
    pub owner_proof: Option<[u8; 32]>,
    pub secret32: Option<[u8; 32]>,
}

/// A guest's place in a loaded room. Dropping it frees the place.
pub(crate) struct Seat {
    live: Arc<LiveRoom>,
}

impl Seat {
    pub(crate) fn live(&self) -> Arc<LiveRoom> {
        Arc::clone(&self.live)
    }
}

/// The persisted policy behind a service room's `RoomIo`: the owner's window `SetAccess`
/// goes through `ServiceHost::set_access` — the owner API's path — so the store write
/// (epoch bump / credential rotation) always precedes the room change, and a persistence
/// error leaves the room untouched (fail closed).
struct PersistentRoomPolicy {
    host: Arc<ServiceHost>,
    link: String,
}

impl super::serve::RoomPolicy for PersistentRoomPolicy {
    fn set_access(&self, access: AccessMode) -> Result<(), String> {
        self.host.set_access(&self.link, access).map(|_| ())
    }
}

impl Drop for Seat {
    fn drop(&mut self) {
        self.live.claims.fetch_sub(1, Ordering::SeqCst);
    }
}

#[derive(Default)]
struct Inner {
    rooms: HashMap<String, Arc<LiveRoom>>,
    endpoint: Option<Endpoint>,
    accept: Option<tokio::task::JoinHandle<()>>,
    failures: FailureLog,
    /// The task of each loaded room, so `stop` can wait for them to save and release.
    tasks: Vec<tokio::task::JoinHandle<()>>,
    /// The dedicated browser listener (loopback), bound while any link allows browser
    /// access; see `web.rs`.
    web_task: Option<tokio::task::JoinHandle<()>>,
    web_addr: Option<std::net::SocketAddr>,
    /// Failed browser handshakes per `(link, remote)`, for the shared rate limit in `web.rs`.
    web_attempts: HashMap<(String, String), WebStrikes>,
    /// The running tunnel attachment (milestone C), when a provider is configured and at
    /// least one serving link opted in to publishing.
    provider_session: Option<Arc<dyn super::web_provider::ProviderSession>>,
    /// The last provider start failed; reported as `unavailable` and retried on the next
    /// refresh (the records recheck), with native sharing unaffected throughout.
    provider_failed: bool,
    /// The owner tore the provider profile down; no attachment starts again until a link
    /// is explicitly (re)published, so a new profile's different origin is never silent.
    provider_torn_down: bool,
}

#[derive(Clone, Copy)]
struct WebStrikes {
    window_start: Instant,
    count: u32,
    blocked_until: Option<Instant>,
}

/// The service's side of persistent links. Create one with `ServiceHost::new` inside the service's
/// runtime and call `start`.
pub struct ServiceHost {
    store: LinkStore,
    registry: Registry,
    timing: Timing,
    waker: SharedWake,
    inner: Mutex<Inner>,
    /// Serializes binding and closing the endpoint.
    bind: tokio::sync::Mutex<()>,
    /// Connections being handled right now. Closing the endpoint waits for them to finish, so a
    /// guest being removed still receives why.
    connections: Arc<AtomicUsize>,
    /// How the browser listener is configured (static folder, allowed public origin, bind).
    /// Defaults to loopback-only with no static build; the service sets it from its options.
    web_config: RwLock<super::web::WebConfig>,
    /// The tunnel provider, when configured (milestone C). Built from the web config unless
    /// a test injected one.
    provider: RwLock<Option<Arc<dyn super::web_provider::TunnelProvider>>>,
    provider_injected: AtomicBool,
}

/// Counts one connection being handled, from its arrival until it is finished.
struct ConnectionGuard(Arc<AtomicUsize>);

impl ConnectionGuard {
    fn new(count: &Arc<AtomicUsize>) -> Self {
        count.fetch_add(1, Ordering::SeqCst);
        Self(Arc::clone(count))
    }
}

impl Drop for ConnectionGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The home relay of an endpoint address, the hint a ticket carries. None when no relay is known.
pub fn relay_hint(addr: Option<&iroh::EndpointAddr>) -> Option<iroh::RelayUrl> {
    addr.and_then(|addr| addr.relay_urls().next().cloned())
}

/// Whether a link is served by the endpoint: active and not yet expired.
fn serving(record: &LinkRecord, now_ms: u64) -> bool {
    record.state == LinkState::Active && now_ms < record.expires_unix_ms
}

/// Whether the configured static folder is a browser build a tunnel may expose.
/// Without one the tunnel would publish only 404s, so publishing stays unavailable
/// (and unprovisioned) until a build is in place; loopback serving is unaffected.
fn browser_build_available(config: &super::web::WebConfig) -> bool {
    config
        .static_dir
        .as_deref()
        .is_some_and(super::web::is_build_dir)
}

/// The word the API and the join log use for a connection's route.
pub fn transport_name(transport: LinkTransport) -> &'static str {
    match transport {
        LinkTransport::DirectP2p => "direct",
        LinkTransport::Relayed => "relayed",
        LinkTransport::Connecting => "connecting",
    }
}

/// The word the API uses for who may edit.
pub fn access_name(access: AccessMode) -> &'static str {
    match access {
        AccessMode::ReadWrite => "can_edit",
        AccessMode::ReadOnly => "view_only",
    }
}

/// Reads the API's word for access: `can_edit` or `view_only`.
pub fn parse_access(text: &str) -> Result<AccessMode, String> {
    match text {
        "can_edit" => Ok(AccessMode::ReadWrite),
        "view_only" => Ok(AccessMode::ReadOnly),
        other => Err(format!(
            "access must be can_edit or view_only, not {other:?}"
        )),
    }
}

impl ServiceHost {
    pub fn new(store: LinkStore, registry: Registry, waker: SharedWake) -> Arc<Self> {
        Self::with_timing(store, registry, waker, Timing::default())
    }

    pub fn with_timing(
        store: LinkStore,
        registry: Registry,
        waker: SharedWake,
        timing: Timing,
    ) -> Arc<Self> {
        Arc::new(Self {
            store,
            registry,
            timing,
            waker,
            inner: Mutex::new(Inner::default()),
            bind: tokio::sync::Mutex::new(()),
            connections: Arc::default(),
            web_config: RwLock::new(super::web::WebConfig::default()),
            provider: RwLock::new(None),
            provider_injected: AtomicBool::new(false),
        })
    }

    pub fn store(&self) -> &LinkStore {
        &self.store
    }

    /// Starts serving: purges links that expired more than thirty days ago (now, and daily), and
    /// binds the endpoint if any link is active.
    pub async fn start(self: &Arc<Self>) -> Result<(), String> {
        let host = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                if let Err(e) = host.store.purge_expired(unix_now_ms()) {
                    eprintln!("Crtalo service: cannot purge expired share links: {e}");
                }
                tokio::time::sleep(Duration::from_secs(24 * 60 * 60)).await;
            }
        });
        // Records can change without the API: the window and `crtalo share` write them directly when
        // they cannot reach the service, and a resumed or created link must then come online. Read
        // the records again now and then, so the endpoint binds (or closes) without a restart.
        let host = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(host.timing.records_recheck).await;
                if let Err(e) = host.refresh().await {
                    eprintln!("Crtalo service: cannot read the share links: {e}");
                }
            }
        });
        self.refresh().await
    }

    /// Binds the endpoint while a link is active, and closes it when none is.
    pub async fn refresh(self: &Arc<Self>) -> Result<(), String> {
        let _guard = self.bind.lock().await;
        let now = unix_now_ms();
        let want = self
            .store
            .list()?
            .links
            .iter()
            .any(|record| serving(record, now));
        let have = self
            .inner
            .lock()
            .map(|inner| inner.endpoint.is_some())
            .unwrap_or(false);
        if want && !have {
            let key = self.store.endpoint_key()?;
            let endpoint = Endpoint::builder(presets::N0)
                .secret_key(key)
                .alpns(vec![ALPN.to_vec()])
                .bind()
                .await
                .map_err(|e| format!("Cannot bind the share endpoint: {e}"))?;
            let accept = tokio::spawn(accept_loop(Arc::clone(self), endpoint.clone()));
            if let Ok(mut inner) = self.inner.lock() {
                inner.endpoint = Some(endpoint);
                inner.accept = Some(accept);
            }
        } else if !want && have {
            // Let the connections that are ending send their last messages before the endpoint closes.
            let deadline = Instant::now() + Duration::from_secs(2);
            while self.connections.load(Ordering::SeqCst) > 0 && Instant::now() < deadline {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            let (endpoint, accept) = self
                .inner
                .lock()
                .map(|mut inner| (inner.endpoint.take(), inner.accept.take()))
                .unwrap_or((None, None));
            if let Some(accept) = accept {
                accept.abort();
            }
            if let Some(endpoint) = endpoint {
                endpoint.close().await;
            }
        }
        self.refresh_web_listener(now).await
    }

    /// Binds the dedicated browser listener (loopback) while any serving link allows browser
    /// access, and closes it when none does. A provider tunnel attaches to this loopback port;
    /// see `web.rs` for the interface it must present.
    async fn refresh_web_listener(self: &Arc<Self>, now: u64) -> Result<(), String> {
        let links = self.store.list()?.links;
        let want_web = links
            .iter()
            .any(|record| serving(record, now) && record.web_enabled());
        let want_tunnel = links
            .iter()
            .any(|record| serving(record, now) && record.web_enabled() && record.web_tunnel);
        let have_web = self
            .inner
            .lock()
            .map(|inner| inner.web_task.is_some())
            .unwrap_or(false);
        if want_web && !have_web {
            let config = self
                .web_config
                .read()
                .map(|config| config.clone())
                .unwrap_or_default();
            let (addr, task) = super::web::start_web_listener(Arc::clone(self), &config).await?;
            if let Ok(mut inner) = self.inner.lock() {
                inner.web_addr = Some(addr);
                inner.web_task = Some(task);
            }
            eprintln!("Crtalo service: browser access listening on http://{addr}/");
        }
        // The tunnel attachment, in the only safe order: the listener it points at exists
        // first; on the way down the attachment detaches before the port is released.
        let existing_session = self
            .inner
            .lock()
            .ok()
            .and_then(|inner| inner.provider_session.clone());
        let session_stopped = existing_session
            .as_ref()
            .is_some_and(|session| session.state_label() == "unavailable");
        if session_stopped {
            self.stop_provider_session().await;
        }
        let have_session = existing_session.is_some() && !session_stopped;
        let torn_down = self
            .inner
            .lock()
            .map(|inner| inner.provider_torn_down)
            .unwrap_or(false);
        if want_tunnel
            && !have_session
            && !torn_down
            && !browser_build_available(&self.web_config())
        {
            // No browser build to serve: publishing would expose only 404s, so nothing
            // is provisioned or attached. Reported once (until it clears) as
            // `unavailable`; the loopback listener and native links carry on, and a
            // later refresh with a build in place attaches then.
            let already_failed = self
                .inner
                .lock()
                .map(|inner| inner.provider_failed)
                .unwrap_or(false);
            if !already_failed {
                if let Ok(mut inner) = self.inner.lock() {
                    inner.provider_failed = true;
                }
                eprintln!(
                    "Crtalo service: browser tunnel unavailable: no browser build found, so the web link is not published"
                );
            }
        } else if want_tunnel && !have_session && !torn_down {
            if let (Some(provider), Some(addr)) = (self.provider(), self.web_addr()) {
                match provider.start(addr).await {
                    Ok(session) => {
                        if let Ok(mut inner) = self.inner.lock() {
                            inner.provider_session = Some(session);
                            inner.provider_failed = false;
                        }
                    }
                    Err(e) => {
                        // Reported, never fatal: native sharing and the loopback listener
                        // carry on, and the next refresh retries the attach.
                        if let Ok(mut inner) = self.inner.lock() {
                            inner.provider_failed = true;
                        }
                        eprintln!("Crtalo service: browser tunnel unavailable: {e}");
                    }
                }
            }
        } else if !want_tunnel {
            if let Ok(mut inner) = self.inner.lock() {
                inner.provider_failed = false;
            }
            if have_session {
                self.stop_provider_session().await;
            }
        }
        if !want_web && have_web {
            let task = self
                .inner
                .lock()
                .map(|mut inner| {
                    inner.web_addr = None;
                    inner.web_task.take()
                })
                .unwrap_or(None);
            if let Some(task) = task {
                task.abort();
            }
        }
        Ok(())
    }

    /// The configured tunnel provider, if any.
    fn provider(&self) -> Option<Arc<dyn super::web_provider::TunnelProvider>> {
        self.provider.read().ok().and_then(|slot| slot.clone())
    }

    /// Injects a provider (tests: the fake). Wins over the config-built provider.
    #[cfg(test)]
    pub(crate) fn set_provider_for_test(
        &self,
        provider: Arc<dyn super::web_provider::TunnelProvider>,
    ) {
        self.provider_injected.store(true, Ordering::SeqCst);
        if let Ok(mut slot) = self.provider.write() {
            *slot = Some(provider);
        }
    }

    /// Detaches the running tunnel attachment, if any. Logs, never fails the caller.
    async fn stop_provider_session(self: &Arc<Self>) {
        let session = self
            .inner
            .lock()
            .ok()
            .and_then(|mut inner| inner.provider_session.take());
        if let Some(session) = session
            && let Err(e) = session.shutdown().await
        {
            eprintln!("Crtalo service: browser tunnel did not detach cleanly: {e}");
        }
    }

    /// This record's browser publishing status and (when ready) its tunnel origin.
    fn web_status_for(&self, record: &LinkRecord, now: u64) -> (String, Option<String>) {
        if !record.web_enabled() || !serving(record, now) {
            return ("off".into(), None);
        }
        if !record.web_tunnel {
            return ("loopback".into(), None);
        }
        let (session, failed, torn_down) = self
            .inner
            .lock()
            .map(|inner| {
                (
                    inner.provider_session.clone(),
                    inner.provider_failed,
                    inner.provider_torn_down,
                )
            })
            .unwrap_or((None, false, false));
        match session {
            Some(session) => {
                let state = session.state_label();
                if state == "unavailable" {
                    ("unavailable".into(), None)
                } else {
                    (state.into(), Some(session.origin()))
                }
            }
            None if torn_down || failed => ("unavailable".into(), None),
            None if self.provider().is_none() => ("unavailable".into(), None),
            None => ("starting".into(), None),
        }
    }

    /// When the tunnel provider cannot attach without owner/service intervention, returns the
    /// reason (`"provider_off"`, `"torn_down"`, or `"build_missing"`). Transient attach errors
    /// return `None`, so callers polling with `wait_ms` still retry them.
    pub(crate) fn tunnel_block_reason(&self) -> Option<&'static str> {
        if self.provider().is_none() {
            return Some("provider_off");
        }
        let torn_down = self
            .inner
            .lock()
            .map(|inner| inner.provider_torn_down)
            .unwrap_or(false);
        if torn_down {
            return Some("torn_down");
        }
        if !browser_build_available(&self.web_config()) {
            return Some("build_missing");
        }
        None
    }

    /// How the browser listener should be configured. Stored, then applied by the next
    /// `refresh` (the periodic recheck picks a folder or origin change up on its own).
    pub async fn set_web_config(
        self: &Arc<Self>,
        config: super::web::WebConfig,
    ) -> Result<(), String> {
        config.validate()?;
        if config.provider == super::web_provider::ProviderKind::OpenTunnel
            && !self.provider_injected.load(Ordering::SeqCst)
        {
            let dir = config
                .provider_dir
                .clone()
                .unwrap_or_else(|| self.store.root().join("opentunnel"));
            crate::persistence::create_private_dir(&dir)?;
            let api = config
                .provider_api
                .as_deref()
                .map(|text| text.parse())
                .transpose()
                .map_err(|_| "the web provider API is not a URL".to_owned())?;
            let provider: Arc<dyn super::web_provider::TunnelProvider> =
                Arc::new(super::web_provider::OpenTunnelProvider::new(dir, api));
            if let Ok(mut slot) = self.provider.write() {
                *slot = Some(provider);
            }
        } else if config.provider == super::web_provider::ProviderKind::Off
            && !self.provider_injected.load(Ordering::SeqCst)
            && let Ok(mut slot) = self.provider.write()
        {
            // Explicitly off (local-only): a provider built by an earlier config
            // must not keep publishing under the new one.
            *slot = None;
        }
        if let Ok(mut slot) = self.web_config.write() {
            *slot = config;
        }
        // Detach the tunnel first (it points at the old listener), then rebind so the new
        // static folder / origin applies at once; refresh re-attaches to the new port.
        self.stop_provider_session().await;
        let task = self
            .inner
            .lock()
            .map(|mut inner| {
                inner.web_addr = None;
                inner.web_task.take()
            })
            .unwrap_or(None);
        if let Some(task) = task {
            task.abort();
        }
        self.refresh().await
    }

    /// The running tunnel attachment's public origin, when published. The browser
    /// listener treats it as the exact allowed public origin (see `web::origin_allowed`).
    pub fn tunnel_origin(&self) -> Option<String> {
        self.inner
            .lock()
            .ok()
            .and_then(|inner| inner.provider_session.clone())
            .filter(|session| session.state_label() != "unavailable")
            .map(|session| session.origin())
    }

    /// The loopback address of the browser listener, when bound.
    pub fn web_addr(&self) -> Option<std::net::SocketAddr> {
        self.inner.lock().ok().and_then(|inner| inner.web_addr)
    }

    /// The configured browser listener setup (folder/origin/bind), for the owner API.
    pub fn web_config(&self) -> super::web::WebConfig {
        self.web_config
            .read()
            .map(|config| config.clone())
            .unwrap_or_default()
    }

    /// Failed browser handshakes per `(link, remote)`: five in a minute blocks the pair for
    /// ten minutes. Returns whether the pair is blocked now.
    pub(crate) fn web_attempt_blocked(&self, key: &(String, String)) -> bool {
        let now = Instant::now();
        let Ok(mut inner) = self.inner.lock() else {
            return true;
        };
        inner.web_attempts.retain(|_, strikes| {
            strikes.blocked_until.is_some_and(|until| now < until)
                || now.duration_since(strikes.window_start) <= Duration::from_secs(60)
        });
        inner
            .web_attempts
            .get(key)
            .and_then(|strikes| strikes.blocked_until)
            .is_some_and(|until| now < until)
    }

    /// Counts one failed browser handshake for `(link, remote)`.
    pub(crate) fn web_attempt_failed(&self, key: &(String, String)) {
        let now = Instant::now();
        let Ok(mut inner) = self.inner.lock() else {
            return;
        };
        if inner.web_attempts.len() >= MAX_WEB_ATTEMPTS && !inner.web_attempts.contains_key(key) {
            // Prune expired entries first so active blocks are not evicted needlessly.
            inner.web_attempts.retain(|_, strikes| {
                strikes.blocked_until.is_some_and(|until| now < until)
                    || now.duration_since(strikes.window_start) <= Duration::from_secs(60)
            });
            // If still at capacity, evict the oldest entry (preferring unblocked entries
            // over active blocks, then earliest window start).
            while inner.web_attempts.len() >= MAX_WEB_ATTEMPTS {
                let oldest = inner
                    .web_attempts
                    .iter()
                    .min_by_key(|(_, strikes)| {
                        let active_block = strikes.blocked_until.is_some_and(|until| now < until);
                        (active_block, strikes.window_start)
                    })
                    .map(|(k, _)| k.clone());
                match oldest {
                    Some(k) => {
                        inner.web_attempts.remove(&k);
                    }
                    None => break,
                }
            }
        }
        let entry = inner.web_attempts.entry(key.clone()).or_insert(WebStrikes {
            window_start: now,
            count: 0,
            blocked_until: None,
        });
        if now.duration_since(entry.window_start) > Duration::from_secs(60) {
            entry.window_start = now;
            entry.count = 0;
        }
        entry.count += 1;
        if entry.count >= 5 {
            entry.blocked_until = Some(now + Duration::from_secs(10 * 60));
        }
    }

    /// The service's endpoint id, the public half of its key. Links name it.
    pub fn endpoint_id(&self) -> Result<EndpointId, String> {
        Ok(self.store.endpoint_key()?.public())
    }

    /// The address the endpoint is reachable at now, when it is bound (tests dial it directly).
    pub fn endpoint_addr(&self) -> Option<iroh::EndpointAddr> {
        self.inner
            .lock()
            .ok()
            .and_then(|inner| inner.endpoint.as_ref().map(Endpoint::addr))
    }

    /// The `crtalo://join/` link for a record (version 2, no IP addresses). It names the endpoint's
    /// home relay when the endpoint is bound and one is known; the link is valid without it.
    pub fn ticket(&self, record: &LinkRecord) -> Result<String, String> {
        self.ticket_with(record, relay_hint(self.endpoint_addr().as_ref()))
    }

    /// The link for a record with `relay` as its hint.
    pub fn ticket_with(
        &self,
        record: &LinkRecord,
        relay: Option<iroh::RelayUrl>,
    ) -> Result<String, String> {
        Ok(record.ticket(self.endpoint_id()?, relay))
    }

    /// Every link with its status and who is connected.
    pub fn views(&self) -> Result<Vec<LinkView>, String> {
        let listing = self.store.list()?;
        let now = unix_now_ms();
        Ok(listing
            .links
            .into_iter()
            .map(|record| {
                let participants = self.live_room(&record.id).map(|l| l.participants());
                let (web_status, web_origin) = self.web_status_for(&record, now);
                LinkView {
                    status: record.status(now),
                    participants: participants.unwrap_or_default(),
                    web_listener: self.web_addr().map(|addr| addr.to_string()),
                    web_status,
                    web_origin,
                    record,
                }
            })
            .collect())
    }

    /// One link with its status and who is connected.
    pub fn view(&self, id: &str) -> Result<LinkView, String> {
        let record = self.store.get(id)?;
        let now = unix_now_ms();
        let participants = self
            .live_room(id)
            .map(|l| l.participants())
            .unwrap_or_default();
        let (web_status, web_origin) = self.web_status_for(&record, now);
        Ok(LinkView {
            status: record.status(now),
            participants,
            web_listener: self.web_addr().map(|addr| addr.to_string()),
            web_status,
            web_origin,
            record,
        })
    }

    /// The links that share `drawing`.
    pub fn views_for_drawing(&self, drawing: &Path) -> Result<Vec<LinkView>, String> {
        let wanted: HashSet<String> = self
            .store
            .by_drawing(drawing)?
            .into_iter()
            .map(|r| r.id)
            .collect();
        Ok(self
            .views()?
            .into_iter()
            .filter(|view| wanted.contains(&view.record.id))
            .collect())
    }

    fn live_room(&self, id: &str) -> Option<Arc<LiveRoom>> {
        self.inner
            .lock()
            .ok()
            .and_then(|inner| inner.rooms.get(id).cloned())
    }

    pub async fn create(
        self: &Arc<Self>,
        drawing: &Path,
        label: &str,
        access: AccessMode,
        lifetime: super::links::Lifetime,
        max_guests: u32,
    ) -> Result<LinkRecord, String> {
        let record =
            self.store
                .create(drawing, label, access, lifetime, max_guests, unix_now_ms())?;
        self.refresh().await?;
        Ok(record)
    }

    pub async fn pause(self: &Arc<Self>, id: &str) -> Result<LinkRecord, String> {
        let record = self.store.set_state(id, LinkState::Paused)?;
        self.end_link(id, LINK_PAUSED);
        self.refresh().await?;
        Ok(record)
    }

    pub async fn resume(self: &Arc<Self>, id: &str) -> Result<LinkRecord, String> {
        let record = self.store.set_state(id, LinkState::Active)?;
        self.refresh().await?;
        Ok(record)
    }

    /// Changes who may edit (native guests). Connected guests hear it at once. Browser
    /// guests are always view-only, so this never affects what they may do.
    pub fn set_access(&self, id: &str, access: AccessMode) -> Result<LinkRecord, String> {
        let record = self.store.set_access(id, access)?;
        if let Some(live) = self.live_room(id) {
            serve::set_room_access(&live.io, access);
        }
        Ok(record)
    }

    /// Turns browser access on for a link (with a fresh web secret) and returns the record
    /// and the full browser URL to copy. Already-connected browser guests are ended, as their
    /// credential has changed. The URL is given out here only; list replies never carry it.
    pub async fn enable_web(self: &Arc<Self>, id: &str) -> Result<(LinkRecord, String), String> {
        let record = self.store.enable_web(id)?;
        if let Some(live) = self.live_room(id) {
            self.end_web_peers(&live, "Browser access was turned off or rotated");
        }
        self.refresh().await?;
        Ok((record.clone(), self.web_url(&record)))
    }

    /// Turns browser access off, ends its guests, and closes the browser listener when no
    /// link allows it any more. Native guests are unaffected.
    pub async fn disable_web(self: &Arc<Self>, id: &str) -> Result<LinkRecord, String> {
        let record = self.store.disable_web(id)?;
        if let Some(live) = self.live_room(id) {
            self.end_web_peers(&live, "Browser access turned off");
        }
        self.refresh().await?;
        Ok(record)
    }

    /// Rotates the browser secret, ends its guests, and returns the record and the new URL.
    pub async fn rotate_web(self: &Arc<Self>, id: &str) -> Result<(LinkRecord, String), String> {
        let record = self.store.rotate_web(id)?;
        if let Some(live) = self.live_room(id) {
            self.end_web_peers(&live, "Browser access was turned off or rotated");
        }
        self.refresh().await?;
        Ok((record.clone(), self.web_url(&record)))
    }

    /// Publishes (or stops publishing) this link's browser address through the tunnel
    /// provider. Explicit owner opt-in per link: nothing is published while this is off,
    /// whatever the service is configured with. Publishing again after a profile teardown
    /// is the owner's signal that a fresh provider profile is acceptable.
    pub async fn set_web_tunnel(
        self: &Arc<Self>,
        id: &str,
        on: bool,
    ) -> Result<LinkRecord, String> {
        let record = self.store.set_web_tunnel(id, on)?;
        if on && let Ok(mut inner) = self.inner.lock() {
            inner.provider_torn_down = false;
        }
        self.refresh().await?;
        Ok(self.store.get(id).unwrap_or(record))
    }

    /// Tears the tunnel profile down: detaches, deletes the tunnel with the provider and
    /// removes the local credentials, then refuses to re-attach until a link is explicitly
    /// republished (a fresh profile means a different origin — never a silent swap).
    /// With the real provider the server delete needs its API reachable; if that fails the
    /// local profile is kept and the error is reported. Native links are unaffected.
    pub async fn teardown_web_profile(self: &Arc<Self>) -> Result<(), String> {
        self.stop_provider_session().await;
        if let Ok(mut inner) = self.inner.lock() {
            inner.provider_torn_down = true;
            inner.provider_failed = false;
        }
        match self.provider() {
            Some(provider) => provider.remove_profile().await,
            None => Err("No tunnel provider is configured".into()),
        }
    }

    /// The browser URL for a record. A tunnel-published link uses the provider origin when
    /// the attachment is ready; before that it stays relative (never another origin).
    /// Otherwise the configured public origin, else this machine's loopback listener.
    pub fn web_url(&self, record: &LinkRecord) -> String {
        let fragment = record.web_fragment().unwrap_or_default();
        if record.web_tunnel {
            let session = self
                .inner
                .lock()
                .ok()
                .and_then(|inner| inner.provider_session.clone())
                .filter(|session| session.state_label() != "unavailable");
            if let Some(session) = session {
                return format!("{}/{fragment}", session.origin());
            }
            return format!("/{fragment}");
        }
        let config = self.web_config();
        if let Some(origin) = &config.allowed_origin {
            format!("{origin}/{fragment}")
        } else if let Some(addr) = self.web_addr() {
            format!("http://{addr}/{fragment}")
        } else {
            format!("/{fragment}")
        }
    }

    /// Ends every browser guest of a room with `reason`; native guests stay connected.
    fn end_web_peers(&self, live: &LiveRoom, reason: &str) {
        self.broadcast_web(
            live,
            ControlMsg::SessionEnded {
                reason: reason.into(),
            },
        );
    }

    fn broadcast_web(&self, live: &LiveRoom, msg: ControlMsg) {
        let web: HashSet<String> = live
            .web_peers
            .lock()
            .map(|set| set.clone())
            .unwrap_or_default();
        if let Ok(map) = live.io.peers.lock() {
            for id in &web {
                if let Some(tx) = map.get(id) {
                    let _ = tx.send(msg.clone());
                }
            }
        }
    }

    pub fn set_label(&self, id: &str, label: &str) -> Result<LinkRecord, String> {
        self.store.set_label(id, label)
    }

    pub fn set_max_guests(&self, id: &str, max_guests: u32) -> Result<LinkRecord, String> {
        self.store.set_max_guests(id, max_guests)
    }

    /// Restarts the lifetime from now. Connected guests keep their connection.
    pub fn renew(&self, id: &str) -> Result<LinkRecord, String> {
        let record = self.store.renew(id, unix_now_ms())?;
        if let Some(live) = self.live_room(id) {
            live.expires_unix_ms
                .store(record.expires_unix_ms, Ordering::SeqCst);
        }
        Ok(record)
    }

    /// Gives the link a new secret. Connected guests are dropped; the old link stops working.
    /// Browser access, when on, is rotated with it: both transports are invalidated.
    pub async fn rotate(self: &Arc<Self>, id: &str) -> Result<LinkRecord, String> {
        let mut record = self.store.rotate(id)?;
        if record.web_enabled() {
            record = self.store.rotate_web(id)?;
        }
        self.end_link(id, REASON_ROTATED);
        self.refresh().await?;
        Ok(record)
    }

    /// Deletes the link. Connected guests are dropped with "Link revoked".
    pub async fn revoke(self: &Arc<Self>, id: &str) -> Result<(), String> {
        self.store.revoke(id)?;
        self.end_link(id, REASON_REVOKED);
        self.refresh().await
    }

    /// Pauses every link and drops every connection. The kill switch.
    pub async fn stop_all(self: &Arc<Self>) -> Result<usize, String> {
        let paused = self.store.stop_all();
        let loaded: Vec<String> = self
            .inner
            .lock()
            .map(|inner| inner.rooms.keys().cloned().collect())
            .unwrap_or_default();
        for id in loaded {
            self.end_link(&id, LINK_PAUSED);
        }
        self.refresh().await?;
        paused
    }

    /// Stops the service's side of links, within `within`. The endpoint closes without a
    /// `SessionEnded`, so guests see the connection drop and keep retrying. Each loaded room then
    /// saves what changed, releases its drawing's lease and leaves. Used by the service on
    /// SIGTERM, SIGINT and Ctrl+C, and by tests.
    pub async fn stop(self: &Arc<Self>, within: Duration) {
        let deadline = tokio::time::Instant::now() + within;
        // The lock is released before the first await.
        let (endpoint, accept, web_task, provider_session, rooms, tasks) = {
            let Ok(mut inner) = self.inner.lock() else {
                return;
            };
            (
                inner.endpoint.take(),
                inner.accept.take(),
                inner.web_task.take(),
                inner.provider_session.take(),
                inner
                    .rooms
                    .values()
                    .cloned()
                    .collect::<Vec<Arc<LiveRoom>>>(),
                std::mem::take(&mut inner.tasks),
            )
        };
        if let Some(accept) = accept {
            accept.abort();
        }
        // Detach the tunnel before releasing the browser listener port it pointed at.
        if let Some(session) = provider_session {
            let _ = session.shutdown().await;
        }
        if let Some(web_task) = web_task {
            web_task.abort();
        }
        if let Some(endpoint) = endpoint {
            let _ = tokio::time::timeout_at(deadline, endpoint.close()).await;
        }
        for room in &rooms {
            room.closing.store(true, Ordering::SeqCst);
            room.stop.notify_one();
        }
        for task in tasks {
            let _ = tokio::time::timeout_at(deadline, task).await;
        }
    }

    /// Removes one guest from a link's room. The guest is told it was removed by the owner.
    pub fn kick(&self, id: &str, peer_id: &str) -> Result<(), String> {
        let live = self
            .live_room(id)
            .ok_or_else(|| "Nobody is connected to this link".to_owned())?;
        serve::kick_peer(&live.io, peer_id, "Removed by the owner");
        Ok(())
    }

    /// Ends a loaded room's connections with `reason`. The room saves, releases its lease and
    /// leaves the map once its task has done so.
    fn end_link(&self, id: &str, reason: &str) {
        let live = self.inner.lock().ok().and_then(|inner| {
            let live = inner.rooms.get(id).cloned()?;
            live.closing.store(true, Ordering::SeqCst);
            Some(live)
        });
        if let Some(live) = live {
            live.end(reason);
        }
    }

    /// Closes a room from inside its own task (expiry or unload): no new guest joins it.
    fn close_live(&self, live: &Arc<LiveRoom>, reason: Option<&str>) {
        if let Ok(_inner) = self.inner.lock() {
            live.closing.store(true, Ordering::SeqCst);
        }
        if let Some(reason) = reason {
            live.end(reason);
        }
    }

    /// Takes a place in the link's room, loading the room if no one is in it. Refused while the
    /// room is closing, and when the owner's window holds the drawing.
    fn seat(self: &Arc<Self>, record: &LinkRecord) -> Result<Seat, String> {
        self.seat_checked(record, None)
    }

    /// Takes a place for a browser guest, reserving its slot against the link's guest limit
    /// under the same lock that hands out places, so a native guest and a browser guest racing
    /// to join cannot both take the last slot.
    pub(crate) fn seat_web(self: &Arc<Self>, record: &LinkRecord) -> Result<Seat, String> {
        self.seat_checked(record, Some(record.max_guests))
    }

    fn seat_checked(
        self: &Arc<Self>,
        record: &LinkRecord,
        guest_capacity: Option<u32>,
    ) -> Result<Seat, String> {
        let mut inner = self.inner.lock().map_err(|_| REASON_DRAWING.to_owned())?;
        if let Some(live) = inner.rooms.get(&record.id).cloned() {
            if live.closing.load(Ordering::SeqCst) {
                return Err(OWNER_EDITING_OFFLINE.into());
            }
            if let Some(capacity) = guest_capacity {
                // `claims` counts every admitted seat (native, browser and owner windows,
                // including guests still being admitted); owners are not guests.
                let owners = live
                    .io
                    .room
                    .lock()
                    .map(|room| room.owners.len())
                    .unwrap_or(0);
                let used = live.claims.load(Ordering::SeqCst).saturating_sub(owners) as u64;
                if used >= u64::from(capacity.max(1)) {
                    return Err(REASON_FULL.into());
                }
            }
            live.claims.fetch_add(1, Ordering::SeqCst);
            return Ok(Seat { live });
        }

        let drawing = PathBuf::from(&record.drawing);
        let (document, bytes) = drawings::load(&drawing).map_err(|_| REASON_DRAWING.to_owned())?;
        let label = format!("Live link \"{}\"", record.label);
        let lease = match self.registry.acquire(&drawing, Holder::Headless, &label) {
            Ok(lease) => lease,
            Err(Refusal::Held(_)) => return Err(OWNER_EDITING_OFFLINE.into()),
            Err(Refusal::Failed(_)) => return Err(REASON_DRAWING.into()),
        };
        let folder = crate::assets::folder_for(&drawing);
        let (events, _no_listener) = mpsc::channel::<HostEvent>();
        let closing = Arc::new(AtomicBool::new(false));
        // The room's access must be the link's stored access from the first admission, before
        // any guest registers: a fresh `HostRoom` defaults to editable, which would let the
        // first guest of a view-only link edit until something corrected it.
        let mut host_room = HostRoom::new(document, "Host".into());
        host_room.access = record.access;
        let io = RoomIo {
            room: Arc::new(Mutex::new(host_room)),
            peers: Arc::default(),
            asset_folders: Arc::new(RwLock::new(vec![
                folder.clone(),
                crate::assets::embedded_folder(),
            ])),
            primary_asset_folder: Arc::new(RwLock::new(folder)),
            events,
            waker: Arc::clone(&self.waker),
            closing: Arc::clone(&closing),
            // The owner's window routes SetAccess through the same persisted policy path
            // as the owner API (store epoch/rotation first, then room + broadcast).
            policy: Some(Arc::new(PersistentRoomPolicy {
                host: Arc::clone(self),
                link: record.id.clone(),
            })),
        };
        let persistence =
            Persistence::start_at_revision(drawing.clone(), bytes, 0, Arc::clone(&self.waker));
        let live = Arc::new(LiveRoom {
            link: record.id.clone(),
            io,
            instance: format!("room-{}", uuid::Uuid::new_v4().simple()),
            web_peers: Mutex::new(HashSet::default()),
            expires_unix_ms: AtomicU64::new(record.expires_unix_ms),
            closing,
            claims: AtomicUsize::new(1),
            stop: Notify::new(),
        });
        inner.rooms.insert(record.id.clone(), Arc::clone(&live));
        inner.tasks.retain(|task| !task.is_finished());
        inner.tasks.push(tokio::spawn(run_room(
            Arc::clone(self),
            Arc::clone(&live),
            persistence,
            lease,
            self.timing,
        )));
        Ok(Seat { live })
    }

    fn forget(&self, live: &Arc<LiveRoom>) {
        if let Ok(mut inner) = self.inner.lock()
            && inner
                .rooms
                .get(&live.link)
                .is_some_and(|room| Arc::ptr_eq(room, live))
        {
            inner.rooms.remove(&live.link);
        }
    }

    /// Checks a Hello against the link's record on disk. Returns the guest's place in the room and
    /// whether it is the owner, or the reason it is refused and whether that counts as a failed
    /// handshake for its remote endpoint.
    fn decide(
        self: &Arc<Self>,
        hello: &Hello,
        now_ms: u64,
    ) -> Result<(Seat, bool, LinkRecord), (String, bool)> {
        if hello.protocol_ver != PROTOCOL_VERSION {
            return Err((
                format!(
                    "Protocol version mismatch (host v{PROTOCOL_VERSION}, guest v{})",
                    hello.protocol_ver
                ),
                false,
            ));
        }
        let id = match hello.link.as_deref() {
            Some(id) if valid_id(id) => id,
            _ => return Err((REASON_UNKNOWN_SECRET.into(), true)),
        };
        let Ok(record) = self.store.get(id) else {
            return Err((REASON_UNKNOWN_SECRET.into(), true));
        };
        let Some(given) = hello.secret32 else {
            return Err((REASON_UNKNOWN_SECRET.into(), true));
        };
        if !secrets_match(&record.secret, &given) {
            return Err((REASON_UNKNOWN_SECRET.into(), true));
        }
        match record.status(now_ms) {
            LinkStatus::Paused => return Err((LINK_PAUSED.into(), false)),
            LinkStatus::Expired => return Err((REASON_EXPIRED.into(), false)),
            LinkStatus::DrawingMissing => return Err((REASON_DRAWING.into(), false)),
            LinkStatus::Active => {}
        }
        let owner = hello
            .owner_proof
            .is_some_and(|proof| secrets_match(&record.owner_secret, &proof));
        let seat = self.seat(&record).map_err(|reason| (reason, false))?;
        if !owner {
            let (connected, owners) = {
                let peers = seat.live.io.peers.lock().map(|m| m.len()).unwrap_or(0);
                let owners = seat
                    .live
                    .io
                    .room
                    .lock()
                    .map(|r| r.owners.len())
                    .unwrap_or(0);
                (peers, owners)
            };
            if connected.saturating_sub(owners) >= record.max_guests as usize {
                return Err((REASON_FULL.into(), false));
            }
        }
        Ok((seat, owner, record))
    }

    /// Handles one incoming connection: refuses it, or serves it as a participant of its link.
    async fn admit(self: &Arc<Self>, conn: Connection) {
        let _counted = ConnectionGuard::new(&self.connections);
        let remote = conn.remote_id();
        let now = Instant::now();
        let blocked = self
            .inner
            .lock()
            .map(|mut inner| inner.failures.blocked(remote, now))
            .unwrap_or(true);
        if blocked {
            conn.close(0u32.into(), b"refused");
            return;
        }
        let Ok((mut send, mut recv)) = conn.accept_bi().await else {
            return;
        };
        let mut kind = [0u8; 1];
        if recv.read_exact(&mut kind).await.is_err() || kind[0] != STREAM_CONTROL {
            return;
        }
        let hello = match read_json::<ControlMsg>(&mut recv, MAX_CONTROL_BYTES).await {
            Ok(ControlMsg::Hello {
                protocol_ver,
                peer_id,
                name,
                known_features,
                last_seq,
                link,
                owner_proof,
                secret32,
                ..
            }) => Hello {
                protocol_ver,
                peer_id,
                name,
                known_features,
                last_seq,
                link,
                owner_proof,
                secret32,
            },
            _ => return,
        };

        let (seat, owner, record) = match self.decide(&hello, unix_now_ms()) {
            Ok(admitted) => admitted,
            Err((reason, failure)) => {
                if failure && let Ok(mut inner) = self.inner.lock() {
                    inner.failures.failed(remote, Instant::now());
                }
                let _ = write_json(
                    &mut send,
                    &ControlMsg::Rejected { reason },
                    MAX_CONTROL_BYTES,
                )
                .await;
                let _ = send.finish();
                // Give the refusal time to reach the guest before the connection is dropped.
                let _ = tokio::time::timeout(Duration::from_secs(2), conn.closed()).await;
                return;
            }
        };

        let _ = self.store.record_join(
            &record.id,
            &hello.name,
            &remote.to_string(),
            transport_name(connection_transport(&conn)),
            unix_now_ms(),
        );
        let admission = Admission {
            requested_id: Some(hello.peer_id),
            name: hello.name,
            known_features: hello.known_features,
            last_seq: hello.last_seq,
            owner,
            persistent: true,
        };
        serve::serve_admitted(
            conn,
            send,
            recv,
            admission,
            seat.live.io.clone(),
            AssetGate::Admitted,
        )
        .await;
        drop(seat);
    }
}

async fn accept_loop(host: Arc<ServiceHost>, endpoint: Endpoint) {
    while let Some(incoming) = endpoint.accept().await {
        let host = Arc::clone(&host);
        tokio::spawn(async move {
            if let Ok(conn) = incoming.await {
                host.admit(conn).await;
            }
        });
    }
}

/// Hands the room's document to the save worker when it has changed since `saved`.
fn save_if_changed(live: &LiveRoom, persistence: &Persistence, saved: &mut u64) {
    let snapshot = live.io.room.lock().ok().map(|r| (r.doc.clone(), r.seq));
    if let Some((doc, seq)) = snapshot
        && seq != *saved
    {
        persistence.save(doc, seq);
        *saved = seq;
    }
}

/// The task that owns a loaded room: saves its changes, keeps its lease, ends it at expiry and
/// unloads it once nobody has been in it for `unload_after`.
async fn run_room(
    host: Arc<ServiceHost>,
    live: Arc<LiveRoom>,
    persistence: Persistence,
    mut lease: Lease,
    timing: Timing,
) {
    let mut tick = tokio::time::interval(timing.tick);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut saved_seq = 0u64;
    let mut idle_since: Option<Instant> = None;
    let mut last_beat = Instant::now();
    let label = live.link.clone();

    loop {
        tokio::select! {
            _ = live.stop.notified() => break,
            _ = tick.tick() => {}
        }
        save_if_changed(&live, &persistence, &mut saved_seq);
        while let Ok(event) = persistence.events.try_recv() {
            match event {
                SaveEvent::Conflict(message) | SaveEvent::Error(message) => {
                    eprintln!("Crtalo service: share link {label}: {message}");
                }
                SaveEvent::Saved(_) | SaveEvent::External { .. } => {}
            }
        }
        if last_beat.elapsed() >= HEARTBEAT {
            last_beat = Instant::now();
            if let Err(e) = lease.heartbeat() {
                eprintln!("Crtalo service: share link {label}: {e}");
            }
        }
        if unix_now_ms() >= live.expires_unix_ms() {
            host.close_live(&live, Some(REASON_EXPIRED));
            break;
        }
        // Unload only when nobody holds a place. A closing room refuses joiners, so the check is
        // decided under the same lock that hands out places.
        let idle = live.claims.load(Ordering::SeqCst) == 0;
        if idle {
            let since = *idle_since.get_or_insert_with(Instant::now);
            if since.elapsed() >= host.timing.unload_after {
                let unload = host.inner.lock().map(|_| {
                    if live.claims.load(Ordering::SeqCst) == 0 {
                        live.closing.store(true, Ordering::SeqCst);
                        true
                    } else {
                        false
                    }
                });
                if unload.unwrap_or(false) {
                    break;
                }
            }
        } else {
            idle_since = None;
        }
    }

    // Save what changed, let the writer finish, then give the drawing back.
    host.close_live(&live, None);
    save_if_changed(&live, &persistence, &mut saved_seq);
    let _ = tokio::task::spawn_blocking(move || {
        if let Err(e) = persistence.flush() {
            eprintln!("Crtalo service: cannot save a share link's drawing: {e}");
        }
        drop(lease);
    })
    .await;
    host.forget(&live);
}

#[cfg(test)]
#[path = "service_host_tests.rs"]
mod tests;
