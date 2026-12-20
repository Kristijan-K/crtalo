//! The tunnel provider behind browser delivery (milestone C, docs/next/web-share.md):
//! a small interface — start, readiness, origin, status, shutdown, profile teardown —
//! with the real OpenTunnel SDK implementation and a fake one for tests.
//!
//! The provider attaches exactly one route, the apex `@`, to the dedicated browser
//! listener's loopback port. It never sees the service's MCP/API port, link secrets, or drawing
//! content: TLS terminates in the SDK process, the relay forwards ciphertext, and the
//! browser still authenticates with its own fragment secret (`web.rs`).
//!
//! Opt-in is explicit and layered: the service defaults to a provider (OpenTunnel,
//! no setup needed; `CRTALO_WEB_PROVIDER=off` turns it off for this service), and
//! each link opts in with `web_tunnel` — nothing is provisioned or attached until a
//! link is explicitly published. One isolated, durable Crtalo profile (`crtalo`, under the Crtalo data
//! folder's `opentunnel/` storage, 0700 like the link records) serves every published
//! link with one stable random hostname per installation.
use std::future::Future;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// The SDK profile Crtalo owns. Lowercase letters and hyphens only (the SDK requires it).
pub const PROFILE: &str = "crtalo";
/// The one route name the provider attaches, to the browser listener and nothing else.
/// `@` is the SDK's apex route: SNI `<hostname>` uses it, so the published origin is
/// exactly `https://<hostname>` from SDK state (a named route would live at
/// `<route>.<hostname>` instead, and the apex would have no route at all).
pub const ROUTE_NAME: &str = "@";
const READY_TIMEOUT: Duration = Duration::from_secs(30);

type Fut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Which tunnel provider the service is configured to use. The enum's own default is
/// `Off` (a library/test host stays local-only until configured); the service layer
/// maps an unset `CRTALO_WEB_PROVIDER` to `OpenTunnel` for no-setup publishing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProviderKind {
    #[default]
    Off,
    OpenTunnel,
}

impl ProviderKind {
    pub fn parse(text: &str) -> Result<Self, String> {
        match text {
            "off" | "none" | "" => Ok(ProviderKind::Off),
            "opentunnel" => Ok(ProviderKind::OpenTunnel),
            other => Err(format!(
                "web provider must be off or opentunnel, not {other:?}"
            )),
        }
    }

    /// The provider for a `CRTALO_WEB_PROVIDER` value: unset means OpenTunnel (the
    /// no-setup default, provisioned lazily on first explicit publish), while an
    /// explicitly set value is parsed as before — `off`/`none`/`""` keep the
    /// service local-only and anything else is refused by name.
    pub fn from_env_value(value: Option<&str>) -> Result<Self, String> {
        match value {
            None => Ok(ProviderKind::OpenTunnel),
            Some(text) => Self::parse(text),
        }
    }
}

/// A running tunnel attachment: origin and status for the owner, and a shutdown that
/// detaches before anything else is released.
pub trait ProviderSession: Send + Sync {
    /// The public origin (`https://<hostname>`), derived from provider state.
    fn origin(&self) -> String;
    /// `ready`, `starting` or `unavailable` — what the owner UI and API report.
    fn state_label(&self) -> &'static str;
    fn shutdown(self: Arc<Self>) -> Fut<'static, Result<(), String>>;
}

/// Starts tunnel attachments to a loopback target and tears the profile down.
pub trait TunnelProvider: Send + Sync {
    fn start<'a>(&'a self, target: SocketAddr)
    -> Fut<'a, Result<Arc<dyn ProviderSession>, String>>;
    /// Deletes the tunnel on the server and removes the local credentials. With the real
    /// SDK this needs the provider API reachable; on failure the local profile is kept
    /// (the SDK deletes server-side first, so nothing is orphaned silently).
    fn remove_profile<'a>(&'a self) -> Fut<'a, Result<(), String>>;
}

/// The routes the real provider attaches: exactly one, to the loopback browser listener.
/// (The test and the `start` guard both pin this: the MCP port is never a target.)
pub fn routes_for(target: SocketAddr) -> opentunnel::Routes {
    [(
        ROUTE_NAME.to_string(),
        opentunnel::Route::new(target.to_string()),
    )]
    .into()
}

fn short(error: impl std::fmt::Display) -> String {
    let text = error.to_string();
    text.chars().take(300).collect()
}

/// Probes the loopback listener the way the public page will arrive: a plain HTTP request
/// must get an answer (200 with a build, 404 with none configured) before an origin is
/// offered. A WebSocket handshake is covered by the loopback tests against `web.rs`.
async fn verify_listener(target: SocketAddr) -> Result<(), String> {
    let mut stream = tokio::time::timeout(
        Duration::from_secs(3),
        tokio::net::TcpStream::connect(target),
    )
    .await
    .map_err(|_| "timed out reaching the browser listener".to_owned())?
    .map_err(|e| format!("cannot reach the browser listener at {target}: {e}"))?;
    let request = format!("GET / HTTP/1.1\r\nHost: {target}\r\nConnection: close\r\n\r\n");
    stream
        .write_all(request.as_bytes())
        .await
        .map_err(|e| format!("cannot ask the browser listener: {e}"))?;
    let mut buf = [0u8; 512];
    let read = tokio::time::timeout(Duration::from_secs(3), stream.read(&mut buf)).await;
    let read = read
        .map_err(|_| "timed out waiting for the browser listener".to_owned())?
        .map_err(|e| format!("cannot read from the browser listener: {e}"))?;
    let text = String::from_utf8_lossy(&buf[..read]);
    let status: u16 = text
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .ok_or_else(|| "the browser listener answered garbage".to_owned())?;
    match status {
        200 | 404 => Ok(()),
        other => Err(format!("the browser listener answered HTTP {other}")),
    }
}

// ---------------------------------------------------------------------------
// The real provider: OpenTunnel SDK, pinned in Cargo.toml
// ---------------------------------------------------------------------------

pub struct OpenTunnelProvider {
    client: opentunnel::Client,
}

impl OpenTunnelProvider {
    /// `storage_root` is the SDK storage root (the folder holding profile folders);
    /// `api` optionally overrides the provider API base URL (isolated test setups).
    pub fn new(storage_root: PathBuf, api: Option<reqwest::Url>) -> Self {
        let client = opentunnel::Client::new(opentunnel::ClientOptions {
            api,
            storage: Some(opentunnel::Storage::at(storage_root)),
            ca_cert: None,
        });
        Self { client }
    }
}

impl TunnelProvider for OpenTunnelProvider {
    fn start<'a>(
        &'a self,
        target: SocketAddr,
    ) -> Fut<'a, Result<Arc<dyn ProviderSession>, String>> {
        Box::pin(async move {
            if !target.ip().is_loopback() {
                return Err("the tunnel target must be the loopback browser listener".into());
            }
            // One durable profile per installation: ensure() creates it once (stable
            // random hostname) and reuses/reissues its certificate afterwards.
            let identity = self
                .client
                .ensure(PROFILE)
                .await
                .map_err(|e| format!("OpenTunnel profile: {}", short(e)))?;
            let tunnel = self
                .client
                .connect(PROFILE, routes_for(target))
                .map_err(|e| format!("OpenTunnel attach: {}", short(e)))?;
            match tokio::time::timeout(READY_TIMEOUT, tunnel.ready()).await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => {
                    let _ = tunnel.close().await;
                    return Err(format!("OpenTunnel did not attach: {}", short(e)));
                }
                Err(_) => {
                    let _ = tunnel.close().await;
                    return Err("OpenTunnel did not attach in time".into());
                }
            }
            if let Err(e) = verify_listener(target).await {
                let _ = tunnel.close().await;
                return Err(e);
            }
            let origin = format!("https://{}", identity.hostname);
            Ok(Arc::new(OpenTunnelSession {
                tunnel: Mutex::new(Some(tunnel)),
                origin,
            }) as Arc<dyn ProviderSession>)
        })
    }

    fn remove_profile<'a>(&'a self) -> Fut<'a, Result<(), String>> {
        Box::pin(async move {
            self.client
                .remove(PROFILE)
                .await
                .map_err(|e| format!("OpenTunnel teardown: {}", short(e)))
        })
    }
}

struct OpenTunnelSession {
    tunnel: Mutex<Option<opentunnel::Tunnel>>,
    origin: String,
}

impl ProviderSession for OpenTunnelSession {
    fn origin(&self) -> String {
        self.origin.clone()
    }

    fn state_label(&self) -> &'static str {
        let state = self
            .tunnel
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().map(|tunnel| tunnel.status().state));
        match state {
            Some(opentunnel::State::Connected) => "ready",
            Some(opentunnel::State::Stopped) | None => "unavailable",
            Some(_) => "starting",
        }
    }

    fn shutdown(self: Arc<Self>) -> Fut<'static, Result<(), String>> {
        Box::pin(async move {
            let tunnel = self.tunnel.lock().ok().and_then(|mut slot| slot.take());
            match tunnel {
                Some(tunnel) => tunnel.close().await.map_err(short),
                None => Ok(()),
            }
        })
    }
}

// ---------------------------------------------------------------------------
// The fake provider (tests): durable hostname in its own folder, scriptable failures
// ---------------------------------------------------------------------------

#[cfg(test)]
pub struct FakeProvider {
    storage: PathBuf,
    state: Arc<Mutex<FakeState>>,
}

#[cfg(test)]
#[derive(Default)]
struct FakeState {
    fail_starts: u32,
    starts: u32,
    shutdowns: u32,
    targets: Vec<SocketAddr>,
}

#[cfg(test)]
impl FakeProvider {
    pub fn new(storage: PathBuf) -> Self {
        Self {
            storage,
            state: Arc::new(Mutex::new(FakeState::default())),
        }
    }

    pub fn fail_next_starts(&self, count: u32) {
        if let Ok(mut state) = self.state.lock() {
            state.fail_starts = count;
        }
    }

    pub fn starts(&self) -> u32 {
        self.state.lock().map(|state| state.starts).unwrap_or(0)
    }

    pub fn shutdowns(&self) -> u32 {
        self.state.lock().map(|state| state.shutdowns).unwrap_or(0)
    }

    pub fn targets(&self) -> Vec<SocketAddr> {
        self.state
            .lock()
            .map(|state| state.targets.clone())
            .unwrap_or_default()
    }

    fn hostname(&self) -> String {
        let file = self.storage.join("hostname");
        if let Ok(text) = std::fs::read_to_string(&file) {
            let text = text.trim();
            if !text.is_empty() {
                return text.to_owned();
            }
        }
        let host = format!("crtalo-{}.test", uuid::Uuid::new_v4().simple());
        let _ = std::fs::create_dir_all(&self.storage);
        let _ = std::fs::write(&file, format!("{host}\n"));
        host
    }
}

#[cfg(test)]
impl TunnelProvider for FakeProvider {
    fn start<'a>(
        &'a self,
        target: SocketAddr,
    ) -> Fut<'a, Result<Arc<dyn ProviderSession>, String>> {
        Box::pin(async move {
            if !target.ip().is_loopback() {
                return Err("fake provider: target must be loopback".into());
            }
            {
                let mut state = self
                    .state
                    .lock()
                    .map_err(|_| "fake provider lock".to_owned())?;
                state.starts += 1;
                state.targets.push(target);
                if state.fail_starts > 0 {
                    state.fail_starts -= 1;
                    return Err("fake provider: scripted start failure".into());
                }
            }
            verify_listener(target).await?;
            Ok(Arc::new(FakeSession {
                origin: format!("https://{}", self.hostname()),
                provider: Arc::new(FakeShared {
                    storage: self.storage.clone(),
                }),
                shutdowns: self.state.clone(),
            }) as Arc<dyn ProviderSession>)
        })
    }

    fn remove_profile<'a>(&'a self) -> Fut<'a, Result<(), String>> {
        Box::pin(async move {
            let _ = std::fs::remove_file(self.storage.join("hostname"));
            Ok(())
        })
    }
}

#[cfg(test)]
struct FakeShared {
    storage: PathBuf,
}

#[cfg(test)]
struct FakeSession {
    origin: String,
    provider: Arc<FakeShared>,
    shutdowns: Arc<Mutex<FakeState>>,
}

#[cfg(test)]
impl ProviderSession for FakeSession {
    fn origin(&self) -> String {
        self.origin.clone()
    }

    fn state_label(&self) -> &'static str {
        "ready"
    }

    fn shutdown(self: Arc<Self>) -> Fut<'static, Result<(), String>> {
        Box::pin(async move {
            let _ = self.provider.storage.join("hostname");
            if let Ok(mut state) = self.shutdowns.lock() {
                state.shutdowns += 1;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
#[path = "web_provider_tests.rs"]
mod tests;
