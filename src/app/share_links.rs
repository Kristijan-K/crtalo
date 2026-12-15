//! Persistent Live Share links in the editor (docs/next/persistent-share-links.md, sections 9 and
//! 14): the Share chooser, the persistent link form and File → Live connections.
//!
//! Every dialog works through a `LinkBackend`: the Crtalo service's loopback API while the service
//! runs, and the link records on disk while it does not. Off the service a link can be paused,
//! resumed, renewed, rotated, switched to view-only or revoked, but not created or joined. Jobs run
//! on a worker thread, so the window never waits for the service; results come back through
//! `share_links_poll`, which runs once per frame.
use super::{AppState, Modal};
use crate::collab::AccessMode;
use crate::collab::links::{
    Lifetime, LinkRecord, LinkState, LinkStore, ServiceApi, running_service,
};
use crate::collab::service_host::access_name;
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
                self.ticket(&id).map(Some)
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
            LinkOp::Revoke(id) => done(self.api.expect("DELETE", &path(id, ""), None)),
            LinkOp::Kick { id, peer } => done(self.api.expect(
                "POST",
                &path(id, &format!("/kick/{peer}")),
                None,
            )),
            LinkOp::StopAll => done(self.api.expect("POST", "/share/stop-all", None)),
        }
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
            LinkOp::Revoke(id) => self.store.revoke(id).map(|_| None),
            LinkOp::Kick { .. } => {
                Err("No one is connected: the Crtalo service is not running.".into())
            }
            LinkOp::StopAll => self.store.stop_all().map(|_| None),
        }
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
    },
    Applied(String),
    /// A persistent link was asked for while the service is not running: whether it is installed.
    NeedService(bool),
    Failed(String),
}

enum Job {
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

/// The real connector: the running service if it answers, else the records on disk.
pub fn default_connector() -> Connector {
    Arc::new(|| -> Arc<dyn LinkBackend> {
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
            pending: 0,
            refresh_now: false,
            last_refresh: None,
            tx,
            rx,
        }
    }

    fn run(&mut self, job: Job) {
        self.pending += 1;
        let connect = self.connect.clone();
        let installed = self.installed;
        let tx = self.tx.clone();
        let work = move || {
            let done = execute(&connect, installed, job);
            let _ = tx.send(done);
        };
        if self.inline {
            work();
        } else {
            thread::spawn(work);
        }
    }
}

fn execute(connect: &Connector, installed: fn() -> bool, job: Job) -> Done {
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
            match backend.apply(&op) {
                Ok(Some(link)) => Done::Link { link, message },
                Ok(None) => Done::Applied(message),
                Err(e) => Done::Failed(e),
            }
        }
        Job::InstallService => match service_command(&["install", "--create-token"]) {
            Ok(text) => Done::Applied(first_line(
                &text,
                "The Crtalo service is installed and running.",
            )),
            Err(e) => Done::Failed(e),
        },
        Job::StartService => match service_command(&["start"]) {
            Ok(text) => Done::Applied(first_line(&text, "The Crtalo service is running.")),
            Err(e) => Done::Failed(e),
        },
    }
}

fn done_text(op: &LinkOp) -> String {
    match op {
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
        self.share_links.service_need = None;
        self.share_links.error = None;
        self.modal = Modal::PersistentLink;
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
        };
        self.share_links_run(op);
    }

    /// Runs one link op in the background. The result is shown when it lands.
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

    /// Pauses or resumes persistent links as a whole. Off pauses every link and refuses new ones.
    pub fn set_persistent_links_allowed(&mut self, allowed: bool) {
        self.settings.persistent_links = allowed;
        if let Err(e) = self.settings.save() {
            self.share_links.error = Some(e);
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
                Done::Link { link, message } => {
                    tx.copy_rich(ClipboardContent::new(link));
                    self.status = message.clone();
                    self.share_links.message = Some(message);
                    self.share_links.refresh_now = true;
                    if self.modal == Modal::PersistentLink {
                        self.modal = Modal::LiveConnections;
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

    /// The link of the open drawing that ends within three days, for the Share button's notice.
    /// Nothing is shown while the links of the open drawing are still being listed.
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
    }

    /// The share state that talks to `fake`, running jobs at once so a poll sees their results.
    pub fn state(fake: &Arc<Fake>) -> ShareLinks {
        let fake = fake.clone();
        let mut links =
            ShareLinks::with_connector(Arc::new(move || fake.clone() as Arc<dyn LinkBackend>));
        links.inline = true;
        links.installed = || false;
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
