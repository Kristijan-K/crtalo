//! AI requests and chats in this window: the panel, the events they send, and the connection
//! settings. A request or chat is a job, with its own claim on part of the drawing; the jobs
//! themselves are in jobs.rs.
use super::jobs::{Job, JobHolder, JobState};
use super::{AppState, Modal, SPINNER_FRAME};
use crate::ai::{self, Client, Event, Scope};
use crate::canvas_api::live::{LiveBridge, LiveEvent, LiveScene};
use crate::claims::{Area, Holder};
use crate::persistence::Event as SaveEvent;
use crate::scene::{Document, Element, Patch, Stage};
use rune::{TextEdit, Tx};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// What the AI panel shows and remembers while it is open.
#[derive(Default)]
pub struct AiPanel {
    pub open: bool,
    /// The session and mode of the last request, for a follow-up.
    pub last: Option<(String, ai::Mode)>,
    /// The follow-up field under a finished request.
    pub follow_up: TextEdit,
    /// The model for this ask only. Empty means the server/agent default.
    /// Reset to the saved default every time the panel opens.
    pub ask_model: String,
    /// Whether the Ask panel's inline model picker is expanded.
    pub ask_picker_open: bool,
    /// The filter typed into the Ask panel's model picker.
    pub ask_search: TextEdit,
    /// The style chosen for this ask, by slug. A new ask starts with the default style the person chose.
    pub ask_style: Option<String>,
    /// Whether the Style picker is expanded.
    pub style_picker_open: bool,
    /// The styles to offer (Default is added by the view). Read when the prompt opens.
    pub styles: Vec<crate::styles::StyleInfo>,
}

/// What one job has shown so far: its stage, the strokes it has staged, and what it looked at.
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
    /// The claim the job held; released when the result lands.
    pub claim: u64,
    pub scope: Scope,
    /// The frozen document the run was built from.
    pub base: Document,
    pub patch: Patch,
}

impl AppState {
    /// The saved default model for the agent the AI panel runs.
    pub fn effective_model(&self) -> String {
        if self.settings.agent == crate::agents::Agent::OpenCode {
            self.settings.model.clone()
        } else {
            self.settings.agent_model.clone()
        }
    }

    /// Opens the AI panel with the prompt focused. The mode is guessed from the prompt text.
    /// A new ask starts from the saved default; the picker changes the model for this ask only.
    pub fn show_prompt(&mut self) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        self.ai_panel.open = true;
        self.ai_panel.ask_model = self.effective_model();
        self.ai_panel.ask_picker_open = false;
        self.ai_panel.ask_search = TextEdit::new("");
        self.ai_panel.ask_style = Some(crate::styles::default_slug());
        self.ai_panel.style_picker_open = false;
        self.ai_panel.styles = crate::styles::list();
        self.prompt.focused = true;
        // Populate the picker list without clearing a cached one: a headless render and
        // the tests never probe the network.
        if !self.snapshot_only && self.models.is_empty() {
            self.refresh_models_for_ask();
        }
    }

    /// Request text the AI would receive for the current marking, without submitting it.
    #[cfg(test)]
    pub(crate) fn request_for_test(&self, mode: ai::Mode, text: String) -> ai::Request {
        self.request_for_area(&self.area_for_ai(), mode, text)
    }

    pub fn close_ai_panel(&mut self) {
        self.ai_panel.open = false;
        self.ai_panel.ask_picker_open = false;
        self.ai_panel.style_picker_open = false;
        self.ai_panel.ask_search = TextEdit::new("");
        self.prompt.focused = false;
    }

    /// Expand or collapse the Ask panel's model picker, clearing its filter as it opens.
    pub fn toggle_ask_picker(&mut self) {
        self.ai_panel.ask_picker_open = !self.ai_panel.ask_picker_open;
        self.ai_panel.ask_search = TextEdit::new("");
        if self.ai_panel.ask_picker_open {
            self.ai_panel.ask_search.focused = true;
            if !self.snapshot_only && self.models.is_empty() {
                self.refresh_models_for_ask();
            }
        }
    }

    /// Pick a model for this ask only, keeping a variant the new model also offers.
    /// Never touches the saved settings. Keeps the picker open when the new model
    /// offers reasoning variants, so they can be picked next; otherwise closes it.
    pub fn pick_ask_model(&mut self, id: &str) {
        let base = id.split('#').next().unwrap_or(id);
        let previous = self
            .ai_panel
            .ask_model
            .split_once('#')
            .map(|(_, variant)| variant.to_owned());
        let variants = self
            .models
            .iter()
            .find(|m| m.id == base)
            .map(|m| m.variants.clone())
            .unwrap_or_default();
        let keep = previous.filter(|v| variants.iter().any(|x| x == v));
        self.ai_panel.ask_model = match keep {
            Some(variant) => format!("{base}#{variant}"),
            None => base.to_owned(),
        };
        if variants.is_empty() {
            self.ai_panel.ask_picker_open = false;
            self.ai_panel.ask_search = TextEdit::new("");
        }
    }

    /// Use the server/agent default for this ask only.
    pub fn pick_ask_default(&mut self) {
        self.ai_panel.ask_model = String::new();
        self.ai_panel.ask_picker_open = false;
        self.ai_panel.ask_search = TextEdit::new("");
    }

    /// Pick a reasoning variant of this ask's model; None restores its default.
    pub fn pick_ask_variant(&mut self, variant: Option<&str>) {
        let base = self
            .ai_panel
            .ask_model
            .split('#')
            .next()
            .unwrap_or("")
            .to_owned();
        if base.is_empty() {
            return;
        }
        self.ai_panel.ask_model = match variant {
            Some(v) if !v.is_empty() => format!("{base}#{v}"),
            _ => base,
        };
    }

    /// Refresh the shared model list for the agent the AI panel runs (not the
    /// Settings editor's in-progress choice). Used by the Ask panel so opening
    /// it never depends on Settings having been opened first.
    pub fn refresh_models_for_ask(&mut self) {
        let mut settings = self.settings.clone();
        settings.server = self.settings.server.clone();
        settings.agent = self.settings.agent;
        self.model_message = if self.models.is_empty() {
            "Loading models…".into()
        } else {
            self.model_message.clone()
        };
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

    /// Switches drawing from OpenCode chats in this window on or off. Off by default, not saved.
    pub fn toggle_live(&mut self) {
        let on = self.live.is_some();
        self.set_live(!on, LiveBridge::new);
    }

    /// Turns the switch on with the given bridge, or off (dropping any chat's drawing in view).
    pub(crate) fn set_live(&mut self, on: bool, make: impl FnOnce(ai::SharedWake) -> LiveBridge) {
        if !on {
            self.live = None;
            while let Some(index) = self
                .jobs
                .iter()
                .position(|j| j.holder == JobHolder::Chat && j.working())
            {
                self.remove_job(index);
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

    /// Answers the bridge's requests and shows a chat's drawing as a job.
    pub(crate) fn handle_live(&mut self, event: LiveEvent) {
        match event {
            LiveEvent::Open {
                draft_id,
                client,
                scope,
                // Overlapping work refuses the chat; it may ask again for a free region.
                wait: _,
                reply,
            } => {
                let answer = self.open_chat(draft_id, client, scope.as_ref());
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
                let working = self.jobs.iter().position(|j| {
                    j.holder == JobHolder::Chat
                        && j.working()
                        && j.session.as_deref() == Some(draft_id.as_str())
                });
                if let Some(index) = working {
                    self.remove_job(index);
                    self.status = reason;
                }
            }
        }
    }

    /// A chat asks to draw. It takes a claim on the marked region, or the whole drawing, and is
    /// refused while another job's claim overlaps that.
    fn open_chat(
        &mut self,
        draft_id: String,
        client: String,
        scope: Option<&crate::canvas_api::live::ChatScope>,
    ) -> Result<LiveScene, String> {
        if self.live.is_none() {
            return Err("Drawing from chats is off in this window.".to_owned());
        }
        let base = self.store.document.clone();
        // The scope the chat asked for, else the region the person marked, else the whole drawing.
        let area = match scope {
            Some(scope) => crate::canvas_api::live::chat_area(&base, scope)?,
            None => match self.region_for_ai() {
                Some(rect) => Area::Region(rect),
                None => Area::Whole,
            },
        };
        // The chat is labelled by the agent that asked (e.g. "Claude Code chat"); see agents.rs.
        let label = client.clone();
        let claim = match self.claims.request(
            &base,
            Holder::Chat {
                draft: draft_id.clone(),
                client,
            },
            area.clone(),
            &label,
            false,
        ) {
            Ok(claim) => claim,
            Err(busy) => {
                let labels: Vec<String> = busy
                    .blocking
                    .iter()
                    .filter_map(|id| self.claims.get(*id))
                    .map(|c| c.label.clone())
                    .collect();
                return Err(format!(
                    "This window is busy where you asked to draw: {}. Ask for a region that is free, or wait.",
                    labels.join(", ")
                ));
            }
        };
        let mut job = Job::new(claim, JobHolder::Chat, ai::Mode::Draw, String::new(), area);
        job.label = label.clone();
        job.session = Some(draft_id);
        job.base = Some(base.clone());
        job.state = JobState::Running;
        job.started = Some(Instant::now());
        job.progress = "Drawing…".into();
        self.jobs.push(job);
        self.ai_panel.open = true;
        self.status = format!("{label} is drawing");
        self.error = None;
        Ok(LiveScene {
            document: base,
            revision: self.store.revision,
            selection: self.selected.clone(),
            pointer: self.cursor_world(),
            window: self.canvas_size,
            dark: self.dark.get(),
            assets: Some(self.assets.folder().to_path_buf()),
            claim: self.claims.get(claim).map(claim_info),
            other_claims: self
                .claims
                .iter()
                .filter(|c| c.id != claim)
                .map(claim_info)
                .collect(),
        })
    }

    /// Why a patch that changes the component library may not commit under
    /// `claim`: the window's own record of that claim (the claims registry
    /// and the job's retained area) must be a whole-drawing claim. The scope
    /// a commit carries is the caller's word for what it may touch; for a
    /// drawing-global change the window checks its own claim instead, so a
    /// scoped job can never widen itself into the library. A patch that
    /// changes no library is never refused here.
    pub(super) fn library_claim_refusal(
        &self,
        claim: u64,
        patch: &Patch,
        base: &crate::scene::Document,
    ) -> Option<String> {
        if !patch.library_differs_from(base) {
            return None;
        }
        let registered_whole = self.claims.get(claim).is_some_and(|c| c.area.is_whole());
        let job_whole = self
            .jobs
            .iter()
            .find(|j| j.claim == claim)
            .is_some_and(|j| j.area.is_whole());
        if registered_whole && job_whole {
            None
        } else {
            patch.library_claim_refusal(base, false)
        }
    }

    /// Applies a chat's whole drawing as one undo step, rebased onto the canvas as it is now.
    pub(super) fn commit_live(
        &mut self,
        draft_id: &str,
        patch: &Patch,
        scope: &Scope,
        images: &[PathBuf],
    ) -> Result<u64, String> {
        let gone = || "This drawing is no longer current.".to_owned();
        if self.live.is_none() {
            return Err(gone());
        }
        let Some(index) = self.jobs.iter().position(|j| {
            j.holder == JobHolder::Chat && j.running() && j.session.as_deref() == Some(draft_id)
        }) else {
            return Err(gone());
        };
        if self.gesture.is_some() {
            return Err("The canvas is being edited; try again in a moment.".to_owned());
        }
        let Some(base) = self.jobs[index].base.clone() else {
            return Err(gone());
        };
        let claim = self.jobs[index].claim;
        // A library-changing drawing commits only under the whole-drawing
        // claim this window granted the chat, whatever scope the commit
        // carries; the claim is checked before anything is installed.
        if let Some(message) = self.library_claim_refusal(claim, patch, &base) {
            return Err(message);
        }
        // A workspace lease granted after this chat began holds part of what it would draw.
        if let Some(message) = self.lease_refusal(patch) {
            return Err(message);
        }
        ai::install_assets(images, &self.assets)?;
        let changed = scope.commit_rebased(&mut self.store, &base, patch)?;
        if changed {
            self.selected.clear();
            self.queue_save();
        }
        self.end_job(
            claim,
            JobState::Done {
                at: Instant::now(),
                changed,
            },
        );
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

    /// Moves the spinner on while a job runs. Returns whether the frame changed.
    pub(super) fn advance_spinner(&mut self, now: Instant) -> bool {
        let Some(started) = self
            .jobs
            .iter()
            .filter(|j| j.running())
            .filter_map(|j| j.started)
            .min()
        else {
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

    pub fn apply_settings(&mut self) {
        if self.working_jobs() > 0 {
            self.error = Some(
                "Wait for the AI request to finish or cancel it before changing settings.".into(),
            );
            return;
        }
        let agent = self.settings_agent;
        let model = self.settings_model.text.trim().to_owned();
        let server = self.settings_server.text.trim().to_owned();
        if agent == crate::agents::Agent::OpenCode {
            let mut probe = self.settings.clone();
            probe.model = model.clone();
            if let Err(e) = probe.model_ref() {
                self.error = Some(e);
                return;
            }
        }
        let voice = self
            .voice_ui
            .is_open()
            .then(|| self.voice_ui.settings_from_edits());
        let apply_fields = |s: &mut ai::Settings| {
            s.agent = agent;
            if agent == crate::agents::Agent::OpenCode {
                s.model = model.clone();
                s.server = server.clone();
            } else {
                // The other agents take their own model name; OpenCode's server and model are kept.
                s.agent_model = model.clone();
            }
            if let Some(ref voice) = voice {
                s.voice = Box::new(voice.clone());
            }
        };
        let saved = if self.snapshot_only || self.canvas_only {
            let mut next = self.settings.clone();
            apply_fields(&mut next);
            Ok(next)
        } else {
            ai::Settings::update(apply_fields)
        };
        match saved {
            Ok(next) => {
                self.settings = next.clone();
                self.voice_ui.close();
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
                self.doc_import
                    .backend
                    .refresh_ai(self.settings.clone(), self.client.clone());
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
        self.settings_agent = self.settings.agent;
        self.settings_model = TextEdit::new(self.stored_model(self.settings_agent));
        self.settings_server = TextEdit::new(self.settings.server.clone());
        self.voice_ui.open_from(&self.settings.voice);
        self.model_picker_open = false;
        self.model_search = TextEdit::new("");
        // New themes installed since the window started are listed when Settings opens.
        self.themes.reload();
        self.modal = Modal::Settings;
        // Which agents are on PATH is read here, so the Settings view does not look it up each frame.
        self.setup.refresh_agents();
        // A headless render and the tests never probe the network or ask for models.
        if !self.snapshot_only {
            self.refresh_models();
        }
    }

    pub fn refresh_models(&mut self) {
        let mut settings = self.settings.clone();
        settings.server = self.settings_server.text.trim().to_owned();
        // The list shown is for the agent chosen in the guide, which may not be saved yet.
        settings.agent = self.settings_agent;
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
        self.voice_ui.close();
    }

    /// Pick a model in the setup guide, keeping a variant the new model also offers.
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
        self.model_search = TextEdit::new("");
    }

    /// Pick whatever custom model string was typed into the model picker search box.
    pub fn pick_custom_model(&mut self) {
        let custom = self.model_search.text.trim().to_owned();
        if custom.is_empty() {
            return;
        }
        self.settings_model = TextEdit::new(custom);
        self.model_picker_open = false;
        self.model_search = TextEdit::new("");
    }

    /// Use the server or agent's default model instead of a specific one.
    pub fn pick_server_default(&mut self) {
        self.settings_model = TextEdit::new("");
        self.model_picker_open = false;
        self.model_search = TextEdit::new("");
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

    /// Expand or collapse the setup guide's model picker, clearing its filter as it opens.
    pub fn toggle_model_picker(&mut self) {
        self.model_picker_open = !self.model_picker_open;
        self.model_search = TextEdit::new("");
        if self.model_picker_open {
            self.model_search.focused = true;
            self.settings_server.focused = false;
        }
    }

    pub fn poll(&mut self, tx: &mut Tx) -> bool {
        let mut changed = false;
        // Finished Automation runs land here (proposal preview, console, failure).
        if self.poll_automation() {
            changed = true;
        }
        // The style board's compile lands here, and the board cache follows the window's file.
        if self.poll_style_board() {
            changed = true;
        }
        if self.poll_voice_ui() {
            changed = true;
        }
        // The template board bar follows the active tab's file and refreshes after a save.
        if self.poll_template_board() {
            changed = true;
        }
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
                    if (matches!(self.modal, Modal::Settings | Modal::Setup)
                        || self.ai_panel.open)
                        && (server == self.settings_server.text.trim()
                            || server == self.settings.server) =>
                {
                    match result {
                        Ok((default, models)) => {
                            let default_label = if default.id.is_empty() {
                                default.name.as_str()
                            } else {
                                default.id.as_str()
                            };
                            self.model_message = if default.tools {
                                format!(
                                    "Default: {default_label} ({})",
                                    if default.vision {
                                        "vision"
                                    } else {
                                        "text only"
                                    }
                                )
                            } else {
                                format!(
                                    "Default {default_label} has no tools; select a model below.",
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
                } => {
                    if session_id == super::export::EXPORT_PROGRESS_SESSION {
                        self.status = message;
                    } else if let Some(index) = self.running_index(&session_id) {
                        self.jobs[index].progress = message;
                    }
                }
                // The patch is the job's whole drawing so far; it is shown from the next rebuild.
                Event::Preview { session_id, patch } => {
                    if let Some(index) = self.running_index(&session_id) {
                        self.jobs[index].preview_patch = Some(patch);
                        self.preview_revision = None;
                        if self.gesture.is_none() {
                            self.rebuild_preview();
                        }
                    }
                }
                Event::Strokes {
                    session_id,
                    elements,
                    removed_ids,
                    stage,
                } => {
                    if let Some(index) = self.running_index(&session_id) {
                        self.stage_strokes(index, elements, removed_ids, stage);
                    }
                }
                Event::Stage { session_id, stage } => {
                    if let Some(index) = self.running_index(&session_id) {
                        self.jobs[index].run.stage = Some(stage);
                    }
                }
                Event::Look { session_id, world } => {
                    if let Some(index) = self.running_index(&session_id) {
                        self.jobs[index].run.looked = Some(world);
                    }
                }
                Event::Assets { session_id, files } => {
                    if let Some(index) = self.running_index(&session_id)
                        && let Err(e) = ai::install_assets(&files, &self.assets)
                    {
                        let claim = self.jobs[index].claim;
                        self.stop_job(claim);
                        self.error = Some(format!("AI image was not applied: {e}"));
                    }
                }
                // A chat's drawing is committed through LiveEvent::Commit, not here.
                Event::Finished { session_id, patch } => {
                    if let Some(index) = self.running_index(&session_id)
                        && self.jobs[index].holder == JobHolder::Run
                    {
                        // An AI merge job's result is delivered to its box, not committed (see merge.rs).
                        let claim = self.jobs[index].claim;
                        if self.merge_owns_claim(claim) {
                            self.merge_finish_ai(claim, patch);
                        } else {
                            self.finish_job(index, patch);
                        }
                    }
                }
                Event::Failed {
                    session_id,
                    message,
                } => {
                    if let Some(index) = self.running_index(&session_id) {
                        self.fail_job(index, message);
                    }
                }
                Event::Exported(Ok(path), note) => {
                    self.status = match note {
                        Some(note) => format!("Exported {}. {note}", path.display()),
                        None => format!("Exported {}", path.display()),
                    };
                }
                Event::Exported(Err(e), _) => self.error = Some(e),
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
                        self.saved_revision = revision;
                        self.saving = false;
                        if self.working_jobs() == 0 {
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
                        // The file now keeps the view it was reloaded with; the window keeps its own.
                        self.file_viewport = document.viewport.clone();
                        let mut next = document;
                        next.viewport = self.store.document.viewport.clone();
                        self.commit_without_save(next);
                        if let Some(super::collab::CollabRole::Host(host)) = &self.collab.role {
                            host.submit_external_reload(self.store.document.clone());
                        }
                        if let Some(p) = &self.persistence {
                            p.accept_external(self.store.revision);
                            self.saved_revision = self.store.revision;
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
        if self.expire_settled_jobs(Instant::now()) {
            changed = true;
        }
        if self.working_jobs() > 0 && self.advance_spinner(Instant::now()) {
            changed = true;
        }
        if self.poll_setup() {
            changed = true;
        }
        if self.poll_agent_connect() {
            changed = true;
        }
        if !self.snapshot_only {
            tx.wake_after(Duration::from_millis(120));
        }
        changed
    }
}

/// A claim as a chat is told about it. Rects go out as x, y, width, height.
fn claim_info(claim: &crate::claims::Claim) -> crate::canvas_api::live::ClaimInfo {
    crate::canvas_api::live::ClaimInfo {
        holder: match &claim.holder {
            Holder::Chat { client, .. } => client.clone(),
            Holder::Run { .. } => "AI run".to_owned(),
            Holder::Headless { .. } => "AI chat".to_owned(),
            Holder::RemoteAi {
                peer_name,
                merge: false,
                ..
            } => format!("{peer_name}'s AI"),
            Holder::RemoteAi { peer_name, .. } => format!("{peer_name}'s merge"),
            Holder::Merge { name } => format!("{name} merge"),
        },
        label: claim.label.clone(),
        rect: claim.area.rect().map(|[l, t, r, b]| [l, t, r - l, b - t]),
    }
}
