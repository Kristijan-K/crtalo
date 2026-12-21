//! The optional AI and chat setup guide. Window-local: it never edits a drawing.
//!
//! Opening, checking and closing the guide change no settings and start nothing. The only writes
//! and the only process start happen after the person presses the explicit confirmation buttons;
//! that work runs off the UI thread and reports back through a channel.
use super::{AppState, Modal};
use crate::agents::Agent;
use crate::service_manager::SystemRunner;
use crate::setup_assistant::{
    self, AuthenticatedProbeConsent, Check, CheckId, Environment, InspectionConfig, LiveMode,
    Report, RunningService, ServiceReachability, ServiceStartOptions, SetupPaths, SetupPreview,
    StartConsent, UserConsent, find_program,
};
use crate::{ai, connect, paths};
use rune::{TextEdit, Tx};
use std::sync::mpsc::{self, Receiver};

/// The last page of the guide, shared with the view.
pub const LAST_STEP: usize = 1;

enum Event {
    Report(Box<Report>),
    Started(Box<Result<RunningService, String>>),
}

/// The result of one agent's connect command, run off the UI thread.
pub struct AgentEvent {
    agent: Agent,
    result: Result<String, String>,
}

/// What the setup guide knows between frames. None of it is saved with the drawing.
#[derive(Default)]
pub struct SetupGuide {
    pub step: usize,
    report: Option<Report>,
    checking: bool,
    /// A message for the page the person is on: a refusal, a result or an error.
    message: Option<String>,
    /// The start review is open; nothing has been created or started yet.
    pub start_confirmation: bool,
    starting: bool,
    /// The verify review is open; no token has been sent yet.
    pub verify_confirmation: bool,
    verifying: bool,
    /// The raw manual steps and JSON config are open on the chat page.
    pub show_manual: bool,
    service: Option<RunningService>,
    events: Option<Receiver<Event>>,
    /// The agents on PATH that Settings can connect. Refreshed when Settings opens; OpenCode is
    /// connected from its own part of the section, so it is not listed here.
    pub agents: Vec<Agent>,
    /// The agent whose connect command is running, if one is.
    pub agent_busy: Option<Agent>,
    /// The result of the last connect, for the person to read.
    pub agent_message: Option<String>,
    agent_events: Option<Receiver<AgentEvent>>,
}

impl SetupGuide {
    /// Lists the agents on PATH that have a connect command. Only PATH is read; no agent runs.
    pub fn refresh_agents(&mut self) {
        let path = std::env::var_os("PATH");
        self.agents = Agent::ALL
            .into_iter()
            .filter(|agent| *agent != Agent::OpenCode)
            .filter(|agent| find_program(path.as_deref(), agent.program()).is_some())
            .collect();
    }

    /// Begin a fresh visit. A service this window started stays tracked.
    pub fn reset_for_visit(&mut self) {
        self.step = 0;
        self.report = None;
        self.checking = false;
        self.message = None;
        self.start_confirmation = false;
        self.starting = false;
        self.verify_confirmation = false;
        self.verifying = false;
        self.show_manual = false;
        self.events = None;
    }

    #[cfg(test)]
    pub fn checking(&self) -> bool {
        self.checking
    }

    pub fn starting(&self) -> bool {
        self.starting
    }

    pub fn verifying(&self) -> bool {
        self.verifying
    }

    pub fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }

    #[cfg(test)]
    pub fn report(&self) -> Option<&Report> {
        self.report.as_ref()
    }

    /// Whether this window already started the local service.
    pub fn service_started(&self) -> bool {
        self.service.is_some()
    }

    /// One line on the OpenCode installation. Empty until a check has run.
    pub fn opencode_status(&self) -> String {
        let Some(report) = &self.report else {
            return if self.checking {
                "Checking the local setup…".into()
            } else {
                String::new()
            };
        };
        check(report, CheckId::OpenCodeCli)
            .map(|check| check.summary.clone())
            .unwrap_or_default()
    }

    /// One line on the local MCP service and what the last check actually proved.
    pub fn mcp_status(&self) -> String {
        if let Some(service) = &self.service {
            return format!(
                "Local service running on 127.0.0.1:{} (pid {}).",
                service.port(),
                service.pid()
            );
        }
        let Some(report) = &self.report else {
            return if self.checking {
                "Checking the local setup…".into()
            } else {
                String::new()
            };
        };
        let port = report
            .preview
            .as_ref()
            .map(|preview| preview.external_port)
            .unwrap_or(setup_assistant::DEFAULT_EXTERNAL_PORT);
        match &report.service_probe {
            Some(ServiceReachability::Authenticated { server_name }) => {
                format!("Connected to {server_name} on 127.0.0.1:{port}.")
            }
            Some(ServiceReachability::TokenRejected) => {
                format!("127.0.0.1:{port} rejected the token in your token file.")
            }
            Some(ServiceReachability::AuthenticationUnverified { .. }) => {
                format!("A service is listening on 127.0.0.1:{port} (identity unverified).")
            }
            Some(ServiceReachability::NotListening) => {
                format!("Local service is not running on 127.0.0.1:{port}.")
            }
            Some(ServiceReachability::PortOccupiedUnverified { .. }) => {
                format!("127.0.0.1:{port} is used by another program.")
            }
            Some(ServiceReachability::Failed { reason }) => {
                format!("The connection check did not finish: {reason}")
            }
            None => check(report, CheckId::ExternalService)
                .map(|check| check.summary.clone())
                .unwrap_or_default(),
        }
    }

    /// Whether the window can offer the consented check that sends the token.
    pub fn can_verify(&self) -> bool {
        let Some(report) = &self.report else {
            return false;
        };
        !report.probe_authenticated
            && matches!(
                report.service_probe,
                Some(
                    ServiceReachability::AuthenticationUnverified { .. }
                        | ServiceReachability::TokenRejected
                        | ServiceReachability::PortOccupiedUnverified { .. }
                )
            )
    }

    /// The warning shown before the token is sent to the loopback listener.
    pub fn verify_warning(&self) -> String {
        if self.paths().is_none() {
            return String::new();
        }
        let port = self
            .report
            .as_ref()
            .and_then(|report| report.preview.as_ref())
            .map(|preview| preview.external_port)
            .unwrap_or(setup_assistant::DEFAULT_EXTERNAL_PORT);
        format!("Send your local token to 127.0.0.1:{port} to verify it is Crtalo?")
    }

    fn paths(&self) -> Option<&SetupPaths> {
        self.report.as_ref()?.paths.as_ref()
    }

    /// The manual setup steps, numbered, with their commands.
    pub fn instructions(&self) -> String {
        let Some(preview) = self.preview() else {
            return String::new();
        };
        let mut text = String::new();
        for (index, step) in preview.steps.iter().enumerate() {
            text.push_str(&format!("{}. {} — {}\n", index + 1, step.title, step.body));
            if let Some(command) = &step.command {
                text.push_str(&format!("   {command}\n"));
            }
        }
        for note in &preview.notes {
            text.push_str(&format!("• {note}\n"));
        }
        text
    }

    /// The fragment to merge into the chat client's configuration. Never a token value.
    pub fn preview(&self) -> Option<&SetupPreview> {
        self.report.as_ref()?.preview.as_ref()
    }

    pub fn fragment(&self) -> String {
        self.preview()
            .map(|preview| preview.fragment.clone())
            .unwrap_or_default()
    }

    /// What the explicit start button will do, in plain words.
    pub fn start_info(&self) -> String {
        if self.paths().is_none() {
            return String::new();
        }
        let port = self
            .preview()
            .map(|preview| preview.external_port)
            .unwrap_or(setup_assistant::DEFAULT_EXTERNAL_PORT);
        format!(
            "Creates an owner-only token file (0600, reused if present) and starts the local MCP service on 127.0.0.1:{port}. Does not edit OpenCode config."
        )
    }

    /// The whole setup as clipboard text: instructions, the fragment and the notes.
    /// It refers to the token file and never contains the token itself.
    pub fn copy_text(&self) -> Option<String> {
        let preview = self.preview()?;
        let mut text =
            String::from("Crtalo: connect a chat app to the local headless MCP service.\n\n");
        text.push_str(&self.instructions());
        text.push_str("\nMerge this into the OpenCode V2 configuration under mcp.servers:\n");
        text.push_str(&preview.fragment);
        text.push('\n');
        Some(text)
    }

    fn apply(&mut self, report: Report) {
        self.report = Some(report);
        self.message = None;
    }
}

fn check(report: &Report, id: CheckId) -> Option<&Check> {
    report.checks.iter().find(|check| check.id == id)
}

/// The agents whose program is on PATH right now. The guide marks them; it never runs them.
fn agents_on_path() -> Vec<crate::agents::Agent> {
    let path = std::env::var_os("PATH");
    crate::agents::Agent::ALL
        .into_iter()
        .filter(|agent| setup_assistant::find_program(path.as_deref(), agent.program()).is_some())
        .collect()
}

impl AppState {
    /// Open the optional guide from Help, Settings, or the idle canvas.
    pub fn open_setup_guide(&mut self) {
        if self.gesture.is_some()
            || !matches!(self.modal, Modal::None | Modal::Help | Modal::Settings)
        {
            return;
        }
        self.setup.reset_for_visit();
        self.settings_agent = self.settings.agent;
        self.settings_model = TextEdit::new(self.stored_model(self.settings_agent));
        self.settings_server = TextEdit::new(self.settings.server.clone());
        self.model_picker_open = false;
        self.model_search = TextEdit::new("");
        self.setup_agents_found = agents_on_path();
        self.modal = Modal::Setup;
        // A headless render and the tests never probe the network or ask for models.
        if !self.snapshot_only {
            self.refresh_models();
            self.setup_check_connection();
        }
    }

    pub fn close_setup_guide(&mut self) {
        if self.modal != Modal::Setup {
            return;
        }
        self.setup.start_confirmation = false;
        self.setup.verify_confirmation = false;
        self.settings_model.focused = false;
        self.settings_server.focused = false;
        self.model_picker_open = false;
        self.model_search = TextEdit::new("");
        // An agent chosen but not saved is dropped with the rest of the unsaved guide.
        self.settings_agent = self.settings.agent;
        self.modal = Modal::None;
    }

    fn setup_ai_dirty(&self) -> bool {
        let model = self.settings_model.text.trim();
        let server = self.settings_server.text.trim();
        self.settings_agent != self.settings.agent
            || model != self.stored_model(self.settings_agent)
            || (self.settings_agent == Agent::OpenCode && server != self.settings.server)
    }

    /// Persists only the AI fields edited in the setup guide (agent, model, server).
    /// Leaves voice settings and `Modal::Setup` untouched.
    fn persist_setup_ai_settings(&mut self) -> Result<(), String> {
        if self.working_jobs() > 0 {
            return Err(
                "Wait for the AI request to finish or cancel it before changing settings.".into(),
            );
        }
        let agent = self.settings_agent;
        let model = self.settings_model.text.trim().to_owned();
        let server = self.settings_server.text.trim().to_owned();
        if agent == Agent::OpenCode {
            let mut probe = self.settings.clone();
            probe.model = model.clone();
            probe.model_ref()?;
        }
        let apply_fields = |s: &mut ai::Settings| {
            s.agent = agent;
            if agent == Agent::OpenCode {
                s.model = model.clone();
                s.server = server.clone();
            } else {
                s.agent_model = model.clone();
            }
        };
        let next = if self.snapshot_only || self.canvas_only {
            let mut next = self.settings.clone();
            apply_fields(&mut next);
            next
        } else {
            ai::Settings::update(apply_fields).map_err(|e| format!("Settings: {e}"))?
        };
        self.settings = next.clone();
        if let Some(client) = &mut self.client {
            client.settings = next;
        } else if !(self.snapshot_only || self.canvas_only) {
            match ai::Client::start(next) {
                Ok(client) => self.client = Some(client),
                Err(e) => {
                    self.doc_import
                        .backend
                        .refresh_ai(self.settings.clone(), self.client.clone());
                    return Err(e);
                }
            }
        }
        self.doc_import
            .backend
            .refresh_ai(self.settings.clone(), self.client.clone());
        Ok(())
    }

    pub fn setup_next_page(&mut self) {
        self.model_picker_open = false;
        self.model_search.focused = false;
        if self.setup.step == 0 && self.setup_ai_dirty() {
            if let Err(error) = self.persist_setup_ai_settings() {
                self.setup.message = Some(error);
                return;
            }
            self.setup.message = Some("Model and server saved.".into());
        }
        self.setup.step = (self.setup.step + 1).min(LAST_STEP);
    }

    pub fn setup_previous_page(&mut self) {
        self.setup.step = self.setup.step.saturating_sub(1);
    }

    pub fn setup_skip(&mut self) {
        self.close_setup_guide();
    }

    /// Show or hide the raw manual steps and JSON config on the chat page.
    pub fn setup_toggle_manual(&mut self) {
        self.setup.show_manual = !self.setup.show_manual;
    }

    pub fn setup_refresh_models(&mut self) {
        self.refresh_models();
    }

    /// Save the model and server but keep the guide open, reporting the result on its page.
    pub fn setup_save_settings(&mut self) {
        self.model_picker_open = false;
        self.model_search = TextEdit::new("");
        match self.persist_setup_ai_settings() {
            Ok(()) => self.setup.message = Some("Model and server saved.".into()),
            Err(error) => self.setup.message = Some(error),
        }
    }

    pub fn setup_default_model(&mut self) {
        self.pick_server_default();
    }

    /// Moves the choice to the next agent. The model field then shows that agent's saved model,
    /// so one agent's model is never offered to another.
    pub fn setup_cycle_agent(&mut self) {
        let all = crate::agents::Agent::ALL;
        let at = all
            .iter()
            .position(|a| *a == self.settings_agent)
            .unwrap_or(0);
        self.settings_agent = all[(at + 1) % all.len()];
        self.settings_model = TextEdit::new(self.stored_model(self.settings_agent));
        self.model_picker_open = false;
        self.model_search = TextEdit::new("");
        self.models.clear();
        self.default_model = None;
        // A headless render and the tests never probe the network or ask for models.
        if !self.snapshot_only {
            self.refresh_models();
        }
    }

    /// The model the saved settings hold for `agent`: OpenCode's `model`, or the `agent_model` of
    /// the agent the settings already run. Empty for another agent.
    pub fn stored_model(&self, agent: crate::agents::Agent) -> String {
        if agent == crate::agents::Agent::OpenCode {
            self.settings.model.clone()
        } else if self.settings.agent == agent {
            self.settings.agent_model.clone()
        } else {
            String::new()
        }
    }

    pub fn setup_toggle_model_picker(&mut self) {
        self.toggle_model_picker();
    }

    pub fn setup_pick_model(&mut self, id: &str) {
        self.pick_model(id);
    }

    pub fn setup_pick_custom_model(&mut self) {
        self.pick_custom_model();
    }

    pub fn setup_pick_variant(&mut self, variant: Option<&str>) {
        self.pick_variant(variant);
    }

    /// Read-only check. It never sends the bearer token to the loopback listener.
    pub fn setup_check_connection(&mut self) {
        if self.setup.checking || self.setup.verifying || self.setup.starting {
            return;
        }
        self.setup.checking = true;
        self.setup.message = None;
        let config = InspectionConfig {
            live: LiveMode::Endpoint,
            ..InspectionConfig::default()
        };
        self.spawn_setup_check(move || setup_assistant::inspect(&Environment::current(), &config));
    }

    /// The explicitly approved check that sends the token to the local listener.
    pub fn setup_verify_connection(&mut self) {
        if self.setup.checking || self.setup.verifying || self.setup.starting {
            return;
        }
        self.setup.verify_confirmation = false;
        self.setup.verifying = true;
        self.setup.message = None;
        let config = InspectionConfig {
            live: LiveMode::Endpoint,
            ..InspectionConfig::default()
        };
        self.spawn_setup_check(move || {
            setup_assistant::inspect_authenticated(
                &Environment::current(),
                &config,
                AuthenticatedProbeConsent::after_explicit_approval(),
            )
        });
    }

    fn spawn_setup_check(&mut self, work: impl FnOnce() -> Report + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        self.setup.events = Some(rx);
        let waker = self.waker.clone();
        let spawned = std::thread::Builder::new()
            .name("crtalo-setup-check".into())
            .spawn(move || {
                let report = work();
                let _ = tx.send(Event::Report(Box::new(report)));
                ai::wake(&waker);
            });
        if let Err(error) = spawned {
            self.setup.checking = false;
            self.setup.verifying = false;
            self.setup.message = Some(format!("Cannot start the setup check: {error}"));
        }
    }

    pub fn setup_review_verify(&mut self) {
        self.setup.verify_confirmation = true;
    }

    pub fn setup_cancel_verify(&mut self) {
        self.setup.verify_confirmation = false;
    }

    /// Review what starting the local service will create and start. Nothing happens yet.
    pub fn setup_review_start(&mut self) {
        if self.setup.paths().is_none() {
            self.setup.message =
                Some("Check the setup first: the token and service paths are unknown.".into());
            return;
        }
        self.setup.start_confirmation = true;
    }

    pub fn setup_cancel_start(&mut self) {
        self.setup.start_confirmation = false;
    }

    /// The approved action: create or reuse a safe token, then start the local service.
    pub fn setup_confirm_start(&mut self) {
        if !self.setup.start_confirmation || self.setup.starting {
            return;
        }
        let Some(paths) = self.setup.paths().cloned() else {
            self.setup.start_confirmation = false;
            self.setup.message =
                Some("Check the setup first: the token and service paths are unknown.".into());
            return;
        };
        self.setup.start_confirmation = false;
        self.setup.starting = true;
        self.setup.message = None;
        let (tx, rx) = mpsc::channel();
        self.setup.events = Some(rx);
        let waker = self.waker.clone();
        let spawned = std::thread::Builder::new()
            .name("crtalo-setup-start".into())
            .spawn(move || {
                let result =
                    setup_assistant::create_token(&paths, UserConsent::after_explicit_approval())
                        .map_err(|error| error.to_string())
                        .and_then(|_| {
                            setup_assistant::start_service(
                                &paths,
                                &ServiceStartOptions::default(),
                                StartConsent::after_explicit_approval(),
                            )
                            .map_err(|error| error.to_string())
                        });
                let _ = tx.send(Event::Started(Box::new(result)));
                ai::wake(&waker);
            });
        if let Err(error) = spawned {
            self.setup.starting = false;
            self.setup.message = Some(format!("Cannot start the local service: {error}"));
        }
    }

    pub fn setup_copy_instructions(&mut self, tx: &mut Tx) {
        match self.setup.copy_text() {
            Some(text) => {
                tx.copy(text);
                self.setup.message = Some("Setup instructions copied.".into());
            }
            None => {
                self.setup.message =
                    Some("Check the setup first to prepare the instructions.".into());
            }
        }
    }

    /// Drain the off-thread check and start results. Called from the frame poll.
    pub(super) fn poll_setup(&mut self) -> bool {
        let mut events = Vec::new();
        if let Some(rx) = &self.setup.events {
            while let Ok(event) = rx.try_recv() {
                events.push(event);
            }
        }
        if events.is_empty() {
            return false;
        }
        self.setup.events = None;
        for event in events {
            self.setup.checking = false;
            self.setup.verifying = false;
            self.setup.starting = false;
            match event {
                Event::Report(report) => self.setup.apply(*report),
                Event::Started(result) => match *result {
                    Ok(service) => {
                        self.setup.message = Some("The local service is running.".into());
                        self.setup.service = Some(service);
                    }
                    Err(error) => self.setup.message = Some(error),
                },
            }
        }
        true
    }
}

impl AppState {
    /// The person pressed Connect for one agent. The press is the consent: the agent's own add
    /// command runs on a worker thread, and its result is shown when it finishes.
    pub fn connect_agent(&mut self, agent: Agent) {
        if self.setup.agent_busy.is_some() {
            return;
        }
        self.setup.agent_message = None;
        let (tx, rx) = mpsc::channel();
        self.setup.agent_events = Some(rx);
        self.setup.agent_busy = Some(agent);
        let launcher = paths::launcher_path();
        let waker = self.waker.clone();
        let spawned = std::thread::Builder::new()
            .name("crtalo-agent-connect".into())
            .spawn(move || {
                let result = connect::add(agent, &launcher, &SystemRunner);
                let _ = tx.send(AgentEvent { agent, result });
                ai::wake(&waker);
            });
        if let Err(error) = spawned {
            self.setup.agent_busy = None;
            self.setup.agent_message = Some(format!("Cannot start the connection: {error}"));
        }
    }

    /// Drain the finished connect command. Called from the frame poll.
    pub(super) fn poll_agent_connect(&mut self) -> bool {
        let Some(rx) = &self.setup.agent_events else {
            return false;
        };
        let event = match rx.try_recv() {
            Ok(event) => event,
            Err(mpsc::TryRecvError::Empty) => return false,
            // The worker ended without an answer (it panicked): do not leave the button busy.
            Err(mpsc::TryRecvError::Disconnected) => {
                self.setup.agent_events = None;
                self.setup.agent_busy = None;
                self.setup.agent_message = Some("The connection stopped unexpectedly.".into());
                return true;
            }
        };
        self.setup.agent_events = None;
        self.setup.agent_busy = None;
        self.setup.agent_message = Some(match event.result {
            Ok(message) => format!("{} {}", message, restart_hint(event.agent)),
            Err(message) => message,
        });
        true
    }
}

/// What to do after a connect: an agent that was already open reads its MCP list only when it starts.
fn restart_hint(agent: Agent) -> &'static str {
    match agent {
        Agent::Claude | Agent::Codex | Agent::Agy | Agent::Gemini => {
            "Start a new chat in it to use Crtalo."
        }
        Agent::OpenCode => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::state;

    #[test]
    fn a_finished_connect_clears_the_busy_mark_and_shows_its_result() {
        let mut s = state();
        let (tx, rx) = mpsc::channel();
        s.setup.agent_events = Some(rx);
        s.setup.agent_busy = Some(Agent::Claude);
        assert!(!s.poll_agent_connect(), "nothing has finished yet");
        tx.send(AgentEvent {
            agent: Agent::Claude,
            result: Ok("Connected Claude Code.".into()),
        })
        .unwrap();
        assert!(s.poll_agent_connect());
        assert_eq!(s.setup.agent_busy, None);
        let message = s.setup.agent_message.clone().unwrap();
        assert!(message.starts_with("Connected Claude Code."), "{message}");
        assert!(message.contains("Start a new chat"), "{message}");

        // A worker that ends without an answer must not leave the button busy.
        let (tx, rx) = mpsc::channel::<AgentEvent>();
        s.setup.agent_events = Some(rx);
        s.setup.agent_busy = Some(Agent::Codex);
        drop(tx);
        assert!(s.poll_agent_connect());
        assert_eq!(s.setup.agent_busy, None);
        assert_eq!(
            s.setup.agent_message.as_deref(),
            Some("The connection stopped unexpectedly.")
        );
    }

    fn report_with(probe: ServiceReachability) -> Report {
        Report {
            paths: None,
            path_error: None,
            checks: Vec::new(),
            token: None,
            config: None,
            service_probe: Some(probe),
            probe_authenticated: false,
            preview: None,
            preview_error: None,
        }
    }

    fn test_paths() -> SetupPaths {
        SetupPaths {
            config_home: "/home/t/.config".into(),
            data_home: "/home/t/.local/share".into(),
            opencode_config_dir: "/home/t/.config/opencode".into(),
            opencode_config_candidates: vec!["/home/t/.config/opencode/opencode.json".into()],
            token_path: "/home/t/.config/crtalo/token".into(),
            data_dir: "/home/t/.local/share/crtalo".into(),
            executable: "/usr/bin/crtalo".into(),
        }
    }

    #[test]
    fn opening_from_another_dialog_does_nothing_and_escape_closes() {
        let mut s = state();
        s.modal = Modal::Export;
        s.open_setup_guide();
        assert_eq!(s.modal, Modal::Export);

        s.modal = Modal::Help;
        s.open_setup_guide();
        assert_eq!(s.modal, Modal::Setup);
        s.close_setup_guide();
        assert_eq!(s.modal, Modal::None);
    }

    #[test]
    fn the_agent_choice_cycles_and_each_agent_keeps_its_own_model() {
        use crate::agents::Agent;
        let mut s = state();
        s.settings.model = "provider/model".into();
        s.settings.agent_model = "opus".into();
        s.open_setup_guide();
        assert_eq!(s.settings_agent, Agent::OpenCode);
        assert_eq!(s.settings_model.text, "provider/model");
        // The saved agent is OpenCode, so Claude's model is not offered yet.
        s.setup_cycle_agent();
        assert_eq!(s.settings_agent, Agent::Claude);
        assert_eq!(s.settings_model.text, "");
        s.settings_model = TextEdit::new("sonnet");
        s.setup_cycle_agent();
        s.setup_cycle_agent();
        s.setup_cycle_agent();
        s.setup_cycle_agent();
        assert_eq!(s.settings_agent, Agent::OpenCode, "five agents, then back");
        assert_eq!(s.settings_model.text, "provider/model");
        // Cancelling the guide drops the choice that was not saved.
        s.setup_cycle_agent();
        s.close_setup_guide();
        assert_eq!(s.settings_agent, Agent::OpenCode);
    }

    #[test]
    fn a_saved_agent_is_offered_with_its_own_model() {
        use crate::agents::Agent;
        let mut s = state();
        s.settings.agent = Agent::Codex;
        s.settings.agent_model = "gpt-5".into();
        s.settings.model = "provider/model".into();
        assert_eq!(s.stored_model(Agent::Codex), "gpt-5");
        assert_eq!(s.stored_model(Agent::Claude), "");
        assert_eq!(s.stored_model(Agent::OpenCode), "provider/model");
    }

    #[test]
    fn pages_clamp_at_both_ends() {
        let mut s = state();
        assert_eq!(LAST_STEP, 1, "the guide has two pages and no ready page");
        s.setup_previous_page();
        assert_eq!(s.setup.step, 0);
        for _ in 0..10 {
            s.setup_next_page();
        }
        assert_eq!(s.setup.step, LAST_STEP);
    }

    #[test]
    fn the_chat_status_is_one_short_line() {
        let mut s = state();
        for (probe, expected) in [
            (
                ServiceReachability::Authenticated {
                    server_name: "crtalo-headless".into(),
                },
                "Connected to crtalo-headless on 127.0.0.1:7332.",
            ),
            (
                ServiceReachability::TokenRejected,
                "127.0.0.1:7332 rejected the token in your token file.",
            ),
            (
                ServiceReachability::AuthenticationUnverified {
                    reason: "no token was sent".into(),
                },
                "A service is listening on 127.0.0.1:7332 (identity unverified).",
            ),
            (
                ServiceReachability::NotListening,
                "Local service is not running on 127.0.0.1:7332.",
            ),
            (
                ServiceReachability::PortOccupiedUnverified {
                    reason: "a web server answered".into(),
                },
                "127.0.0.1:7332 is used by another program.",
            ),
        ] {
            s.setup.report = Some(report_with(probe));
            assert_eq!(s.setup.mcp_status(), expected);
        }
    }

    #[test]
    fn the_consent_reviews_are_short_and_change_nothing() {
        let mut s = state();
        s.setup.report = Some(Report {
            paths: Some(test_paths()),
            ..report_with(ServiceReachability::NotListening)
        });
        let start = s.setup.start_info();
        assert_eq!(
            start,
            "Creates an owner-only token file (0600, reused if present) and starts the local MCP service on 127.0.0.1:7332. Does not edit OpenCode config."
        );
        assert!(!start.contains("--token-file"), "no wall of CLI flags");
        assert!(!start.contains("/usr/bin/crtalo"), "no raw paths");
        assert_eq!(
            s.setup.verify_warning(),
            "Send your local token to 127.0.0.1:7332 to verify it is Crtalo?"
        );
        assert!(!s.setup.starting(), "reviewing starts nothing");
        assert!(!s.setup.verifying(), "reviewing sends nothing");
    }

    #[test]
    fn the_manual_steps_start_hidden_and_the_toggle_flips_them() {
        let mut s = state();
        assert!(!s.setup.show_manual, "a visit opens on the short copy");
        s.setup_toggle_manual();
        assert!(s.setup.show_manual);
        s.setup_toggle_manual();
        assert!(!s.setup.show_manual);
        s.setup.show_manual = true;
        s.setup.reset_for_visit();
        assert!(!s.setup.show_manual, "a new visit starts collapsed again");
    }

    #[test]
    fn the_approved_start_needs_the_review_to_be_open_first() {
        let mut s = state();
        s.setup_confirm_start();
        assert!(!s.setup.starting(), "nothing starts without the review");

        s.setup_review_start();
        assert!(s.setup.message().is_some(), "a missing report is named");
        assert!(!s.setup.start_confirmation, "no review without paths");

        s.setup_confirm_start();
        assert!(!s.setup.starting());
    }

    #[test]
    fn copying_without_a_report_asks_for_a_check_and_writes_nothing() {
        let mut s = state();
        assert!(s.setup.copy_text().is_none());
        let mut tx = Tx::default();
        s.setup_copy_instructions(&mut tx);
        assert!(
            s.setup
                .message()
                .is_some_and(|message| message.contains("Check the setup")),
            "without a report it says what to do"
        );
    }

    #[test]
    fn a_headless_render_opens_the_guide_without_probing_anything() {
        let mut s = state();
        assert!(s.snapshot_only);
        s.open_setup_guide();
        assert_eq!(s.modal, Modal::Setup);
        assert!(!s.setup.checking(), "no check is started for a render");
        assert!(s.setup.report().is_none());
        assert!(s.setup.opencode_status().is_empty());
        assert!(s.setup.mcp_status().is_empty());
        assert!(s.setup.start_info().is_empty());
        assert!(s.setup.instructions().is_empty());
        assert!(s.setup.fragment().is_empty());
        assert!(!s.setup.can_verify());
        s.close_setup_guide();
        assert_eq!(s.modal, Modal::None);
    }

    #[test]
    fn closing_the_guide_clears_both_confirmation_reviews() {
        let mut s = state();
        s.modal = Modal::Setup;
        s.setup.start_confirmation = true;
        s.setup.verify_confirmation = true;
        s.close_setup_guide();
        assert!(!s.setup.start_confirmation);
        assert!(!s.setup.verify_confirmation);
    }

    #[test]
    fn next_auto_saves_changed_ai_fields_while_skip_and_close_discard_them() {
        let mut s = state();
        s.open_setup_guide();
        s.settings_model = TextEdit::new("provider/next-model");
        s.settings_server = TextEdit::new("http://127.0.0.1:4096");
        s.setup_next_page();
        assert_eq!(s.setup.step, 1);
        assert_eq!(s.settings.model, "provider/next-model");
        assert_eq!(s.settings.server, "http://127.0.0.1:4096");
        assert_eq!(s.setup.message(), Some("Model and server saved."));

        // Skip discards unsaved edits on a fresh visit.
        s.open_setup_guide();
        s.settings_model = TextEdit::new("provider/discarded-skip");
        s.settings_server = TextEdit::new("http://127.0.0.1:9999");
        s.setup_skip();
        assert_eq!(s.modal, Modal::None);
        assert_eq!(s.settings.model, "provider/next-model");
        assert_eq!(s.settings.server, "http://127.0.0.1:4096");

        // Close (×) also discards unsaved edits.
        s.open_setup_guide();
        s.settings_model = TextEdit::new("provider/discarded-close");
        s.close_setup_guide();
        assert_eq!(s.modal, Modal::None);
        assert_eq!(s.settings.model, "provider/next-model");
    }
}
