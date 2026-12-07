//! Drawing from a chat into an open window. Off until the window's owner switches it on.
//!
//! While on, the window listens on a loopback port and leaves a private registration file with a
//! random secret, which only the same user can read. The draft lives in the window process, so
//! closing the window ends it. Switching off removes the file, forgets the secret and drops the draft.
#![allow(dead_code)] // The window-side switch and event consumer land with the editor split.

use super::control::{CALL_WAIT, Control, Gate, PEN_MESSAGE};
use super::geometry::{self, Rect};
use super::render::{LocalHost, private_directory, write_private};
use super::{Draft, Mode, Profile, Scope, ToolResult, call as call_tool};
use crate::ai::{self, SharedWake, wake};
use crate::mcp::constant_time_equal;
use crate::scene::{Document, Patch};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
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
}

/// What the window has to handle. Reply senders that are dropped count as a refusal.
#[derive(Debug)]
pub enum LiveEvent {
    /// A chat wants to draw. Answer with the current scene, or why not.
    Open {
        draft_id: String,
        client: String,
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
    assets: PathBuf,
}

struct Shared {
    on: AtomicBool,
    secret: String,
    window: String,
    directory: PathBuf,
    draft: Mutex<Option<LiveDraft>>,
    tx: mpsc::Sender<LiveEvent>,
    waker: SharedWake,
    connections: AtomicUsize,
}

impl Shared {
    fn send(&self, event: LiveEvent) {
        let _ = self.tx.send(event);
        wake(&self.waker);
    }

    fn end(&self, reason: &str) -> bool {
        let ended = self.draft.lock().ok().and_then(|mut d| d.take());
        let Some(draft) = ended else { return false };
        draft.control.stop();
        let _ = fs::remove_dir_all(&draft.assets);
        self.send(LiveEvent::Ended {
            draft_id: draft.id,
            reason: reason.to_owned(),
        });
        true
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

    /// The draft a chat is drawing now.
    pub fn drawing(&self) -> Option<String> {
        let shared = self.shared.as_ref()?;
        shared.draft.lock().ok()?.as_ref().map(|d| d.id.clone())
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
            draft: Mutex::new(None),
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
            .name("opendraw-live".into())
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
        shared.end("Drawing from chats was switched off in this window");
    }

    /// Stops the current drawing but leaves the switch on.
    pub fn end(&self, reason: &str) -> bool {
        self.shared.as_ref().is_some_and(|s| s.end(reason))
    }

    /// The person takes the pen: calls wait until resumed.
    pub fn pause(&self) -> bool {
        self.control().is_some_and(|c| c.pause())
    }
    pub fn resume(&self) -> bool {
        self.control().is_some_and(|c| c.resume())
    }
    fn control(&self) -> Option<Arc<Control>> {
        let shared = self.shared.as_ref()?;
        shared
            .draft
            .lock()
            .ok()?
            .as_ref()
            .map(|d| d.control.clone())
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
            let idle = shared.draft.lock().is_ok_and(|d| {
                d.as_ref()
                    .is_some_and(|d| d.used.elapsed() > IDLE && !d.control.is_paused())
            });
            if idle {
                shared.end("The chat stopped drawing");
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
        "ping" => Ok(json!({"drawing":shared.draft.lock().map_err(|_| "Unavailable")?.is_some()})),
        "open" => open_draft(shared, text("client"), text("brief"), text("mode")),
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
            let mine = shared
                .draft
                .lock()
                .map_err(|_| "Unavailable")?
                .as_ref()
                .is_some_and(|d| d.id == text("draft"));
            if !mine {
                return Err("That live drawing has ended".into());
            }
            shared.end("The chat stopped drawing");
            Ok(json!({}))
        }
        _ => Err("Unknown operation".into()),
    }
}

fn open_draft(
    shared: &Arc<Shared>,
    client: &str,
    brief: &str,
    mode: &str,
) -> Result<Value, String> {
    if shared.draft.lock().map_err(|_| "Unavailable")?.is_some() {
        return Err("Another chat is already drawing in that window".into());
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
        reply,
    });
    let scene = scene
        .recv_timeout(ANSWER)
        .map_err(|_| "The window did not answer")??;
    scene.document.validate()?;
    let view = view(&scene.document, scene.window);
    let mut draft = Draft::new(scene.document, scene.revision, Profile::Live, mode);
    draft.scope = mode.scope(&scene.selection, &[]);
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
    let mut slot = shared.draft.lock().map_err(|_| "Unavailable")?;
    if slot.is_some() {
        return Err("Another chat is already drawing in that window".into());
    }
    if !shared.on.load(Ordering::SeqCst) {
        return Err(OFF.into());
    }
    *slot = Some(LiveDraft {
        id,
        draft,
        used: Instant::now(),
        control: Arc::new(Control::default()),
        serial: Arc::new(Mutex::new(())),
        assets,
    });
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
    const GONE: &str = "That live drawing has ended; open it again to continue";
    type Snapshot = (Draft, Arc<Control>, Arc<Mutex<()>>, PathBuf);
    let current = |shared: &Shared| -> Result<Snapshot, String> {
        if !shared.on.load(Ordering::SeqCst) {
            return Err(OFF.into());
        }
        let mut slot = shared.draft.lock().map_err(|_| "Unavailable")?;
        let live = slot.as_mut().filter(|d| d.id == id).ok_or(GONE)?;
        live.used = Instant::now();
        Ok((
            live.draft.clone(),
            live.control.clone(),
            live.serial.clone(),
            live.assets.clone(),
        ))
    };
    let (_, control, serial, assets) = current(shared)?;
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
    let result = call_tool(&mut draft, tool, arguments, &mut host);
    match control.wait(CALL_WAIT) {
        Gate::Open => {}
        Gate::Paused => {
            return Ok(json!({"result":ToolResult::ok(json!({"wait":PEN_MESSAGE})).to_mcp()}));
        }
        Gate::Stopped => return Err(GONE.into()),
    }
    let finished = draft.finished.is_some();
    {
        let mut slot = shared.draft.lock().map_err(|_| "Unavailable")?;
        let live = slot.as_mut().filter(|d| d.id == id).ok_or(GONE)?;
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
    // Finishing hands the whole drawing to the window, which applies it as one undoable change.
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
    shared.end(if outcome.is_ok() {
        "Finished"
    } else {
        "The canvas changed, so nothing was applied"
    });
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
    ai::state_dir().join("live")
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
pub fn open(window: &Registration, client: &str, brief: &str, mode: &str) -> Result<Value, String> {
    let mut reply = send(
        window,
        json!({"op":"open","client":client,"brief":brief,"mode":mode}),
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
            std::env::temp_dir().join(format!("opendraw-live-{}", Uuid::new_v4().simple()));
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
        }
    }

    /// Answers events until the closure is done with a request from another thread.
    fn serve_while<T: Send + 'static>(
        w: &Window,
        store: &mut Store,
        seen: &mut Vec<String>,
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
                    let _ = reply.send(Ok(scene(store)));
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
        serve_while(w, store, seen, |r| open(&r, "chat", "a fox", "draw")).unwrap()["id"]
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
        let second = serve_while(&w, &mut store, &mut seen, |r| open(&r, "other", "", "draw"));
        assert!(second.unwrap_err().contains("already drawing"));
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
            move || open(&target, "chat", "", "draw")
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
}
