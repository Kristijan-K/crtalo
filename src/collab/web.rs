//! Browser guests (`/v1/live`): the dedicated HTTP/WebSocket listener for milestone B/D
//! (docs/next/web-share.md sections B and D, service side).
//!
//! A browser guest joins a persistent link's room with an independent web secret (the
//! `#v1.<link-id>.<base64url-secret>` fragment), receives a projected full snapshot, then
//! live commits, presence and assets over one WebSocket. Browser guests are always
//! view-only: there is no browser edit path at all (every `OpSubmit` is refused),
//! whatever a stored record claims, and no browser path to owner powers, AI jobs or the
//! local management API, which stay on the loopback service port — never this one.
//! Native guests keep editing.
//!
//! Wire contract (JSON text frames, internally tagged `type`, PascalCase variants,
//! snake_case fields):
//! - in: `Join {version:1, link, secret, name, features}` (≤4 KiB, first, within 5 s;
//!   `secret` is the base64url 32-byte web secret as a string — a raw `[u8; 32]` array is
//!   also accepted), `OpSubmit {op_id, base_seq, delta}` (always refused, see below),
//!   `Presence {cursor, selected}`, `AssetGet {name}`.
//! - out: `Welcome {peer_id, access, seq, instance, snapshot}`, `Commit {seq, author_id,
//!   op_id, delta}`, `OpReject {op_id, reason}`, `AccessChanged {access}` (always
//!   `view_only`), `Presence {peer_id, cursor, selected}`, `Asset {name, data}` (standard
//!   base64; empty data means the asset could not be served), `Ended {reason}`,
//!   `Rejected {reason}`.
//!
//! Deviations from a minimal reading of the contract, kept deliberately:
//! - outbound `Presence` carries `peer_id` so a cursor can be attributed (the contract's
//!   `Presence` fields describe what a guest sends).
//! - outbound `OpSubmit` frames are refused (`OpReject`, view-only): browser editing
//!   does not exist, whatever a stored grant or a crafted client claims.
//! - Peer join/leave and AI-job traffic are not forwarded: the contract has no such
//!   messages, and AI jobs are not a browser capability.
//!
//! Provider interface (milestone C, OpenTunnel): this listener binds **loopback only**.
//! A tunnel attaches to the one loopback port reported by `ServiceHost::web_addr` (and by
//! the owner API's enable reply as `web_listener`), terminates TLS/WSS publicly, and
//! forwards to `http://127.0.0.1:<port>` preserving the path and the browser's `Host` and
//! `Origin` headers. The owner configures `allowed_origin` to the exact public origin
//! (`https://<route>.<host>`); upgrade requests whose `Origin`/`Host` are neither
//! loopback nor that origin are refused. Nothing else needs to reach the provider: the
//! static browser build is served by this listener from `WebConfig::static_dir`.
use super::links::{LinkState, secrets_match, valid_id};
use super::protocol::{ControlMsg, MAX_CONTROL_BYTES};
use super::serve::{self, RoomIo};
use super::service_host::{REASON_DRAWING, REASON_EXPIRED};
use super::{LINK_PAUSED, LinkTransport, SyncDelta, unix_now_ms};
use crate::assets;
use crate::scene::{Document, valid_asset};
use axum::Router;
use axum::body::Body;
use axum::extract::{ConnectInfo, Path as AxumPath, State, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use base64::{
    Engine as _, engine::general_purpose::STANDARD, engine::general_purpose::URL_SAFE_NO_PAD,
};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, SocketAddr};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc as tokio_mpsc;

/// A browser guest's effective permission, as the wire and the owner API spell it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WebAccessWire {
    ViewOnly,
}

/// How the browser listener is set up. Loopback-only by construction: a non-loopback bind
/// is refused, because a tunnel (milestone C) attaches to the loopback port.
#[derive(Clone, Debug)]
pub struct WebConfig {
    /// The browser build folder served at `/` (its `index.html` is the shell). `None`
    /// serves no static files; the socket still works for tests and wiring.
    pub static_dir: Option<PathBuf>,
    /// The exact public origin a provider presents (`https://<route>.<host>`). Requests
    /// from loopback origins are always allowed for local use; any other origin or host
    /// must match this exactly.
    pub allowed_origin: Option<String>,
    /// Where to listen. Must be loopback; port 0 picks a free port.
    pub bind: SocketAddr,
    /// The tunnel provider (milestone C). Off in a bare `WebConfig` (local-only:
    /// browser access then exists only at the loopback address, and at
    /// `allowed_origin` when a tunnel the owner runs separately presents it); the
    /// service's own configuration defaults it to `OpenTunnel` unless
    /// `CRTALO_WEB_PROVIDER` says otherwise. `OpenTunnel` publishes opted-in links
    /// at their tunnel origin; see `web_provider.rs`.
    pub provider: super::web_provider::ProviderKind,
    /// Provider API base URL override (isolated test setups); the SDK default otherwise.
    pub provider_api: Option<String>,
    /// Provider profile storage root override. Defaults to `<data>/opentunnel`.
    pub provider_dir: Option<PathBuf>,
}

impl Default for WebConfig {
    fn default() -> Self {
        Self {
            static_dir: None,
            allowed_origin: None,
            bind: SocketAddr::from(([127, 0, 0, 1], 0)),
            provider: super::web_provider::ProviderKind::Off,
            provider_api: None,
            provider_dir: None,
        }
    }
}

/// The ownership marker every shipped/installed viewer folder carries. Keep the name
/// and text in sync with `VIEWER_MARKER` in `src/install/mod.rs` (and the copy
/// `scripts/web-build.sh` stamps into `target/web`): the installer replaces or
/// removes a viewer only when it carries this marker, and auto-discovery below
/// requires it for the same reason.
pub(crate) const VIEWER_MARKER: &str = ".crtalo-viewer";
pub(crate) const VIEWER_MARKER_CONTENT: &str =
    "Installed by Crtalo for the browser viewer. Safe for Crtalo to replace or remove.\n";

/// Whether `dir` is a folder Crtalo itself installed as the browser viewer: a real
/// folder (not a symlink) whose marker file (also not a symlink) carries the expected
/// content, ignoring surrounding whitespace like the installer check does.
fn has_viewer_marker(dir: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(dir) else {
        return false;
    };
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return false;
    }
    let marker = dir.join(VIEWER_MARKER);
    let Ok(marker_meta) = std::fs::symlink_metadata(&marker) else {
        return false;
    };
    if !marker_meta.is_file() || marker_meta.file_type().is_symlink() {
        return false;
    }
    std::fs::read_to_string(&marker).is_ok_and(|text| text.trim() == VIEWER_MARKER_CONTENT.trim())
}

/// Whether `dir` is a built browser folder (not the repo's `web/` sources): the shell
/// page plus at least one top-level `.wasm` from `scripts/web-build.sh`.
pub(crate) fn is_build_dir(dir: &Path) -> bool {
    if !dir.join("index.html").is_file() {
        return false;
    }
    std::fs::read_dir(dir)
        .map(|entries| {
            entries.filter_map(|e| e.ok()).any(|entry| {
                entry
                    .path()
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("wasm"))
            })
        })
        .unwrap_or(false)
}

/// Whether an auto-discovered location is Crtalo's own viewer build: a real build
/// (see `is_build_dir`) in a real (non-symlink) folder carrying the ownership marker.
/// An unrelated `web` folder that merely contains a page and some `.wasm` is not
/// served as the viewer just because it sits beside the executable.
fn is_auto_discovered_viewer(dir: &Path) -> bool {
    has_viewer_marker(dir) && is_build_dir(dir)
}

/// Finds the browser build folder the service should serve, in order: the explicit
/// `CRTALO_WEB_DIR`/`WebConfig` folder, then layouts relative to the running binary —
/// `<exe>/web` and `<exe>/../web` (local `target/debug|release` builds find
/// `target/web`), `<exe>/../share/crtalo/web` (installed layout; `bin/install` copies
/// `target/web` there when present) and `<exe>/../Resources/web` (macOS bundle) — then
/// `<cwd>/target/web` for `cargo run` from a checkout. The first auto-discovered
/// folder that is Crtalo's own marked viewer build (see `is_auto_discovered_viewer`)
/// wins; an explicit folder that exists is still honoured as-is, marker or not
/// (the operator asked for it, errors will be plain 404s).
pub fn resolve_static_dir(
    explicit: Option<PathBuf>,
    exe: Option<PathBuf>,
    cwd: &Path,
) -> Option<PathBuf> {
    if let Some(dir) = &explicit
        && dir.is_dir()
    {
        return Some(dir.clone());
    }
    let mut candidates = Vec::new();
    if let Some(exe) = exe
        && let Some(dir) = exe.parent()
    {
        candidates.push(dir.join("web"));
        candidates.push(dir.join("..").join("web"));
        candidates.push(dir.join("..").join("share/crtalo/web"));
        candidates.push(dir.join("../..").join("share/crtalo/web"));
        candidates.push(dir.join("..").join("Resources/web"));
    }
    candidates.push(cwd.join("target/web"));
    candidates
        .into_iter()
        .find(|dir| is_auto_discovered_viewer(dir))
        .map(|dir| normalize_lexically(&dir))
}

/// Resolves `.`/`..` components lexically (no filesystem access), so returned paths
/// compare equal to the layout they came from.
fn normalize_lexically(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

impl WebConfig {
    pub fn validate(&self) -> Result<(), String> {
        if !self.bind.ip().is_loopback() {
            return Err(
                "The browser listener must bind a loopback address; a tunnel attaches to it".into(),
            );
        }
        if let Some(api) = &self.provider_api
            && api.parse::<reqwest::Url>().is_err()
        {
            return Err(format!("the web provider API {api:?} is not a URL"));
        }
        if let Some(origin) = &self.allowed_origin {
            let trimmed = origin.trim_end_matches('/');
            let Some(rest) = trimmed
                .strip_prefix("https://")
                .or_else(|| trimmed.strip_prefix("http://"))
            else {
                return Err(format!(
                    "The allowed web origin must start with https:// or http://, not {origin:?}"
                ));
            };
            if rest.is_empty() || rest.contains(['/', '?', '#', ' ', '\t']) || !rest.contains('.') {
                return Err(format!(
                    "The allowed web origin must be a bare origin like https://room.example.com, not {origin:?}"
                ));
            }
        }
        Ok(())
    }
}

/// The snapshot a browser guest receives: the drawing, without the merge lineage (which
/// can carry a previous drawing in full), without its embedded image bytes (assets are
/// fetched by name over `AssetGet`, each checked against the drawing's references).
pub fn project_snapshot(document: &Document) -> Document {
    let mut projected = document.clone();
    projected.meta.lineage = None;
    projected.embedded_assets.clear();
    projected.embed_assets = false;
    // Strip local filesystem links so browser guests never see owner paths.
    for el in &mut projected.elements {
        strip_local_links_element(el);
    }
    for master in &mut projected.components {
        for el in &mut master.elements {
            strip_local_links_element(el);
        }
    }
    projected
}

/// Removes `LinkTarget::File` and legacy `code.link` from an element before sending to browser guests.
pub fn strip_local_links_element(el: &mut crate::scene::Element) {
    if matches!(
        el.link.as_ref().map(|l| &l.target),
        Some(crate::scene::LinkTarget::File { .. })
    ) {
        el.link = None;
    }
    if let Some(code) = el.code.as_mut() {
        code.link = None;
    }
}

struct AssetFx {
    natural: [f32; 2],
    obscure: Vec<crate::scene::Obscure>,
    redact: Vec<[f32; 4]>,
}

/// Collects every `obscure` and `redact` region targeting `name` across the drawing's
/// elements and component template elements. Returns `None` when the drawing does not
/// reference `name` at all.
fn collect_asset_fx(document: &Document, name: &str) -> Option<AssetFx> {
    let mut found = false;
    let mut natural = [0.0f32, 0.0f32];
    let mut obscure = Vec::new();
    let mut redact = Vec::new();
    let elements = document
        .elements
        .iter()
        .chain(document.components.iter().flat_map(|c| c.elements.iter()));
    for element in elements {
        let Some(image) = &element.image else {
            continue;
        };
        if image.asset != name {
            continue;
        }
        found = true;
        if natural == [0.0, 0.0] {
            natural = image.natural;
        }
        for region in &image.obscure {
            let duplicate = obscure.iter().any(|existing: &crate::scene::Obscure| {
                existing.kind == region.kind
                    && existing
                        .rect
                        .iter()
                        .zip(region.rect)
                        .all(|(a, b)| a.to_bits() == b.to_bits())
                    && existing.strength.to_bits() == region.strength.to_bits()
            });
            if !duplicate {
                obscure.push(region.clone());
            }
        }
        for rect in &image.redact {
            let duplicate = redact.iter().any(|existing: &[f32; 4]| {
                existing
                    .iter()
                    .zip(rect)
                    .all(|(a, b)| a.to_bits() == b.to_bits())
            });
            if !duplicate {
                redact.push(*rect);
            }
        }
    }
    found.then_some(AssetFx {
        natural,
        obscure,
        redact,
    })
}

/// Bakes every `obscure` (blur/pixelate) and `redact` (solid opaque black) region into a
/// PNG before sending an asset to a browser guest. Fails closed (returns `None`) if the
/// asset cannot be decoded, rasterized (for SVGs), or re-encoded — raw unredacted bytes
/// are never sent when any region is present.
fn bake_asset_fx(name: &str, bytes: Vec<u8>, fx: &AssetFx) -> Option<Vec<u8>> {
    if fx.obscure.is_empty() && fx.redact.is_empty() {
        return Some(bytes);
    }
    let mut rgba = if name.ends_with(".svg") {
        let (ext, sniffed) = assets::sniff(&bytes).ok()?;
        if ext != "svg" {
            return None;
        }
        let side = if fx.natural[0].is_finite()
            && fx.natural[1].is_finite()
            && fx.natural[0] > 0.0
            && fx.natural[1] > 0.0
        {
            fx.natural[0].max(fx.natural[1])
        } else {
            sniffed[0].max(sniffed[1])
        };
        let px = assets::svg_pixels(side);
        let (w, h, raw) = rune::image::svg_rgba(&bytes, px).ok()?;
        image::RgbaImage::from_raw(w, h, raw)?
    } else {
        assets::decode_raster_rgba(&bytes).ok()?
    };
    let (w, h) = rgba.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    let natural = if fx.natural[0].is_finite()
        && fx.natural[1].is_finite()
        && fx.natural[0] > 0.0
        && fx.natural[1] > 0.0
    {
        fx.natural
    } else {
        [w as f32, h as f32]
    };
    if !fx.obscure.is_empty() {
        crate::picture_fx::apply(&mut rgba, natural, &fx.obscure);
    }
    for rect in &fx.redact {
        let [x0, y0, x1, y1] = crate::picture_fx::region_pixels(*rect, w, h);
        for y in y0..y1 {
            for x in x0..x1 {
                rgba.put_pixel(x, y, image::Rgba([0, 0, 0, 255]));
            }
        }
    }
    let mut out = Vec::new();
    image::DynamicImage::ImageRgba8(rgba)
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .ok()?;
    Some(out)
}

// ---------------------------------------------------------------------------
// Wire messages
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(untagged)]
pub(crate) enum SecretInput {
    Text(String),
    Bytes([u8; 32]),
}

impl SecretInput {
    fn bytes(&self) -> Option<[u8; 32]> {
        match self {
            SecretInput::Bytes(bytes) => Some(*bytes),
            SecretInput::Text(text) => {
                let decoded = URL_SAFE_NO_PAD
                    .decode(text.trim().trim_end_matches('='))
                    .ok()?;
                <[u8; 32]>::try_from(decoded.as_slice()).ok()
            }
        }
    }
}

/// Messages a browser guest sends. Strict: unknown `type`s and unknown fields are refused.
#[derive(Deserialize)]
#[serde(tag = "type", deny_unknown_fields)]
pub enum WebIn {
    Join {
        version: u32,
        link: String,
        secret: SecretInput,
        #[serde(default)]
        name: String,
        #[serde(default)]
        features: Vec<String>,
    },
    // Accepted on the wire only to be refused: base_seq/delta are intentionally
    // never read (no browser edit path exists to apply them).
    #[allow(dead_code)]
    OpSubmit {
        op_id: String,
        base_seq: u64,
        delta: Box<SyncDelta>,
    },
    Presence {
        #[serde(default)]
        cursor: Option<[f32; 2]>,
        #[serde(default)]
        selected: Vec<String>,
    },
    AssetGet {
        name: String,
    },
}

/// Messages the service sends a browser guest.
#[derive(Clone, Serialize)]
#[serde(tag = "type")]
pub enum WebOut {
    Welcome {
        peer_id: String,
        access: WebAccessWire,
        seq: u64,
        instance: String,
        snapshot: Box<Document>,
    },
    Commit {
        seq: u64,
        author_id: String,
        op_id: String,
        delta: Box<SyncDelta>,
    },
    OpReject {
        op_id: String,
        reason: String,
    },
    AccessChanged {
        access: WebAccessWire,
    },
    Presence {
        peer_id: String,
        cursor: Option<[f32; 2]>,
        selected: Vec<String>,
    },
    Asset {
        name: String,
        data: String,
    },
    Ended {
        reason: String,
    },
    Rejected {
        reason: String,
    },
}

impl WebOut {
    fn text(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".into())
    }
}

/// The generic refusal for a bad link id or secret: it says nothing about which links exist.
const REASON_BAD_SECRET: &str = "Invalid share link secret";
const REASON_VIEW_ONLY: &str = "Browser guests are view-only";
const JOIN_MAX_BYTES: usize = 4 * 1024;
const JOIN_TIMEOUT: Duration = Duration::from_secs(5);

// ---------------------------------------------------------------------------
// Origin / host policy and handshakes
// ---------------------------------------------------------------------------

fn host_part(value: &str) -> &str {
    let after_scheme = value
        .strip_prefix("https://")
        .or_else(|| value.strip_prefix("http://"))
        .unwrap_or(value);
    after_scheme.split('/').next().unwrap_or(after_scheme)
}

fn is_loopback_authority(authority: &str) -> bool {
    let host = authority
        .strip_prefix('[')
        .and_then(|rest| rest.split(']').next())
        .unwrap_or_else(|| authority.split(':').next().unwrap_or(authority));
    host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "::1"
}

/// Whether a request may use the browser listener.
///
/// Local mode (loopback `Host`, or none): loopback origins always work; a foreign origin
/// only when it is the configured public origin. Public mode (any other `Host` — a tunnel
/// or proxy presented it): **no loopback bypass** — the `Origin` must equal the effective
/// public origin exactly (the tunnel session's origin when published, else the configured
/// `allowed_origin`) and the `Host` must be that origin's host. Forwarding headers are
/// never consulted; the provider contract is to preserve the browser's `Host`/`Origin`.
pub fn origin_allowed(
    headers: &HeaderMap,
    config: &WebConfig,
    tunnel_origin: Option<&str>,
) -> bool {
    let effective = tunnel_origin
        .or(config.allowed_origin.as_deref())
        .map(|origin| origin.trim_end_matches('/'));
    let origin = headers
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.trim_end_matches('/'));
    let host = headers.get(header::HOST).and_then(|v| v.to_str().ok());
    match host {
        Some(host) if !is_loopback_authority(host) => {
            // Public mode: exact Origin and Host, nothing else.
            matches!((origin, effective), (Some(o), Some(e)) if o == e && host_part(e) == host)
        }
        _ => match origin {
            None => true,
            Some(origin) if is_loopback_authority(host_part(origin)) => true,
            Some(origin) => effective.is_some_and(|allowed| allowed == origin),
        },
    }
}

type Host = Arc<super::service_host::ServiceHost>;

pub fn web_router(host: Host) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/v1/live", get(ws_handler))
        .route("/{*path}", get(static_handler))
        .with_state(host)
}

/// Binds the browser listener and serves it until the returned task is aborted.
pub async fn start_web_listener(
    host: Host,
    config: &WebConfig,
) -> Result<(SocketAddr, tokio::task::JoinHandle<()>), String> {
    config.validate()?;
    let listener = tokio::net::TcpListener::bind(config.bind)
        .await
        .map_err(|e| format!("Cannot bind the browser listener {}: {e}", config.bind))?;
    let addr = listener
        .local_addr()
        .map_err(|e| format!("Cannot read the browser listener address: {e}"))?;
    let app = web_router(host).into_make_service_with_connect_info::<SocketAddr>();
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Ok((addr, task))
}

/// Checks origin and (for non-loopback callers) the global rate limit before upgrading.
///
/// Behind OpenTunnel all internet guests arrive from `127.0.0.1`, so loopback callers are
/// never globally blocked at upgrade (one attacker could otherwise lock out every guest for
/// ten minutes); they are still throttled per `(link, ip)` inside `serve_web_socket`.
fn ws_precheck(host: &super::service_host::ServiceHost, headers: &HeaderMap, remote_ip: IpAddr) -> Option<Response> {
    let config = host.web_config();
    let tunnel_origin = host.tunnel_origin();
    if !origin_allowed(headers, &config, tunnel_origin.as_deref()) {
        return Some((StatusCode::FORBIDDEN, "Origin not allowed").into_response());
    }
    if !remote_ip.is_loopback()
        && host.web_attempt_blocked(&("*".to_owned(), remote_ip.to_string()))
    {
        return Some((StatusCode::TOO_MANY_REQUESTS, "Too many attempts").into_response());
    }
    None
}

/// Records a failed browser handshake keyed by `remote_ip` (never the ephemeral port).
/// Non-loopback callers incur both global `("*", ip)` and per-link `(link, ip)` strikes;
/// loopback callers incur only per-link strikes so one attacker behind OpenTunnel cannot
/// trigger a global 10-minute DoS for all guests.
fn record_web_failure(host: &super::service_host::ServiceHost, remote_ip: IpAddr, link: &str) {
    let ip = remote_ip.to_string();
    if !remote_ip.is_loopback() {
        host.web_attempt_failed(&("*".to_owned(), ip.clone()));
    }
    if link != "*" {
        host.web_attempt_failed(&(link.to_owned(), ip));
    }
}

async fn ws_handler(
    State(host): State<Host>,
    headers: HeaderMap,
    ConnectInfo(remote): ConnectInfo<SocketAddr>,
    ws: WebSocketUpgrade,
) -> Response {
    if let Some(response) = ws_precheck(&host, &headers, remote.ip()) {
        return response;
    }
    ws.max_message_size(MAX_CONTROL_BYTES)
        .max_frame_size(MAX_CONTROL_BYTES)
        .on_upgrade(move |socket| serve_web_socket(host, socket, remote))
}

async fn serve_web_socket(host: Host, socket: axum::extract::ws::WebSocket, remote: SocketAddr) {
    let remote_ip = remote.ip();
    let ip_key = remote_ip.to_string();
    let remote_log = remote.to_string();
    let (mut write_half, mut read_half) = socket.split();
    let (out_tx, mut out_rx) = tokio_mpsc::unbounded_channel::<WebOut>();
    let (pong_tx, mut pong_rx) = tokio_mpsc::unbounded_channel::<Vec<u8>>();
    let writer = tokio::spawn(async move {
        loop {
            tokio::select! {
                msg = out_rx.recv() => {
                    let Some(msg) = msg else { break };
                    if write_half
                        .send(axum::extract::ws::Message::Text(msg.text().into()))
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                pong = pong_rx.recv() => {
                    let Some(payload) = pong else { break };
                    if write_half
                        .send(axum::extract::ws::Message::Pong(payload.into()))
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
            }
        }
    });
    let send = |msg: WebOut| {
        let _ = out_tx.send(msg);
    };

    let fail = |link: &str| {
        record_web_failure(&host, remote_ip, link);
    };

    // The first frame must be a small Join, promptly: no drawing is loaded before the
    // credential checks out.
    let first = tokio::time::timeout(JOIN_TIMEOUT, read_half.next()).await;
    let join = match first {
        Ok(Some(Ok(axum::extract::ws::Message::Text(text)))) if text.len() <= JOIN_MAX_BYTES => {
            match serde_json::from_str::<WebIn>(&text) {
                Ok(WebIn::Join {
                    version,
                    link,
                    secret,
                    name,
                    features,
                }) => Some((version, link, secret, name, features)),
                _ => None,
            }
        }
        _ => None,
    };
    let Some((version, link, secret, name, _features)) = join else {
        fail("*");
        send(WebOut::Rejected {
            reason: REASON_BAD_SECRET.into(),
        });
        drop(out_tx);
        let _ = tokio::time::timeout(Duration::from_secs(2), writer).await;
        return;
    };
    if version != 1 {
        fail("*");
        send(WebOut::Rejected {
            reason: format!("Unsupported protocol version {version}"),
        });
        drop(out_tx);
        let _ = tokio::time::timeout(Duration::from_secs(2), writer).await;
        return;
    }

    let reject = |reason: &str, counted: bool| {
        if counted {
            fail(&link);
        }
        send(WebOut::Rejected {
            reason: reason.into(),
        });
    };
    if !valid_id(&link) {
        fail("*");
        send(WebOut::Rejected {
            reason: REASON_BAD_SECRET.into(),
        });
        drop(out_tx);
        let _ = tokio::time::timeout(Duration::from_secs(2), writer).await;
        return;
    }
    if host.web_attempt_blocked(&(link.clone(), ip_key)) {
        // Already blocked for this (link, ip): refuse without extending the block timer.
        send(WebOut::Rejected {
            reason: REASON_BAD_SECRET.into(),
        });
        drop(out_tx);
        let _ = tokio::time::timeout(Duration::from_secs(2), writer).await;
        return;
    }
    let record = match host.store().get(&link) {
        Ok(record) => record,
        Err(_) => {
            reject(REASON_BAD_SECRET, true);
            drop(out_tx);
            let _ = tokio::time::timeout(Duration::from_secs(2), writer).await;
            return;
        }
    };
    let secret_ok = record
        .web_secret
        .zip(secret.bytes())
        .is_some_and(|(stored, given)| secrets_match(&stored, &given));
    if !secret_ok {
        reject(REASON_BAD_SECRET, true);
        drop(out_tx);
        let _ = tokio::time::timeout(Duration::from_secs(2), writer).await;
        return;
    }
    let now = unix_now_ms();
    let status_reason = match record.status(now) {
        super::links::LinkStatus::Paused => Some(LINK_PAUSED),
        super::links::LinkStatus::Expired => Some(REASON_EXPIRED),
        super::links::LinkStatus::DrawingMissing => Some(REASON_DRAWING),
        super::links::LinkStatus::Active => {
            if record.state != LinkState::Active {
                Some(LINK_PAUSED)
            } else {
                None
            }
        }
    };
    if record.state != LinkState::Active && status_reason.is_none() {
        reject(LINK_PAUSED, false);
        drop(out_tx);
        let _ = tokio::time::timeout(Duration::from_secs(2), writer).await;
        return;
    }
    if let Some(reason) = status_reason {
        reject(reason, false);
        drop(out_tx);
        let _ = tokio::time::timeout(Duration::from_secs(2), writer).await;
        return;
    }

    let seat = match host.seat_web(&record) {
        Ok(seat) => seat,
        Err(reason) => {
            reject(&reason, false);
            drop(out_tx);
            let _ = tokio::time::timeout(Duration::from_secs(2), writer).await;
            return;
        }
    };
    let live = seat.live();
    let io = live.io.clone();

    // Register exactly as a native guest is (serve_admitted), but the outbound channel is
    // translated to the web contract by this task.
    let (peer_id, snapshot_doc, seq, _room_access) = {
        let Ok(mut room) = io.room.lock() else {
            drop(seat);
            drop(out_tx);
            let _ = tokio::time::timeout(Duration::from_secs(2), writer).await;
            return;
        };
        let peer = room.register_peer(None, name.clone(), LinkTransport::Connecting);
        (peer.id, room.doc.clone(), room.seq, room.access)
    };
    let (ctrl_tx, mut ctrl_rx) = tokio_mpsc::unbounded_channel::<ControlMsg>();
    let own_tx = ctrl_tx.downgrade();
    let registered = match io.peers.lock() {
        Ok(mut map) if !io.closing.load(std::sync::atomic::Ordering::SeqCst) => {
            map.insert(peer_id.clone(), ctrl_tx);
            true
        }
        _ => false,
    };
    if !registered {
        serve::leave(&io, &peer_id, &own_tx);
        drop(seat);
        send(WebOut::Rejected {
            reason: super::OWNER_EDITING_OFFLINE.into(),
        });
        drop(out_tx);
        let _ = tokio::time::timeout(Duration::from_secs(2), writer).await;
        return;
    }
    if let Ok(mut set) = live.web_peers.lock() {
        set.insert(peer_id.clone());
    }
    let _ = host
        .store()
        .record_join(&record.id, &name, &remote_log, "web", now);

    // Browser guests are always view-only (browser editing was removed); a stored
    // legacy edit grant reads as view-only in the record layer, and nothing here
    // consults it.
    let access = WebAccessWire::ViewOnly;
    send(WebOut::Welcome {
        peer_id: peer_id.clone(),
        access,
        seq,
        instance: live.instance.clone(),
        snapshot: Box::new(project_snapshot(&snapshot_doc)),
    });

    let mut ended = false;
    loop {
        tokio::select! {
            ctrl = ctrl_rx.recv() => {
                let Some(msg) = ctrl else { break };
                if let Some(web_msg) = translate(msg) {
                    let closing = matches!(web_msg, WebOut::Ended { .. });
                    let _ = out_tx.send(web_msg);
                    if closing {
                        ended = true;
                        break;
                    }
                }
            }
            inbound = read_half.next() => {
                let Some(Ok(message)) = inbound else { break };
                use axum::extract::ws::Message;
                match message {
                    Message::Text(text) => {
                        if !handle_inbound(&io, &peer_id, &text, &out_tx) {
                            break;
                        }
                    }
                    Message::Ping(ping) => {
                        let _ = pong_tx.send(ping.to_vec());
                    }
                    Message::Close(_) => break,
                    _ => {}
                }
            }
        }
    }
    let _ = ended;
    serve::leave(&io, &peer_id, &own_tx);
    if let Ok(mut set) = live.web_peers.lock() {
        set.remove(&peer_id);
    }
    drop(seat);
    drop(ctrl_rx);
    drop(out_tx);
    let _ = tokio::time::timeout(Duration::from_secs(2), writer).await;
}

/// Translates one native room message for this guest. Browser guests only ever
/// receive commits, view-only access changes, presence and session ends.
fn translate(msg: ControlMsg) -> Option<WebOut> {
    match msg {
        ControlMsg::OpCommit(op) => Some(WebOut::Commit {
            seq: op.seq,
            author_id: op.author_id,
            op_id: op.op_id,
            delta: Box::new(op.delta),
        }),
        ControlMsg::AccessChanged { .. } => Some(WebOut::AccessChanged {
            access: WebAccessWire::ViewOnly,
        }),
        ControlMsg::Kicked { reason } | ControlMsg::SessionEnded { reason } => {
            Some(WebOut::Ended { reason })
        }
        ControlMsg::PeerPresence {
            peer_id,
            cursor,
            selected,
            ..
        } => Some(WebOut::Presence {
            peer_id,
            cursor,
            selected,
        }),
        _ => None,
    }
}

/// Handles one post-Join text frame. Returns false when the connection should close.
#[allow(clippy::too_many_arguments)]
fn handle_inbound(
    io: &RoomIo,
    peer_id: &str,
    text: &str,
    out_tx: &tokio_mpsc::UnboundedSender<WebOut>,
) -> bool {
    let msg: WebIn = match serde_json::from_str(text) {
        Ok(msg) => msg,
        Err(_) => return true, // ignore malformed frames; the guest stays connected
    };
    match msg {
        WebIn::Join { .. } => true,
        WebIn::Presence { cursor, selected } => {
            serve::handle_peer_message(
                peer_id,
                ControlMsg::PeerPresence {
                    peer_id: peer_id.to_owned(),
                    cursor,
                    selected,
                    editing_text: false,
                },
                io,
            );
            true
        }
        WebIn::AssetGet { name } => {
            let data = load_referenced_asset(io, &name);
            let _ = out_tx.send(WebOut::Asset {
                name,
                data: data.map(|bytes| STANDARD.encode(bytes)).unwrap_or_default(),
            });
            true
        }
        WebIn::OpSubmit { op_id, .. } => {
            // No browser edit path exists: refuse every submit, whatever the stored
            // record or the crafted client claims, and never touch the room.
            let _ = out_tx.send(WebOut::OpReject {
                op_id,
                reason: REASON_VIEW_ONLY.into(),
            });
            true
        }
    }
}

fn load_referenced_asset(io: &RoomIo, name: &str) -> Option<Vec<u8>> {
    if !valid_asset(name) {
        return None;
    }
    let fx = io
        .room
        .lock()
        .ok()
        .and_then(|room| collect_asset_fx(&room.doc, name))?;
    let mut folders = io
        .asset_folders
        .read()
        .map(|folders| folders.clone())
        .unwrap_or_default();
    folders.push(crate::assets::embedded_folder());
    let bytes = assets::load_from(&folders, name).ok()?;
    // Content-addressed invariant, checked even though the folders are ours.
    if !assets::matches_name(name, &bytes) {
        return None;
    }
    bake_asset_fx(name, bytes, &fx)
}

// ---------------------------------------------------------------------------
// Static build files
// ---------------------------------------------------------------------------

const STATIC_EXTENSIONS: &[&str] = &[
    "html", "js", "css", "wasm", "json", "png", "svg", "ico", "woff", "woff2", "ttf", "map",
];

async fn index(State(host): State<Host>) -> Response {
    static_file(&host, Path::new("index.html")).await
}

async fn static_handler(State(host): State<Host>, AxumPath(path): AxumPath<String>) -> Response {
    static_file(&host, Path::new(&path)).await
}

fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "wasm" => "application/wasm",
        "json" => "application/json",
        "png" => "image/png",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "map" => "application/json",
        _ => "application/octet-stream",
    }
}

/// Whether a file name looks content-hashed (`app-<hash>.js`): only those are cached
/// immutably; everything else is served `no-store`.
fn looks_hashed(name: &str) -> bool {
    if !name.contains('.') {
        return false;
    }
    name.split('.').any(|part| {
        part.len() >= 8
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            && part.chars().any(|c| c.is_ascii_digit())
            && part.chars().any(|c| c.is_ascii_alphabetic())
            && !matches!(part, "html" | "json" | "wasm")
    })
}

async fn static_file(host: &Host, relative: &Path) -> Response {
    let config = host.web_config();
    let Some(dir) = config.static_dir.clone() else {
        return (StatusCode::NOT_FOUND, "No browser build is configured").into_response();
    };
    // Only plain relative paths inside the build folder: no `..`, no absolute paths, no
    // dotfiles, and (when the build ships one) only what its manifest lists.
    if relative.is_absolute()
        || relative
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    }
    let file_name = relative
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    if file_name.starts_with('.')
        || !STATIC_EXTENSIONS.contains(&relative.extension().and_then(|e| e.to_str()).unwrap_or(""))
    {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    }
    if let Ok(manifest) = std::fs::read(dir.join("manifest.json")) {
        // `["index.html", ...]` or `{"files": [...]}`; an unreadable manifest lists nothing,
        // so every file is refused rather than guessed at.
        let listed: Vec<String> = serde_json::from_slice::<serde_json::Value>(&manifest)
            .ok()
            .and_then(|value| match value {
                serde_json::Value::Array(files) => Some(
                    files
                        .iter()
                        .filter_map(|f| f.as_str().map(str::to_owned))
                        .collect(),
                ),
                serde_json::Value::Object(mut map) => map
                    .remove("files")
                    .and_then(|files| files.as_array().cloned())
                    .map(|files| {
                        files
                            .iter()
                            .filter_map(|f| f.as_str().map(str::to_owned))
                            .collect()
                    }),
                _ => None,
            })
            .unwrap_or_default();
        let wanted = relative.to_string_lossy().replace('\\', "/");
        if !listed.iter().any(|entry| entry == &wanted) {
            return (StatusCode::NOT_FOUND, "Not found").into_response();
        }
    }
    let Ok(canonical_dir) = std::fs::canonicalize(&dir) else {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    };
    let candidate = canonical_dir.join(relative);
    let Ok(canonical) = std::fs::canonicalize(&candidate) else {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    };
    if !canonical.starts_with(&canonical_dir) || !canonical.is_file() {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    }
    let Ok(bytes) = tokio::fs::read(&canonical).await else {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    };
    if bytes.len() as u64 > 64 * 1024 * 1024 {
        return (StatusCode::PAYLOAD_TOO_LARGE, "File too large").into_response();
    }
    let cache = if looks_hashed(file_name)
        && relative.extension().and_then(|e| e.to_str()) != Some("html")
    {
        "public, max-age=31536000, immutable"
    } else {
        "no-store"
    };
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type(&canonical))
        .header(header::CACHE_CONTROL, cache)
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(
            header::CONTENT_SECURITY_POLICY,
            "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; \
             style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; \
             connect-src 'self' wss: https:; font-src 'self' data:; \
             worker-src 'self' blob:; object-src 'none'; base-uri 'none'; \
             frame-ancestors 'none'",
        )
        .body(Body::from(bytes))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

#[cfg(test)]
#[path = "web_tests.rs"]
mod tests;
