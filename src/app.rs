use crate::ai::{self, Client, Event, Settings};
use crate::persistence::{self, Event as SaveEvent, Persistence};
use crate::scene::{Bindings, Document, Element, Store};
use rune::{Drag, FileDialogOptions, Key, KeyEvent, Phase, TextEdit, Tx, WheelEvent};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

const SPINNER_FRAME: Duration = Duration::from_millis(350);
const UNSAVED_STATUS: &str = "Unsaved · Ctrl+S to save";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Select,
    Pen,
    Arrow,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Modal {
    None,
    Prompt,
    Text,
    Picker,
    Settings,
    Help,
    ConfirmDiscard,
}

enum DocumentAction {
    New,
    Open {
        path: PathBuf,
        document: Document,
        bytes: Option<Vec<u8>>,
    },
}

enum Gesture {
    Move {
        before: Document,
        ids: Vec<String>,
        origin: [f32; 2],
    },
    Resize {
        before: Document,
        id: String,
        origin: [f32; 2],
    },
    Stroke {
        points: Vec<[f32; 2]>,
    },
    Arrow {
        start: [f32; 2],
        current: [f32; 2],
        start_id: Option<String>,
    },
}

pub struct AppState {
    pub store: Store,
    pub selected: Vec<String>,
    pub mode: Mode,
    pub modal: Modal,
    pub prompt: TextEdit,
    pub edit: TextEdit,
    pub edit_id: Option<String>,
    draft_text: Option<Element>,
    pub settings_model: TextEdit,
    pub settings_server: TextEdit,
    pub models: Vec<ai::Model>,
    pub default_model: Option<ai::Model>,
    pub model_index: usize,
    pub model_message: String,
    pub settings: Settings,
    pub cleanup: bool,
    pub cursor: Option<[f32; 2]>,
    pub canvas_size: [f32; 2],
    pub status: String,
    pub error: Option<String>,
    pub saving: bool,
    pub file: Option<PathBuf>,
    pub snapshot_only: bool,
    pub canvas_only: bool,
    replay: Option<(Document, f64, bool)>,
    pub client: Option<Client>,
    pub active_session: Option<String>,
    pub preview: Option<Document>,
    pub spinner: usize,
    spinner_started: Option<Instant>,
    waker: ai::SharedWake,
    gesture: Option<Gesture>,
    pending_action: Option<DocumentAction>,
    persistence: Option<Persistence>,
    tx: Sender<Event>,
    rx: Receiver<Event>,
}

fn app_data() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share")
        })
        .join("opendraw")
}

fn arg_value(flag: &str) -> Option<String> {
    let args: Vec<_> = std::env::args().collect();
    args.windows(2).find(|a| a[0] == flag).map(|a| a[1].clone())
}

type OpenedDocument = (PathBuf, Vec<u8>);

fn startup_document(path: Option<PathBuf>) -> (Document, Option<OpenedDocument>, Option<String>) {
    let Some(path) = path else {
        return (Document::default(), None, None);
    };
    let path = if path.is_absolute() {
        path
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    };
    match persistence::load(&path) {
        Ok((document, Some(bytes))) => (document, Some((path, bytes)), None),
        Ok((_, None)) => (
            Document::default(),
            None,
            Some(format!(
                "Cannot open {}: file does not exist.",
                path.display()
            )),
        ),
        Err(e) => (Document::default(), None, Some(e)),
    }
}

fn drawings_directory() -> Result<PathBuf, String> {
    let dirs = directories::UserDirs::new().ok_or("Cannot determine your home directory")?;
    Ok(dirs
        .picture_dir()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| dirs.home_dir().join("Pictures"))
        .join("OpenDraw"))
}

impl AppState {
    pub fn new() -> Self {
        let snapshot_only = std::env::args()
            .any(|a| a == "--snap" || a == "--tree" || a == "--video" || a == "--script");
        let canvas_only = std::env::args().any(|a| a == "--canvas-only");
        let path = arg_value("--headless-document")
            .or_else(|| arg_value("--file"))
            .map(PathBuf::from);
        let (document, opened, error) = startup_document(path);
        let replay = if std::env::args().any(|a| a == "--replay") {
            let duration = arg_value("--replay-duration")
                .and_then(|v| v.parse::<f64>().ok())
                .unwrap_or(8.0)
                .clamp(2.0, 60.0);
            Some((
                document.clone(),
                duration,
                std::env::args().any(|a| a == "--replay-tip"),
            ))
        } else {
            None
        };
        let waker = std::sync::Arc::new(std::sync::Mutex::new(None));
        let persistence = opened.as_ref().and_then(|(path, bytes)| {
            (!snapshot_only)
                .then(|| Persistence::start(path.clone(), Some(bytes.clone()), waker.clone()))
        });
        let file = opened.map(|(path, _)| path);
        let status = if file.is_some() {
            "Opened"
        } else {
            UNSAVED_STATUS
        };
        let settings = Settings::load();
        let client_result = if snapshot_only {
            None
        } else {
            Some(Client::start(settings.clone()))
        };
        let (client, ai_error) = match client_result {
            Some(Ok(client)) => (Some(client), None),
            Some(Err(e)) => (None, Some(e)),
            None => (None, None),
        };
        let (tx, rx) = mpsc::channel();
        Self {
            store: Store::new(document).expect("loaded documents have already been validated"),
            selected: Vec::new(),
            mode: Mode::Select,
            modal: Modal::None,
            prompt: TextEdit::new(""),
            edit: TextEdit::new(""),
            edit_id: None,
            draft_text: None,
            settings_model: TextEdit::new(settings.model.clone()),
            settings_server: TextEdit::new(settings.server.clone()),
            models: Vec::new(),
            default_model: None,
            model_index: 0,
            model_message: String::new(),
            settings,
            cleanup: false,
            cursor: None,
            canvas_size: [1200.0, 800.0],
            status: status.into(),
            error: error.or(ai_error),
            saving: false,
            file,
            snapshot_only,
            canvas_only,
            replay,
            client,
            active_session: None,
            preview: None,
            spinner: 0,
            spinner_started: None,
            waker,
            gesture: None,
            pending_action: None,
            persistence,
            tx,
            rx,
        }
    }

    pub fn screen_to_world(&self, x: f32, y: f32) -> [f32; 2] {
        let v = &self.store.document.viewport;
        [(x - v.pan_x) / v.zoom, (y - v.pan_y) / v.zoom]
    }

    pub fn world_to_screen(&self, x: f32, y: f32) -> [f32; 2] {
        let v = &self.store.document.viewport;
        [x * v.zoom + v.pan_x, y * v.zoom + v.pan_y]
    }

    pub fn cursor_world(&self) -> [f32; 2] {
        let c = self
            .cursor
            .unwrap_or([self.canvas_size[0] * 0.5, self.canvas_size[1] * 0.5]);
        self.screen_to_world(c[0], c[1])
    }

    pub fn track_canvas_cursor(&mut self, x: f32, y: f32) {
        if self.modal != Modal::None {
            return;
        }
        let [w, h] = self.canvas_size;
        let toolbar_width = 545.0_f32.min((w - 250.0).max(360.0));
        let toolbar_x = ((w - toolbar_width) / 2.0).max(155.0);
        let over_toolbar = (y < 75.0 && x >= toolbar_x && x <= toolbar_x + toolbar_width)
            || (x < 380.0 && (80.0..125.0).contains(&y))
            || (x < 200.0 && (y < 80.0 || (!self.selected.is_empty() && y < 240.0)))
            || (x > w - 120.0 && y < 75.0)
            || (y > h - 75.0 && (x < 240.0 || x > w - 180.0));
        if !over_toolbar {
            self.cursor = Some([x, y]);
        }
    }

    pub fn commit(&mut self, document: Document) {
        match self.store.commit(document) {
            Ok(true) => {
                self.preview = None;
                self.queue_save();
            }
            Ok(false) => {}
            Err(e) => self.error = Some(e),
        }
    }

    fn queue_save(&mut self) {
        if let Some(p) = &self.persistence {
            self.saving = true;
            self.status = "Saving…".into();
            p.save(self.store.document.clone(), self.store.revision);
        } else {
            self.saving = false;
            self.status = UNSAVED_STATUS.into();
        }
    }

    pub fn insert(&mut self, kind: &str) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let [x, y] = self.cursor_world();
        let element = Element::new(kind, x, y);
        let id = element.id.clone();
        let mut next = self.store.document.clone();
        next.elements.push(element);
        self.commit(next);
        self.selected = vec![id];
        self.mode = Mode::Select;
    }

    pub fn open_text(&mut self) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let [x, y] = self.cursor_world();
        let e = Element::new("text", x, y);
        self.edit_id = None;
        self.draft_text = Some(e);
        self.edit = TextEdit::new("");
        self.edit.focused = true;
        self.modal = Modal::Text;
    }

    pub fn finish_text(&mut self, cancel: bool) {
        let id = self.edit_id.clone();
        let draft = self.draft_text.clone();
        let mut next = self.store.document.clone();
        if !cancel {
            let value = self.edit.text.trim().to_owned();
            if let Some(mut e) = draft.filter(|_| !value.is_empty()) {
                e.label = Some(value.clone());
                next.elements.push(e);
            } else if let Some(id) = id {
                if let Some(e) = next.elements.iter_mut().find(|e| e.id == id) {
                    e.label = (!value.is_empty()).then_some(value);
                } else {
                    self.error = Some(
                        "The edited element no longer exists; copy the text before cancelling."
                            .into(),
                    );
                    return;
                }
            }
            if let Err(e) = next.validate() {
                self.error = Some(format!("Text could not be saved: {e}"));
                return;
            }
            if let Some(e) = self
                .draft_text
                .as_ref()
                .filter(|_| !self.edit.text.trim().is_empty())
            {
                self.selected = vec![e.id.clone()];
            } else if let Some(id) = &self.edit_id {
                self.selected = vec![id.clone()];
            }
            self.commit(next);
        }
        self.edit_id = None;
        self.draft_text = None;
        self.modal = Modal::None;
        self.edit.focused = false;
    }

    pub fn show_prompt(&mut self, cleanup: bool) {
        if self.active_session.is_some() || self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        self.cleanup = cleanup;
        self.prompt = TextEdit::new(if cleanup { ai::CLEANUP } else { "" });
        self.prompt.focused = true;
        self.modal = Modal::Prompt;
    }

    pub fn submit_prompt(&mut self, tx: &mut Tx) {
        if self.gesture.is_some() {
            return;
        }
        let Some(client) = &self.client else {
            self.error =
                Some("AI is offline. Check the MCP port and OpenCode installation.".into());
            return;
        };
        let request = client.submit(
            ai::Request {
                document: self.store.document.clone(),
                revision: self.store.revision,
                selection: self.selected.clone(),
                pointer: self.cursor_world(),
                window: self.canvas_size,
                dark: false,
                text: self.prompt.text.clone(),
                mode: if self.cleanup {
                    ai::Mode::Tidy
                } else {
                    ai::Mode::guess(&self.prompt.text)
                },
                assets: self.file.as_ref().map(|p| p.with_extension("assets")),
            },
            self.tx.clone(),
            self.waker.clone(),
        );
        match request {
            Ok(id) => {
                self.active_session = Some(id);
                self.spinner = 0;
                self.spinner_started = Some(Instant::now());
                self.modal = Modal::None;
                self.prompt.focused = false;
                self.status = "Working…".into();
                self.error = None;
                tx.wake_after(Duration::from_millis(100));
            }
            Err(e) => self.error = Some(e),
        }
    }

    pub fn cancel_ai(&mut self) {
        if let Some(id) = self.active_session.take() {
            self.spinner_started = None;
            if let Some(client) = &self.client {
                client.cancel(&id);
            }
            self.preview = None;
            self.status = "AI cancelled".into();
        }
    }

    pub fn apply_settings(&mut self) {
        if self.active_session.is_some() {
            self.error = Some(
                "Wait for the AI request to finish or cancel it before changing settings.".into(),
            );
            return;
        }
        let model = self.settings_model.text.trim().to_owned();
        let mut next = self.settings.clone();
        next.model = model;
        next.server = self.settings_server.text.trim().to_owned();
        if let Err(e) = next.model_ref() {
            self.error = Some(e);
            return;
        }
        match next.save() {
            Ok(()) => {
                self.settings = next.clone();
                if let Some(client) = &mut self.client {
                    client.settings = next;
                } else {
                    match Client::start(next) {
                        Ok(client) => {
                            self.client = Some(client);
                            self.error = None;
                        }
                        Err(e) => self.error = Some(e),
                    }
                }
                self.modal = Modal::None;
                self.status = "Settings saved".into();
            }
            Err(e) => self.error = Some(format!("Settings: {e}")),
        }
    }

    pub fn open_settings(&mut self) {
        if self.modal != Modal::None {
            return;
        }
        self.settings_model = TextEdit::new(self.settings.model.clone());
        self.settings_server = TextEdit::new(self.settings.server.clone());
        self.modal = Modal::Settings;
        self.refresh_models();
    }

    pub fn refresh_models(&mut self) {
        let mut settings = self.settings.clone();
        settings.server = self.settings_server.text.trim().to_owned();
        self.model_message = "Loading models…".into();
        self.models.clear();
        self.default_model = None;
        let tx = self.tx.clone();
        let waker = self.waker.clone();
        let location = self.client.as_ref().map(Client::location);
        std::thread::spawn(move || {
            let result = ai::discover(&settings, location.as_deref());
            let _ = tx.send(Event::Models {
                server: settings.server,
                result,
            });
            ai::wake(&waker);
        });
    }

    pub fn choose_model(&mut self) {
        if let Some(model) = self.models.get(self.model_index) {
            self.settings_model = TextEdit::new(model.id.clone());
        }
    }

    pub fn next_variant(&mut self) {
        let base = self.settings_model.text.split('#').next().unwrap_or("");
        if let Some(model) = self.models.iter().find(|m| m.id == base) {
            let current = self.settings_model.text.split_once('#').map(|x| x.1);
            let next = match current.and_then(|v| model.variants.iter().position(|x| x == v)) {
                Some(i) if i + 1 < model.variants.len() => Some(model.variants[i + 1].as_str()),
                Some(_) => None,
                None => model.variants.first().map(String::as_str),
            };
            self.settings_model = TextEdit::new(
                next.map_or_else(|| model.id.clone(), |v| format!("{}#{v}", model.id)),
            );
        }
    }

    pub fn poll(&mut self, tx: &mut Tx) -> bool {
        let mut changed = false;
        while let Ok(event) = self.rx.try_recv() {
            changed = true;
            match event {
                Event::Models { server, result }
                    if self.modal == Modal::Settings
                        && server == self.settings_server.text.trim() =>
                {
                    match result {
                        Ok((default, models)) => {
                            self.model_index = models
                                .iter()
                                .position(|m| {
                                    self.settings_model.text.split('#').next()
                                        == Some(m.id.as_str())
                                })
                                .unwrap_or(0);
                            self.model_message = if default.tools {
                                format!(
                                    "Default: {} ({})",
                                    default.id,
                                    if default.vision {
                                        "vision"
                                    } else {
                                        "text only"
                                    }
                                )
                            } else {
                                format!(
                                    "Default {} has no tools; select a model below.",
                                    default.id
                                )
                            };
                            self.default_model = Some(default);
                            self.models = models;
                        }
                        Err(e) => self.model_message = format!("Models unavailable: {e}"),
                    }
                }
                Event::Progress {
                    session_id,
                    message,
                } if self.active_session.as_deref() == Some(&session_id) => self.status = message,
                Event::Preview { session_id, patch }
                    if self.active_session.as_deref() == Some(&session_id) =>
                {
                    if self.store.revision == patch.base_revision && self.gesture.is_none() {
                        self.preview = self.client.as_ref().and_then(|client| {
                            client
                                .scope(&session_id)
                                .apply(&self.store.document, &patch)
                                .ok()
                        });
                    }
                }
                Event::Assets { session_id, files }
                    if self.active_session.as_deref() == Some(&session_id) =>
                {
                    let copied = self
                        .file
                        .as_deref()
                        .ok_or_else(|| "Save this drawing before adding AI images".to_owned())
                        .and_then(|path| ai::install_assets(&files, path));
                    if let Err(e) = copied {
                        self.cancel_ai();
                        self.error = Some(format!("AI image was not applied: {e}"));
                    }
                }
                Event::Finished { session_id, patch }
                    if self.active_session.as_deref() == Some(&session_id) =>
                {
                    self.active_session = None;
                    self.spinner_started = None;
                    self.preview = None;
                    if self.gesture.is_some() {
                        self.status = "No changes".into();
                        self.error = Some(
                            "The canvas was being edited; the AI result was discarded.".into(),
                        );
                        continue;
                    }
                    match patch {
                        Some(patch) => match self
                            .client
                            .as_ref()
                            .ok_or_else(|| "AI client unavailable".to_owned())
                            .and_then(|client| {
                                client.scope(&session_id).commit(&mut self.store, &patch)
                            }) {
                            Ok(true) => {
                                self.selected.clear();
                                self.queue_save();
                            }
                            Ok(false) => self.status = "No changes".into(),
                            Err(e) => {
                                self.status = "No changes".into();
                                self.error = Some(e);
                            }
                        },
                        None => self.status = "No changes".into(),
                    }
                }
                Event::Failed {
                    session_id,
                    message,
                } if self.active_session.as_deref() == Some(&session_id) => {
                    self.active_session = None;
                    self.spinner_started = None;
                    self.preview = None;
                    self.status = "AI unavailable".into();
                    self.error = Some(message);
                }
                Event::Exported(Ok(path)) => self.status = format!("Exported {}", path.display()),
                Event::Exported(Err(e)) => self.error = Some(e),
                _ => {}
            }
        }
        let mut save_events = Vec::new();
        if let Some(p) = &self.persistence {
            while let Ok(event) = p.events.try_recv() {
                save_events.push(event);
            }
        }
        for event in save_events {
            changed = true;
            match event {
                SaveEvent::Saved(revision) => {
                    if revision == self.store.revision {
                        self.saving = false;
                        if self.active_session.is_none() {
                            self.status = "Saved locally".into();
                        }
                    }
                }
                SaveEvent::External {
                    document,
                    base_revision,
                } => {
                    if self.store.revision == base_revision
                        && self.gesture.is_none()
                        && self.modal != Modal::Text
                    {
                        self.commit_without_save(document);
                        if let Some(p) = &self.persistence {
                            p.accept_external(self.store.revision);
                        }
                        self.selected.clear();
                        self.status = "Reloaded external changes".into();
                    } else if let Some(p) = &self.persistence {
                        p.reject_external();
                    }
                }
                SaveEvent::Conflict(e) | SaveEvent::Error(e) => {
                    self.error = Some(e);
                    self.saving = false;
                    self.status = "Autosave paused".into();
                }
            }
        }
        if self.active_session.is_some() && self.advance_spinner(Instant::now()) {
            changed = true;
        }
        if !self.snapshot_only {
            tx.wake_after(Duration::from_millis(120));
        }
        changed
    }

    fn advance_spinner(&mut self, now: Instant) -> bool {
        let Some(started) = self.spinner_started else {
            return false;
        };
        let frame = (now.saturating_duration_since(started).as_millis() / SPINNER_FRAME.as_millis()
            % 4) as usize;
        if frame == self.spinner {
            return false;
        }
        self.spinner = frame;
        true
    }

    fn commit_without_save(&mut self, document: Document) {
        if let Err(e) = self.store.commit(document) {
            self.error = Some(e);
        }
    }

    pub fn undo(&mut self, redo: bool) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let changed = if redo {
            self.store.redo()
        } else {
            self.store.undo()
        };
        if changed {
            self.selected.clear();
            self.preview = None;
            self.queue_save();
        }
    }

    pub fn delete_selected(&mut self) {
        if self.selected.is_empty() || self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let mut next = self.store.document.clone();
        let ids = self.selected.clone();
        let deleted: std::collections::HashSet<&str> = ids.iter().map(String::as_str).collect();
        next.elements.retain(|e| !ids.contains(&e.id));
        for e in &mut next.elements {
            crate::scene::detach_deleted(&self.store.document, e, &deleted);
        }
        self.commit(next);
        self.selected.clear();
    }

    pub fn set_fill(&mut self, fill: &str) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let mut next = self.store.document.clone();
        for e in &mut next.elements {
            if self.selected.contains(&e.id) {
                e.style.fill = fill.to_owned();
            }
        }
        self.commit(next);
    }

    pub fn drag(&mut self, drag: &mut Drag, mods: rune::Mods) {
        if self.modal != Modal::None {
            return;
        }
        self.cursor = Some([drag.x, drag.y]);
        let point = self.screen_to_world(drag.x, drag.y);
        match drag.phase {
            Phase::Down => {
                // A gesture mutates the working copy before it is committed. Invalidate
                // any in-flight result before that temporary state becomes visible.
                if self.active_session.is_some() {
                    self.cancel_ai();
                }
                match self.mode {
                    Mode::Select => {
                        let resize = self.selected.iter().find_map(|id| {
                            self.store
                                .document
                                .elements
                                .iter()
                                .find(|e| &e.id == id)
                                .filter(|e| {
                                    (point[0] - e.x - e.w).abs()
                                        <= 10.0 / self.store.document.viewport.zoom
                                        && (point[1] - e.y - e.h).abs()
                                            <= 10.0 / self.store.document.viewport.zoom
                                })
                                .map(|e| e.id.clone())
                        });
                        if let Some(id) = resize {
                            self.gesture = Some(Gesture::Resize {
                                before: self.store.document.clone(),
                                id,
                                origin: point,
                            });
                        } else if let Some(id) = self.store.document.hit(point[0], point[1]) {
                            if mods.shift {
                                if self.selected.contains(&id) {
                                    self.selected.retain(|selected| selected != &id);
                                    return;
                                }
                                self.selected.push(id.clone());
                            } else if !self.selected.contains(&id) {
                                self.selected = vec![id.clone()];
                            }
                            if drag.clicks >= 2 {
                                let value = self
                                    .store
                                    .document
                                    .elements
                                    .iter()
                                    .find(|e| e.id == id)
                                    .and_then(|e| e.label.clone())
                                    .unwrap_or_default();
                                self.edit_id = Some(id);
                                self.draft_text = None;
                                self.edit = TextEdit::new(value);
                                self.edit.focused = true;
                                self.modal = Modal::Text;
                            } else {
                                self.gesture = Some(Gesture::Move {
                                    before: self.store.document.clone(),
                                    ids: self.selected.clone(),
                                    origin: point,
                                });
                            }
                        } else {
                            self.selected.clear();
                        }
                    }
                    Mode::Pen => {
                        self.gesture = Some(Gesture::Stroke {
                            points: vec![point],
                        })
                    }
                    Mode::Arrow => {
                        self.gesture = Some(Gesture::Arrow {
                            start: point,
                            current: point,
                            start_id: self.store.document.bindable_near(
                                point[0],
                                point[1],
                                12.0 / self.store.document.viewport.zoom,
                            ),
                        })
                    }
                }
            }
            Phase::Move => match &mut self.gesture {
                Some(Gesture::Move {
                    before,
                    ids,
                    origin,
                }) => {
                    for e in self
                        .store
                        .document
                        .elements
                        .iter_mut()
                        .filter(|e| ids.contains(&e.id))
                    {
                        if let Some(old) = before.elements.iter().find(|old| old.id == e.id) {
                            e.x = old.x + point[0] - origin[0];
                            e.y = old.y + point[1] - origin[1];
                        }
                    }
                }
                Some(Gesture::Resize { before, id, origin }) => {
                    if let (Some(e), Some(old)) = (
                        self.store
                            .document
                            .elements
                            .iter_mut()
                            .find(|e| &e.id == id),
                        before.elements.iter().find(|e| &e.id == id),
                    ) {
                        e.w = (old.w + point[0] - origin[0]).max(12.0);
                        e.h = (old.h + point[1] - origin[1]).max(12.0);
                        if matches!(e.kind.as_str(), "freehand" | "line" | "arrow") {
                            let sx = if old.w.abs() > f32::EPSILON {
                                e.w / old.w
                            } else {
                                1.0
                            };
                            let sy = if old.h.abs() > f32::EPSILON {
                                e.h / old.h
                            } else {
                                1.0
                            };
                            e.points = old.points.iter().map(|p| [p[0] * sx, p[1] * sy]).collect();
                        }
                    }
                }
                Some(Gesture::Stroke { points }) => {
                    if points
                        .last()
                        .is_none_or(|p| (p[0] - point[0]).abs() + (p[1] - point[1]).abs() > 1.0)
                    {
                        points.push(point);
                    }
                }
                Some(Gesture::Arrow { current, .. }) => *current = point,
                None => {}
            },
            Phase::Up => {
                let gesture = self.gesture.take();
                match gesture {
                    Some(Gesture::Move { before, .. } | Gesture::Resize { before, .. }) => {
                        let after = std::mem::replace(&mut self.store.document, before);
                        if !drag.cancelled() {
                            self.commit(after);
                        }
                    }
                    Some(Gesture::Stroke { points }) if !drag.cancelled() && points.len() > 1 => {
                        let minx = points.iter().map(|p| p[0]).fold(f32::INFINITY, f32::min);
                        let miny = points.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min);
                        let maxx = points
                            .iter()
                            .map(|p| p[0])
                            .fold(f32::NEG_INFINITY, f32::max);
                        let maxy = points
                            .iter()
                            .map(|p| p[1])
                            .fold(f32::NEG_INFINITY, f32::max);
                        let mut e = Element::new("freehand", minx, miny);
                        e.x = minx;
                        e.y = miny;
                        e.w = maxx - minx;
                        e.h = maxy - miny;
                        e.points = points
                            .into_iter()
                            .map(|p| [p[0] - minx, p[1] - miny])
                            .collect();
                        e.style.fill = "transparent".into();
                        let mut next = self.store.document.clone();
                        next.elements.push(e);
                        self.commit(next);
                    }
                    Some(Gesture::Arrow {
                        start,
                        current,
                        start_id,
                    }) if !drag.cancelled()
                        && (current[0] - start[0]).abs() + (current[1] - start[1]).abs() > 5.0 =>
                    {
                        let end_id = self
                            .store
                            .document
                            .bindable_near(
                                current[0],
                                current[1],
                                12.0 / self.store.document.viewport.zoom,
                            )
                            .filter(|id| Some(id) != start_id.as_ref());
                        let mut e = Element::new("arrow", start[0], start[1]);
                        e.x = start[0].min(current[0]);
                        e.y = start[1].min(current[1]);
                        e.w = (start[0] - current[0]).abs();
                        e.h = (start[1] - current[1]).abs();
                        e.points = vec![
                            [start[0] - e.x, start[1] - e.y],
                            [current[0] - e.x, current[1] - e.y],
                        ];
                        e.bindings = Some(Bindings {
                            start_id,
                            end_id,
                            ..Bindings::default()
                        });
                        e.style.fill = "transparent".into();
                        let id = e.id.clone();
                        let mut next = self.store.document.clone();
                        next.elements.push(e);
                        self.commit(next);
                        self.selected = vec![id];
                        self.mode = Mode::Select;
                    }
                    _ => {}
                }
            }
        }
    }

    pub fn wheel(&mut self, e: WheelEvent) -> bool {
        // Never serialize the uncommitted geometry of a drag.
        if self.gesture.is_some() || self.modal != Modal::None {
            return true;
        }
        if e.mods.cmd || e.mods.ctrl {
            let old = self.store.document.viewport.clone();
            let zoom = (old.zoom * (1.0 + e.dy * 0.003)).clamp(0.1, 4.0);
            let world = self.screen_to_world(e.x, e.y);
            self.store.document.viewport.zoom = zoom;
            self.store.document.viewport.pan_x = e.x - world[0] * zoom;
            self.store.document.viewport.pan_y = e.y - world[1] * zoom;
        } else {
            self.store.document.viewport.pan_x += e.dx;
            self.store.document.viewport.pan_y += e.dy;
        }
        self.queue_save();
        true
    }

    pub fn zoom_by(&mut self, factor: f32) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        self.store.document.viewport.zoom =
            (self.store.document.viewport.zoom * factor).clamp(0.1, 4.0);
        self.queue_save();
    }

    fn cancel_gesture(&mut self) {
        if let Some(Gesture::Move { before, .. } | Gesture::Resize { before, .. }) =
            self.gesture.take()
        {
            self.store.document = before;
        }
    }

    pub fn gesture_points(&self) -> Option<Vec<[f32; 2]>> {
        match &self.gesture {
            Some(Gesture::Stroke { points }) => Some(points.clone()),
            Some(Gesture::Arrow { start, current, .. }) => Some(vec![*start, *current]),
            _ => None,
        }
    }

    fn perform_document_action(&mut self, action: DocumentAction) -> Result<(), String> {
        let (document, opened) = match action {
            DocumentAction::New => (Document::default(), None),
            DocumentAction::Open {
                path,
                document,
                bytes,
            } => (document, Some((path, bytes))),
        };
        let next = Store::new(document)?;
        if let Some(p) = &self.persistence {
            p.flush()
                .map_err(|e| format!("Save the current drawing as a copy before switching: {e}"))?;
        }
        // Revisions and AI requests are local to a document.
        self.cancel_ai();
        self.store = next;
        self.persistence = opened.as_ref().map(|(path, bytes)| {
            Persistence::start(path.clone(), bytes.clone(), self.waker.clone())
        });
        self.file = opened.map(|(path, _)| path);
        self.selected.clear();
        self.mode = Mode::Select;
        self.cursor = None;
        self.preview = None;
        self.saving = false;
        self.error = None;
        self.status = if self.file.is_some() {
            "Opened"
        } else {
            UNSAVED_STATUS
        }
        .into();
        Ok(())
    }

    fn request_document_action(&mut self, action: DocumentAction) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        if self.persistence.is_none() && self.store.revision > 0 {
            self.pending_action = Some(action);
            self.error = None;
            self.modal = Modal::ConfirmDiscard;
        } else if let Err(e) = self.perform_document_action(action) {
            self.error = Some(e);
        }
    }

    pub fn new_document(&mut self) {
        self.request_document_action(DocumentAction::New);
    }

    pub fn cancel_document_action(&mut self) {
        self.pending_action = None;
        self.modal = Modal::None;
        self.error = None;
    }

    pub fn confirm_document_action(&mut self, save: bool) {
        if save && let Err(e) = self.save_current() {
            self.error = Some(e);
            return;
        }
        if let Some(action) = self.pending_action.take() {
            self.modal = Modal::None;
            if let Err(e) = self.perform_document_action(action) {
                self.error = Some(e);
            }
        }
    }

    pub fn open_file(&mut self, tx: &mut Tx) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        tx.open_file(
            FileDialogOptions {
                title: "Open drawing".into(),
                ..Default::default()
            }
            .filter("OpenDraw", &["json"]),
            |s: &mut AppState, result, _| match result {
                Ok(Some(path)) => {
                    // Flush before reading, including when reopening the current file.
                    if let Some(p) = &s.persistence
                        && let Err(e) = p.flush()
                    {
                        s.error = Some(format!(
                            "Save the current drawing as a copy before switching: {e}"
                        ));
                        return;
                    }
                    match persistence::load(&path) {
                        Ok((document, Some(bytes))) => {
                            s.request_document_action(DocumentAction::Open {
                                path,
                                document,
                                bytes: Some(bytes),
                            })
                        }
                        Ok((_, None)) => {
                            s.error = Some("The selected drawing no longer exists.".into())
                        }
                        Err(e) => s.error = Some(e),
                    }
                }
                Ok(None) => {}
                Err(e) => s.error = Some(e.to_string()),
            },
        );
    }

    fn adopt_saved_file(&mut self, path: PathBuf, bytes: Vec<u8>) {
        self.persistence = Some(Persistence::start_at_revision(
            path.clone(),
            Some(bytes),
            self.store.revision,
            self.waker.clone(),
        ));
        self.file = Some(path.clone());
        self.saving = false;
        self.error = None;
        self.status = format!("Saved: {}", path.display());
    }

    fn save_default_in(&mut self, directory: &Path, date: &str) -> Result<(), String> {
        for index in 1u64..=u64::MAX {
            let path = directory.join(format!("{date}-{index}.rune-canvas.json"));
            if let Some(bytes) = persistence::create_new(&path, &self.store.document)? {
                self.adopt_saved_file(path, bytes);
                return Ok(());
            }
        }
        Err("No available filename for today's drawing".into())
    }

    fn save_current(&mut self) -> Result<(), String> {
        if let Some(p) = &self.persistence {
            p.save(self.store.document.clone(), self.store.revision);
            p.flush()?;
            self.saving = false;
            self.error = None;
            self.status = "Saved locally".into();
            Ok(())
        } else {
            let directory = drawings_directory()?;
            let date = chrono::Local::now().format("%Y-%m-%d").to_string();
            self.save_default_in(&directory, &date)
        }
    }

    pub fn save_drawing(&mut self) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        if let Err(e) = self.save_current() {
            self.error = Some(e);
            self.saving = false;
            self.status = if self.persistence.is_some() {
                "Autosave paused"
            } else {
                UNSAVED_STATUS
            }
            .into();
        }
    }

    fn save_named(&mut self, path: PathBuf) -> Result<(), String> {
        if self.file.as_ref() == Some(&path) {
            return self.save_current();
        }
        if let Some(p) = &self.persistence {
            // Save As is also the escape hatch for a conflicted original.
            let _ = p.flush();
        }
        let bytes = persistence::create_new(&path, &self.store.document)?
            .ok_or("Choose a new file to avoid overwriting an existing drawing.")?;
        self.adopt_saved_file(path, bytes);
        Ok(())
    }

    pub fn save_as(&mut self, tx: &mut Tx) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        tx.save_file(
            FileDialogOptions {
                title: "Save drawing as".into(),
                directory: drawings_directory().ok().filter(|p| p.is_dir()),
                file_name: Some("drawing.rune-canvas.json".into()),
                ..Default::default()
            }
            .filter("OpenDraw", &["json"]),
            |s: &mut AppState, result, _| match result {
                Ok(Some(mut path)) => {
                    if path.extension().is_none() {
                        path.set_extension("rune-canvas.json");
                    }
                    if let Err(e) = s.save_named(path) {
                        s.error = Some(e);
                    }
                }
                Ok(None) => {}
                Err(e) => s.error = Some(e.to_string()),
            },
        );
    }

    pub fn export_png(&mut self, tx: &mut Tx) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        tx.save_file(
            FileDialogOptions {
                title: "Export PNG".into(),
                file_name: Some("drawing.png".into()),
                ..Default::default()
            }
            .filter("PNG image", &["png"]),
            |s: &mut AppState, result, _| match result {
                Ok(Some(path)) => {
                    if path.exists() {
                        s.error = Some(
                            "Choose a new PNG file to avoid overwriting an existing file.".into(),
                        );
                        return;
                    }
                    let document = s.store.document.clone();
                    let tx = s.tx.clone();
                    let waker = s.waker.clone();
                    s.status = "Exporting PNG…".into();
                    std::thread::spawn(move || {
                        let result = export_png_worker(&document, path);
                        let _ = tx.send(Event::Exported(result));
                        ai::wake(&waker);
                    });
                }
                Ok(None) => {}
                Err(e) => s.error = Some(e.to_string()),
            },
        );
    }
}

fn export_png_worker(document: &Document, path: PathBuf) -> Result<PathBuf, String> {
    let parent = path.parent().ok_or("PNG has no parent directory")?;
    let temp_png = parent.join(format!(".opendraw-{}.png", uuid::Uuid::new_v4().simple()));
    let temp_dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("opendraw-export");
    std::fs::create_dir_all(&temp_dir).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&temp_dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| e.to_string())?;
    }
    let scene = temp_dir.join(format!("{}.json", uuid::Uuid::new_v4().simple()));
    let result = (|| -> Result<PathBuf, String> {
        std::fs::write(
            &scene,
            serde_json::to_vec(document).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        let output =
            std::process::Command::new(std::env::current_exe().map_err(|e| e.to_string())?)
                .args([
                    "--headless-document",
                    &scene.to_string_lossy(),
                    "--canvas-only",
                    "--snap",
                    &temp_png.to_string_lossy(),
                    "--size",
                    "1200x800",
                    "--scale",
                    "1",
                    "--frames",
                    "1",
                ])
                .env_remove("DISPLAY")
                .env_remove("WAYLAND_DISPLAY")
                .output()
                .map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err("Could not render the PNG with Rune".into());
        }
        // A hard link is atomic and refuses to replace a file created after the dialog closed.
        std::fs::hard_link(&temp_png, &path).map_err(|e| format!("Cannot save PNG: {e}"))?;
        Ok(path)
    })();
    let _ = std::fs::remove_file(scene);
    let _ = std::fs::remove_file(temp_png);
    result
}

pub fn on_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if s.gesture.is_some() {
        if matches!(ev.key, Key::Escape) {
            s.cancel_gesture();
        }
        return true;
    }
    if matches!(ev.key, Key::Escape) {
        match s.modal {
            Modal::Text => s.finish_text(true),
            Modal::ConfirmDiscard => s.cancel_document_action(),
            Modal::None if s.active_session.is_some() => s.cancel_ai(),
            Modal::None => {
                s.selected.clear();
                s.mode = Mode::Select;
            }
            _ => {
                s.modal = Modal::None;
                s.prompt.focused = false;
                tx.blur();
            }
        }
        return true;
    }
    if s.modal == Modal::Picker
        && let Key::Text(c) = &ev.key
    {
        let kind = match c.as_str() {
            "b" => Some("ui_button"),
            "i" => Some("ui_input"),
            "k" => Some("ui_card"),
            "n" => Some("ui_navbar"),
            _ => None,
        };
        if let Some(kind) = kind {
            s.modal = Modal::None;
            s.insert(kind);
            return true;
        }
    }
    // Finish a label before a document command so the visible text is included
    // in the save, or in the unsaved-changes confirmation for New/Open.
    if s.modal == Modal::Text && matches!(ev.key, Key::Command('s' | 'n' | 'o')) {
        s.finish_text(false);
        if s.modal == Modal::Text {
            return true;
        }
    }
    if s.modal != Modal::None {
        return false;
    }
    match &ev.key {
        Key::Command('z') => {
            s.undo(ev.mods.shift);
            true
        }
        Key::Command('k') => {
            s.show_prompt(false);
            true
        }
        Key::Command('s') if ev.mods.shift => {
            s.save_as(tx);
            true
        }
        Key::Command('s') => {
            s.save_drawing();
            true
        }
        Key::Command('n') => {
            s.new_document();
            true
        }
        Key::Command('o') => {
            s.open_file(tx);
            true
        }
        Key::Enter if ev.mods.cmd || ev.mods.ctrl => {
            s.show_prompt(true);
            true
        }
        Key::Delete | Key::Backspace => {
            s.delete_selected();
            true
        }
        Key::Text(c) if c.eq_ignore_ascii_case("c") && ev.mods.shift => {
            s.show_prompt(true);
            true
        }
        Key::Text(c) if c == "r" => {
            s.insert("rect");
            true
        }
        Key::Text(c) if c == "o" || c == "c" => {
            s.insert("ellipse");
            true
        }
        Key::Text(c) if c == "p" || c == "d" => {
            s.mode = Mode::Pen;
            true
        }
        Key::Text(c) if c == "a" => {
            s.mode = Mode::Arrow;
            true
        }
        Key::Text(c) if c == "v" => {
            s.mode = Mode::Select;
            true
        }
        Key::Text(c) if c == "t" => {
            s.open_text();
            true
        }
        Key::Text(c) if c == "u" => {
            s.modal = Modal::Picker;
            true
        }
        Key::Text(c) if c == "?" => {
            s.modal = Modal::Help;
            true
        }
        _ => false,
    }
}

pub fn poll(s: &mut AppState, clock: f64, tx: &mut Tx) -> bool {
    if let Some((document, duration, tip)) = &s.replay {
        s.store.document =
            crate::replay::frame(document, (clock / duration).clamp(0.0, 1.0) as f32, *tip);
        return true;
    }
    s.poll(tx)
}
pub fn setup(s: &mut AppState, waker: rune::Waker) {
    if let Ok(mut slot) = s.waker.lock() {
        *slot = Some(waker);
    }
}
pub fn close(s: &mut AppState, _: &mut Tx) {
    s.cancel_gesture();
    if s.modal == Modal::Text {
        s.finish_text(false);
        if s.modal == Modal::Text && s.persistence.is_some() {
            match persistence::save_text_recovery(&app_data().join("recovery"), &s.edit.text) {
                Ok(path) => eprintln!("OpenDraw: unsaved text recovered to {}", path.display()),
                Err(e) => eprintln!("OpenDraw: could not recover unsaved text: {e}"),
            }
        }
    }
    // An untitled drawing is never written until the user explicitly saves it.
    let result = s.persistence.as_ref().map_or(Ok(()), Persistence::flush);
    if let Err(e) = result {
        match persistence::save_recovery(&app_data().join("recovery"), &s.store.document) {
            Ok(path) => eprintln!("OpenDraw: {e}; recovered the drawing to {}", path.display()),
            Err(recovery) => {
                eprintln!("OpenDraw: {e}; could not write a recovery copy: {recovery}")
            }
        }
    }
    s.cancel_ai();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view;
    use rune::{Env, Mods, Runtime};

    fn state() -> AppState {
        let (tx, rx) = mpsc::channel();
        AppState {
            store: Store::new(Document::default()).unwrap(),
            selected: Vec::new(),
            mode: Mode::Select,
            modal: Modal::None,
            prompt: TextEdit::new(""),
            edit: TextEdit::new(""),
            edit_id: None,
            draft_text: None,
            settings_model: TextEdit::new(""),
            settings_server: TextEdit::new(""),
            models: Vec::new(),
            default_model: None,
            model_index: 0,
            model_message: String::new(),
            settings: Settings::default(),
            cleanup: false,
            cursor: None,
            canvas_size: [1200.0, 800.0],
            status: String::new(),
            error: None,
            saving: false,
            file: None,
            snapshot_only: true,
            canvas_only: false,
            replay: None,
            client: None,
            active_session: None,
            preview: None,
            spinner: 0,
            spinner_started: None,
            waker: std::sync::Arc::new(std::sync::Mutex::new(None)),
            gesture: None,
            pending_action: None,
            persistence: None,
            tx,
            rx,
        }
    }

    fn key(key: Key) -> KeyEvent {
        KeyEvent {
            key,
            mods: Mods::default(),
        }
    }

    fn test_directory(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("opendraw-{name}-{}", uuid::Uuid::new_v4().simple()))
    }

    #[test]
    fn startup_is_blank_unless_a_document_was_explicitly_requested() {
        let (document, file, error) = startup_document(None);
        assert_eq!(document, Document::default());
        assert!(file.is_none() && error.is_none());

        let dir = test_directory("startup");
        let path = dir.join("existing.json");
        let mut existing = Document::default();
        existing.elements.push(Element::new("rect", 100.0, 100.0));
        persistence::create_new(&path, &existing).unwrap().unwrap();
        let (loaded, file, error) = startup_document(Some(path.clone()));
        assert_eq!(loaded, existing);
        assert_eq!(file.unwrap().0, path);
        assert!(error.is_none());
        let (blank, file, error) = startup_document(Some(dir.join("missing.json")));
        assert_eq!(blank, Document::default());
        assert!(file.is_none() && error.is_some());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn default_save_uses_date_and_unique_index_then_autosaves() {
        let dir = test_directory("default-save");
        std::fs::create_dir_all(&dir).unwrap();
        let existing = dir.join("2026-12-03-1.rune-canvas.json");
        std::fs::write(&existing, b"unrelated file").unwrap();
        let mut s = state();
        s.insert("rect");
        assert!(s.file.is_none() && s.persistence.is_none());
        assert_eq!(s.status, UNSAVED_STATUS);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);

        s.save_default_in(&dir, "2026-12-03").unwrap();
        let first = dir.join("2026-12-03-2.rune-canvas.json");
        assert_eq!(s.file.as_ref(), Some(&first));
        assert_eq!(persistence::load(&first).unwrap().0, s.store.document);
        assert_eq!(std::fs::read(&existing).unwrap(), b"unrelated file");

        s.insert("ellipse");
        s.persistence.as_ref().unwrap().flush().unwrap();
        assert_eq!(persistence::load(&first).unwrap().0, s.store.document);
        s.save_current().unwrap();
        assert_eq!(s.file.as_ref(), Some(&first));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);

        let mut other = state();
        other.save_default_in(&dir, "2026-12-03").unwrap();
        assert_eq!(other.file, Some(dir.join("2026-12-03-3.rune-canvas.json")));
        drop(other);
        drop(s);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn failed_first_save_stays_unsaved_and_never_activates_autosave() {
        let dir = test_directory("failed-save");
        std::fs::create_dir_all(&dir).unwrap();
        let not_a_directory = dir.join("file");
        std::fs::write(&not_a_directory, b"keep me").unwrap();
        let mut s = state();
        s.insert("rect");
        assert!(s.save_default_in(&not_a_directory, "2026-12-03").is_err());
        assert!(s.file.is_none() && s.persistence.is_none());
        assert_eq!(std::fs::read(&not_a_directory).unwrap(), b"keep me");
        close(&mut s, &mut Tx::default());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn save_as_preserves_original_and_switches_autosave_only_on_success() {
        let dir = test_directory("save-as");
        let first = dir.join("first.json");
        let second = dir.join("second.json");
        let occupied = dir.join("occupied.json");
        let mut s = state();
        s.insert("rect");
        s.save_named(first.clone()).unwrap();
        let before = persistence::load(&first).unwrap().0;
        std::fs::write(&occupied, b"keep me").unwrap();
        assert!(s.save_named(occupied.clone()).is_err());
        assert_eq!(s.file.as_ref(), Some(&first));
        assert_eq!(std::fs::read(&occupied).unwrap(), b"keep me");

        s.save_named(second.clone()).unwrap();
        s.insert("ellipse");
        s.persistence.as_ref().unwrap().flush().unwrap();
        assert_eq!(persistence::load(&first).unwrap().0, before);
        assert_eq!(persistence::load(&second).unwrap().0, s.store.document);
        drop(s);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn save_as_recovers_from_an_external_conflict() {
        let dir = test_directory("save-conflict");
        let original = dir.join("original.json");
        let copy = dir.join("copy.json");
        let mut s = state();
        s.insert("rect");
        s.save_named(original.clone()).unwrap();
        let mut external = Document::default();
        external.meta.title = "External".into();
        std::fs::write(&original, serde_json::to_vec(&external).unwrap()).unwrap();
        s.insert("ellipse");
        assert!(s.save_current().is_err());
        s.save_named(copy.clone()).unwrap();
        assert_eq!(persistence::load(&original).unwrap().0, external);
        assert_eq!(persistence::load(&copy).unwrap().0, s.store.document);
        drop(s);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn newly_saved_file_tracks_the_current_revision_for_external_changes() {
        let dir = test_directory("external-revision");
        let path = dir.join("drawing.json");
        let mut s = state();
        s.insert("rect");
        s.insert("ellipse");
        s.save_named(path.clone()).unwrap();
        let mut external = s.store.document.clone();
        external.meta.title = "External".into();
        std::fs::write(&path, serde_json::to_vec(&external).unwrap()).unwrap();
        assert!(matches!(
            s.persistence
                .as_ref()
                .unwrap()
                .events
                .recv_timeout(Duration::from_secs(4))
                .unwrap(),
            SaveEvent::External { base_revision, .. } if base_revision == s.store.revision
        ));
        drop(s);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn new_warns_before_discard_and_does_not_autosave_the_new_canvas() {
        let dir = test_directory("new");
        let path = dir.join("saved.json");
        let mut s = state();
        s.insert("rect");
        let unsaved = s.store.document.clone();
        s.new_document();
        assert!(s.modal == Modal::ConfirmDiscard);
        s.cancel_document_action();
        assert_eq!(s.store.document, unsaved);
        s.new_document();
        s.confirm_document_action(false);
        assert_eq!(s.store.document, Document::default());
        assert!(s.persistence.is_none() && s.file.is_none());

        s.insert("rect");
        s.save_named(path.clone()).unwrap();
        s.insert("ellipse");
        let saved = s.store.document.clone();
        s.new_document();
        assert_eq!(persistence::load(&path).unwrap().0, saved);
        assert_eq!(s.store.document, Document::default());
        assert!(s.persistence.is_none() && s.file.is_none());
        s.insert("rect");
        close(&mut s, &mut Tx::default());
        assert_eq!(persistence::load(&path).unwrap().0, saved);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        drop(s);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn spinner_advances_by_elapsed_time_not_poll_frequency() {
        let mut s = state();
        let start = Instant::now();
        s.spinner_started = Some(start);
        for _ in 0..100 {
            assert!(!s.advance_spinner(start + Duration::from_millis(349)));
        }
        assert_eq!(s.spinner, 0);
        assert!(s.advance_spinner(start + Duration::from_millis(350)));
        assert_eq!(s.spinner, 1);
        assert!(!s.advance_spinner(start + Duration::from_millis(699)));
        assert!(s.advance_spinner(start + Duration::from_millis(700)));
        assert_eq!(s.spinner, 2);
        assert!(s.advance_spinner(start + Duration::from_millis(1400)));
        assert_eq!(s.spinner, 0);
    }

    #[test]
    fn keyboard_and_dialogs_route_new_open_and_save_as() {
        let dir = test_directory("shortcuts");
        let target = dir.join("named.rune-canvas.json");
        let mut rt = Runtime::new(
            state(),
            view::view,
            (1200.0, 800.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.on_key = Some(on_key);
        rt.frame(0.0);
        rt.key(key(Key::Text("r".into())));
        rt.frame(0.016);
        rt.key(KeyEvent {
            key: Key::Command('s'),
            mods: Mods {
                cmd: true,
                shift: true,
                ..Default::default()
            },
        });
        rt.frame(0.016);
        assert_eq!(rt.file_dialog().unwrap().0, rune::FileDialogKind::Save);
        rt.resolve_file_dialog(Some(dir.join("named"))).unwrap();
        rt.frame(0.016);
        assert_eq!(rt.state.file.as_ref(), Some(&target));
        assert!(target.exists());
        rt.key(KeyEvent {
            key: Key::Command('n'),
            mods: Mods {
                cmd: true,
                ..Default::default()
            },
        });
        rt.frame(0.016);
        assert_eq!(rt.state.store.document, Document::default());
        assert!(rt.state.file.is_none());
        rt.key(key(Key::Text("o".into())));
        rt.frame(0.016);
        rt.key(KeyEvent {
            key: Key::Command('o'),
            mods: Mods {
                cmd: true,
                ..Default::default()
            },
        });
        rt.frame(0.016);
        assert_eq!(rt.file_dialog().unwrap().0, rune::FileDialogKind::Open);
        rt.resolve_file_dialog(Some(target.clone())).unwrap();
        rt.frame(0.016);
        assert!(rt.state.modal == Modal::ConfirmDiscard);
        assert_eq!(rt.state.store.document.elements[0].kind, "ellipse");
        rt.key(key(Key::Escape));
        rt.frame(0.016);
        assert!(rt.state.modal == Modal::None);
        assert_eq!(rt.state.store.document.elements[0].kind, "ellipse");
        rt.key(KeyEvent {
            key: Key::Command('o'),
            mods: Mods {
                cmd: true,
                ..Default::default()
            },
        });
        rt.frame(0.016);
        rt.resolve_file_dialog(Some(target.clone())).unwrap();
        rt.frame(0.016);
        rt.state.confirm_document_action(false);
        assert_eq!(rt.state.store.document.elements[0].kind, "rect");
        assert_eq!(rt.state.file.as_ref(), Some(&target));
        drop(rt);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn save_shortcut_commits_an_active_text_label() {
        let dir = test_directory("save-text");
        let path = dir.join("drawing.json");
        let mut s = state();
        s.save_named(path.clone()).unwrap();
        let mut rt = Runtime::new(
            s,
            view::view,
            (1200.0, 800.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.on_key = Some(on_key);
        rt.frame(0.0);
        rt.key(key(Key::Text("t".into())));
        rt.frame(0.016);
        rt.key(key(Key::Text("Label in progress".into())));
        rt.frame(0.016);
        rt.key(KeyEvent {
            key: Key::Command('s'),
            mods: Mods {
                cmd: true,
                ..Default::default()
            },
        });
        rt.frame(0.016);
        assert!(rt.state.modal == Modal::None);
        assert_eq!(
            persistence::load(&path).unwrap().0.elements[0]
                .label
                .as_deref(),
            Some("Label in progress")
        );
        drop(rt);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn headless_cursor_anchored_insert_and_undo() {
        let mut rt = Runtime::new(
            state(),
            view::view,
            (1200.0, 800.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.on_key = Some(on_key);
        rt.frame(0.0);
        rt.pointer_move(430.0, 340.0);
        rt.frame(0.016);
        rt.key(key(Key::Text("r".into())));
        rt.frame(0.016);
        assert_eq!(rt.state.store.document.elements.len(), 1);
        let e = &rt.state.store.document.elements[0];
        assert!((e.x + e.w / 2.0 - 430.0).abs() < 0.1);
        assert!((e.y + e.h / 2.0 - 340.0).abs() < 0.1);
        rt.key(KeyEvent {
            key: Key::Command('z'),
            mods: Mods {
                cmd: true,
                ..Default::default()
            },
        });
        rt.frame(0.016);
        assert!(rt.state.store.document.elements.is_empty());
    }

    #[test]
    fn prompt_input_receives_typing_without_triggering_canvas_hotkeys() {
        let mut rt = Runtime::new(
            state(),
            view::view,
            (1200.0, 800.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.on_key = Some(on_key);
        rt.frame(0.0);
        rt.key(KeyEvent {
            key: Key::Command('k'),
            mods: Mods {
                cmd: true,
                ..Default::default()
            },
        });
        rt.frame(0.016);
        assert!(rt.state.modal == Modal::Prompt);
        rt.key(key(Key::Text("r".into())));
        rt.frame(0.016);
        assert_eq!(rt.state.prompt.text, "r");
        assert!(rt.state.store.document.elements.is_empty());
    }

    #[test]
    fn cancelling_new_text_does_not_change_history() {
        let mut s = state();
        s.open_text();
        s.edit.replace_text("temporary");
        s.finish_text(true);
        assert!(s.store.document.elements.is_empty());
        assert!(!s.store.undo());
    }

    #[test]
    fn native_input_path_draws_one_undoable_stroke() {
        let mut rt = Runtime::new(
            state(),
            view::view,
            (1200.0, 800.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.on_key = Some(on_key);
        rt.frame(0.0);
        rt.key(key(Key::Text("d".into())));
        rt.pointer_down(220.0, 260.0);
        rt.pointer_move(270.0, 280.0);
        rt.pointer_move(340.0, 300.0);
        rt.pointer_up(340.0, 300.0);
        rt.frame(0.016);
        assert_eq!(rt.state.store.document.elements.len(), 1);
        assert_eq!(rt.state.store.document.elements[0].kind, "freehand");
        assert!(rt.state.store.undo());
        assert!(rt.state.store.document.elements.is_empty());
    }

    #[test]
    fn pointer_can_select_pen_and_draw_a_stroke() {
        let mut rt = Runtime::new(
            state(),
            view::view,
            (1200.0, 800.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.frame(0.0);
        rt.frame(1.0);
        // The middle of the Pen button in the 1200x800 toolbar.
        rt.pointer_move(650.0, 42.0);
        rt.pointer_down(650.0, 42.0);
        rt.pointer_up(650.0, 42.0);
        rt.frame(0.016);
        assert!(rt.state.mode == Mode::Pen);
        rt.pointer_move(300.0, 300.0);
        rt.pointer_down(300.0, 300.0);
        rt.pointer_move(350.0, 330.0);
        rt.pointer_move(400.0, 360.0);
        rt.pointer_up(400.0, 360.0);
        rt.frame(0.016);
        assert_eq!(rt.state.store.document.elements.len(), 1);
        assert_eq!(rt.state.store.document.elements[0].kind, "freehand");
        assert!(rt.state.store.undo());
        assert!(rt.state.store.document.elements.is_empty());
    }

    #[test]
    fn canvas_edits_do_not_move_or_fade_the_toolbar() {
        let mut rt = Runtime::new(
            state(),
            view::view,
            (1200.0, 800.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.on_key = Some(on_key);
        rt.frame(0.0);
        rt.frame(1.0);
        let rects = |rt: &Runtime<AppState>| {
            [
                "tool-select",
                "tool-rect",
                "tool-ellipse",
                "tool-arrow",
                "open-ai",
                "open",
            ]
            .into_iter()
            .map(|key| {
                let e = rt
                    .elements()
                    .into_iter()
                    .find(|e| e.key.as_deref() == Some(key))
                    .expect(key);
                (key, e.rect, e.opacity)
            })
            .collect::<Vec<_>>()
        };
        let before = rects(&rt);
        let check = |rt: &mut Runtime<AppState>| {
            for _ in 0..15 {
                rt.frame(1.0 / 60.0);
                for ((name, old, _), (_, rect, opacity)) in before.iter().zip(rects(rt)) {
                    assert!(
                        old.iter().zip(rect).all(|(a, b)| (a - b).abs() < 0.05),
                        "{name} moved: {old:?} -> {rect:?}"
                    );
                    assert!(opacity > 0.99, "{name} faded to {opacity}");
                }
            }
        };
        rt.pointer_move(610.0, 200.0);
        rt.frame(0.0);
        rt.key(key(Key::Text("r".into())));
        check(&mut rt);
        rt.key(KeyEvent {
            key: Key::Command('z'),
            mods: Mods {
                cmd: true,
                ..Default::default()
            },
        });
        check(&mut rt);
        rt.key(KeyEvent {
            key: Key::Command('z'),
            mods: Mods {
                cmd: true,
                shift: true,
                ..Default::default()
            },
        });
        check(&mut rt);
        rt.key(key(Key::Text("d".into())));
        rt.frame(0.016);
        rt.pointer_down(300.0, 500.0);
        rt.pointer_move(350.0, 520.0);
        rt.frame(0.016);
        rt.pointer_up(350.0, 520.0);
        check(&mut rt);
        rt.key(key(Key::Escape));
        check(&mut rt);
    }

    #[test]
    fn tracking_pointer_does_not_rebuild_the_view() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static BUILDS: AtomicUsize = AtomicUsize::new(0);
        fn counted_view(s: &AppState, cx: &mut rune::Cx<AppState>) -> rune::El {
            BUILDS.fetch_add(1, Ordering::SeqCst);
            view::view(s, cx)
        }
        BUILDS.store(0, Ordering::SeqCst);
        let mut rt = Runtime::new(
            state(),
            counted_view,
            (1200.0, 800.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.on_key = Some(on_key);
        rt.frame(0.0);
        rt.frame(0.016);
        let before = BUILDS.load(Ordering::SeqCst);
        rt.pointer_move(450.0, 300.0);
        rt.frame(0.016);
        rt.pointer_move(470.0, 315.0);
        rt.frame(0.016);
        assert_eq!(
            BUILDS.load(Ordering::SeqCst),
            before,
            "pointer tracking alone rebuilt the view"
        );
        rt.key(key(Key::Text("r".into())));
        rt.frame(0.016);
        let e = &rt.state.store.document.elements[0];
        assert_eq!([e.x + e.w / 2.0, e.y + e.h / 2.0], [470.0, 315.0]);
    }

    #[test]
    fn switching_documents_invalidates_queued_ai_results() {
        let mut s = state();
        s.active_session = Some("ses_old".into());
        let patch = crate::scene::Patch {
            base_revision: 0,
            operation_id: "old".into(),
            summary: "old".into(),
            delete_ids: vec![],
            upsert_elements: vec![Element::new("rect", 100.0, 100.0)],
        };
        s.tx.send(Event::Finished {
            session_id: "ses_old".into(),
            patch: Some(patch),
        })
        .unwrap();
        let mut other = Document::default();
        other.meta.title = "Other".into();
        let path = std::env::temp_dir().join(format!(
            "opendraw-switch-{}.json",
            uuid::Uuid::new_v4().simple()
        ));
        s.perform_document_action(DocumentAction::Open {
            path,
            document: other.clone(),
            bytes: None,
        })
        .unwrap();
        s.poll(&mut Tx::default());
        assert_eq!(s.store.document, other);
        assert!(s.active_session.is_none());
    }

    #[test]
    fn ai_completion_during_a_gesture_is_discarded() {
        let mut s = state();
        let mut doc = Document::default();
        doc.elements.push(Element::new("rect", 100.0, 100.0));
        s.store = Store::new(doc.clone()).unwrap();
        s.gesture = Some(Gesture::Move {
            before: doc.clone(),
            ids: vec![doc.elements[0].id.clone()],
            origin: [0.0, 0.0],
        });
        s.store.document.elements[0].x += 50.0;
        s.active_session = Some("ses_old".into());
        let patch = crate::scene::Patch {
            base_revision: 0,
            operation_id: "p".into(),
            summary: "p".into(),
            delete_ids: vec![],
            upsert_elements: vec![Element::new("rect", 300.0, 100.0)],
        };
        s.tx.send(Event::Finished {
            session_id: "ses_old".into(),
            patch: Some(patch),
        })
        .unwrap();
        s.poll(&mut Tx::default());
        assert_eq!(s.store.document.elements.len(), 1);
        s.cancel_gesture();
        assert_eq!(s.store.document, doc);
        assert!(!s.store.undo());
    }

    #[test]
    fn wheel_during_cancelled_move_never_persists_intermediate_geometry() {
        let mut s = state();
        let mut doc = Document::default();
        doc.elements.push(Element::new("rect", 100.0, 100.0));
        s.store = Store::new(doc.clone()).unwrap();
        let dir =
            std::env::temp_dir().join(format!("opendraw-move-{}", uuid::Uuid::new_v4().simple()));
        let path = dir.join("drawing.json");
        s.persistence = Some(Persistence::start(path.clone(), None, s.waker.clone()));
        s.persistence.as_ref().unwrap().save(doc.clone(), 0);
        s.persistence.as_ref().unwrap().flush().unwrap();
        s.gesture = Some(Gesture::Move {
            before: doc.clone(),
            ids: vec![doc.elements[0].id.clone()],
            origin: [0.0, 0.0],
        });
        s.store.document.elements[0].x += 80.0;
        s.wheel(WheelEvent::new(0.0, 50.0));
        s.cancel_gesture();
        s.persistence.as_ref().unwrap().flush().unwrap();
        assert_eq!(persistence::load(&path).unwrap().0, doc);
        drop(s);
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_dir(dir);
    }

    #[test]
    fn text_validation_keeps_the_editor_and_clearing_a_label_commits() {
        let mut s = state();
        let mut e = Element::new("rect", 100.0, 100.0);
        e.label = Some("Old".into());
        s.store.document.elements.push(e.clone());
        s.modal = Modal::Text;
        s.edit_id = Some(e.id);
        s.edit = TextEdit::new("x".repeat(50_001));
        s.finish_text(false);
        assert!(s.modal == Modal::Text);
        assert_eq!(s.edit.text.len(), 50_001);
        assert_eq!(s.store.document.elements[0].label.as_deref(), Some("Old"));
        s.edit = TextEdit::new("");
        s.finish_text(false);
        assert!(s.modal == Modal::None);
        assert_eq!(s.store.document.elements[0].label, None);
    }

    #[test]
    fn modal_backdrop_prevents_toolbar_edits() {
        let mut rt = Runtime::new(
            state(),
            view::view,
            (1200.0, 800.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.state.modal = Modal::Help;
        rt.frame(0.0);
        rt.pointer_down(445.0, 42.0);
        rt.pointer_up(445.0, 42.0);
        rt.frame(0.016);
        assert!(rt.state.store.document.elements.is_empty());
        assert!(rt.state.modal == Modal::Help);
    }

    #[test]
    fn toolbar_pointer_movement_preserves_last_canvas_position() {
        let mut s = state();
        s.track_canvas_cursor(500.0, 350.0);
        s.track_canvas_cursor(445.0, 42.0);
        s.insert("rect");
        let e = &s.store.document.elements[0];
        assert_eq!([e.x + e.w / 2.0, e.y + e.h / 2.0], [500.0, 350.0]);
    }

    #[test]
    fn resizing_a_freehand_path_scales_its_points() {
        let mut s = state();
        let mut path = Element::new("freehand", 0.0, 0.0);
        path.x = 300.0;
        path.y = 250.0;
        path.w = 100.0;
        path.h = 80.0;
        path.points = vec![[0.0, 0.0], [100.0, 80.0]];
        s.selected = vec![path.id.clone()];
        s.store.document.elements.push(path);
        let mut rt = Runtime::new(
            s,
            view::view,
            (1200.0, 800.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.frame(0.0);
        rt.pointer_down(400.0, 330.0);
        rt.pointer_move(460.0, 380.0);
        rt.pointer_up(460.0, 380.0);
        rt.frame(0.016);
        let e = &rt.state.store.document.elements[0];
        assert_eq!(e.points[1], [160.0, 130.0]);
    }
}
