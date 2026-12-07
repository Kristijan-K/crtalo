//! AI runs, their events, and the connection settings.
use super::changes;
use super::{AppState, Modal, SPINNER_FRAME, Tool};
use crate::ai::Scope;
use crate::ai::{self, Client, Event};
use crate::canvas_api::live::{LiveBridge, LiveEvent};
use crate::persistence::Event as SaveEvent;
use crate::scene::{Document, Element, Patch, Stage};
use rune::{TextEdit, Tx};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// What the AI panel shows and remembers while it is open.
#[derive(Default)]
pub struct AiPanel {
    pub open: bool,
    /// The mode the person picked; None means guess it from the prompt text.
    pub mode: Option<ai::Mode>,
    /// What the current run has shown so far.
    pub run: RunView,
    /// The person pressed Pause; the run stays paused until they resume it.
    pub user_paused: bool,
    /// The last run's session and mode, for a follow-up.
    pub last: Option<(String, ai::Mode)>,
    /// The follow-up field under a finished run.
    pub follow_up: TextEdit,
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

/// A finished run's result, waiting for the canvas gesture in progress to end before it lands.
pub(super) struct PendingCommit {
    pub scope: Scope,
    /// The frozen document the run was built from.
    pub base: Document,
    pub patch: Patch,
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
            // Reopening after Beautify starts clean, not with the Tidy boilerplate.
            if self.active_session.is_none() && self.prompt.text.trim() == ai::CLEANUP.trim() {
                self.prompt = TextEdit::new("");
            }
        }
        self.prompt.focused = self.active_session.is_none();
    }

    /// Picks a mode from the panel's tabs. Switching away from an untouched Beautify prompt
    /// clears it, and the prompt keeps the keyboard so typing works straight away.
    pub fn set_ai_mode(&mut self, mode: ai::Mode) {
        self.ai_panel.mode = Some(mode);
        if self.active_session.is_none() {
            if mode != ai::Mode::Tidy && self.prompt.text.trim() == ai::CLEANUP.trim() {
                self.prompt = TextEdit::new("");
            }
            self.prompt.focused = true;
        }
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
            self.preview_revision = Some(self.store.revision);
        } else {
            self.preview_revision = None;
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

    #[cfg(test)]
    pub(crate) fn request_for_test(&self, mode: ai::Mode, text: String) -> ai::Request {
        self.request(mode, text)
    }

    fn request(&self, mode: ai::Mode, text: String) -> ai::Request {
        ai::Request {
            document: self.store.document.clone(),
            revision: self.store.revision,
            // A marked region wins: the run is about what it holds, and stays inside it.
            selection: self.scope_ids(),
            region: self.region_for_ai(),
            pointer: self.cursor_world(),
            window: self.canvas_size,
            dark: self.dark.get(),
            text,
            mode,
            assets: Some(self.assets.folder().to_path_buf()),
        }
    }

    fn begin_run(&mut self, id: String, tx: &mut Tx) {
        self.active_session = Some(id);
        self.ai_panel.run = RunView::default();
        self.ai_panel.user_paused = false;
        self.spinner = 0;
        self.spinner_started = Some(Instant::now());
        self.prompt.focused = false;
        self.ai_panel.follow_up.focused = false;
        self.status = "Working…".into();
        self.error = None;
        tx.wake_after(Duration::from_millis(100));
    }

    pub fn submit_prompt(&mut self, tx: &mut Tx) {
        if self.gesture.is_some() || self.active_session.is_some() {
            return;
        }
        let mode = self
            .ai_panel
            .mode
            .unwrap_or_else(|| ai::Mode::guess(&self.prompt.text));
        // Tidy with no prompt is the deterministic local tidy: no model, no connection needed.
        if mode == ai::Mode::Tidy && self.prompt.text.trim().is_empty() {
            self.tidy_now();
            return;
        }
        let Some(client) = &self.client else {
            self.error =
                Some("AI is offline. Check the MCP port and OpenCode installation.".into());
            return;
        };
        let request = self.request(mode, self.prompt.text.clone());
        let base = request.document.clone();
        let request = client.submit(request, self.tx.clone(), self.waker.clone());
        match request {
            Ok(id) => {
                self.ai_panel.last = Some((id.clone(), mode));
                self.run_bases.insert(id.clone(), base);
                self.begin_run(id, tx);
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// Continues the last run in the same conversation with the follow-up field's text.
    pub fn send_follow_up(&mut self, tx: &mut Tx) {
        if self.gesture.is_some() || self.active_session.is_some() {
            return;
        }
        let text = self.ai_panel.follow_up.text.trim().to_owned();
        if text.is_empty() {
            return;
        }
        let Some((id, mode)) = self.ai_panel.last.clone() else {
            self.error = Some("Start a request before following up.".into());
            return;
        };
        let Some(client) = &self.client else {
            self.error =
                Some("AI is offline. Check the MCP port and OpenCode installation.".into());
            return;
        };
        let request = self.request(mode, text);
        let base = request.document.clone();
        let request = client.follow_up(&id, request, self.tx.clone(), self.waker.clone());
        match request {
            Ok(()) => {
                self.ai_panel.follow_up = TextEdit::new("");
                self.run_bases.insert(id.clone(), base);
                self.begin_run(id, tx);
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// The person pauses or resumes the running AI.
    pub fn toggle_pause(&mut self) {
        let (Some(id), Some(client)) = (self.active_session.as_deref(), &self.client) else {
            return;
        };
        if client.is_paused(id) {
            client.resume(id);
            self.ai_panel.user_paused = false;
        } else {
            client.pause(id);
            self.ai_panel.user_paused = true;
        }
    }

    /// The person takes the pen: the AI stops, and what it has drawn is committed as one step
    /// through the usual Finished event.
    pub fn take_the_pen(&mut self) {
        let (Some(id), Some(client)) = (self.active_session.clone(), &self.client) else {
            return;
        };
        if client.finish_now(&id) {
            self.tool = Tool::Pen;
            self.ai_panel.user_paused = false;
            self.status = "Keeping what is drawn…".into();
        }
    }

    /// Whether the running AI is paused, by the person or by a gesture on the canvas.
    pub fn ai_paused(&self) -> bool {
        match (&self.active_session, &self.client) {
            (Some(id), Some(client)) => client.is_paused(id),
            _ => false,
        }
    }

    /// Switches drawing from OpenCode chats in this window on or off. Off by default, not saved.
    pub fn toggle_live(&mut self) {
        let on = self.live.is_some();
        self.set_live(!on, LiveBridge::new);
    }

    /// Turns the switch on with the given bridge, or off (dropping any chat's drawing in view).
    pub(crate) fn set_live(&mut self, on: bool, make: impl FnOnce(ai::SharedWake) -> LiveBridge) {
        if !on {
            self.live = None;
            if let Some(id) = self.live_draft.take() {
                self.run_bases.remove(&id);
                if self.active_session.as_deref() == Some(id.as_str()) {
                    self.active_session = None;
                    self.spinner_started = None;
                }
                self.end_run_view();
                self.preview = None;
            }
            self.status = "Chats can no longer draw here".into();
            return;
        }
        if self.live.is_some() {
            return;
        }
        let mut bridge = make(self.waker.clone());
        let title = self.store.document.meta.title.clone();
        match bridge.enable(&title) {
            Ok(()) => {
                self.live = Some(bridge);
                self.error = None;
                self.status = "Chats can draw in this window".into();
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// Whether a chat is drawing in this window now.
    pub fn live_drawing(&self) -> bool {
        self.live_draft.is_some()
    }

    /// Answers the bridge's requests and shows a chat's drawing as a run.
    pub(crate) fn handle_live(&mut self, event: LiveEvent) {
        match event {
            LiveEvent::Open {
                draft_id,
                client: _,
                scope,
                // Reserved: the window queues a wait once claims are taken here (phase 2).
                wait: _,
                reply,
            } => {
                // Phase 2 keeps the requested area on the claim. Until then, a scope that names
                // nothing on this canvas is refused rather than drawn somewhere else.
                let requested = scope
                    .as_ref()
                    .map(|scope| crate::canvas_api::live::chat_area(&self.store.document, scope));
                let answer = if self.live.is_none() {
                    Err("Drawing from chats is off in this window.".to_owned())
                } else if let Some(Err(error)) = requested {
                    Err(error)
                } else if self.active_session.is_some() || self.gesture.is_some() {
                    Err(
                        "This window is busy with another drawing; try again when it is done."
                            .to_owned(),
                    )
                } else {
                    let base = self.store.document.clone();
                    self.run_bases.insert(draft_id.clone(), base.clone());
                    self.live_draft = Some(draft_id.clone());
                    self.active_session = Some(draft_id);
                    self.ai_panel.open = true;
                    self.ai_panel.run = RunView::default();
                    self.spinner = 0;
                    self.spinner_started = Some(Instant::now());
                    self.status = "OpenCode chat is drawing".into();
                    self.error = None;
                    Ok(crate::canvas_api::live::LiveScene {
                        document: base,
                        revision: self.store.revision,
                        selection: self.selected.clone(),
                        pointer: self.cursor_world(),
                        window: self.canvas_size,
                        dark: self.dark.get(),
                        assets: Some(self.assets.folder().to_path_buf()),
                        claim: None,
                        other_claims: Vec::new(),
                    })
                };
                let _ = reply.send(answer);
            }
            // Progress from a chat is shown exactly like progress from an AI run.
            LiveEvent::Canvas(event) => {
                let _ = self.tx.send(event);
            }
            LiveEvent::Commit {
                draft_id,
                patch,
                scope,
                images,
                reply,
            } => {
                let answer = self.commit_live(&draft_id, &patch, &scope, &images);
                let _ = reply.send(answer);
            }
            LiveEvent::Ended { draft_id, reason } => {
                if self.live_draft.as_deref() == Some(draft_id.as_str()) {
                    self.run_bases.remove(&draft_id);
                    self.live_draft = None;
                    if self.active_session.as_deref() == Some(draft_id.as_str()) {
                        self.active_session = None;
                    }
                    self.spinner_started = None;
                    self.end_run_view();
                    self.preview = None;
                    self.status = reason;
                }
            }
        }
    }

    /// Applies a chat's whole drawing as one undo step, if that drawing is still the current one.
    fn commit_live(
        &mut self,
        draft_id: &str,
        patch: &Patch,
        scope: &Scope,
        images: &[PathBuf],
    ) -> Result<u64, String> {
        if self.live.is_none() || self.live_draft.as_deref() != Some(draft_id) {
            return Err("This drawing is no longer current.".to_owned());
        }
        if self.gesture.is_some() {
            return Err("The canvas is being edited; try again in a moment.".to_owned());
        }
        let Some(base) = self.run_bases.get(draft_id).cloned() else {
            return Err("This drawing is no longer current.".to_owned());
        };
        ai::install_assets(images, &self.assets)?;
        let changed = scope.commit_rebased(&mut self.store, &base, patch)?;
        self.run_bases.remove(draft_id);
        if changed {
            self.selected.clear();
            self.queue_save();
        }
        self.live_draft = None;
        if self.active_session.as_deref() == Some(draft_id) {
            self.active_session = None;
        }
        self.spinner_started = None;
        self.end_run_view();
        self.preview = None;
        self.status = if changed {
            "Chat drawing added".into()
        } else {
            "No changes".into()
        };
        if let Some(live) = &self.live {
            live.end("The chat's drawing was added");
        }
        Ok(self.store.revision)
    }

    /// Whether a canvas gesture is in progress.
    pub fn drawing_now(&self) -> bool {
        self.gesture.is_some()
    }

    pub fn cancel_ai(&mut self) {
        if let Some(id) = self.active_session.take() {
            self.run_bases.remove(&id);
            self.spinner_started = None;
            self.end_run_view();
            if self.live_draft.as_deref() == Some(id.as_str()) {
                self.live_draft = None;
                if let Some(live) = &self.live {
                    live.end("Stopped in this window");
                }
            } else if let Some(client) = &self.client {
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
                self.model_picker_open = false;
                self.model_search = TextEdit::new("");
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
        self.model_picker_open = false;
        self.model_search = TextEdit::new("");
        // New themes installed since the window started are listed when Settings opens.
        self.themes.reload();
        self.modal = Modal::Settings;
        // A headless render and the tests never probe the network or ask for models.
        if !self.snapshot_only {
            self.refresh_models();
        }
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

    /// Dismiss Settings without saving its changes.
    pub fn close_settings(&mut self) {
        self.modal = Modal::None;
        self.model_picker_open = false;
        self.model_search = TextEdit::new("");
    }

    /// Pick a model in Settings, keeping a variant the new model also offers.
    pub fn pick_model(&mut self, id: &str) {
        let base = id.split('#').next().unwrap_or(id);
        let previous = self
            .settings_model
            .text
            .split_once('#')
            .map(|(_, variant)| variant.to_owned());
        let variants = self
            .models
            .iter()
            .find(|m| m.id == base)
            .map(|m| m.variants.clone())
            .unwrap_or_default();
        let keep = previous.filter(|v| variants.iter().any(|x| x == v));
        self.settings_model = TextEdit::new(match keep {
            Some(variant) => format!("{base}#{variant}"),
            None => base.to_owned(),
        });
        self.model_picker_open = false;
    }

    /// Use the server's default model instead of a specific one.
    pub fn pick_server_default(&mut self) {
        self.settings_model = TextEdit::new("");
        self.model_picker_open = false;
    }

    /// Pick a reasoning variant of the current model; None restores its default.
    pub fn pick_variant(&mut self, variant: Option<&str>) {
        let base = self
            .settings_model
            .text
            .split('#')
            .next()
            .unwrap_or("")
            .to_owned();
        if base.is_empty() {
            return;
        }
        self.settings_model = TextEdit::new(match variant {
            Some(v) if !v.is_empty() => format!("{base}#{v}"),
            _ => base,
        });
    }

    /// Expand or collapse the Settings model picker, clearing its filter as it opens.
    pub fn toggle_model_picker(&mut self) {
        self.model_picker_open = !self.model_picker_open;
        if self.model_picker_open {
            self.model_search = TextEdit::new("");
        }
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
        let live_events: Vec<LiveEvent> = match &self.live {
            Some(live) => std::iter::from_fn(|| live.next_event()).collect(),
            None => Vec::new(),
        };
        for event in live_events {
            changed = true;
            self.handle_live(event);
        }
        if self.tick_replay() {
            changed = true;
        }
        if self.tick_tutorial_demo() {
            changed = true;
        }
        if self.modal == Modal::Tutorials && self.tutorials.demo_playing() && !self.snapshot_only {
            tx.wake_after(Duration::from_millis(33));
        }
        while let Ok(event) = self.rx.try_recv() {
            changed = true;
            match event {
                Event::Models { server, result }
                    if matches!(self.modal, Modal::Settings | Modal::Setup)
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
                    // The patch is shown as it applies to the canvas now: edits made since it was
                    // drawn do not hide the run's work.
                    if self.gesture.is_none() {
                        self.preview = self.client.as_ref().and_then(|client| {
                            client
                                .scope(&session_id)
                                .apply(&self.store.document, &patch)
                                .ok()
                        });
                        self.preview_revision = Some(self.store.revision);
                    } else {
                        self.preview_revision = None;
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
                // A chat's drawing is committed through LiveEvent::Commit, not here.
                Event::Finished { session_id, patch }
                    if self.active_session.as_deref() == Some(&session_id)
                        && self.live_draft.as_deref() != Some(session_id.as_str()) =>
                {
                    self.active_session = None;
                    self.spinner_started = None;
                    self.preview = None;
                    self.end_run_view();
                    self.ai_panel.follow_up.focused = self.ai_panel.open;
                    let base = self.run_bases.remove(&session_id);
                    let Some(patch) = patch else {
                        self.status = "No changes".into();
                        continue;
                    };
                    let Some(base) = base else {
                        self.status = "No changes".into();
                        self.error =
                            Some("That request can no longer be applied; start a new one.".into());
                        continue;
                    };
                    let scope = self
                        .client
                        .as_ref()
                        .map(|client| client.scope(&session_id))
                        .unwrap_or_default();
                    let pending = PendingCommit { scope, base, patch };
                    if self.gesture.is_some() {
                        // The person is drawing or moving: the result lands as soon as that ends.
                        self.status = "Adding the AI result when your edit ends…".into();
                        self.pending_commits.push(pending);
                    } else {
                        self.apply_run_commit(pending);
                    }
                }
                Event::Failed {
                    session_id,
                    message,
                } if self.active_session.as_deref() == Some(&session_id) => {
                    self.run_bases.remove(&session_id);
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
        self.apply_pending_commits();
        self.refresh_run_preview();
        if self.active_session.is_some() && self.advance_spinner(Instant::now()) {
            changed = true;
        }
        if self.poll_setup() {
            changed = true;
        }
        if !self.snapshot_only {
            tx.wake_after(Duration::from_millis(120));
        }
        changed
    }

    /// Applies the results of runs that finished while a canvas gesture was going, once none is.
    pub(super) fn apply_pending_commits(&mut self) {
        if self.gesture.is_some() {
            return;
        }
        for pending in std::mem::take(&mut self.pending_commits) {
            self.apply_run_commit(pending);
        }
    }

    /// Commits one finished run as one undo step, rebased onto the canvas as it is now.
    fn apply_run_commit(&mut self, pending: PendingCommit) {
        let before = self.store.document.clone();
        match pending
            .scope
            .commit_rebased(&mut self.store, &pending.base, &pending.patch)
        {
            Ok(true) => {
                self.changes = changes::between(&before, &self.store.document);
                self.selected.clear();
                self.queue_save();
            }
            Ok(false) => self.status = "No changes".into(),
            Err(e) => {
                self.status = "No changes".into();
                self.error = Some(e);
            }
        }
    }

    /// Rebuilds the shown run preview when the document changed since it was built: a person's
    /// edit, an undo or a committed gesture changes what the run's strokes sit on.
    fn refresh_run_preview(&mut self) {
        let run = &self.ai_panel.run;
        let has_work = !run.staged.is_empty() || !run.removed.is_empty();
        if self.active_session.is_none() || self.gesture.is_some() || !has_work {
            return;
        }
        if self.preview_revision == Some(self.store.revision) {
            return;
        }
        self.preview = Some(self.staged_document());
        self.preview_revision = Some(self.store.revision);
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

/// Whether a change alters or removes an element the run is showing or has removed: the run's own
/// visible work. Changes to anything else leave the run alone; its patch is rebased when it ends.
pub(super) fn touches_run(before: &Document, after: &Document, run: &RunView) -> bool {
    let own =
        |id: &str| run.staged.iter().any(|e| e.id == id) || run.removed.iter().any(|r| r == id);
    before
        .elements
        .iter()
        .any(|old| own(&old.id) && after.elements.iter().find(|e| e.id == old.id) != Some(old))
}
