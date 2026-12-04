//! AI runs, their events, and the connection settings.
use super::{AppState, Modal, SPINNER_FRAME};
use crate::ai::{self, Client, Event};
use crate::persistence::Event as SaveEvent;
use crate::scene::{Document, Element, Stage};
use rune::{TextEdit, Tx};
use std::time::{Duration, Instant};

/// What the AI panel shows and remembers while it is open.
#[derive(Default)]
pub struct AiPanel {
    pub open: bool,
    /// The mode the person picked; None means guess it from the prompt text.
    pub mode: Option<ai::Mode>,
    /// What the current run has shown so far.
    pub run: RunView,
}

/// The live view of one run: its stage, the strokes it has staged, and what it looked at.
#[derive(Default)]
pub struct RunView {
    pub stage: Option<Stage>,
    /// Elements the run has added or changed, in drawing order. Committed only at Finished.
    pub staged: Vec<Element>,
    /// Elements of the frozen document that the run has removed.
    pub removed: Vec<String>,
    /// The last world rectangle the AI looked at: x, y, width, height.
    pub looked: Option<[f32; 4]>,
}

impl AppState {
    /// Opens the AI panel. Beautify (`tidy`) preselects Tidy and the clean-up prompt.
    pub fn show_prompt(&mut self, tidy: bool) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let was_open = self.ai_panel.open;
        self.ai_panel.open = true;
        if tidy {
            self.ai_panel.mode = Some(ai::Mode::Tidy);
            if self.active_session.is_none() {
                self.prompt = TextEdit::new(ai::CLEANUP);
            }
        } else if !was_open {
            self.ai_panel.mode = None;
        }
        self.prompt.focused = self.active_session.is_none();
    }

    /// Time since the current run started, while one is running.
    pub fn run_elapsed(&self) -> Option<std::time::Duration> {
        self.spinner_started.map(|started| started.elapsed())
    }

    /// The frozen document with this run's strokes applied: what the canvas shows while the AI works.
    pub fn staged_document(&self) -> Document {
        let run = &self.ai_panel.run;
        let mut document = self.store.document.clone();
        let mut elements: Vec<Element> = document
            .elements
            .into_iter()
            .filter(|e| !run.removed.contains(&e.id))
            .collect();
        for staged in &run.staged {
            match elements.iter_mut().find(|e| e.id == staged.id) {
                Some(slot) => *slot = staged.clone(),
                None => elements.push(staged.clone()),
            }
        }
        document.elements = elements;
        document
    }

    /// Records one accepted call of the run and shows it on the canvas (not committed).
    fn stage_strokes(
        &mut self,
        elements: Vec<Element>,
        removed_ids: Vec<String>,
        stage: Option<Stage>,
    ) {
        let run = &mut self.ai_panel.run;
        if let Some(stage) = stage {
            run.stage = Some(stage);
        }
        for id in removed_ids {
            let before = run.staged.len();
            run.staged.retain(|e| e.id != id);
            if run.staged.len() == before {
                run.removed.push(id);
            }
        }
        for element in elements {
            match run.staged.iter_mut().find(|e| e.id == element.id) {
                Some(slot) => *slot = element,
                None => run.staged.push(element),
            }
        }
        if self.gesture.is_none() {
            self.preview = Some(self.staged_document());
        }
    }

    /// A finished or failed run no longer has staged strokes; its stage list stays visible.
    fn end_run_view(&mut self) {
        self.ai_panel.run.staged.clear();
        self.ai_panel.run.removed.clear();
    }

    pub fn close_ai_panel(&mut self) {
        self.ai_panel.open = false;
        self.prompt.focused = false;
    }

    pub fn submit_prompt(&mut self, tx: &mut Tx) {
        if self.gesture.is_some() || self.active_session.is_some() {
            return;
        }
        let Some(client) = &self.client else {
            self.error =
                Some("AI is offline. Check the MCP port and OpenCode installation.".into());
            return;
        };
        let mode = self
            .ai_panel
            .mode
            .unwrap_or_else(|| ai::Mode::guess(&self.prompt.text));
        let request = client.submit(
            ai::Request {
                document: self.store.document.clone(),
                revision: self.store.revision,
                selection: self.selected.clone(),
                pointer: self.cursor_world(),
                window: self.canvas_size,
                dark: self.dark.get(),
                text: self.prompt.text.clone(),
                mode,
                assets: Some(self.assets.folder().to_path_buf()),
            },
            self.tx.clone(),
            self.waker.clone(),
        );
        match request {
            Ok(id) => {
                self.active_session = Some(id);
                self.ai_panel.run = RunView::default();
                self.spinner = 0;
                self.spinner_started = Some(Instant::now());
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
            self.end_run_view();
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
                Event::Strokes {
                    session_id,
                    elements,
                    removed_ids,
                    stage,
                } if self.active_session.as_deref() == Some(&session_id) => {
                    self.stage_strokes(elements, removed_ids, stage);
                }
                Event::Stage { session_id, stage }
                    if self.active_session.as_deref() == Some(&session_id) =>
                {
                    self.ai_panel.run.stage = Some(stage);
                }
                Event::Look { session_id, world }
                    if self.active_session.as_deref() == Some(&session_id) =>
                {
                    self.ai_panel.run.looked = Some(world);
                }
                Event::Assets { session_id, files }
                    if self.active_session.as_deref() == Some(&session_id) =>
                {
                    if let Err(e) = ai::install_assets(&files, &self.assets) {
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
                    self.end_run_view();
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
                    self.end_run_view();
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

    pub(super) fn advance_spinner(&mut self, now: Instant) -> bool {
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
}
