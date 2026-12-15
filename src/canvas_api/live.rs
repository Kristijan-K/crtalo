//! Drawing from a chat into an open window. Off until the window's owner switches it on.
//!
//! While on, the window listens on a loopback port and leaves a private registration file with a
//! random secret, which only the same user can read. The draft lives in the window process, so
//! closing the window ends it. Switching off removes the file, forgets the secret and drops the draft.
#![allow(dead_code)] // The window-side switch and event consumer land with the editor split.

use super::args::{Object, Problems};
use super::control::{CALL_WAIT, Control, Gate, PEN_MESSAGE};
use super::geometry::{self, Rect};
use super::render::{LocalHost, private_directory, write_private};
use super::{Draft, Edit, Mode, Profile, Scope, ToolResult, call as call_tool};
use crate::ai::{self, SharedWake, wake};
use crate::claims::{self, Area};
use crate::mcp::constant_time_equal;
use crate::scene::{Document, Patch};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};
use uuid::Uuid;

const MAX_MESSAGE: u64 = 24_000_000;
const MAX_CONNECTIONS: usize = 8;
/// How long the window has to answer before a chat is told no.
const ANSWER: Duration = Duration::from_secs(10);
/// A chat that stopped drawing gives the canvas back.
const IDLE: Duration = Duration::from_secs(900);
const CALL_TIMEOUT: Duration = Duration::from_secs(120);

/// The window's canvas at the moment a chat starts drawing.
#[derive(Clone, Debug)]
pub struct LiveScene {
    pub document: Document,
    pub revision: u64,
    pub selection: Vec<String>,
    pub pointer: [f32; 2],
    /// Canvas size in points.
    pub window: [f32; 2],
    pub dark: bool,
    /// The folder with the document's images.
    pub assets: Option<PathBuf>,
    /// The claim the window granted this chat; None means the whole drawing.
    pub claim: Option<ClaimInfo>,
    /// Other claims on the window. Read-only for this chat.
    pub other_claims: Vec<ClaimInfo>,
}

/// Part of the window's canvas a chat asks to draw in. As JSON it is the MCP argument: "whole",
/// or {"region":[x,y,w,h]}, {"scene":"id"} or {"elements":["id"]}.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChatScope {
    Whole,
    /// x, y, w, h in world units.
    Region([f32; 4]),
    Scene(String),
    Elements(Vec<String>),
}

/// A claim as a chat is told about it: who holds it, what it is called, and where it is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClaimInfo {
    /// "AI run", or the chat's agent label such as "Claude Code chat".
    pub holder: String,
    pub label: String,
    /// x, y, w, h in world units; None for the whole drawing.
    #[serde(default)]
    pub rect: Option<[f32; 4]>,
}

/// The claims a live drawing reports through get_state: its own, and the others on the window.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClaimView {
    pub claim: Option<ClaimInfo>,
    pub others: Vec<ClaimInfo>,
}

/// Reads a canvas_open scope: "whole", or an object with exactly one of region, scene or elements.
pub fn parse_scope(value: &Value, path: &str, problems: &mut Problems) -> Option<ChatScope> {
    let place = if path.is_empty() { "scope" } else { path };
    if value.as_str() == Some("whole") {
        return Some(ChatScope::Whole);
    }
    if !value.is_object() {
        problems.add(
            place,
            r#"expected "whole" or an object with one of region, scene or elements"#,
        );
        return None;
    }
    let a = Object::read(
        value,
        place,
        &[("region", &[]), ("scene", &[]), ("elements", &[])],
        problems,
    );
    let given = ["region", "scene", "elements"]
        .into_iter()
        .filter(|name| a.has(name))
        .count();
    if given != 1 {
        problems.add(place, "give exactly one of region, scene or elements");
        return None;
    }
    if a.has("region") {
        return a.rect("region", problems).map(ChatScope::Region);
    }
    if a.has("scene") {
        return a.id("scene", problems).map(ChatScope::Scene);
    }
    if a.get("elements")
        .and_then(Value::as_array)
        .is_some_and(Vec::is_empty)
    {
        problems.add(a.path("elements"), "needs at least one id");
        return None;
    }
    Some(ChatScope::Elements(a.strings("elements", 500, problems)))
}

/// The area of a document a chat scope names, as a claim takes it. A scope that names nothing on
/// this canvas is an error the chat is told about.
pub fn chat_area(doc: &Document, scope: &ChatScope) -> Result<Area, String> {
    match scope {
        ChatScope::Whole => Ok(Area::Whole),
        ChatScope::Region([x, y, w, h]) => {
            if [x, y, w, h].iter().any(|n| !n.is_finite()) || *w <= 0.0 || *h <= 0.0 {
                return Err("A region needs a finite position and a positive size".into());
            }
            Ok(Area::Region([*x, *y, x + w, y + h]))
        }
        ChatScope::Scene(id) => {
            let scene = doc
                .elements
                .iter()
                .find(|e| e.kind == "scene" && e.id == *id)
                .ok_or_else(|| format!("No scene with id {id} on this canvas"))?;
            let [x, y, w, h] = geometry::element_bounds(doc, scene);
            Ok(Area::Scene {
                id: id.clone(),
                rect: [x, y, x + w, y + h],
            })
        }
        ChatScope::Elements(ids) => {
            if let Some(missing) = ids
                .iter()
                .find(|id| !doc.elements.iter().any(|e| e.id == **id))
            {
                return Err(format!("No element with id {missing} on this canvas"));
            }
            claims::padded_selection(doc, ids).ok_or_else(|| "Nothing to draw around".to_owned())
        }
    }
}

/// What the window has to handle. Reply senders that are dropped count as a refusal.
#[derive(Debug)]
pub enum LiveEvent {
    /// A chat wants to draw. Answer with the current scene, or why not.
    Open {
        draft_id: String,
        client: String,
        /// The part of the canvas asked for; None is the default (marked region, else whole).
        scope: Option<ChatScope>,
        /// Accepted for compatibility and passed through only: the window does not queue
        /// (see the editor's handle_live), so a busy area is refused at once and no
        /// caller ever waits unboundedly for a window.
        wait: bool,
        reply: SyncSender<Result<LiveScene, String>>,
    },
    /// Progress to show, in the same form as an AI run; its session_id is the draft id.
    Canvas(ai::Event),
    /// Apply the whole drawing as one undoable change: copy the images, then scope.commit(&mut
    /// store, &patch). Recheck that the bridge is still enabled and this draft is current
    /// immediately before committing; disabling or closing a window invalidates queued events.
    /// Answer with the new revision, or why not.
    Commit {
        draft_id: String,
        patch: Patch,
        scope: Scope,
        images: Vec<PathBuf>,
        reply: SyncSender<Result<u64, String>>,
    },
    /// The draft is gone. Anything provisional should be removed from view.
    Ended { draft_id: String, reason: String },
}

struct LiveDraft {
    id: String,
    draft: Draft,
    used: Instant,
    control: Arc<Control>,
    /// Keeps one tool call at a time.
    serial: Arc<Mutex<()>>,
    /// This draft's in-memory scoped script session, dropped when the draft ends and
    /// never read from or written to the drawing's script sidecars.
    script: Arc<Mutex<super::scoped_script::ScopedScriptSession>>,
    assets: PathBuf,
}

/// Most chats one window draws for at once.
pub const MAX_DRAFTS: usize = 32;

struct Shared {
    on: AtomicBool,
    secret: String,
    window: String,
    directory: PathBuf,
    /// Every chat drawing in this window, by draft id.
    drafts: Mutex<HashMap<String, LiveDraft>>,
    tx: mpsc::Sender<LiveEvent>,
    waker: SharedWake,
    connections: AtomicUsize,
}

impl Shared {
    fn send(&self, event: LiveEvent) {
        let _ = self.tx.send(event);
        wake(&self.waker);
    }

    /// Ends one chat's drawing, if it is still open.
    fn end_draft(&self, id: &str, reason: &str) -> bool {
        let ended = self.drafts.lock().ok().and_then(|mut d| d.remove(id));
        let Some(draft) = ended else { return false };
        self.close(draft, reason);
        true
    }

    /// Ends every chat's drawing.
    fn end_all(&self, reason: &str) -> bool {
        let ended: Vec<LiveDraft> = self
            .drafts
            .lock()
            .map(|mut d| d.drain().map(|(_, draft)| draft).collect())
            .unwrap_or_default();
        let any = !ended.is_empty();
        for draft in ended {
            self.close(draft, reason);
        }
        any
    }

    fn close(&self, draft: LiveDraft, reason: &str) {
        draft.control.stop();
        let _ = fs::remove_dir_all(&draft.assets);
        self.send(LiveEvent::Ended {
            draft_id: draft.id,
            reason: reason.to_owned(),
        });
    }
}

/// One window's permission switch and server.
pub struct LiveBridge {
    directory: PathBuf,
    waker: SharedWake,
    tx: mpsc::Sender<LiveEvent>,
    rx: Receiver<LiveEvent>,
    shared: Option<Arc<Shared>>,
}

impl LiveBridge {
    /// Starts switched off.
    pub fn new(waker: SharedWake) -> Self {
        Self::in_directory(directory(), waker)
    }

    pub fn in_directory(directory: PathBuf, waker: SharedWake) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            directory,
            waker,
            tx,
            rx,
            shared: None,
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.shared.is_some()
    }

    /// A chat drawing in this window, if any.
    pub fn drawing(&self) -> Option<String> {
        let shared = self.shared.as_ref()?;
        shared.drafts.lock().ok()?.keys().next().cloned()
    }

    /// How many chats are drawing in this window.
    pub fn drawings(&self) -> usize {
        self.shared
            .as_ref()
            .and_then(|s| s.drafts.lock().ok().map(|d| d.len()))
            .unwrap_or(0)
    }

    /// The person allowed chats to draw in this window.
    pub fn enable(&mut self, title: &str) -> Result<(), String> {
        if self.shared.is_some() {
            return Ok(());
        }
        private_directory(&self.directory)?;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .map_err(|e| format!("Cannot open the live canvas: {e}"))?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let window = Uuid::new_v4().simple().to_string();
        let secret = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let shared = Arc::new(Shared {
            on: AtomicBool::new(true),
            secret: secret.clone(),
            window: window.clone(),
            directory: self.directory.clone(),
            drafts: Mutex::new(HashMap::new()),
            tx: self.tx.clone(),
            waker: self.waker.clone(),
            connections: AtomicUsize::new(0),
        });
        let registration = Registration {
            version: 1,
            window: window.clone(),
            pid: std::process::id(),
            port,
            secret,
            title: title
                .chars()
                .filter(|c| !c.is_control())
                .take(200)
                .collect(),
        };
        let bytes = serde_json::to_vec(&registration).map_err(|e| e.to_string())?;
        write_private(&self.directory.join(format!("{window}.json")), &bytes)?;
        let serving = shared.clone();
        std::thread::Builder::new()
            .name("crtalo-live".into())
            .spawn(move || serve(&listener, &serving))
            .map_err(|e| e.to_string())?;
        self.shared = Some(shared);
        Ok(())
    }

    /// Switched off, or the window is closing: no more calls, and an unfinished drawing is dropped.
    pub fn disable(&mut self) {
        let Some(shared) = self.shared.take() else {
            return;
        };
        shared.on.store(false, Ordering::SeqCst);
        let _ = fs::remove_file(self.directory.join(format!("{}.json", shared.window)));
        shared.end_all("Drawing from chats was switched off in this window");
    }

    /// Stops every chat's drawing but leaves the switch on.
    pub fn end(&self, reason: &str) -> bool {
        self.shared.as_ref().is_some_and(|s| s.end_all(reason))
    }

    /// Stops one chat's drawing but leaves the switch on.
    pub fn end_draft(&self, draft: &str, reason: &str) -> bool {
        self.shared
            .as_ref()
            .is_some_and(|s| s.end_draft(draft, reason))
    }

    /// The person takes the pen in every drawing: calls wait until resumed.
    pub fn pause(&self) -> bool {
        let mut any = false;
        for control in self.controls() {
            any |= control.pause();
        }
        any
    }
    pub fn resume(&self) -> bool {
        let mut any = false;
        for control in self.controls() {
            any |= control.resume();
        }
        any
    }
    /// The person takes the pen in one drawing.
    pub fn pause_draft(&self, draft: &str) -> bool {
        self.control(draft).is_some_and(|c| c.pause())
    }
    pub fn resume_draft(&self, draft: &str) -> bool {
        self.control(draft).is_some_and(|c| c.resume())
    }
    fn control(&self, draft: &str) -> Option<Arc<Control>> {
        let shared = self.shared.as_ref()?;
        shared
            .drafts
            .lock()
            .ok()?
            .get(draft)
            .map(|d| d.control.clone())
    }
    fn controls(&self) -> Vec<Arc<Control>> {
        let Some(shared) = self.shared.as_ref() else {
            return Vec::new();
        };
        shared
            .drafts
            .lock()
            .map(|d| d.values().map(|d| d.control.clone()).collect())
            .unwrap_or_default()
    }

    pub fn next_event(&self) -> Option<LiveEvent> {
        self.rx.try_recv().ok()
    }

    /// Waits for an event, for tests and for windows without a poll hook.
    pub fn wait_event(&self, time: Duration) -> Option<LiveEvent> {
        self.rx.recv_timeout(time).ok()
    }
}

impl Drop for LiveBridge {
    fn drop(&mut self) {
        self.disable();
    }
}

fn serve(listener: &TcpListener, shared: &Arc<Shared>) {
    let mut checked = Instant::now();
    while shared.on.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, peer)) => {
                if !peer.ip().is_loopback()
                    || shared.connections.load(Ordering::SeqCst) >= MAX_CONNECTIONS
                {
                    continue;
                }
                shared.connections.fetch_add(1, Ordering::SeqCst);
                let shared = shared.clone();
                std::thread::spawn(move || {
                    let _ = answer(stream, &shared);
                    shared.connections.fetch_sub(1, Ordering::SeqCst);
                });
            }
            Err(_) => std::thread::sleep(Duration::from_millis(40)),
        }
        if checked.elapsed() > Duration::from_secs(5) {
            checked = Instant::now();
            let idle: Vec<String> = shared
                .drafts
                .lock()
                .map(|d| {
                    d.values()
                        .filter(|d| d.used.elapsed() > IDLE && !d.control.is_paused())
                        .map(|d| d.id.clone())
                        .collect()
                })
                .unwrap_or_default();
            for id in idle {
                shared.end_draft(&id, "The chat stopped drawing");
            }
        }
    }
}

/// One request line and one response line per connection.
fn answer(mut stream: TcpStream, shared: &Arc<Shared>) -> Result<(), String> {
    stream.set_nonblocking(false).map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .map_err(|e| e.to_string())?;
    stream
        .set_write_timeout(Some(Duration::from_secs(10)))
        .map_err(|e| e.to_string())?;
    let mut line = String::new();
    let reader = stream.try_clone().map_err(|e| e.to_string())?;
    BufReader::new(reader.take(MAX_MESSAGE))
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    let request: Value = serde_json::from_str(&line).map_err(|_| "Not a live canvas request")?;
    let secret = request.get("secret").and_then(Value::as_str).unwrap_or("");
    // A web page can open connections but cannot know the secret; say nothing to it.
    if !constant_time_equal(secret.as_bytes(), shared.secret.as_bytes()) {
        return Err("Wrong secret".into());
    }
    let reply = match handle(shared, &request) {
        Ok(mut value) => {
            value["ok"] = json!(true);
            value
        }
        Err(e) => json!({"ok":false,"error":e}),
    };
    let mut bytes = reply.to_string();
    bytes.push('\n');
    stream
        .write_all(bytes.as_bytes())
        .map_err(|e| e.to_string())
}

const OFF: &str = "Drawing from chats is switched off in that window";

fn handle(shared: &Arc<Shared>, request: &Value) -> Result<Value, String> {
    if !shared.on.load(Ordering::SeqCst) {
        return Err(OFF.into());
    }
    let text = |key: &str| request.get(key).and_then(Value::as_str).unwrap_or("");
    match text("op") {
        "ping" => {
            let drawings = shared.drafts.lock().map_err(|_| "Unavailable")?.len();
            Ok(json!({"drawing": drawings > 0, "drawings": drawings}))
        }
        "open" => {
            let scope = match request.get("scope") {
                None | Some(Value::Null) => None,
                Some(value) => Some(
                    serde_json::from_value::<ChatScope>(value.clone())
                        .map_err(|_| "The window does not understand that scope")?,
                ),
            };
            let wait = request
                .get("wait")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            open_draft(
                shared,
                text("client"),
                text("brief"),
                text("mode"),
                scope,
                wait,
            )
        }
        "call" => {
            let empty = json!({});
            run_tool(
                shared,
                text("draft"),
                text("tool"),
                request.get("arguments").unwrap_or(&empty),
            )
        }
        "close" => {
            if !shared.end_draft(text("draft"), "The chat stopped drawing") {
                return Err("That live drawing has ended".into());
            }
            Ok(json!({}))
        }
        _ => Err("Unknown operation".into()),
    }
}

/// The scope a live draft works under, from the claim the window granted:
/// the claim confines every change the chat makes, and no claim means no
/// region.
///
/// A granted whole-drawing claim (a claim is present and its rect is None)
/// is confined by nothing: the editor's incidental selection must not narrow
/// it, or a whole claim could still only touch the selected shapes — and
/// could never change the component library. The mode still governs what
/// its tools may do and its add flag, and Annotate keeps its
/// own-elements-only rule. A region, scene or selection claim (rect Some)
/// is never broadened, and no claim at all is not a whole claim: both keep
/// the selection-bounded scope they had.
fn claim_scope(mode: Mode, selection: &[String], claim: Option<&ClaimInfo>) -> Scope {
    let rect = claim
        .and_then(|c| c.rect)
        .map(|[x, y, w, h]| [x, y, x + w, y + h]);
    let whole_claim = claim.is_some_and(|c| c.rect.is_none());
    let mut scope = if whole_claim {
        mode.scope(&[], &[])
    } else {
        mode.scope(selection, &[])
    };
    if whole_claim && mode != Mode::Annotate {
        scope.edit = Edit::All;
    }
    // No claim at all is never a whole claim: Tidy with an empty selection would
    // otherwise come back as Edit::All (see Mode::scope) and read as whole-canvas
    // permission until the window-side refusal at commit. Keep it selection-bounded —
    // empty means it changes nothing — as the doc comment promises.
    if claim.is_none() && mode == Mode::Tidy && selection.is_empty() {
        scope.edit = Edit::Only(Default::default());
        scope.add = false;
    }
    scope.within(rect)
}

fn open_draft(
    shared: &Arc<Shared>,
    client: &str,
    brief: &str,
    mode: &str,
    scope: Option<ChatScope>,
    wait: bool,
) -> Result<Value, String> {
    let full =
        format!("This window already has {MAX_DRAFTS} chats drawing; wait for one to finish.");
    if shared.drafts.lock().map_err(|_| "Unavailable")?.len() >= MAX_DRAFTS {
        return Err(full);
    }
    let mode = Mode::ALL
        .into_iter()
        .find(|m| m.name() == mode)
        .unwrap_or(Mode::Draw);
    let id = format!("live-{}", Uuid::new_v4().simple());
    let (reply, scene) = sync_channel(1);
    shared.send(LiveEvent::Open {
        draft_id: id.clone(),
        client: client
            .chars()
            .filter(|c| !c.is_control())
            .take(80)
            .collect(),
        scope,
        wait,
        reply,
    });
    let scene = scene
        .recv_timeout(ANSWER)
        .map_err(|_| "The window did not answer")??;
    scene.document.validate()?;
    let view = view(&scene.document, scene.window);
    let mut draft = Draft::new(scene.document, scene.revision, Profile::Live, mode);
    draft.scope = claim_scope(mode, &scene.selection, scene.claim.as_ref());
    draft.claims = Some(ClaimView {
        claim: scene.claim.clone(),
        others: scene.other_claims.clone(),
    });
    draft.selection = scene.selection;
    draft.pointer = Some(scene.pointer);
    draft.canvas = view;
    draft.dark = scene.dark;
    draft.paper = draft.document.meta.paper.clone();
    draft.brief = brief.chars().take(4_000).collect();
    draft.assets.extend(scene.assets);
    let assets = shared.directory.join(format!("{id}.assets"));
    let value = json!({
        "id": id,
        "revision": draft.revision,
        "view": geometry::report(view),
        "pointer": [scene.pointer[0].round(), scene.pointer[1].round()],
        "you_may": draft.scope.describe(),
        "canvas": super::state::summary(&draft),
    });
    let mut drafts = shared.drafts.lock().map_err(|_| "Unavailable")?;
    // The window said yes, so a chat that cannot start is told so: it gets an end, not a draft.
    let refusal = if !shared.on.load(Ordering::SeqCst) {
        OFF.to_owned()
    } else if drafts.len() >= MAX_DRAFTS {
        format!("This window already has {MAX_DRAFTS} chats drawing; wait for one to finish.")
    } else {
        String::new()
    };
    if !refusal.is_empty() {
        drop(drafts);
        shared.send(LiveEvent::Ended {
            draft_id: id,
            reason: refusal.clone(),
        });
        return Err(refusal);
    }
    drafts.insert(
        id.clone(),
        LiveDraft {
            script: Arc::new(Mutex::new(
                super::scoped_script::ScopedScriptSession::new(id.clone()).for_agent(),
            )),
            id,
            draft,
            used: Instant::now(),
            control: Arc::new(Control::default()),
            serial: Arc::new(Mutex::new(())),
            assets,
        },
    );
    Ok(value)
}

/// What the window shows, in world units.
pub fn view(document: &Document, window: [f32; 2]) -> Rect {
    let v = &document.viewport;
    [
        -v.pan_x / v.zoom,
        -v.pan_y / v.zoom,
        window[0] / v.zoom,
        window[1] / v.zoom,
    ]
}

fn run_tool(
    shared: &Arc<Shared>,
    id: &str,
    tool: &str,
    arguments: &Value,
) -> Result<Value, String> {
    // The window is reached only through the headless service (`live::call`), which has already refused
    // every direct name at the MCP boundary (registry::direct_refusal); a drawing tool it delegates here
    // (get_state, a script run) runs as it always did.
    const GONE: &str = "That live drawing has ended; open it again to continue";
    type Snapshot = (
        Draft,
        Arc<Control>,
        Arc<Mutex<()>>,
        PathBuf,
        Arc<Mutex<super::scoped_script::ScopedScriptSession>>,
    );
    let current = |shared: &Shared| -> Result<Snapshot, String> {
        if !shared.on.load(Ordering::SeqCst) {
            return Err(OFF.into());
        }
        let mut drafts = shared.drafts.lock().map_err(|_| "Unavailable")?;
        let live = drafts.get_mut(id).ok_or(GONE)?;
        live.used = Instant::now();
        Ok((
            live.draft.clone(),
            live.control.clone(),
            live.serial.clone(),
            live.assets.clone(),
            live.script.clone(),
        ))
    };
    let (_, control, serial, assets, script) = current(shared)?;
    let _turn = serial.lock().map_err(|_| "Unavailable")?;
    match control.wait(CALL_WAIT) {
        Gate::Open => {}
        Gate::Paused => {
            return Ok(json!({"result":ToolResult::ok(json!({"wait":PEN_MESSAGE})).to_mcp()}));
        }
        Gate::Stopped => return Err(GONE.into()),
    }
    // The draft is copied so that nothing is locked while a picture renders.
    let (mut draft, ..) = current(shared)?;
    let steps = draft.steps;
    let mut host = LocalHost::new(shared.directory.clone(), assets.clone(), &draft.assets);
    // A scoped script runs on this same draft: the claim's scope, locks, the pen gate
    // above and the one-step commit at finish are unchanged, and this draft's in-memory
    // session is the only script state. The script host cannot read files, generate
    // images or export, whatever a direct tool on this host could do.
    let mut saved_script = None;
    let result = if tool == "script" {
        let mut session = script.lock().map_err(|_| "Unavailable")?;
        // As in the editor MCP: a call discarded for the pen restores its session.
        saved_script = Some(session.clone());
        session.run(&mut draft, arguments, &mut host)
    } else {
        call_tool(&mut draft, tool, arguments, &mut host)
    };
    match control.wait(CALL_WAIT) {
        Gate::Open => {}
        Gate::Paused => {
            if let Some(saved) = saved_script
                && let Ok(mut restored) = script.lock()
            {
                *restored = saved;
            }
            return Ok(json!({"result":ToolResult::ok(json!({"wait":PEN_MESSAGE})).to_mcp()}));
        }
        Gate::Stopped => return Err(GONE.into()),
    }
    let finished = draft.finished.is_some();
    {
        let mut drafts = shared.drafts.lock().map_err(|_| "Unavailable")?;
        let live = drafts.get_mut(id).ok_or(GONE)?;
        if !shared.on.load(Ordering::SeqCst) || live.control.stopped() {
            return Err(OFF.into());
        }
        live.draft = draft.clone();
        live.used = Instant::now();
    }
    for change in host.changes {
        if let Some(stage) = change.stage {
            shared.send(LiveEvent::Canvas(ai::Event::Stage {
                session_id: id.into(),
                stage,
            }));
        }
        shared.send(LiveEvent::Canvas(ai::Event::Strokes {
            session_id: id.into(),
            elements: change.elements,
            removed_ids: change.removed,
            stage: change.stage,
        }));
    }
    for world in host.looks {
        shared.send(LiveEvent::Canvas(ai::Event::Look {
            session_id: id.into(),
            world,
        }));
    }
    if draft.steps != steps
        && let Some(patch) = draft.patch("Live drawing")
    {
        shared.send(LiveEvent::Canvas(ai::Event::Preview {
            session_id: id.into(),
            patch,
        }));
    }
    if !finished {
        return Ok(json!({"result":result.to_mcp()}));
    }
    // Finishing hands this chat's drawing to the window, which applies it as one undoable change.
    let outcome = match draft.patch("Drawn from a chat") {
        None => Ok(draft.revision),
        Some(patch) => {
            let images = images(&assets, &patch);
            let (reply, answer) = sync_channel(1);
            shared.send(LiveEvent::Commit {
                draft_id: id.into(),
                patch,
                scope: draft.scope.clone(),
                images,
                reply,
            });
            answer
                .recv_timeout(ANSWER)
                .map_err(|_| "The window did not answer".to_owned())
                .and_then(|r| r)
        }
    };
    // Only this chat ends; the others in the window keep drawing.
    shared.end_draft(
        id,
        if outcome.is_ok() {
            "Finished"
        } else {
            "The canvas changed, so nothing was applied"
        },
    );
    match outcome {
        Ok(revision) => Ok(
            json!({"result":ToolResult::ok(json!({"finished":true,"revision":revision,"say":"The drawing is on the person's canvas as one undo step."})).to_mcp()}),
        ),
        Err(e) => {
            Ok(json!({"result":ToolResult::error(format!("Nothing was applied: {e}")).to_mcp()}))
        }
    }
}

/// New image files a patch needs.
pub fn images(directory: &Path, patch: &Patch) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = patch
        .upsert_elements
        .iter()
        .filter_map(|e| e.image.as_ref())
        .filter(|i| crate::scene::valid_asset(&i.asset))
        .map(|i| directory.join(&i.asset))
        .filter(|p| p.is_file())
        .collect();
    out.sort();
    out.dedup();
    out
}

// The chat side.

#[derive(Clone, Serialize, Deserialize)]
pub struct Registration {
    version: u32,
    pub window: String,
    pid: u32,
    port: u16,
    secret: String,
    pub title: String,
}

/// Secrets never appear in debug output.
impl std::fmt::Debug for Registration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Registration")
            .field("window", &self.window)
            .field("title", &self.title)
            .finish_non_exhaustive()
    }
}

pub fn directory() -> PathBuf {
    crate::paths::state_dir().join("live")
}

fn alive(pid: u32) -> bool {
    crate::process::running(pid)
}

/// Windows that currently allow drawing. Files of windows that are gone are removed.
pub fn windows(directory: &Path) -> Vec<Registration> {
    let Ok(entries) = fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten().take(200) {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !metadata.file_type().is_file() || metadata.len() > 4_096 {
            continue;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // Someone else could have written a readable file; never use one.
            if metadata.permissions().mode() & 0o077 != 0 {
                continue;
            }
        }
        let Ok(registration) = fs::read(&path)
            .map_err(|_| ())
            .and_then(|b| serde_json::from_slice::<Registration>(&b).map_err(|_| ()))
        else {
            continue;
        };
        if registration.version != 1 || registration.secret.len() != 64 || registration.port == 0 {
            continue;
        }
        if !alive(registration.pid) {
            let _ = fs::remove_file(&path);
            continue;
        }
        out.push(registration);
    }
    out.sort_by(|a, b| a.window.cmp(&b.window));
    out
}

fn send(window: &Registration, mut message: Value, timeout: Duration) -> Result<Value, String> {
    message["secret"] = json!(window.secret);
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, window.port));
    let gone = |_| "That window is closed or no longer allows drawing".to_owned();
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(2)).map_err(gone)?;
    stream
        .set_read_timeout(Some(timeout))
        .map_err(|e| e.to_string())?;
    stream
        .set_write_timeout(Some(Duration::from_secs(10)))
        .map_err(|e| e.to_string())?;
    let mut line = message.to_string();
    line.push('\n');
    stream.write_all(line.as_bytes()).map_err(gone)?;
    let mut reply = String::new();
    BufReader::new(stream.take(MAX_MESSAGE))
        .read_line(&mut reply)
        .map_err(gone)?;
    let reply: Value = serde_json::from_str(&reply)
        .map_err(|_| "That window is closed or no longer allows drawing")?;
    if reply.get("ok").and_then(Value::as_bool) == Some(true) {
        return Ok(reply);
    }
    Err(reply
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or("The window refused")
        .to_owned())
}

/// Starts drawing in a window.
pub fn open(
    window: &Registration,
    client: &str,
    brief: &str,
    mode: &str,
    scope: Option<&ChatScope>,
    wait: bool,
) -> Result<Value, String> {
    let mut reply = send(
        window,
        json!({"op":"open","client":client,"brief":brief,"mode":mode,"scope":scope,"wait":wait}),
        ANSWER + Duration::from_secs(5),
    )?;
    if let Some(map) = reply.as_object_mut() {
        map.remove("ok");
    }
    Ok(reply)
}

/// Runs a tool in the window and returns its MCP result.
pub fn call(
    window: &Registration,
    draft: &str,
    tool: &str,
    arguments: &Value,
) -> Result<Value, String> {
    let reply = send(
        window,
        json!({"op":"call","draft":draft,"tool":tool,"arguments":arguments}),
        CALL_TIMEOUT,
    )?;
    reply
        .get("result")
        .cloned()
        .ok_or_else(|| "The window sent an empty reply".into())
}

pub fn close(window: &Registration, draft: &str) -> Result<(), String> {
    send(window, json!({"op":"close","draft":draft}), ANSWER).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Element, Store};

    struct Window {
        bridge: LiveBridge,
        directory: PathBuf,
    }

    fn window() -> Window {
        let directory =
            std::env::temp_dir().join(format!("crtalo-live-{}", Uuid::new_v4().simple()));
        let bridge = LiveBridge::in_directory(directory.clone(), Arc::new(Mutex::new(None)));
        Window { bridge, directory }
    }
    impl Drop for Window {
        fn drop(&mut self) {
            self.bridge.disable();
            let _ = fs::remove_dir_all(&self.directory);
        }
    }

    fn scene(store: &Store) -> LiveScene {
        LiveScene {
            document: store.document.clone(),
            revision: store.revision,
            selection: vec![],
            pointer: [100.0, 100.0],
            window: [1200.0, 800.0],
            dark: false,
            assets: None,
            claim: None,
            other_claims: vec![],
        }
    }

    /// Answers events until the closure is done with a request from another thread.
    fn serve_while<T: Send + 'static>(
        w: &Window,
        store: &mut Store,
        seen: &mut Vec<String>,
        request: impl FnOnce(Registration) -> T + Send + 'static,
    ) -> T {
        serve_with(w, store, seen, scene, request)
    }

    /// serve_while, answering chats with the scene the answer function makes of the store.
    fn serve_with<T: Send + 'static>(
        w: &Window,
        store: &mut Store,
        seen: &mut Vec<String>,
        answer: impl Fn(&Store) -> LiveScene,
        request: impl FnOnce(Registration) -> T + Send + 'static,
    ) -> T {
        let target = windows(&w.directory).pop().expect("a registered window");
        let client = std::thread::spawn(move || request(target));
        let mut base = store.document.clone();
        loop {
            match w.bridge.wait_event(Duration::from_millis(20)) {
                Some(LiveEvent::Open { reply, .. }) => {
                    seen.push("open".into());
                    base = store.document.clone();
                    let _ = reply.send(Ok(answer(store)));
                }
                Some(LiveEvent::Commit {
                    patch,
                    scope,
                    reply,
                    ..
                }) => {
                    seen.push("commit".into());
                    let _ = reply.send(
                        scope
                            .commit_rebased(store, &base, &patch)
                            .map(|_| store.revision),
                    );
                }
                Some(LiveEvent::Canvas(ai::Event::Strokes { elements, .. })) => {
                    seen.push(format!("strokes {}", elements.len()))
                }
                Some(LiveEvent::Canvas(_)) => {}
                Some(LiveEvent::Ended { reason, .. }) => seen.push(format!("ended {reason}")),
                None if client.is_finished() => return client.join().unwrap(),
                None => {}
            }
        }
    }

    fn opened(w: &Window, store: &mut Store, seen: &mut Vec<String>) -> String {
        serve_while(w, store, seen, |r| {
            open(&r, "chat", "a fox", "draw", None, false)
        })
        .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    #[test]
    fn nothing_is_reachable_until_the_switch_is_on() {
        let mut w = window();
        assert!(windows(&w.directory).is_empty() && !w.bridge.is_enabled());
        w.bridge.enable("Sketch").unwrap();
        let found = windows(&w.directory);
        assert_eq!((found.len(), found[0].title.as_str()), (1, "Sketch"));
        assert!(!format!("{found:?}").contains(&found[0].secret));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let file = w.directory.join(format!("{}.json", found[0].window));
            assert_eq!(
                fs::metadata(&file).unwrap().permissions().mode() & 0o777,
                0o600
            );
            assert_eq!(
                fs::metadata(&w.directory).unwrap().permissions().mode() & 0o777,
                0o700
            );
            // A file others could have written is not trusted.
            fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
            assert!(windows(&w.directory).is_empty());
        }
        w.bridge.disable();
        assert!(!w.bridge.is_enabled());
        assert!(
            send(&found[0], json!({"op":"ping"}), Duration::from_secs(1)).is_err(),
            "an old secret is useless after switching off"
        );
    }

    #[test]
    fn a_wrong_secret_or_a_web_page_gets_no_answer() {
        let mut w = window();
        w.bridge.enable("x").unwrap();
        let mut target = windows(&w.directory).pop().unwrap();
        assert!(send(&target, json!({"op":"ping"}), Duration::from_secs(2)).is_ok());
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, target.port)).unwrap();
        stream
            .write_all(b"POST / HTTP/1.1\r\nOrigin: https://evil.example\r\n\r\n{}")
            .unwrap();
        let mut reply = String::new();
        let _ = stream.read_to_string(&mut reply);
        assert!(reply.is_empty());
        target.secret = "0".repeat(64);
        assert!(send(&target, json!({"op":"ping"}), Duration::from_secs(2)).is_err());
    }

    #[test]
    fn a_live_drawing_is_staged_and_committed_as_one_undo_step() {
        let mut w = window();
        w.bridge.enable("x").unwrap();
        let mut document = Document::default();
        document.elements.push(Element::new("rect", 100.0, 100.0));
        let mut store = Store::new(document.clone()).unwrap();
        let mut seen = Vec::new();
        let id = opened(&w, &mut store, &mut seen);
        assert_eq!(w.bridge.drawing(), Some(id.clone()));
        let second = serve_while(&w, &mut store, &mut seen, |r| {
            open(&r, "other", "", "draw", None, false)
        });
        assert!(
            second.is_ok(),
            "a second chat is the window's decision now: {second:?}"
        );
        for stage in ["contour", "detail"] {
            let draft = id.clone();
            let reply = serve_while(&w, &mut store, &mut seen, move |r| {
                call(
                    &r,
                    &draft,
                    "draw",
                    &json!({"stage":stage,"strokes":[{"points":[[1,2],[30,40]]}]}),
                )
            })
            .unwrap();
            assert!(reply.get("isError").is_none(), "{reply}");
            assert_eq!(store.document, document, "staged, not applied");
        }
        let draft = id.clone();
        let reply = serve_while(&w, &mut store, &mut seen, move |r| {
            call(&r, &draft, "revise", &json!({"delete":[r.window]}))
        });
        assert_eq!(reply.unwrap()["isError"], true);
        // Looking is checked elsewhere; a blind second finish is accepted.
        for _ in 0..2 {
            let draft = id.clone();
            serve_while(&w, &mut store, &mut seen, move |r| {
                call(&r, &draft, "finish", &json!({"summary":"Fox"}))
            })
            .unwrap();
        }
        assert_eq!(store.document.elements.len(), 3);
        assert!(store.undo());
        assert_eq!(store.document, document);
        assert!(!store.undo(), "one undo step");
        assert_eq!(seen.iter().filter(|s| *s == "commit").count(), 1);
        assert!(
            seen.iter().any(|s| s == "strokes 1") && seen.iter().any(|s| s == "ended Finished"),
            "{seen:?}"
        );
        let gone = serve_while(&w, &mut store, &mut seen, move |r| {
            call(&r, &id, "draw", &json!({}))
        });
        assert!(gone.unwrap_err().contains("ended"));
    }

    #[test]
    fn a_canvas_that_moved_on_keeps_the_persons_edit_and_the_chat_lands() {
        let mut w = window();
        w.bridge.enable("x").unwrap();
        let mut store = Store::new(Document::default()).unwrap();
        let mut seen = Vec::new();
        let id = opened(&w, &mut store, &mut seen);
        let draft = id.clone();
        serve_while(&w, &mut store, &mut seen, move |r| {
            call(
                &r,
                &draft,
                "draw",
                &json!({"strokes":[{"points":[[1,2],[30,40]]}]}),
            )
        })
        .unwrap();
        let mut edited = store.document.clone();
        edited.elements.push(Element::new("rect", 1.0, 1.0));
        store.commit(edited.clone()).unwrap();
        // The person's edit is elsewhere, so the chat's stroke lands on top of it as one step. The
        // first finish asks for a look; a blind second finish is accepted, as in the test above.
        let mut finished = Value::Null;
        for _ in 0..2 {
            let draft = id.clone();
            finished = serve_while(&w, &mut store, &mut seen, move |r| {
                call(&r, &draft, "finish", &json!({}))
            })
            .unwrap();
        }
        assert!(
            finished.to_string().contains(r#"finished\":true"#),
            "{finished}"
        );
        assert_eq!(store.document.elements.len(), edited.elements.len() + 1);
        assert_eq!(
            store.document.elements[..edited.elements.len()],
            edited.elements[..]
        );
        assert!(w.bridge.drawing().is_none());
    }

    #[test]
    fn switching_off_or_closing_the_window_ends_the_drawing() {
        let mut w = window();
        w.bridge.enable("x").unwrap();
        let mut store = Store::new(Document::default()).unwrap();
        let mut seen = Vec::new();
        let id = opened(&w, &mut store, &mut seen);
        let target = windows(&w.directory).pop().unwrap();
        w.bridge.disable();
        assert!(
            call(
                &target,
                &id,
                "draw",
                &json!({"strokes":[{"points":[[1,2],[30,40]]}]})
            )
            .is_err()
        );
        assert!(windows(&w.directory).is_empty());
        assert!(matches!(
            w.bridge.next_event(),
            Some(LiveEvent::Ended { .. })
        ));
        // On again is a new permission: the old draft stays gone.
        w.bridge.enable("x").unwrap();
        let target = windows(&w.directory).pop().unwrap();
        assert!(
            call(&target, &id, "draw", &json!({}))
                .unwrap_err()
                .contains("ended")
        );
        w.bridge.end("Stop");
        assert!(w.bridge.is_enabled());
    }

    #[test]
    fn a_window_may_refuse_and_dead_windows_are_forgotten() {
        let mut w = window();
        w.bridge.enable("x").unwrap();
        let target = windows(&w.directory).pop().unwrap();
        let client = std::thread::spawn({
            let target = target.clone();
            move || open(&target, "chat", "", "draw", None, false)
        });
        match w.bridge.wait_event(Duration::from_secs(5)) {
            Some(LiveEvent::Open { reply, .. }) => {
                reply.send(Err("Finish your text first".into())).unwrap()
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(
            client.join().unwrap().unwrap_err(),
            "Finish your text first"
        );
        assert!(w.bridge.drawing().is_none());
        let mut dead = target;
        dead.pid = u32::MAX - 1;
        dead.window = "dead".into();
        write_private(
            &w.directory.join("dead.json"),
            &serde_json::to_vec(&dead).unwrap(),
        )
        .unwrap();
        #[cfg(target_os = "linux")]
        {
            assert_eq!(windows(&w.directory).len(), 1);
            assert!(!w.directory.join("dead.json").exists());
        }
    }

    const REFUSED: &str = "This window is busy where you asked to draw: the left part is claimed by an AI run. Ask for a region that is free, or wait.";

    #[test]
    fn the_scope_and_wait_reach_the_window_and_older_requests_still_work() {
        let mut w = window();
        w.bridge.enable("x").unwrap();
        let target = windows(&w.directory).pop().unwrap();
        let asked = std::thread::spawn({
            let target = target.clone();
            move || {
                open(
                    &target,
                    "chat",
                    "",
                    "draw",
                    Some(&ChatScope::Elements(vec!["a".into()])),
                    true,
                )
            }
        });
        match w.bridge.wait_event(Duration::from_secs(5)) {
            Some(LiveEvent::Open {
                scope, wait, reply, ..
            }) => {
                assert_eq!(scope, Some(ChatScope::Elements(vec!["a".into()])));
                assert!(wait);
                reply.send(Err(REFUSED.into())).unwrap();
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(asked.join().unwrap().unwrap_err(), REFUSED);

        // A chat from before scopes sent neither field: the window sees the default.
        let plain = std::thread::spawn({
            let target = target.clone();
            move || {
                send(
                    &target,
                    json!({"op":"open","client":"old","brief":"","mode":"draw"}),
                    Duration::from_secs(5),
                )
            }
        });
        match w.bridge.wait_event(Duration::from_secs(5)) {
            Some(LiveEvent::Open {
                scope, wait, reply, ..
            }) => {
                assert!(scope.is_none() && !wait);
                reply.send(Err("busy".into())).unwrap();
            }
            other => panic!("{other:?}"),
        }
        assert!(plain.join().unwrap().is_err());

        // A scope the window cannot read is refused before any event reaches the window.
        let garbled = send(
            &target,
            json!({"op":"open","client":"bad","brief":"","mode":"draw","scope":{"nowhere":1}}),
            Duration::from_secs(5),
        );
        assert!(garbled.unwrap_err().contains("does not understand"));
        assert!(w.bridge.wait_event(Duration::from_millis(100)).is_none());
    }

    #[test]
    fn a_granted_claim_confines_the_chat_and_get_state_says_where_it_may_work() {
        let mut w = window();
        w.bridge.enable("x").unwrap();
        let mut store = Store::new(Document::default()).unwrap();
        let mut seen = Vec::new();
        let claim = ClaimInfo {
            holder: "AI run".into(),
            label: "Left".into(),
            rect: Some([0.0, 0.0, 200.0, 200.0]),
        };
        let other = ClaimInfo {
            holder: "OpenCode chat".into(),
            label: "Right".into(),
            rect: Some([800.0, 0.0, 100.0, 100.0]),
        };
        let opened = serve_with(
            &w,
            &mut store,
            &mut seen,
            move |s| LiveScene {
                claim: Some(claim.clone()),
                other_claims: vec![other.clone()],
                ..scene(s)
            },
            |r| open(&r, "chat", "", "draw", None, false),
        )
        .unwrap();
        let id = opened["id"].as_str().unwrap().to_owned();

        let draft = id.clone();
        let inside = serve_while(&w, &mut store, &mut seen, move |r| {
            call(
                &r,
                &draft,
                "draw",
                &json!({"strokes":[{"points":[[10,10],[60,60]]}]}),
            )
        })
        .unwrap();
        assert!(inside.get("isError").is_none(), "{inside}");

        let draft = id.clone();
        let outside = serve_while(&w, &mut store, &mut seen, move |r| {
            call(
                &r,
                &draft,
                "draw",
                &json!({"strokes":[{"points":[[500,500],[560,560]]}]}),
            )
        })
        .unwrap();
        assert_eq!(outside["isError"], true, "{outside}");

        let draft = id.clone();
        let state = serve_while(&w, &mut store, &mut seen, move |r| {
            call(&r, &draft, "get_state", &json!({}))
        })
        .unwrap();
        let state: Value =
            serde_json::from_str(state["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(state["claim"]["label"], "Left");
        assert_eq!(state["other_claims"][0]["label"], "Right");
        assert!(state["you_may"].as_str().unwrap().contains("region"));
        assert_eq!(
            store.document,
            Document::default(),
            "nothing is applied yet"
        );
    }

    #[test]
    fn a_whole_claim_chat_edits_beyond_the_selection_and_defines_a_token() {
        let mut w = window();
        w.bridge.enable("Sketch").unwrap();
        let mut doc = Document::default();
        for (id, x) in [("sel", 100.0), ("other", 400.0)] {
            let mut e = Element::new("rect", x, 100.0);
            e.id = id.into();
            doc.elements.push(e);
        }
        let original_other_x = doc.elements[1].x;
        let mut store = Store::new(doc.clone()).unwrap();
        let mut seen = Vec::new();
        // The window has "sel" selected, but it granted a whole-drawing claim:
        // the selection must not narrow the chat to it.
        let whole = ClaimInfo {
            holder: "chat".into(),
            label: "All".into(),
            rect: None,
        };
        let opened = serve_with(
            &w,
            &mut store,
            &mut seen,
            move |s| LiveScene {
                claim: Some(whole.clone()),
                selection: vec!["sel".into()],
                ..scene(s)
            },
            |r| open(&r, "chat", "", "diagram", None, false),
        )
        .unwrap();
        let id = opened["id"].as_str().unwrap().to_owned();
        assert!(
            opened["you_may"].as_str().unwrap().contains("anything"),
            "{opened}"
        );

        let draft = id.clone();
        let token = serve_while(&w, &mut store, &mut seen, move |r| {
            call(
                &r,
                &draft,
                "components",
                &json!({"op":"define_token","name":"Brand","value":"#112233"}),
            )
        })
        .unwrap();
        assert!(token.get("isError").is_none(), "{token}");
        let draft = id.clone();
        let moved = serve_while(&w, &mut store, &mut seen, move |r| {
            call(
                &r,
                &draft,
                "revise",
                &json!({"move":[{"ids":["other"],"by":[10,0]}]}),
            )
        })
        .unwrap();
        assert!(moved.get("isError").is_none(), "{moved}");
        assert_eq!(store.document, doc, "staged, not applied");

        for _ in 0..2 {
            let draft = id.clone();
            serve_while(&w, &mut store, &mut seen, move |r| {
                call(&r, &draft, "finish", &json!({}))
            })
            .unwrap();
        }
        assert_eq!(store.document.tokens.len(), 1, "the library change landed");
        assert_eq!(
            store.document.elements[1].x,
            original_other_x + 10.0,
            "an element outside the editor selection moved under a whole claim"
        );
        assert!(store.undo());
        assert_eq!(store.document, doc, "one undo step for element and library");
        assert!(!store.undo());
    }

    #[test]
    fn chat_areas_follow_the_scope_and_name_what_is_missing() {
        let mut doc = Document::default();
        // Element::new centres on the point, so the corner is set on its own.
        let mut rect = Element::new("rect", 0.0, 0.0);
        rect.x = 10.0;
        rect.y = 20.0;
        rect.id = "r1".into();
        rect.w = 30.0;
        rect.h = 40.0;
        doc.elements.push(rect);
        let mut scene = Element::new("scene", 0.0, 0.0);
        scene.id = "s1".into();
        scene.w = 300.0;
        scene.h = 200.0;
        doc.elements.push(scene);

        assert_eq!(chat_area(&doc, &ChatScope::Whole), Ok(Area::Whole));
        assert_eq!(
            chat_area(&doc, &ChatScope::Region([10.0, 20.0, 30.0, 40.0])),
            Ok(Area::Region([10.0, 20.0, 40.0, 60.0]))
        );
        assert!(chat_area(&doc, &ChatScope::Region([0.0, 0.0, 0.0, 5.0])).is_err());
        assert!(chat_area(&doc, &ChatScope::Region([f32::NAN, 0.0, 5.0, 5.0])).is_err());
        // A scene's area is its element's bounds, as the rest of the canvas measures them.
        let [x, y, w, h] = geometry::element_bounds(&doc, &doc.elements[1]);
        assert_eq!(
            chat_area(&doc, &ChatScope::Scene("s1".into())),
            Ok(Area::Scene {
                id: "s1".into(),
                rect: [x, y, x + w, y + h]
            })
        );
        assert!(
            chat_area(&doc, &ChatScope::Scene("r1".into())).is_err(),
            "a rect is not a scene"
        );
        assert!(chat_area(&doc, &ChatScope::Scene("nope".into())).is_err());
        let Ok(Area::Elements { ids, rect }) =
            chat_area(&doc, &ChatScope::Elements(vec!["r1".into()]))
        else {
            panic!("a selection is an area");
        };
        assert_eq!(ids, vec!["r1".to_string()]);
        // The box is the element's bounds, padded by the 120-unit minimum on every side.
        assert_eq!(rect, [-110.0, -100.0, 160.0, 180.0]);
        assert!(chat_area(&doc, &ChatScope::Elements(vec!["r1".into(), "nope".into()])).is_err());
    }

    #[test]
    fn a_whole_claim_gives_a_whole_scope_and_a_partial_claim_is_never_broadened() {
        let claim = |rect: Option<[f32; 4]>| ClaimInfo {
            holder: "AI run".into(),
            label: "x".into(),
            rect,
        };
        let selection = vec!["a".to_string()];
        // A granted whole claim (present, no rect): the incidental editor
        // selection does not narrow it, whatever it contains.
        for mode in [Mode::Draw, Mode::Diagram, Mode::Tidy] {
            let scope = claim_scope(mode, &selection, Some(&claim(None)));
            assert!(scope.covers_whole_drawing(), "{mode:?}: {scope:?}");
            assert!(scope.allows_library_edits(), "{mode:?}");
            assert!(scope.may_edit("anything"), "{mode:?}");
        }
        // Annotate keeps its own-elements-only rule even under a whole claim
        // (and its tool list has no components tool at all).
        let annotate = claim_scope(Mode::Annotate, &selection, Some(&claim(None)));
        assert!(!annotate.covers_whole_drawing(), "{annotate:?}");
        assert!(!annotate.allows_library_edits());
        // A region claim stays confined to the region and the selection,
        // however the whole-claim rule above reads.
        let region = claim_scope(
            Mode::Draw,
            &selection,
            Some(&claim(Some([10.0, 20.0, 300.0, 400.0]))),
        );
        assert_eq!(region.region, Some([10.0, 20.0, 310.0, 420.0]));
        assert!(!region.covers_whole_drawing());
        assert!(!region.allows_library_edits());
        assert!(region.may_edit("a") && !region.may_edit("b"));
        // No claim at all is not a whole claim: the selection still bounds it.
        let none = claim_scope(Mode::Draw, &selection, None);
        assert!(!none.covers_whole_drawing());
        assert!(!none.allows_library_edits());
        assert!(none.may_edit("a") && !none.may_edit("b"));
    }

    #[test]
    fn a_scope_argument_is_whole_or_exactly_one_known_way_to_name_an_area() {
        let mut p = Problems::default();
        assert_eq!(
            parse_scope(&json!("whole"), "scope", &mut p),
            Some(ChatScope::Whole)
        );
        assert_eq!(
            parse_scope(&json!({"region":[1,2,3,4]}), "scope", &mut p),
            Some(ChatScope::Region([1.0, 2.0, 3.0, 4.0]))
        );
        assert_eq!(
            parse_scope(&json!({"scene":"s"}), "scope", &mut p),
            Some(ChatScope::Scene("s".into()))
        );
        assert_eq!(
            parse_scope(&json!({"elements":["a","b"]}), "scope", &mut p),
            Some(ChatScope::Elements(vec!["a".into(), "b".into()]))
        );
        assert!(p.is_empty(), "{p}");
        for bad in [
            json!("everything"),
            json!({}),
            json!({"region":[1,2,3,4],"scene":"s"}),
            json!({"elements":[]}),
            json!({"region":[1,2,0,4]}),
            json!({"regoin":[1,2,3,4]}),
            json!(5),
        ] {
            let mut p = Problems::default();
            assert_eq!(parse_scope(&bad, "scope", &mut p), None, "{bad}");
            assert!(!p.is_empty(), "{bad}");
        }
        let mut p = Problems::default();
        parse_scope(&json!({"regoin":[1,2,3,4]}), "scope", &mut p);
        let text = p.to_string();
        assert!(
            text.contains("did you mean `region`") && text.contains("scope.regoin"),
            "{text}"
        );
    }

    #[test]
    fn a_disabled_scoped_script_is_refused_at_the_live_boundary_and_the_draft_survives() {
        let _guard = super::super::scoped_script::test_lock();
        super::super::scoped_script::force_scoped_on(Some(false));
        let mut w = window();
        w.bridge.enable("x").unwrap();
        let mut store = Store::new(Document::default()).unwrap();
        let mut seen = Vec::new();
        let id = opened(&w, &mut store, &mut seen);
        let draft = id.clone();
        let reply = serve_while(&w, &mut store, &mut seen, move |r| {
            call(
                &r,
                &draft,
                "script",
                &json!({"code": "canvas.shapes({shapes:[{id:'s1',kind:'rect',at:[10,10],box:[40,30]}]})"}),
            )
        })
        .unwrap();
        assert_eq!(reply["isError"], true, "{reply}");
        assert!(
            reply.to_string().contains("turned off for agents"),
            "{reply}"
        );
        assert_eq!(
            w.bridge.drawing(),
            Some(id.clone()),
            "the draft is still open"
        );
        assert!(store.document.elements.is_empty());
        assert!(!seen.iter().any(|s| s == "commit"), "{seen:?}");
        // The same draft still takes ordinary tools.
        let draft = id.clone();
        let reply = serve_while(&w, &mut store, &mut seen, move |r| {
            call(
                &r,
                &draft,
                "draw",
                &json!({"strokes":[{"points":[[1,2],[30,40]]}]}),
            )
        })
        .unwrap();
        assert!(reply.get("isError").is_none(), "{reply}");
        super::super::scoped_script::force_scoped_on(None);
    }

    #[test]
    fn a_scoped_script_at_the_live_boundary_stays_in_its_claim_and_commits_as_one_undo_step() {
        let _guard = super::super::scoped_script::test_lock();
        super::super::scoped_script::force_scoped_on(Some(true));
        let mut w = window();
        w.bridge.enable("x").unwrap();
        let mut store = Store::new(Document::default()).unwrap();
        let mut seen = Vec::new();
        let claim = ClaimInfo {
            holder: "AI run".into(),
            label: "Left".into(),
            rect: Some([0.0, 0.0, 200.0, 200.0]),
        };
        let opened_reply = serve_with(
            &w,
            &mut store,
            &mut seen,
            move |s| LiveScene {
                claim: Some(claim.clone()),
                ..scene(s)
            },
            |r| open(&r, "chat", "", "draw", None, false),
        )
        .unwrap();
        let id = opened_reply["id"].as_str().unwrap().to_owned();
        let revision = opened_reply["revision"].clone();

        // Inside the claimed rectangle the script draws, previewed like any live call.
        let draft = id.clone();
        let inside = serve_while(&w, &mut store, &mut seen, move |r| {
            call(
                &r,
                &draft,
                "script",
                &json!({"revision": revision, "code": "canvas.shapes({shapes:[{id:'s1',kind:'rect',at:[10,10],box:[50,40]}]}); memory.set('k', 'v'); return memory.get('k')"}),
            )
        })
        .unwrap();
        assert!(inside.get("isError").is_none(), "{inside}");
        let inside_body: Value =
            serde_json::from_str(inside["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(inside_body["value"], json!("v"), "{inside}");
        assert!(store.document.elements.is_empty(), "staged, not applied");

        // Outside the claim, a stale revision, recursion and generation are all refused
        // at this boundary and change nothing in the staged draft or the store.
        for arguments in [
            json!({"code": "canvas.shapes({shapes:[{id:'s2',kind:'rect',at:[500,500],box:[40,30]}]})"}),
            json!({"revision": 999, "code": "canvas.shapes({shapes:[{id:'s3',kind:'rect',at:[10,10],box:[40,30]}]})"}),
            json!({"code": "canvas.script({code: '1'})"}),
            json!({"code": "canvas.generate_image({prompt: 'a cat'})"}),
            json!({"code": "canvas.place({image: '/tmp/secret.png', at: [10, 10]})"}),
        ] {
            let draft = id.clone();
            let value = arguments.clone();
            let refused = serve_while(&w, &mut store, &mut seen, move |r| {
                call(&r, &draft, "script", &value)
            })
            .unwrap();
            assert_eq!(refused["isError"], true, "{arguments}: {refused}");
            assert!(store.document.elements.is_empty());
        }

        // The job's memory is still there for its next script in this draft.
        let draft = id.clone();
        let remembered = serve_while(&w, &mut store, &mut seen, move |r| {
            call(
                &r,
                &draft,
                "script",
                &json!({"code": "return memory.get('k')"}),
            )
        })
        .unwrap();
        let remembered_body: Value =
            serde_json::from_str(remembered["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(remembered_body["value"], json!("v"), "{remembered}");

        // Finish (twice: the first asks for a look) commits the whole live draft,
        // scripted shape included, as the existing one undo step.
        for _ in 0..2 {
            let draft = id.clone();
            serve_while(&w, &mut store, &mut seen, move |r| {
                call(&r, &draft, "finish", &json!({"summary": "Scripted live"}))
            })
            .unwrap();
        }
        assert_eq!(store.document.elements.len(), 1);
        assert_eq!(store.document.elements[0].id, "s1");
        assert!(store.undo());
        assert!(store.document.elements.is_empty());
        assert!(!store.undo(), "one undo step");
        assert_eq!(seen.iter().filter(|s| *s == "commit").count(), 1);
        assert!(w.bridge.drawing().is_none());
        super::super::scoped_script::force_scoped_on(None);
    }

    fn open_claimed(
        w: &Window,
        store: &mut Store,
        seen: &mut Vec<String>,
        label: &str,
        rect: [f32; 4],
    ) -> String {
        let claim = ClaimInfo {
            holder: "OpenCode chat".into(),
            label: label.into(),
            rect: Some(rect),
        };
        serve_with(
            w,
            store,
            seen,
            move |s| LiveScene {
                claim: Some(claim.clone()),
                ..scene(s)
            },
            |r| open(&r, "chat", "", "draw", None, false),
        )
        .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn draw_at(
        w: &Window,
        store: &mut Store,
        seen: &mut Vec<String>,
        id: &str,
        points: Value,
    ) -> Value {
        let id = id.to_owned();
        serve_while(w, store, seen, move |r| {
            call(&r, &id, "draw", &json!({"strokes":[{"points": points}]}))
        })
        .unwrap()
    }

    fn state_of(w: &Window, store: &mut Store, seen: &mut Vec<String>, id: &str) -> Value {
        let id = id.to_owned();
        let reply = serve_while(w, store, seen, move |r| {
            call(&r, &id, "get_state", &json!({}))
        })
        .unwrap();
        serde_json::from_str(reply["content"][0]["text"].as_str().unwrap()).unwrap()
    }

    #[test]
    fn two_chats_draw_in_one_window_each_in_its_own_scope() {
        let mut w = window();
        w.bridge.enable("x").unwrap();
        let mut store = Store::new(Document::default()).unwrap();
        let mut seen = Vec::new();
        let a = open_claimed(&w, &mut store, &mut seen, "Left", [0.0, 0.0, 200.0, 200.0]);
        let b = open_claimed(
            &w,
            &mut store,
            &mut seen,
            "Right",
            [500.0, 0.0, 200.0, 200.0],
        );
        assert_ne!(a, b);
        assert_eq!(w.bridge.drawings(), 2);

        let own = draw_at(&w, &mut store, &mut seen, &a, json!([[10, 10], [60, 60]]));
        assert!(own.get("isError").is_none(), "{own}");
        let own = draw_at(&w, &mut store, &mut seen, &b, json!([[510, 10], [560, 60]]));
        assert!(own.get("isError").is_none(), "{own}");
        // Each chat is refused outside its own scope, so every call reached its own drawing.
        let wrong = draw_at(&w, &mut store, &mut seen, &a, json!([[510, 10], [560, 60]]));
        assert_eq!(wrong["isError"], true, "{wrong}");
        let wrong = draw_at(&w, &mut store, &mut seen, &b, json!([[10, 10], [60, 60]]));
        assert_eq!(wrong["isError"], true, "{wrong}");

        assert_eq!(
            state_of(&w, &mut store, &mut seen, &a)["claim"]["label"],
            "Left"
        );
        assert_eq!(
            state_of(&w, &mut store, &mut seen, &b)["claim"]["label"],
            "Right"
        );
    }

    #[test]
    fn committing_one_chat_does_not_end_the_other() {
        let mut w = window();
        w.bridge.enable("x").unwrap();
        let mut store = Store::new(Document::default()).unwrap();
        let mut seen = Vec::new();
        let a = open_claimed(&w, &mut store, &mut seen, "Left", [0.0, 0.0, 200.0, 200.0]);
        let b = open_claimed(
            &w,
            &mut store,
            &mut seen,
            "Right",
            [500.0, 0.0, 200.0, 200.0],
        );
        assert!(
            draw_at(&w, &mut store, &mut seen, &a, json!([[10, 10], [60, 60]]))
                .get("isError")
                .is_none()
        );
        assert!(
            draw_at(&w, &mut store, &mut seen, &b, json!([[510, 10], [560, 60]]))
                .get("isError")
                .is_none()
        );

        // The first finish asks for a look; a blind second finish commits a's drawing.
        let mut finished = Value::Null;
        for _ in 0..2 {
            let id = a.clone();
            finished = serve_while(&w, &mut store, &mut seen, move |r| {
                call(&r, &id, "finish", &json!({}))
            })
            .unwrap();
        }
        assert!(
            finished.to_string().contains(r#"finished\":true"#),
            "{finished}"
        );
        assert_eq!(seen.iter().filter(|s| *s == "commit").count(), 1);
        assert!(!store.document.elements.is_empty());
        assert_eq!(w.bridge.drawings(), 1, "only a has ended");
        assert_eq!(w.bridge.drawing(), Some(b.clone()));
        assert_eq!(
            state_of(&w, &mut store, &mut seen, &b)["claim"]["label"],
            "Right"
        );
    }

    #[test]
    fn disabling_the_window_ends_every_chat() {
        let mut w = window();
        w.bridge.enable("x").unwrap();
        let mut store = Store::new(Document::default()).unwrap();
        let mut seen = Vec::new();
        let a = open_claimed(&w, &mut store, &mut seen, "Left", [0.0, 0.0, 200.0, 200.0]);
        let b = open_claimed(
            &w,
            &mut store,
            &mut seen,
            "Right",
            [500.0, 0.0, 200.0, 200.0],
        );
        let target = windows(&w.directory).pop().unwrap();
        w.bridge.disable();
        for id in [&a, &b] {
            assert!(call(&target, id, "draw", &json!({})).is_err());
        }
        let mut ended = 0;
        while let Some(event) = w.bridge.next_event() {
            if let LiveEvent::Ended { reason, .. } = event {
                assert!(reason.contains("switched off"), "{reason}");
                ended += 1;
            }
        }
        assert_eq!(ended, 2);
    }

    #[test]
    fn a_window_takes_at_most_32_chats_at_once() {
        let mut w = window();
        w.bridge.enable("x").unwrap();
        let mut store = Store::new(Document::default()).unwrap();
        let mut seen = Vec::new();
        let mut ids = Vec::new();
        for _ in 0..MAX_DRAFTS {
            ids.push(opened(&w, &mut store, &mut seen));
        }
        assert_eq!(w.bridge.drawings(), MAX_DRAFTS);
        let refused = serve_while(&w, &mut store, &mut seen, |r| {
            open(&r, "chat", "", "draw", None, false)
        });
        assert!(refused.unwrap_err().contains("already has 32 chats"));
        assert_eq!(w.bridge.drawings(), MAX_DRAFTS);
        // Ending one chat frees its place.
        assert!(w.bridge.end_draft(&ids[0], "Stopped"));
        let again = serve_while(&w, &mut store, &mut seen, |r| {
            open(&r, "chat", "", "draw", None, false)
        });
        assert!(again.is_ok(), "{again:?}");
    }
}
