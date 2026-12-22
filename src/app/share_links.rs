//! Persistent Live Share links in the editor (docs/next/persistent-share-links.md, sections 9 and
//! 14): the Share chooser, the persistent link form and File → Live connections.
//!
//! Every dialog works through a `LinkBackend`: the Crtalo service's loopback API while the service
//! runs, and the link records on disk while it does not. Off the service a link can be paused,
//! resumed, renewed, rotated, switched to view-only or revoked, but not created or joined. Jobs run
//! on a worker thread, so the window never waits for the service; results come back through
//! `share_links_poll`, which runs once per frame.
use super::collab::CollabRole;
use super::{AppState, Modal};
use crate::assets::Assets;
use crate::collab::AccessMode;
use crate::collab::client::{Dial, GuestSession};
use crate::collab::links::{
    Lifetime, LinkRecord, LinkState, LinkStore, ServiceApi, running_service,
};
use crate::collab::service_host::access_name;
use crate::collab::{JoinTicket, PeerInfo};
use crate::service_manager;
use rune::{ClipboardContent, TextEdit, Tx};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// A link that ends within this many milliseconds is highlighted and offers **Renew**.
pub const RENEW_WITHIN_MS: u64 = 3 * 24 * 60 * 60 * 1000;
/// How often the dialog refreshes while it is open, and how often the window looks otherwise.
const REFRESH_OPEN: Duration = Duration::from_secs(2);
const REFRESH_CLOSED: Duration = Duration::from_secs(30);
const DAY_MS: u64 = 24 * 60 * 60 * 1000;
/// The guest limit a new persistent link starts with.
pub const DEFAULT_MAX_GUESTS: u32 = 8;
/// Said when a persistent link is created while the service is not running.
pub const SERVICE_NEEDED: &str =
    "The Crtalo service is not running, so a persistent link cannot be created or joined yet.";

/// What a person asks of one link. Every op is a write except `Ticket`, which reads the link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkOp {
    Create {
        drawing: PathBuf,
        label: String,
        view_only: bool,
        lifetime: Lifetime,
        max_guests: u32,
        enable_web: bool,
    },
    Ticket(String),
    Pause(String),
    Resume(String),
    SetAccess {
        id: String,
        view_only: bool,
    },
    Renew(String),
    Rotate(String),
    /// Turns browser access on (always view-only) and copies the web link.
    EnableWeb {
        id: String,
    },
    /// Copies the link's current browser URL.
    WebTicket(String),
    RotateWeb(String),
    DisableWeb(String),
    /// Publishes (or stops publishing) the web link through the tunnel provider.
    SetWebTunnel {
        id: String,
        on: bool,
    },
    Revoke(String),
    Kick {
        id: String,
        peer: String,
    },
    StopAll,
}

/// Where the dialog's answers come from. The service's API is the authority while it runs.
pub trait LinkBackend: Send + Sync {
    /// Whether the Crtalo service answers. Persistent links are created and joined only through it.
    fn online(&self) -> bool;
    /// Every link in the API's JSON shape (see `share_link_json` in service.rs).
    fn list(&self) -> Result<Vec<Value>, String>;
    /// Applies one op. `Create` and `Ticket` return the `crtalo://join/…` link.
    fn apply(&self, op: &LinkOp) -> Result<Option<String>, String>;
    /// The link's join log, oldest first.
    fn join_log(&self, id: &str) -> Vec<String>;
    /// The active links of one drawing: not paused, not expired, and not missing.
    fn active_for(&self, drawing: &Path) -> Result<Vec<LinkRow>, String> {
        let key = canonical(drawing).to_string_lossy().into_owned();
        Ok(self
            .list()?
            .iter()
            .filter_map(LinkRow::from_json)
            .filter(|row| row.drawing == key && row.status == "active")
            .collect())
    }
    /// The dial an owner's window joins with: the link's ticket and the owner's proof.
    fn owner_dial(&self, id: &str) -> Result<Dial, String>;
}

/// The Crtalo service's loopback API, behind its token.
pub struct ServiceBackend {
    api: ServiceApi,
}

impl ServiceBackend {
    fn ticket(&self, id: &str) -> Result<String, String> {
        let reply = self
            .api
            .expect("GET", &format!("/share/links/{id}/link"), None)?;
        reply["link"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| "The Crtalo service sent no link".to_owned())
    }
}

impl LinkBackend for ServiceBackend {
    fn online(&self) -> bool {
        true
    }

    fn list(&self) -> Result<Vec<Value>, String> {
        let reply = self.api.expect("GET", "/share/links", None)?;
        Ok(reply["links"].as_array().cloned().unwrap_or_default())
    }

    fn apply(&self, op: &LinkOp) -> Result<Option<String>, String> {
        let path = |id: &str, tail: &str| format!("/share/links/{id}{tail}");
        let done = |result: Result<Value, String>| result.map(|_| None);
        match op {
            LinkOp::Create {
                drawing,
                label,
                view_only,
                lifetime,
                max_guests,
                enable_web,
            } => {
                let body = json!({
                    "drawing": drawing.to_string_lossy(),
                    "label": label,
                    "access": access_name(access_of(*view_only)),
                    "lifetime": format!("{}d", lifetime.days()),
                    "max_guests": max_guests,
                });
                let made = self.api.expect("POST", "/share/links", Some(&body))?;
                let id = made["id"].as_str().unwrap_or_default().to_owned();
                if *enable_web {
                    let reply = self
                        .api
                        .expect("POST", &path(&id, "/web"), Some(&json!({})))?;
                    Ok(Some(
                        reply["web_url"]
                            .as_str()
                            .map(str::to_owned)
                            .unwrap_or_default(),
                    ))
                } else {
                    self.ticket(&id).map(Some)
                }
            }
            LinkOp::Ticket(id) => self.ticket(id).map(Some),
            LinkOp::Pause(id) => done(self.api.expect(
                "PATCH",
                &path(id, ""),
                Some(&json!({"state": "paused"})),
            )),
            LinkOp::Resume(id) => done(self.api.expect(
                "PATCH",
                &path(id, ""),
                Some(&json!({"state": "active"})),
            )),
            LinkOp::SetAccess { id, view_only } => done(self.api.expect(
                "PATCH",
                &path(id, ""),
                Some(&json!({"access": access_name(access_of(*view_only))})),
            )),
            LinkOp::Renew(id) => done(self.api.expect("POST", &path(id, "/renew"), None)),
            LinkOp::Rotate(id) => done(self.api.expect("POST", &path(id, "/rotate"), None)),
            LinkOp::EnableWeb { id } => {
                let reply = self
                    .api
                    .expect("POST", &path(id, "/web"), Some(&json!({})))?;
                Ok(Some(
                    reply["web_url"]
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_default(),
                ))
            }
            LinkOp::WebTicket(id) => {
                let reply = self.api.expect("GET", &path(id, "/web"), None)?;
                Ok(Some(
                    reply["web_url"]
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_default(),
                ))
            }
            LinkOp::RotateWeb(id) => {
                let reply = self.api.expect("POST", &path(id, "/web/rotate"), None)?;
                Ok(Some(
                    reply["web_url"]
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_default(),
                ))
            }
            LinkOp::DisableWeb(id) => done(self.api.expect("DELETE", &path(id, "/web"), None)),
            LinkOp::SetWebTunnel { id, on } => done(self.api.expect(
                "PATCH",
                &path(id, ""),
                Some(&json!({"web_tunnel": on})),
            )),
            LinkOp::Revoke(id) => done(self.api.expect("DELETE", &path(id, ""), None)),
            LinkOp::Kick { id, peer } => done(self.api.expect(
                "POST",
                &path(id, &format!("/kick/{peer}")),
                None,
            )),
            LinkOp::StopAll => done(self.api.expect("POST", "/share/stop-all", None)),
        }
    }

    fn active_for(&self, drawing: &Path) -> Result<Vec<LinkRow>, String> {
        let path = percent_encode(&canonical(drawing).to_string_lossy());
        let reply =
            self.api
                .expect("GET", &format!("/share/links/by-drawing?path={path}"), None)?;
        Ok(reply["links"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(LinkRow::from_json)
            .filter(|row| row.status == "active")
            .collect())
    }

    fn owner_dial(&self, id: &str) -> Result<Dial, String> {
        let JoinTicket::Persistent(ticket) = JoinTicket::decode(&self.ticket(id)?)? else {
            return Err("The Crtalo service sent a link that is not persistent".into());
        };
        let mut dial = Dial::persistent(&ticket);
        dial.owner_proof = Some(LinkStore::default_store().get(id)?.owner_secret);
        Ok(dial)
    }

    fn join_log(&self, id: &str) -> Vec<String> {
        LinkStore::default_store().join_log(id)
    }
}

/// The records on disk, for when the service is not running. It refuses what needs the service.
pub struct StoreBackend {
    store: LinkStore,
}

impl LinkBackend for StoreBackend {
    fn online(&self) -> bool {
        false
    }

    fn list(&self) -> Result<Vec<Value>, String> {
        let now = now_ms();
        Ok(self
            .store
            .list()?
            .links
            .iter()
            .map(|record| record_json(record, now))
            .collect())
    }

    fn apply(&self, op: &LinkOp) -> Result<Option<String>, String> {
        let now = now_ms();
        match op {
            LinkOp::Create { .. } => Err(SERVICE_NEEDED.into()),
            LinkOp::Ticket(id) => {
                let endpoint = self.store.endpoint_key()?.public();
                Ok(Some(self.store.get(id)?.ticket(endpoint, None)))
            }
            LinkOp::Pause(id) => self.store.set_state(id, LinkState::Paused).map(|_| None),
            LinkOp::Resume(id) => self.store.set_state(id, LinkState::Active).map(|_| None),
            LinkOp::SetAccess { id, view_only } => self
                .store
                .set_access(id, access_of(*view_only))
                .map(|_| None),
            LinkOp::Renew(id) => self.store.renew(id, now).map(|_| None),
            LinkOp::Rotate(id) => self.store.rotate(id).map(|_| None),
            // The browser listener lives in the service; offline a link can only be
            // reconfigured on disk (it takes effect when the service next runs).
            LinkOp::EnableWeb { .. } | LinkOp::WebTicket(_) => Err(SERVICE_NEEDED.into()),
            LinkOp::RotateWeb(id) => self.store.rotate_web(id).map(|_| None),
            LinkOp::DisableWeb(id) => self.store.disable_web(id).map(|_| None),
            // Publishing needs the service's tunnel; offline, queueing the flag on disk
            // would expose the drawing whenever the service next starts, long after the
            // click. Stopping a publication is safe to record offline.
            LinkOp::SetWebTunnel { on: true, .. } => Err(
                "The Crtalo service is not running, so the web link cannot be published yet. Start the service, then Publish."
                    .into(),
            ),
            LinkOp::SetWebTunnel { id, on: false } => {
                self.store.set_web_tunnel(id, false).map(|_| None)
            }
            LinkOp::Revoke(id) => self.store.revoke(id).map(|_| None),
            LinkOp::Kick { .. } => {
                Err("No one is connected: the Crtalo service is not running.".into())
            }
            LinkOp::StopAll => self.store.stop_all().map(|_| None),
        }
    }

    fn owner_dial(&self, _id: &str) -> Result<Dial, String> {
        Err(SERVICE_NEEDED.into())
    }

    fn join_log(&self, id: &str) -> Vec<String> {
        self.store.join_log(id)
    }
}

fn access_of(view_only: bool) -> AccessMode {
    if view_only {
        AccessMode::ReadOnly
    } else {
        AccessMode::ReadWrite
    }
}

/// A record in the service's JSON shape, without participants (nobody is connected offline).
fn record_json(record: &LinkRecord, now: u64) -> Value {
    json!({
        "id": record.id,
        "label": record.label,
        "drawing": record.drawing,
        "state": match record.state { LinkState::Active => "active", LinkState::Paused => "paused" },
        "access": access_name(record.access),
        "web_enabled": record.web_enabled(),
        "web_access": record.web_access.word(),
        "web_tunnel": record.web_tunnel,
        // Offline nothing is published: a tunnelled record reads unavailable, never
        // loopback, so the dialog cannot claim a live publication the service is not serving.
        "web_status": if !record.web_enabled() {
            "off"
        } else if record.web_tunnel {
            "unavailable"
        } else {
            "loopback"
        },
        "web_origin": serde_json::Value::Null,
        "status": record.status(now).label(),
        "expires_unix_ms": record.expires_unix_ms,
        "lifetime_days": record.lifetime_days,
        "max_guests": record.max_guests,
        "last_join_unix_ms": record.last_join_unix_ms,
        "rotation": record.rotation,
        "participants": [],
    })
}

/// Someone connected to a link right now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Participant {
    pub id: String,
    pub name: String,
    pub transport: String,
    pub owner: bool,
}

/// One persistent link as the dialog shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkRow {
    pub id: String,
    pub label: String,
    /// The canonical path of the drawing the link shares.
    pub drawing: String,
    pub drawing_name: String,
    /// `active` or `paused`.
    pub state: String,
    /// `active`, `paused`, `expired` or `drawing missing`.
    pub status: String,
    pub view_only: bool,
    /// Browser access is enabled for this link.
    pub web_enabled: bool,
    /// The owner opted in to publishing this link's web address through a tunnel.
    pub web_tunnel: bool,
    /// `off`, `loopback`, `starting`, `ready` or `unavailable`.
    pub web_status: String,
    pub expires_unix_ms: u64,
    pub last_join_unix_ms: Option<u64>,
    pub max_guests: u32,
    pub participants: Vec<Participant>,
}

impl LinkRow {
    /// Reads one link from the API's JSON shape. A row without an id or drawing is skipped.
    pub fn from_json(value: &Value) -> Option<Self> {
        let drawing = value["drawing"].as_str()?.to_owned();
        let participants = value["participants"]
            .as_array()
            .map(|list| {
                list.iter()
                    .map(|p| Participant {
                        id: p["id"].as_str().unwrap_or_default().to_owned(),
                        name: p["name"].as_str().unwrap_or_default().to_owned(),
                        transport: p["transport"].as_str().unwrap_or_default().to_owned(),
                        owner: p["owner"].as_bool().unwrap_or(false),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some(Self {
            id: value["id"].as_str()?.to_owned(),
            label: value["label"].as_str().unwrap_or_default().to_owned(),
            drawing_name: Path::new(&drawing)
                .file_name()
                .map_or_else(|| drawing.clone(), |n| n.to_string_lossy().into_owned()),
            state: value["state"].as_str().unwrap_or("active").to_owned(),
            status: value["status"].as_str().unwrap_or("active").to_owned(),
            view_only: value["access"].as_str() == Some("view_only"),
            web_enabled: value["web_enabled"].as_bool().unwrap_or(false),
            web_tunnel: value["web_tunnel"].as_bool().unwrap_or(false),
            web_status: value["web_status"].as_str().unwrap_or("off").to_owned(),
            expires_unix_ms: value["expires_unix_ms"].as_u64().unwrap_or(0),
            last_join_unix_ms: value["last_join_unix_ms"].as_u64(),
            max_guests: value["max_guests"].as_u64().unwrap_or(0) as u32,
            participants,
            drawing,
        })
    }

    pub fn paused(&self) -> bool {
        self.state == "paused"
    }

    /// What the dialog says the link is doing. Off the service an active link reads offline.
    pub fn state_text(&self, online: bool) -> &'static str {
        match self.status.as_str() {
            "paused" => "Paused",
            "expired" => "Expired",
            "drawing missing" => "Drawing missing",
            _ if online => "Active",
            _ => "Service offline",
        }
    }

    /// Whether an active link ends within three days, so the owner should renew it.
    pub fn expiring_soon(&self, now: u64) -> bool {
        self.status == "active"
            && self.expires_unix_ms > now
            && self.expires_unix_ms - now <= RENEW_WITHIN_MS
    }

    /// `Expires in 3 days`, `Expires today`, or `Expired`.
    pub fn expiry_text(&self, now: u64) -> String {
        if self.expires_unix_ms <= now {
            return "Expired".into();
        }
        let left = self.expires_unix_ms - now;
        match left.div_ceil(DAY_MS) {
            1 if left <= DAY_MS / 2 => "Expires today".into(),
            1 => "Expires in 1 day".into(),
            days => format!("Expires in {days} days"),
        }
    }
}

/// What the service says about the open drawing.
pub enum Linked {
    /// No active link: the drawing is the window's to write.
    None,
    /// A link exists but the service does not answer: the window writes the drawing until it does.
    Offline(String),
    /// An active link on a running service: the window joins it as the owner.
    Live { dial: Dial },
}

/// Where the open drawing stands with the service, and how this window holds it.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum Phase {
    #[default]
    Idle,
    /// The drawing's links are being looked up: the window neither writes nor leases it yet.
    Checking,
    /// Not linked: an ordinary window with its writer lease.
    Local,
    /// Linked, and the service is not running: an ordinary window with a banner.
    Offline(String),
    /// Linked and joined as the owner: the service writes the drawing.
    Live,
}

#[derive(Clone, Debug, Default)]
pub struct Watch {
    /// The open drawing the phase is for.
    pub path: Option<PathBuf>,
    pub phase: Phase,
    pub checked: Option<Instant>,
}

/// How long a window waits for the service to answer a link check before it treats the service as unreachable.
pub const CHECK_WITHIN: Duration = Duration::from_millis(1500);

/// Reads the active links of one drawing from the records on disk.
pub type LocalRows = Arc<dyn Fn(&Path) -> Vec<LinkRow> + Send + Sync>;

/// How often a window whose drawing is linked but unreachable looks for the service again.
const OFFLINE_RECHECK: Duration = Duration::from_secs(2);

/// The outcome of one background job, handed back to the window.
pub enum Done {
    Listed {
        rows: Vec<LinkRow>,
        online: bool,
        drawing: Option<PathBuf>,
        logs: Vec<(String, Vec<String>)>,
    },
    /// A `crtalo://join/…` link to copy, and what to say about it.
    Link {
        link: String,
        message: String,
        /// Whether the link was just created, so the window now joins it as the owner.
        created: bool,
    },
    /// The link check of the drawing a window asked about.
    Checked {
        path: PathBuf,
        result: Result<Linked, String>,
    },
    Applied(String),
    /// A persistent link was asked for while the service is not running: whether it is installed.
    NeedService(bool),
    Failed(String),
}

enum Job {
    Check {
        path: PathBuf,
        local: LocalRows,
    },
    Refresh {
        drawing: Option<PathBuf>,
        logs: Vec<String>,
    },
    Link(LinkOp),
    InstallService,
    StartService,
}

/// How the window reaches its links. Tests replace it with a fake.
pub type Connector = Arc<dyn Fn() -> Arc<dyn LinkBackend> + Send + Sync>;

/// The Live connections state, kept on the window.
pub struct ShareLinks {
    connect: Connector,
    /// Whether the service is installed, asked when a persistent link waits on it. Tests say no.
    installed: fn() -> bool,
    /// Run jobs on the calling thread (tests). The window runs them on a worker thread.
    pub inline: bool,
    pub rows: Vec<LinkRow>,
    /// Whether the service answered the last refresh.
    pub online: bool,
    pub listed: bool,
    /// The canonical path of the drawing the last listing was asked for, to find its link.
    pub drawing: Option<PathBuf>,
    /// The open drawing the last refresh was asked for. A different open drawing refreshes at once.
    requested: Option<PathBuf>,
    pub message: Option<String>,
    pub error: Option<String>,
    /// Keys of the expanded parts of rows: `now:<id>` and `log:<id>`.
    pub expanded: HashSet<String>,
    pub logs: HashMap<String, Vec<String>>,
    /// The link whose **Revoke** is waiting for a second press.
    pub confirm_revoke: Option<String>,
    /// `Some(installed)` after a persistent link was asked for while the service is not running.
    pub service_need: Option<bool>,
    pub label: TextEdit,
    pub view_only: bool,
    pub lifetime: Lifetime,
    pub max_guests: u32,
    pub enable_web: bool,
    /// The open drawing's link state, followed by `AppState::follow_drawing`.
    pub watch: Watch,
    /// Reads a drawing's links from the records on disk, before the service is asked.
    pub local: LocalRows,
    /// Runs `crtalo service ...` for the Install and Start buttons. Tests put a fake here.
    pub service: ServiceCommand,
    pending: usize,
    refresh_now: bool,
    last_refresh: Option<Instant>,
    tx: mpsc::Sender<Done>,
    rx: mpsc::Receiver<Done>,
}

impl Default for ShareLinks {
    fn default() -> Self {
        Self::with_connector(default_connector())
    }
}

/// How long a headless run (`--snap`, `--script`, ...) waits for a `--join` to be connected or refused
/// before its events run. A room that does not answer in time is reported as the run's error.
pub const SNAPSHOT_JOIN_WAIT: Duration = Duration::from_secs(30);

/// The real connector: the running service if it answers, else the records on disk.
pub fn default_connector() -> Connector {
    Arc::new(|| -> Arc<dyn LinkBackend> {
        // An invalid CRTALO_SERVICE_PORT is said on stderr; the records on disk answer instead.
        if let Err(message) = crate::bridge::service_port_override() {
            eprintln!("Crtalo: {message}");
        }
        match running_service() {
            Some(api) => Arc::new(ServiceBackend { api }),
            None => Arc::new(StoreBackend {
                store: LinkStore::default_store(),
            }),
        }
    })
}

impl ShareLinks {
    /// A state whose backend is `connect`. The window runs jobs on a worker thread; tests set
    /// `inline` so a job's result is ready when they poll.
    pub fn with_connector(connect: Connector) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            connect,
            installed: service_installed,
            inline: false,
            rows: Vec::new(),
            online: false,
            listed: false,
            drawing: None,
            requested: None,
            message: None,
            error: None,
            expanded: HashSet::new(),
            logs: HashMap::new(),
            confirm_revoke: None,
            service_need: None,
            label: TextEdit::new(String::new()),
            view_only: false,
            lifetime: Lifetime::default(),
            max_guests: DEFAULT_MAX_GUESTS,
            enable_web: false,
            watch: Watch::default(),
            local: Arc::new(|path| local_rows(&LinkStore::default_store(), path)),
            service: Arc::new(service_command),
            pending: 0,
            refresh_now: false,
            last_refresh: None,
            tx,
            rx,
        }
    }

    /// Looks up the links of the open drawing.
    fn check(&mut self, path: PathBuf) {
        self.watch.checked = Some(Instant::now());
        let local = Arc::clone(&self.local);
        self.run(Job::Check { path, local });
    }

    fn run(&mut self, job: Job) {
        self.pending += 1;
        let connect = self.connect.clone();
        let installed = self.installed;
        let service = Arc::clone(&self.service);
        let tx = self.tx.clone();
        let work = move || {
            let done = execute(&connect, installed, &service, job);
            let _ = tx.send(done);
        };
        if self.inline {
            work();
        } else {
            thread::spawn(work);
        }
    }
}

fn execute(
    connect: &Connector,
    installed: fn() -> bool,
    service: &ServiceCommand,
    job: Job,
) -> Done {
    match job {
        Job::Refresh { drawing, logs } => {
            let backend = connect();
            match backend.list() {
                Ok(values) => Done::Listed {
                    rows: values.iter().filter_map(LinkRow::from_json).collect(),
                    online: backend.online(),
                    drawing: drawing.map(|p| canonical(&p)),
                    logs: logs
                        .into_iter()
                        .map(|id| {
                            let lines = backend.join_log(&id);
                            (id, lines)
                        })
                        .collect(),
                },
                Err(e) => Done::Failed(e),
            }
        }
        Job::Link(op) => {
            let backend = connect();
            if matches!(op, LinkOp::Create { .. }) && !backend.online() {
                return Done::NeedService(installed());
            }
            let message = done_text(&op);
            let created = matches!(op, LinkOp::Create { .. });
            match backend.apply(&op) {
                Ok(Some(link)) => Done::Link {
                    link,
                    message,
                    created,
                },
                Ok(None) => Done::Applied(message),
                Err(e) => Done::Failed(e),
            }
        }
        Job::Check { path, local } => {
            let rows = local(&path);
            let Some(row) = rows.first() else {
                return Done::Checked {
                    path,
                    result: Ok(Linked::None),
                };
            };
            let label = row.label.clone();
            // The service is asked on its own thread, and the window waits no longer than CHECK_WITHIN.
            let (answer_tx, answer_rx) = mpsc::channel();
            let probe_connect = Arc::clone(connect);
            let probe_path = path.clone();
            let probe_label = label.clone();
            thread::spawn(move || {
                let backend = probe_connect();
                let result = if backend.online() {
                    backend
                        .active_for(&probe_path)
                        .and_then(|rows| match rows.first() {
                            None => Ok(Linked::None),
                            Some(row) => backend
                                .owner_dial(&row.id)
                                .map(|dial| Linked::Live { dial }),
                        })
                } else {
                    Ok(Linked::Offline(probe_label))
                };
                let _ = answer_tx.send(result);
            });
            let result = answer_rx
                .recv_timeout(CHECK_WITHIN)
                .unwrap_or(Ok(Linked::Offline(label)));
            Done::Checked { path, result }
        }
        Job::InstallService => match service(&["install", "--create-token"]) {
            Ok(text) => Done::Applied(first_line(
                &text,
                "The Crtalo service is installed and running.",
            )),
            Err(e) => Done::Failed(e),
        },
        Job::StartService => match service(&["start"]) {
            Ok(text) => Done::Applied(first_line(&text, "The Crtalo service is running.")),
            Err(e) => Done::Failed(e),
        },
    }
}

fn done_text(op: &LinkOp) -> String {
    match op {
        LinkOp::Create {
            enable_web: true, ..
        } => "Web browser link created and copied".into(),
        LinkOp::Create { .. } => "Persistent link created and copied".into(),
        LinkOp::Ticket(_) => "Link copied".into(),
        LinkOp::Pause(_) => "Link paused".into(),
        LinkOp::Resume(_) => "Link resumed".into(),
        LinkOp::SetAccess {
            view_only: true, ..
        } => "Link is view only".into(),
        LinkOp::SetAccess { .. } => "Link can edit".into(),
        LinkOp::Renew(_) => "Link renewed".into(),
        LinkOp::Rotate(_) => "Link rotated: the old link no longer works".into(),
        LinkOp::EnableWeb { .. } => "Browser access on: web link copied".into(),
        LinkOp::WebTicket(_) => "Web link copied".into(),
        LinkOp::RotateWeb(_) => "Web link rotated: the old web link no longer works".into(),
        LinkOp::DisableWeb(_) => "Browser access turned off".into(),
        LinkOp::SetWebTunnel { on: true, .. } => {
            "Publishing the web link through the tunnel".into()
        }
        LinkOp::SetWebTunnel { .. } => "Web link is no longer published".into(),
        LinkOp::Revoke(_) => "Link revoked".into(),
        LinkOp::Kick { .. } => "Guest removed".into(),
        LinkOp::StopAll => "Every link is paused".into(),
    }
}

fn first_line(text: &str, fallback: &str) -> String {
    text.lines()
        .find(|line| !line.trim().is_empty())
        .map_or_else(|| fallback.to_owned(), |line| line.trim().to_owned())
}

/// Whether the service is installed, so the form can say what it needs.
fn service_installed() -> bool {
    matches!(
        service_manager::status(&crate::paths::current()),
        service_manager::Status::Installed { .. }
    )
}

/// Runs `crtalo service <args>`: the Install and Start buttons, and their text or error.
pub type ServiceCommand = Arc<dyn Fn(&[&str]) -> Result<String, String> + Send + Sync>;

/// Runs `crtalo service <args>` with this program, so the install uses the CLI's own defaults.
fn service_command(args: &[&str]) -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| format!("Cannot find Crtalo: {e}"))?;
    let output = std::process::Command::new(exe)
        .arg("service")
        .args(args)
        .output()
        .map_err(|e| format!("Cannot run the Crtalo service command: {e}"))?;
    let out = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if output.status.success() {
        Ok(out)
    } else {
        let err = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        Err(if err.is_empty() { out } else { err })
    }
}

/// The active links of a drawing in the records on disk.
fn local_rows(store: &LinkStore, path: &Path) -> Vec<LinkRow> {
    let key = canonical(path).to_string_lossy().into_owned();
    let now = now_ms();
    store
        .list()
        .map(|listing| {
            listing
                .links
                .iter()
                .filter_map(|record| LinkRow::from_json(&record_json(record, now)))
                .filter(|row| row.drawing == key && row.status == "active")
                .collect()
        })
        .unwrap_or_default()
}

fn percent_encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// `15 Mar 2027`, in UTC. The dialog shows the day a link ends.
pub fn date_text(ms: u64) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    // Howard Hinnant's civil-from-days, for a day count since 1970-01-01.
    let z = (ms / DAY_MS) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{day} {} {year}", MONTHS[(month - 1) as usize])
}

/// The last join as a date and time in UTC, or "Never joined".
pub fn last_used_text(ms: Option<u64>) -> String {
    match ms {
        None => "Never joined".into(),
        Some(ms) => {
            let secs = ms / 1000;
            format!(
                "{} {:02}:{:02} UTC",
                date_text(ms),
                (secs % 86_400) / 3600,
                (secs % 3600) / 60
            )
        }
    }
}

impl AppState {
    /// Opens the Share chooser: a quick link, or a persistent one.
    pub fn open_share_chooser(&mut self) {
        self.popover = None;
        self.modal = Modal::ShareChoice;
    }

    /// Opens the persistent link form with the defaults: Can edit, 30 days, 8 guests.
    pub fn open_persistent_form(&mut self) {
        let title = self.store.document.meta.title.clone();
        self.share_links.label = TextEdit::new(title);
        self.share_links.view_only = false;
        self.share_links.lifetime = Lifetime::default();
        self.share_links.max_guests = DEFAULT_MAX_GUESTS;
        self.share_links.enable_web = false;
        self.share_links.service_need = None;
        self.share_links.error = None;
        self.modal = Modal::PersistentLink;
    }

    /// Opens the persistent link form pre-configured for a view-only web browser link.
    pub fn open_web_link_form(&mut self) {
        self.open_persistent_form();
        self.share_links.view_only = true;
        self.share_links.enable_web = true;
    }

    /// Opens File → Live connections and refreshes its list at once.
    pub fn open_live_connections(&mut self) {
        self.popover = None;
        self.modal = Modal::LiveConnections;
        self.share_links.error = None;
        self.share_links.refresh_now = true;
    }

    /// Asks for a persistent link of the open drawing. The drawing must be saved first, and
    /// persistent links must be allowed. Without the service the form offers to start it.
    pub fn create_persistent_link(&mut self) {
        if !self.settings.persistent_links {
            self.share_links.error =
                Some("Persistent links are off. Turn them on in Live connections.".into());
            return;
        }
        let Some(file) = self.file.clone() else {
            self.share_links.error =
                Some("Save the drawing first: a persistent link shares a saved file.".into());
            return;
        };
        self.share_links.service_need = None;
        let label = self.share_links.label.text.trim().to_owned();
        let op = LinkOp::Create {
            drawing: file,
            label,
            view_only: self.share_links.view_only,
            lifetime: self.share_links.lifetime,
            max_guests: self.share_links.max_guests,
            enable_web: self.share_links.enable_web,
        };
        self.share_links_run(op);
    }

    /// Runs one link op in the background. The result is shown when it lands.
    /// A headless run with `--join` waits here, before its events run, until the room connects or
    /// refuses the guest. A refusal or a timeout is left as the run's error, so the picture says why.
    pub(crate) fn wait_for_snapshot_join(&mut self) {
        let outcome = match &self.collab.role {
            Some(CollabRole::Guest(guest)) => guest.wait_for_join(SNAPSHOT_JOIN_WAIT),
            _ => return,
        };
        if let Err(message) = outcome {
            self.error = Some(message);
        }
    }

    pub fn share_links_run(&mut self, op: LinkOp) {
        self.share_links.error = None;
        self.share_links.message = None;
        self.share_links.confirm_revoke = None;
        self.share_links.run(Job::Link(op));
    }

    /// Installs the Crtalo service for this person and starts it, or only starts it when installed.
    pub fn share_links_service(&mut self, install: bool) {
        self.share_links.error = None;
        let job = if install {
            Job::InstallService
        } else {
            Job::StartService
        };
        self.share_links.run(job);
    }

    /// Whether this window is in a persistent room: it owns a linked drawing, or it joined by a
    /// persistent link. In such a room the service's own room peer is not a person.
    pub fn in_persistent_room(&self) -> bool {
        self.collab.owner
            || self
                .collab
                .last_ticket
                .as_deref()
                .is_some_and(|raw| matches!(JoinTicket::decode(raw), Ok(JoinTicket::Persistent(_))))
    }

    /// The room's participants as the Share popover lists them. In a persistent room the service's
    /// room peer (the host, but no person) is left out; a quick room lists its host as before.
    pub fn room_people(&self) -> Vec<&PeerInfo> {
        let persistent = self.in_persistent_room();
        self.collab
            .peers
            .iter()
            .filter(|peer| !(persistent && peer.is_host && peer.id != self.collab.my_peer_id))
            .collect()
    }

    /// How many people are in the room: what the Live button and PARTICIPANTS count.
    pub fn people_count(&self) -> usize {
        if self.in_persistent_room() {
            self.room_people()
                .len()
                .max(usize::from(self.collab.is_active()))
        } else {
            self.collab.peer_count()
        }
    }

    /// Pauses or resumes persistent links as a whole. Off pauses every link and refuses new ones.
    pub fn set_persistent_links_allowed(&mut self, allowed: bool) {
        self.settings.persistent_links = allowed;
        if !(self.snapshot_only || self.canvas_only) {
            match crate::ai::Settings::update(|s| s.persistent_links = allowed) {
                Ok(updated) => self.settings = updated,
                Err(e) => self.share_links.error = Some(e),
            }
        }
        if !allowed {
            self.share_links_run(LinkOp::StopAll);
        }
    }

    /// Opens or closes one expanded part of a link row: `now:<id>` or `log:<id>`.
    pub fn toggle_link_part(&mut self, key: String) {
        if !self.share_links.expanded.remove(&key) {
            self.share_links.expanded.insert(key);
        }
        self.share_links.refresh_now = true;
    }

    /// Drains finished jobs and refreshes the list on schedule. Returns whether anything changed.
    pub fn share_links_poll(&mut self, tx: &mut Tx) -> bool {
        let mut changed = self.share_links_drain(tx);
        self.follow_drawing();
        self.share_links_refresh_if_due();
        if self.share_links.inline {
            changed |= self.share_links_drain(tx);
        }
        changed
    }

    fn share_links_drain(&mut self, tx: &mut Tx) -> bool {
        let mut changed = false;
        while let Ok(done) = self.share_links.rx.try_recv() {
            changed = true;
            self.share_links.pending = self.share_links.pending.saturating_sub(1);
            match done {
                Done::Listed {
                    rows,
                    online,
                    drawing,
                    logs,
                } => {
                    self.share_links.rows = rows;
                    self.share_links.online = online;
                    self.share_links.listed = true;
                    self.share_links.drawing = drawing;
                    for (id, lines) in logs {
                        self.share_links.logs.insert(id, lines);
                    }
                }
                Done::Link {
                    link,
                    message,
                    created,
                } => {
                    tx.copy_rich(ClipboardContent::new(link));
                    self.status = message.clone();
                    self.share_links.message = Some(message);
                    self.share_links.refresh_now = true;
                    if self.modal == Modal::PersistentLink {
                        self.modal = Modal::LiveConnections;
                    }
                    if created {
                        // The new link is the drawing's: the window joins it as the owner.
                        self.share_links.watch = Watch {
                            path: self.file.clone(),
                            phase: Phase::Checking,
                            checked: None,
                        };
                        if let Some(path) = self.file.clone() {
                            self.share_links.check(path);
                        }
                    }
                }
                Done::Applied(message) => {
                    self.status = message.clone();
                    self.share_links.message = Some(message);
                    self.share_links.refresh_now = true;
                }
                Done::NeedService(installed) => {
                    self.share_links.service_need = Some(installed);
                }
                Done::Checked { path, result } => self.share_links_checked(path, result),
                Done::Failed(error) => {
                    self.share_links.error = Some(error);
                    self.share_links.refresh_now = true;
                }
            }
        }
        changed
    }

    fn share_links_refresh_if_due(&mut self) {
        if self.share_links.pending > 0 {
            return;
        }
        let every = if self.modal == Modal::LiveConnections {
            REFRESH_OPEN
        } else {
            REFRESH_CLOSED
        };
        let due = self
            .share_links
            .last_refresh
            .is_none_or(|at| at.elapsed() >= every);
        // A different open drawing needs its links listed at once, for the Share button's notice.
        let drawing_moved = self.share_links.requested != self.file;
        if !(due || self.share_links.refresh_now || drawing_moved) {
            return;
        }
        self.share_links.last_refresh = Some(Instant::now());
        self.share_links.refresh_now = false;
        self.share_links.requested = self.file.clone();
        let logs: Vec<String> = self
            .share_links
            .expanded
            .iter()
            .filter_map(|key| key.strip_prefix("log:").map(str::to_owned))
            .collect();
        let drawing = self.file.clone();
        self.share_links.run(Job::Refresh { drawing, logs });
    }

    /// Follows the open drawing. When it changes, its links are looked up; a window that was the
    /// owner of another drawing's room leaves that room. While the service is unreachable the
    /// lookup is repeated, so the window hands over as soon as the service answers.
    pub(super) fn follow_drawing(&mut self) {
        let file = self.file.clone();
        if self.share_links.watch.path == file {
            let offline = matches!(self.share_links.watch.phase, Phase::Offline(_));
            let due = self
                .share_links
                .watch
                .checked
                .is_none_or(|at| at.elapsed() >= OFFLINE_RECHECK);
            if offline
                && due
                && self.share_links.pending == 0
                && let Some(path) = file
            {
                self.check_drawing(path);
            }
            return;
        }
        if self.collab.is_owner() {
            self.stop_collab();
        }
        let phase = if file.is_some() {
            Phase::Checking
        } else {
            Phase::Idle
        };
        self.share_links.watch = Watch {
            path: file.clone(),
            phase,
            checked: None,
        };
        if let Some(path) = file {
            self.check_drawing(path);
        }
    }

    /// Starts the link check of a drawing. A test's window runs it at once, so its phase is never
    /// left at checking; the window itself runs it on its own threads.
    fn check_drawing(&mut self, path: PathBuf) {
        if !self.share_links.inline {
            self.share_links.check(path);
            return;
        }
        self.share_links.watch.checked = Some(Instant::now());
        let local = Arc::clone(&self.share_links.local);
        let connect = Arc::clone(&self.share_links.connect);
        let installed = self.share_links.installed;
        let service = Arc::clone(&self.share_links.service);
        if let Done::Checked { path, result } =
            execute(&connect, installed, &service, Job::Check { path, local })
        {
            self.share_links_checked(path, result);
        }
    }

    fn share_links_checked(&mut self, path: PathBuf, result: Result<Linked, String>) {
        let current = self.file.as_ref() == Some(&path)
            && self.share_links.watch.path.as_ref() == Some(&path);
        if !current {
            return;
        }
        match result {
            Ok(Linked::None) => {
                self.share_links.watch.phase = Phase::Local;
                self.tick_lease(Instant::now());
            }
            Ok(Linked::Offline(label)) => {
                self.share_links.watch.phase = Phase::Offline(label);
                self.tick_lease(Instant::now());
            }
            Ok(Linked::Live { dial }) => {
                if self.share_links.watch.phase != Phase::Live {
                    self.enter_owner(dial);
                }
            }
            Err(error) => {
                self.share_links.watch.phase = Phase::Local;
                self.share_links.error = Some(error);
                self.tick_lease(Instant::now());
            }
        }
    }

    /// Joins the service's room for the open drawing as its owner. The window first saves what
    /// it holds, so the service loads it, then lets go of its lease and writes nothing more.
    fn enter_owner(&mut self, dial: Dial) {
        let Some(path) = self.file.clone() else {
            return;
        };
        if let Some(p) = &self.persistence
            && let Err(e) = p.flush()
        {
            self.share_links.watch.phase = Phase::Local;
            self.error = Some(format!(
                "Save the drawing before linking it to the Crtalo service: {e}"
            ));
            return;
        }
        self.persistence = None;
        self.release_lease();
        self.stop_collab();
        let staging = Assets::for_document(&path, self.store.document.embed_assets)
            .with_waker_of(&self.assets);
        let folder = staging.folder().to_path_buf();
        match GuestSession::connect_dial(
            dial,
            self.collab_display_name(),
            folder,
            self.waker.clone(),
        ) {
            Ok(guest) => {
                self.collab.role = Some(CollabRole::Guest(guest));
                self.collab.owner = true;
                self.collab.connecting = true;
                self.collab.staging_assets = Some(staging);
                self.share_links.watch.phase = Phase::Live;
                self.status = "Connecting to the Crtalo service…".into();
            }
            Err(e) => {
                self.share_links.watch.phase = Phase::Local;
                self.error = Some(e);
            }
        }
    }

    /// Why an edit is refused while the open drawing's link is being checked.
    pub fn share_links_refusal(&self) -> Option<String> {
        (self.share_links.watch.phase == Phase::Checking)
            .then(|| "Connecting to the Crtalo service…".to_owned())
    }

    /// How soon the window must look again: while a check runs, or while a linked drawing waits
    /// for the service.
    pub fn share_links_wake(&self) -> Option<Duration> {
        if self.share_links.pending > 0 || self.share_links.watch.phase == Phase::Checking {
            return Some(Duration::from_millis(50));
        }
        matches!(self.share_links.watch.phase, Phase::Offline(_)).then_some(OFFLINE_RECHECK)
    }

    /// The link of the open drawing that ends within three days, for the Share button's notice.
    /// Nothing is shown while the links of the open drawing are still being listed.
    /// The active link for the open drawing, for the Share popover's browser controls.
    pub fn active_link(&self) -> Option<&LinkRow> {
        let links = &self.share_links;
        if links.requested != self.file {
            return None;
        }
        let key = links.drawing.as_ref()?.to_string_lossy().into_owned();
        links
            .rows
            .iter()
            .find(|row| row.drawing == key && row.status == "active")
    }

    pub fn expiring_link(&self) -> Option<&LinkRow> {
        let links = &self.share_links;
        if links.requested != self.file {
            return None;
        }
        let key = links.drawing.as_ref()?.to_string_lossy().into_owned();
        let now = now_ms();
        links
            .rows
            .iter()
            .find(|row| row.drawing == key)
            .filter(|row| row.expiring_soon(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_dates_match_the_calendar() {
        assert_eq!(date_text(0), "1 Jan 1970");
        // 2027-03-15 00:00 UTC.
        assert_eq!(date_text(1_805_068_800_000), "15 Mar 2027");
        // 2024-02-29 00:00 UTC, a leap day.
        assert_eq!(date_text(1_709_164_800_000), "29 Feb 2024");
    }

    #[test]
    fn offline_publishing_is_refused_and_reads_unavailable_not_loopback() {
        // Fresh install shape: the service is not running, so the window is on the
        // records backend. Publish must not queue an exposure on disk.
        let root = std::env::temp_dir().join(format!(
            "crtalo-offline-publish-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let drawing = root.join("plan.rune-canvas.json");
        std::fs::write(&drawing, b"{}").unwrap();
        let store = LinkStore::at(root.join("data"));
        let record = store
            .create(
                &drawing,
                "Plan",
                AccessMode::ReadOnly,
                Lifetime::OneDay,
                8,
                now_ms(),
            )
            .unwrap();
        store.enable_web(&record.id).unwrap();
        let backend = StoreBackend {
            store: store.clone(),
        };

        let refused = backend
            .apply(&LinkOp::SetWebTunnel {
                id: record.id.clone(),
                on: true,
            })
            .unwrap_err();
        assert!(refused.contains("not running"), "{refused}");
        assert!(
            !store.get(&record.id).unwrap().web_tunnel,
            "nothing was queued for the service's next start"
        );

        // A record tunnelled while the service ran reads unavailable offline, and
        // unpublishing offline is safe to record.
        store.set_web_tunnel(&record.id, true).unwrap();
        let json = record_json(&store.get(&record.id).unwrap(), now_ms());
        assert_eq!(json["web_status"], "unavailable");
        assert_eq!(json["web_tunnel"], true);
        backend
            .apply(&LinkOp::SetWebTunnel {
                id: record.id.clone(),
                on: false,
            })
            .unwrap();
        assert!(!store.get(&record.id).unwrap().web_tunnel);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn expiry_text_counts_whole_days() {
        let mut row = sample_row();
        let now = 1_000 * DAY_MS;
        row.expires_unix_ms = now + 3 * DAY_MS - 1;
        assert_eq!(row.expiry_text(now), "Expires in 3 days");
        row.expires_unix_ms = now + DAY_MS / 4;
        assert_eq!(row.expiry_text(now), "Expires today");
        row.expires_unix_ms = now;
        assert_eq!(row.expiry_text(now), "Expired");
    }

    #[test]
    fn a_link_near_its_end_is_renewable_and_offline_reads_so() {
        let mut row = sample_row();
        let now = 1_000 * DAY_MS;
        row.expires_unix_ms = now + 2 * DAY_MS;
        assert!(row.expiring_soon(now));
        row.expires_unix_ms = now + 10 * DAY_MS;
        assert!(!row.expiring_soon(now));
        assert_eq!(row.state_text(true), "Active");
        assert_eq!(row.state_text(false), "Service offline");
        row.status = "paused".into();
        assert_eq!(row.state_text(false), "Paused");
    }

    pub(crate) fn sample_row() -> LinkRow {
        LinkRow {
            id: "lnk_aaaaaaaaaaaa".into(),
            label: "Review".into(),
            drawing: "/tmp/review.rune-canvas.json".into(),
            drawing_name: "review.rune-canvas.json".into(),
            state: "active".into(),
            status: "active".into(),
            view_only: false,
            web_enabled: false,
            web_tunnel: false,
            web_status: "off".into(),
            expires_unix_ms: 0,
            last_join_unix_ms: None,
            max_guests: 8,
            participants: Vec::new(),
        }
    }
}

/// Tests use an in-memory backend: they never reach the real service or the user's link records.
#[cfg(test)]
pub(crate) mod fake {
    use super::*;
    use std::sync::Mutex;

    /// A backend that keeps its links in memory and records every op it was asked for.
    pub struct Fake {
        pub online: bool,
        pub rows: Mutex<Vec<Value>>,
        pub ops: Mutex<Vec<LinkOp>>,
    }

    impl Fake {
        pub fn new(online: bool, rows: Vec<Value>) -> Arc<Self> {
            Arc::new(Self {
                online,
                rows: Mutex::new(rows),
                ops: Mutex::new(Vec::new()),
            })
        }

        pub fn ops(&self) -> Vec<LinkOp> {
            self.ops.lock().unwrap().clone()
        }

        fn set(&self, id: &str, key: &str, value: Value) {
            for row in self.rows.lock().unwrap().iter_mut() {
                if row["id"] == id {
                    row[key] = value.clone();
                }
            }
        }
    }

    impl LinkBackend for Fake {
        fn online(&self) -> bool {
            self.online
        }

        fn list(&self) -> Result<Vec<Value>, String> {
            Ok(self.rows.lock().unwrap().clone())
        }

        fn apply(&self, op: &LinkOp) -> Result<Option<String>, String> {
            self.ops.lock().unwrap().push(op.clone());
            match op {
                LinkOp::Create { .. } => Ok(Some("crtalo://join/fake".into())),
                LinkOp::Ticket(_) => Ok(Some("crtalo://join/fake".into())),
                LinkOp::Pause(id) => {
                    self.set(id, "state", json!("paused"));
                    self.set(id, "status", json!("paused"));
                    Ok(None)
                }
                LinkOp::Resume(id) => {
                    self.set(id, "state", json!("active"));
                    self.set(id, "status", json!("active"));
                    Ok(None)
                }
                LinkOp::StopAll => {
                    let ids: Vec<String> = self
                        .rows
                        .lock()
                        .unwrap()
                        .iter()
                        .filter_map(|r| r["id"].as_str().map(str::to_owned))
                        .collect();
                    for id in ids {
                        self.set(&id, "state", json!("paused"));
                        self.set(&id, "status", json!("paused"));
                    }
                    Ok(None)
                }
                LinkOp::Revoke(id) => {
                    self.rows.lock().unwrap().retain(|r| r["id"] != id.as_str());
                    Ok(None)
                }
                _ => Ok(None),
            }
        }

        fn join_log(&self, _id: &str) -> Vec<String> {
            vec!["1700000000000\tAna\tendpoint\tdirect".into()]
        }

        fn owner_dial(&self, _id: &str) -> Result<Dial, String> {
            Err("The fake service has no room".into())
        }
    }

    /// The share state that talks to `fake`, running jobs at once so a poll sees their results.
    pub fn state(fake: &Arc<Fake>) -> ShareLinks {
        let fake = fake.clone();
        let mut links =
            ShareLinks::with_connector(Arc::new(move || fake.clone() as Arc<dyn LinkBackend>));
        links.inline = true;
        links.installed = || false;
        links.local = Arc::new(|_| Vec::new());
        links
    }

    /// The state every test starts with: no links, and nothing outside the test is reached.
    pub fn quiet() -> ShareLinks {
        state(&Fake::new(false, Vec::new()))
    }

    /// A link in the service's JSON shape.
    pub fn link(id: &str, drawing: &str, state: &str, status: &str, expires_unix_ms: u64) -> Value {
        json!({
            "id": id,
            "label": format!("Link {id}"),
            "drawing": drawing,
            "state": state,
            "access": "can_edit",
            "status": status,
            "expires_unix_ms": expires_unix_ms,
            "lifetime_days": 30,
            "max_guests": 8,
            "last_join_unix_ms": null,
            "rotation": 0,
            "participants": [{"id": "peer-1", "name": "Ana", "transport": "direct", "owner": false}],
        })
    }
}

#[cfg(test)]
mod runtime_tests {
    use super::fake::{self, Fake};
    use super::*;
    use crate::app::tests::{rt_for, state};

    fn drawing(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("crtalo-links-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{name}.rune-canvas.json"));
        std::fs::write(&path, b"{}").unwrap();
        canonical(&path)
    }

    #[test]
    fn a_persistent_link_is_created_through_the_service_and_copied() {
        let fake = Fake::new(true, Vec::new());
        let file = drawing("review");
        let mut s = state();
        s.share_links = fake::state(&fake);
        s.file = Some(file.clone());
        let clipboard = rune::clipboard::memory();
        let mut rt = rt_for(s);
        rt.use_clipboard(&clipboard);
        rt.update(|s, _| s.open_persistent_form());
        rt.update(|s, tx| {
            s.share_links.label = TextEdit::new(String::from("Review"));
            s.share_links.view_only = true;
            s.create_persistent_link();
            s.share_links_poll(tx);
        });
        let ops = fake.ops();
        assert_eq!(
            ops,
            vec![LinkOp::Create {
                drawing: file,
                label: "Review".into(),
                view_only: true,
                lifetime: Lifetime::ThirtyDays,
                max_guests: DEFAULT_MAX_GUESTS,
                enable_web: false,
            }]
        );
        assert_eq!(
            clipboard.text().map(|t| t.to_string()),
            Some("crtalo://join/fake".to_string())
        );
        assert_eq!(rt.state.modal, Modal::LiveConnections);
    }

    #[test]
    fn without_the_service_a_persistent_link_is_not_created_and_the_form_offers_to_start_it() {
        let fake = Fake::new(false, Vec::new());
        let mut s = state();
        s.share_links = fake::state(&fake);
        s.file = Some(drawing("review"));
        let mut rt = rt_for(s);
        rt.update(|s, _| s.open_persistent_form());
        rt.update(|s, tx| {
            s.create_persistent_link();
            s.share_links_poll(tx);
        });
        assert!(
            fake.ops()
                .iter()
                .all(|op| !matches!(op, LinkOp::Create { .. })),
            "nothing is created"
        );
        assert_eq!(
            rt.state.share_links.service_need,
            Some(false),
            "not installed: install offered"
        );
        assert_eq!(rt.state.modal, Modal::PersistentLink);
    }

    #[test]
    fn a_drawing_must_be_saved_and_persistent_links_must_be_allowed_before_creating() {
        let fake = Fake::new(true, Vec::new());
        let mut s = state();
        s.share_links = fake::state(&fake);
        s.file = None;
        let mut rt = rt_for(s);
        rt.update(|s, _| s.create_persistent_link());
        assert!(
            rt.state
                .share_links
                .error
                .as_deref()
                .unwrap()
                .contains("Save the drawing first")
        );
        rt.update(|s, _| {
            s.file = Some(drawing("off"));
            s.settings.persistent_links = false;
            s.create_persistent_link();
        });
        assert!(
            rt.state
                .share_links
                .error
                .as_deref()
                .unwrap()
                .contains("Persistent links are off")
        );
        assert!(fake.ops().is_empty());
    }

    #[test]
    fn stop_all_pauses_every_link_and_the_list_shows_it() {
        let file = drawing("stop");
        let rows = vec![fake::link(
            "lnk_one",
            &file.to_string_lossy(),
            "active",
            "active",
            u64::MAX / 2,
        )];
        let fake = Fake::new(true, rows);
        let mut s = state();
        s.share_links = fake::state(&fake);
        let mut rt = rt_for(s);
        rt.update(|s, tx| {
            s.open_live_connections();
            s.share_links_poll(tx);
        });
        assert_eq!(rt.state.share_links.rows[0].state_text(true), "Active");
        rt.update(|s, tx| {
            s.share_links_run(LinkOp::StopAll);
            s.share_links_poll(tx);
        });
        assert!(fake.ops().contains(&LinkOp::StopAll));
        assert_eq!(rt.state.share_links.rows[0].state_text(true), "Paused");
    }
}

/// The owner window against a real in-process service. Every test has its own temporary folders,
/// its own endpoints and its own lease registry, so none touches the real service or data folder.
#[cfg(test)]
mod owner_tests {
    use super::*;
    use crate::app::document::use_test_data;
    use crate::app::tests::{rt_for, state};
    use crate::collab::client::{ClientEvent, GuestSession};
    use crate::collab::links::{LinkRecord, LinkStore};
    use crate::collab::protocol::ControlMsg;
    use crate::collab::service_host::{ServiceHost, Timing};
    use crate::collab::{AccessMode, SyncDelta};
    use crate::file_lease::Registry;
    use crate::persistence::{self, Persistence};
    use crate::scene::{Document, Element, Store};
    use rune::Runtime;
    use std::sync::atomic::{AtomicBool, Ordering};

    fn shape(id: &str) -> Element {
        let mut e = Element::new("rect", 10.0, 10.0);
        e.id = id.into();
        e.w = 40.0;
        e.h = 30.0;
        e
    }

    /// One test's service and drawing. The switch says whether the service answers.
    struct World {
        root: PathBuf,
        drawing: PathBuf,
        store: LinkStore,
        runtime: tokio::runtime::Runtime,
        host: Arc<ServiceHost>,
        up: Arc<AtomicBool>,
    }

    impl World {
        fn new(name: &str, elements: &[Element]) -> Self {
            let root = std::env::temp_dir().join(format!(
                "crtalo-owner-{name}-{}",
                uuid::Uuid::new_v4().simple()
            ));
            std::fs::create_dir_all(root.join("leases")).unwrap();
            let drawing = root.join("arch.rune-canvas.json");
            let doc = Document {
                elements: elements.to_vec(),
                ..Default::default()
            };
            persistence::write_private(&drawing, &doc).unwrap();
            let store = LinkStore::at(root.join("data"));
            let registry = Registry::at(root.join("leases"));
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .unwrap();
            let host = ServiceHost::with_timing(
                store.clone(),
                registry.clone(),
                Arc::default(),
                Timing {
                    unload_after: Duration::from_millis(300),
                    tick: Duration::from_millis(50),
                    records_recheck: Duration::from_millis(200),
                },
            );
            Self {
                root,
                drawing,
                store,
                runtime,
                host,
                up: Arc::new(AtomicBool::new(false)),
            }
        }

        fn link(&self) -> LinkRecord {
            self.store
                .create(
                    &self.drawing,
                    "Review",
                    AccessMode::ReadWrite,
                    Lifetime::OneDay,
                    8,
                    now_ms(),
                )
                .unwrap()
        }

        /// The service starts answering: its endpoint is bound for the active links.
        fn start(&self) {
            self.up.store(true, Ordering::SeqCst);
            self.runtime.block_on(self.host.start()).unwrap();
        }

        fn backend(&self) -> Arc<dyn LinkBackend> {
            Arc::new(TestBackend {
                handle: self.runtime.handle().clone(),
                host: Arc::clone(&self.host),
                store: self.store.clone(),
                up: Arc::clone(&self.up),
            })
        }

        /// A window with the drawing open, as an ordinary open would leave it.
        fn window(&self) -> Runtime<AppState> {
            self.window_with(None)
        }

        /// A window whose service answers after `delay`, when given.
        fn window_with(&self, delay: Option<Duration>) -> Runtime<AppState> {
            // The window's leases go to the same folder the service uses, as in the real app data.
            use_test_data(self.root.clone());
            let mut s = state();
            let backend = self.backend();
            let connect: Connector = Arc::new(move || {
                if let Some(delay) = delay {
                    std::thread::sleep(delay);
                }
                Arc::clone(&backend)
            });
            s.share_links = ShareLinks::with_connector(connect);
            s.share_links.inline = true;
            s.share_links.installed = || false;
            let store = self.store.clone();
            s.share_links.local = Arc::new(move |path| local_rows(&store, path));
            let mut rt = rt_for(s);
            rt.poll = Some(crate::app::poll);
            rt.update(|s, _| {
                let (doc, bytes) = persistence::load(&self.drawing).unwrap();
                s.store = Store::new(doc).unwrap();
                s.persistence = Some(Persistence::start(
                    self.drawing.clone(),
                    bytes,
                    s.waker.clone(),
                ));
                s.file = Some(self.drawing.clone());
            });
            rt
        }

        fn guest(&self, record: &LinkRecord, name: &str) -> GuestSession {
            let dial = Dial {
                addr: self.host.endpoint_addr().expect("the endpoint is bound"),
                secret: [0; 16],
                link: Some(record.id.clone()),
                secret32: Some(record.secret),
                owner_proof: None,
                persistent: true,
            };
            GuestSession::connect_dial(
                dial,
                name.into(),
                std::env::temp_dir(),
                Arc::new(std::sync::Mutex::new(None)),
            )
            .expect("the guest starts")
        }

        fn file_has(&self, id: &str) -> bool {
            persistence::load(&self.drawing)
                .map(|(doc, _)| doc.elements.iter().any(|e| e.id == id))
                .unwrap_or(false)
        }
    }

    impl Drop for World {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    /// The service as a window sees it, in this test's own runtime.
    struct TestBackend {
        handle: tokio::runtime::Handle,
        host: Arc<ServiceHost>,
        store: LinkStore,
        up: Arc<AtomicBool>,
    }

    impl LinkBackend for TestBackend {
        fn online(&self) -> bool {
            self.up.load(Ordering::SeqCst)
        }

        fn list(&self) -> Result<Vec<Value>, String> {
            let now = now_ms();
            Ok(self
                .store
                .list()?
                .links
                .iter()
                .map(|record| record_json(record, now))
                .collect())
        }

        fn apply(&self, op: &LinkOp) -> Result<Option<String>, String> {
            match op {
                LinkOp::Create {
                    drawing,
                    label,
                    view_only,
                    lifetime,
                    max_guests,
                    ..
                } => {
                    let access = access_of(*view_only);
                    let record = self.handle.block_on(self.host.create(
                        drawing,
                        label,
                        access,
                        *lifetime,
                        *max_guests,
                    ))?;
                    self.host.ticket(&record).map(Some)
                }
                _ => Err("This test service only creates links".into()),
            }
        }

        fn join_log(&self, _id: &str) -> Vec<String> {
            Vec::new()
        }

        fn owner_dial(&self, id: &str) -> Result<Dial, String> {
            if !self.online() {
                return Err(SERVICE_NEEDED.into());
            }
            let record = self.store.get(id)?;
            let addr = self
                .host
                .endpoint_addr()
                .ok_or("the endpoint is not bound")?;
            Ok(Dial {
                addr,
                secret: [0; 16],
                link: Some(record.id.clone()),
                secret32: Some(record.secret),
                owner_proof: Some(record.owner_secret),
                persistent: true,
            })
        }
    }

    /// Frames the window until done holds, or fifteen seconds pass.
    fn settle(rt: &mut Runtime<AppState>, done: impl Fn(&AppState) -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            rt.frame(0.02);
            if done(&rt.state) {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Frames the window while reading the guest, until one of its events is wanted.
    fn until(
        rt: &mut Runtime<AppState>,
        guest: &GuestSession,
        mut want: impl FnMut(&ClientEvent) -> bool,
    ) -> Option<ClientEvent> {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            rt.frame(0.02);
            while let Some(event) = guest.try_recv() {
                if want(&event) {
                    return Some(event);
                }
            }
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn owner_live(s: &AppState) -> bool {
        s.collab.is_owner() && s.collab.confirmed_doc.is_some()
    }

    fn has_element(s: &AppState, id: &str) -> bool {
        s.store.document.elements.iter().any(|e| e.id == id)
    }

    fn accepted(event: &ClientEvent, id: &str) -> bool {
        matches!(event, ClientEvent::OpCommit(op) if op.delta.upserts.iter().any(|u| u.id == id))
    }

    fn one_element(id: &str) -> SyncDelta {
        SyncDelta::between(
            &Document::default(),
            &Document {
                elements: vec![shape(id)],
                ..Default::default()
            },
        )
    }

    /// A window that owns the linked drawing, with one guest connected. Returns the guest's
    /// sequence number too, for its next edit.
    fn owner_with_guest(
        world: &World,
        record: &LinkRecord,
    ) -> (Runtime<AppState>, GuestSession, u64) {
        world.start();
        let mut rt = world.window();
        assert!(settle(&mut rt, owner_live), "the window joins as the owner");
        let ana = world.guest(record, "Ana");
        let Some(ClientEvent::Connected { seq, .. }) = until(&mut rt, &ana, |e| {
            matches!(e, ClientEvent::Connected { .. })
        }) else {
            panic!("the guest joins the owner's room");
        };
        (rt, ana, seq)
    }

    #[test]
    fn opening_a_linked_drawing_with_the_service_up_joins_as_the_owner() {
        let world = World::new("owner", &[shape("saved")]);
        let record = world.link();
        world.start();
        let mut rt = world.window();
        assert!(settle(&mut rt, owner_live), "the window joins as the owner");
        assert!(
            rt.state.lease.is_none(),
            "the owner window takes no writer lease"
        );
        assert!(
            rt.state.persistence.is_none(),
            "the owner window writes nothing itself"
        );
        assert!(
            has_element(&rt.state, "saved"),
            "the drawing arrives from the service"
        );
        assert_eq!(rt.state.status, "Live via the Crtalo service");

        let ana = world.guest(&record, "Ana");
        let Some(ClientEvent::Connected { seq, .. }) = until(&mut rt, &ana, |e| {
            matches!(e, ClientEvent::Connected { .. })
        }) else {
            panic!("a guest joins the owner's room");
        };

        rt.update(|s, _| {
            let mut doc = s.store.document.clone();
            doc.elements.push(shape("owner-edit"));
            assert!(s.commit(doc), "the owner's edit is accepted");
        });
        assert!(
            until(&mut rt, &ana, |e| accepted(e, "owner-edit")).is_some(),
            "the guest sees the owner's edit"
        );

        ana.send(ControlMsg::OpSubmit {
            op_id: "ana-1".into(),
            base_seq: seq,
            delta: one_element("ana-edit"),
        });
        assert!(
            settle(&mut rt, |s| has_element(s, "ana-edit")),
            "the owner sees the guest's edit"
        );
        let deadline = Instant::now() + Duration::from_secs(15);
        while !(world.file_has("owner-edit") && world.file_has("ana-edit")) {
            assert!(Instant::now() < deadline, "the service saves both edits");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(rt.state.lease.is_none(), "still no writer lease");
    }

    #[test]
    fn the_owner_sets_access_and_kicks_through_the_service() {
        let world = World::new("control", &[shape("saved")]);
        let record = world.link();
        let (mut rt, ana, _) = owner_with_guest(&world, &record);
        assert!(settle(&mut rt, |s| s
            .collab
            .peers
            .iter()
            .any(|p| p.name == "Ana")));

        rt.update(|s, _| s.set_collab_access(AccessMode::ReadOnly));
        assert!(
            until(&mut rt, &ana, |e| matches!(
                e,
                ClientEvent::AccessChanged(AccessMode::ReadOnly)
            ))
            .is_some(),
            "the guest learns the room is view-only"
        );
        rt.update(|s, _| s.set_collab_access(AccessMode::ReadWrite));

        let peer = rt
            .state
            .collab
            .peers
            .iter()
            .find(|p| p.name == "Ana")
            .map(|p| p.id.clone())
            .expect("Ana is listed");
        rt.update(|s, _| s.kick_collab_peer(&peer));
        assert!(
            until(&mut rt, &ana, |e| matches!(
                e,
                ClientEvent::SessionEnded { .. }
            ))
            .is_some(),
            "the kicked guest's session ends"
        );
    }

    #[test]
    fn a_linked_drawing_with_the_service_down_is_edited_locally_then_handed_over() {
        let world = World::new("down", &[shape("saved")]);
        let _record = world.link();
        let mut rt = world.window();
        assert!(
            settle(&mut rt, |s| matches!(
                s.share_links.watch.phase,
                Phase::Offline(_)
            )),
            "a linked drawing waits for the service"
        );
        assert!(
            rt.state.lease.is_some(),
            "the window holds its lease while the service is away"
        );
        assert!(
            rt.state.persistence.is_some(),
            "the window saves its own edits"
        );

        rt.update(|s, _| {
            let mut doc = s.store.document.clone();
            doc.elements.push(shape("local-edit"));
            assert!(s.commit(doc), "the window edits locally");
        });
        let deadline = Instant::now() + Duration::from_secs(15);
        while !world.file_has("local-edit") {
            assert!(Instant::now() < deadline, "the local edit is saved");
            rt.frame(0.02);
            std::thread::sleep(Duration::from_millis(20));
        }

        world.start();
        assert!(
            settle(&mut rt, owner_live),
            "the window hands over to the service"
        );
        assert!(
            rt.state.lease.is_none(),
            "the lease is released at the handover"
        );
        assert!(
            rt.state.persistence.is_none(),
            "the window stops writing the file"
        );
        assert!(
            has_element(&rt.state, "local-edit"),
            "the local edit survives the handover"
        );
    }

    #[test]
    fn creating_a_link_from_an_open_window_switches_it_to_the_owner() {
        let world = World::new("create", &[shape("saved")]);
        world.start();
        let mut rt = world.window();
        assert!(
            settle(&mut rt, |s| s.share_links.watch.phase == Phase::Local),
            "the unlinked drawing is the window's"
        );
        assert!(rt.state.lease.is_some());
        rt.update(|s, _| {
            s.open_persistent_form();
            s.create_persistent_link();
        });
        assert!(
            settle(&mut rt, owner_live),
            "the window joins its new link as the owner"
        );
        assert!(rt.state.lease.is_none(), "and gives up its lease");
    }

    #[test]
    fn closing_the_owner_window_leaves_the_room_and_the_guests_stay() {
        let world = World::new("leave", &[shape("saved")]);
        let record = world.link();
        let (mut rt, ana, seq) = owner_with_guest(&world, &record);

        rt.update(|s, _| s.stop_collab());
        assert!(!rt.state.collab.is_owner(), "the window has left the room");
        let quiet_until = Instant::now() + Duration::from_millis(800);
        while Instant::now() < quiet_until {
            assert!(
                !matches!(ana.try_recv(), Some(ClientEvent::SessionEnded { .. })),
                "the guest is not ended by the owner leaving"
            );
            std::thread::sleep(Duration::from_millis(10));
        }

        ana.send(ControlMsg::OpSubmit {
            op_id: "after-close-1".into(),
            base_seq: seq,
            delta: one_element("after-close"),
        });
        assert!(
            until(&mut rt, &ana, |e| accepted(e, "after-close")).is_some(),
            "the room still commits the guest's edits"
        );
        let deadline = Instant::now() + Duration::from_secs(15);
        while !world.file_has("after-close") {
            assert!(
                Instant::now() < deadline,
                "the service saves the guest's edit"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn add_element(rt: &mut Runtime<AppState>, id: &str) -> bool {
        let mut accepted = false;
        rt.update(|s, _| {
            let mut doc = s.store.document.clone();
            doc.elements.push(shape(id));
            accepted = s.commit(doc);
        });
        accepted
    }

    #[test]
    fn an_edit_during_the_check_is_refused_and_then_editing_works_once_the_owner_joins() {
        let world = World::new("during-up", &[shape("saved")]);
        let _record = world.link();
        world.start();
        let mut rt = world.window();
        rt.state.share_links.inline = false;
        rt.update(|s, _| s.follow_drawing());
        assert_eq!(
            rt.state.share_links.watch.phase,
            Phase::Checking,
            "the drawing is being checked"
        );

        assert!(
            !add_element(&mut rt, "during-check"),
            "an edit during the check is refused"
        );
        assert_eq!(rt.state.status, "Connecting to the Crtalo service…");
        assert!(
            !has_element(&rt.state, "during-check"),
            "the document is unchanged"
        );

        assert!(settle(&mut rt, owner_live), "the window joins as the owner");
        assert!(
            add_element(&mut rt, "after-check"),
            "editing works after the join"
        );
        assert!(has_element(&rt.state, "after-check"));
    }

    #[test]
    fn an_edit_during_the_check_is_refused_and_then_editing_works_locally_when_the_service_is_down()
    {
        let world = World::new("during-down", &[shape("saved")]);
        let _record = world.link();
        let mut rt = world.window();
        rt.state.share_links.inline = false;
        rt.update(|s, _| s.follow_drawing());
        assert_eq!(rt.state.share_links.watch.phase, Phase::Checking);

        assert!(
            !add_element(&mut rt, "during-check"),
            "an edit during the check is refused"
        );
        assert!(
            !has_element(&rt.state, "during-check"),
            "the document is unchanged"
        );

        assert!(
            settle(&mut rt, |s| matches!(
                s.share_links.watch.phase,
                Phase::Offline(_)
            )),
            "the service is down: the drawing is local"
        );
        assert!(add_element(&mut rt, "after-check"), "editing works locally");
        assert!(has_element(&rt.state, "after-check"));
    }

    #[test]
    fn a_service_that_is_slower_than_the_check_limit_is_taken_as_down() {
        let world = World::new("slow", &[shape("saved")]);
        let _record = world.link();
        world.start();
        let mut rt = world.window_with(Some(Duration::from_secs(3)));
        let began = Instant::now();
        rt.update(|s, _| s.follow_drawing());
        assert!(
            began.elapsed() < CHECK_WITHIN + Duration::from_secs(1),
            "the window stops waiting for a slow service"
        );
        assert!(
            settle(&mut rt, |s| matches!(
                s.share_links.watch.phase,
                Phase::Offline(_)
            )),
            "the slow service is treated as unreachable"
        );
        assert!(
            rt.state.lease.is_some(),
            "the window edits locally with its lease"
        );
        assert!(
            add_element(&mut rt, "local-after-timeout"),
            "editing works locally"
        );
    }

    #[test]
    fn owner_edits_queue_while_the_service_is_gone_and_land_once_it_returns() {
        let world = World::new("reverse", &[shape("saved")]);
        let _record = world.link();
        world.start();
        let mut rt = world.window();
        assert!(settle(&mut rt, owner_live), "the window joins as the owner");

        // The service's room stops while the owner is connected.
        let host = Arc::clone(&world.host);
        world.runtime.block_on(host.stop(Duration::from_secs(3)));
        assert!(
            add_element(&mut rt, "offline-edit"),
            "the owner's edit is accepted and queued"
        );

        // For a while nothing reaches the file, and the owner takes no lease.
        let quiet_until = Instant::now() + Duration::from_secs(2);
        while Instant::now() < quiet_until {
            rt.frame(0.02);
            assert!(
                !world.file_has("offline-edit"),
                "no local write while the service is gone"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(rt.state.lease.is_none(), "no writer lease is taken");
        assert!(rt.state.collab.is_owner(), "the window stays the owner");
        assert!(rt.state.persistence.is_none());

        // A new service starts on the same store; the owner reconnects and the edit lands once.
        let successor = ServiceHost::with_timing(
            world.store.clone(),
            Registry::at(world.root.join("leases")),
            Arc::default(),
            Timing {
                unload_after: Duration::from_millis(300),
                tick: Duration::from_millis(50),
                records_recheck: Duration::from_millis(200),
            },
        );
        world.runtime.block_on(successor.start()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(40);
        while !world.file_has("offline-edit") {
            assert!(
                Instant::now() < deadline,
                "the queued edit reaches the file"
            );
            rt.frame(0.02);
            std::thread::sleep(Duration::from_millis(20));
        }
        let (saved, _) = persistence::load(&world.drawing).unwrap();
        let copies = saved
            .elements
            .iter()
            .filter(|e| e.id == "offline-edit")
            .count();
        assert_eq!(copies, 1, "the edit lands exactly once");
    }
}

#[cfg(test)]
mod service_button_tests {
    use super::*;
    use crate::app::tests::{rt_for, state};
    use rune::Runtime;
    use std::sync::Mutex as StdMutex;
    use std::time::Instant;

    /// A service that is down: links cannot be created, so the window asks for the service.
    struct Offline;

    impl LinkBackend for Offline {
        fn online(&self) -> bool {
            false
        }
        fn list(&self) -> Result<Vec<Value>, String> {
            Ok(Vec::new())
        }
        fn apply(&self, _op: &LinkOp) -> Result<Option<String>, String> {
            Ok(None)
        }
        fn join_log(&self, _id: &str) -> Vec<String> {
            Vec::new()
        }
        fn owner_dial(&self, _id: &str) -> Result<Dial, String> {
            Err("The service is down".into())
        }
    }

    /// A window whose service commands go to `reply` and are recorded, with the service not installed.
    fn window(
        reply: fn(&[&str]) -> Result<String, String>,
    ) -> (Runtime<AppState>, Arc<StdMutex<Vec<String>>>) {
        let seen = Arc::new(StdMutex::new(Vec::new()));
        let mut s = state();
        let connect: Connector = Arc::new(|| Arc::new(Offline) as Arc<dyn LinkBackend>);
        s.share_links = ShareLinks::with_connector(connect);
        s.share_links.inline = true;
        s.share_links.installed = || false;
        let recorder = Arc::clone(&seen);
        s.share_links.service = Arc::new(move |args: &[&str]| {
            recorder.lock().unwrap().push(args.join(" "));
            reply(args)
        });
        let mut rt = rt_for(s);
        rt.poll = Some(crate::app::poll);
        (rt, seen)
    }

    /// Frames the window until `done` holds, or gives up after 15 s.
    fn settled(rt: &mut Runtime<AppState>, done: impl Fn(&AppState) -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            rt.frame(0.02);
            if done(&rt.state) {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn install_and_start_run_the_service_command_and_show_what_it_said() {
        let (mut rt, seen) = window(|_| Ok("Service installed and running\nmore detail".into()));
        rt.update(|s, _| s.share_links_service(true));
        assert!(settled(&mut rt, |s| s.share_links.message.is_some()));
        assert_eq!(
            rt.state.share_links.message.as_deref(),
            Some("Service installed and running")
        );
        assert!(rt.state.share_links.error.is_none());
        rt.update(|s, _| s.share_links_service(false));
        assert!(settled(&mut rt, |_| seen.lock().unwrap().len() == 2));
        assert_eq!(*seen.lock().unwrap(), ["install --create-token", "start"]);
    }

    #[test]
    fn a_failed_service_command_is_the_window_error_and_nothing_else_runs() {
        let (mut rt, seen) = window(|_| Err("Cannot register the service".into()));
        rt.update(|s, _| s.share_links_service(false));
        assert!(settled(&mut rt, |s| s.share_links.error.is_some()));
        assert_eq!(
            rt.state.share_links.error.as_deref(),
            Some("Cannot register the service")
        );
        assert!(rt.state.share_links.message.is_none());
        assert_eq!(*seen.lock().unwrap(), ["start"]);
    }

    #[test]
    fn a_persistent_link_with_the_service_down_offers_install_and_then_start_runs_it() {
        let (mut rt, seen) = window(|_| Ok("Service started".into()));
        rt.update(|s, _| {
            s.share_links_run(LinkOp::Create {
                drawing: PathBuf::from("none.crtalo"),
                label: "Test".into(),
                view_only: false,
                lifetime: Lifetime::default(),
                max_guests: DEFAULT_MAX_GUESTS,
                enable_web: false,
            });
        });
        assert!(settled(&mut rt, |s| s.share_links.service_need == Some(false)));
        assert!(
            seen.lock().unwrap().is_empty(),
            "nothing runs until the person asks"
        );
        rt.update(|s, _| s.share_links_service(false));
        assert!(settled(&mut rt, |s| s.share_links.message.is_some()));
        assert_eq!(*seen.lock().unwrap(), ["start"]);
    }
}
