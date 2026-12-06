//! The optional AI and chat setup guide. Window-local: it never edits a drawing.
//!
//! Opening, checking and closing the guide change no settings and start nothing. The only writes
//! and the only process start happen after the person presses the explicit confirmation buttons;
//! that work runs off the UI thread and reports back through a channel.
use super::{AppState, Modal};
use crate::ai;
use crate::setup_assistant::{
    self, AuthenticatedProbeConsent, Check, CheckId, Environment, InspectionConfig, LiveMode,
    Report, RunningService, ServiceReachability, ServiceStartOptions, SetupPaths, SetupPreview,
    StartConsent, UserConsent,
};
use rune::{TextEdit, Tx};
use std::sync::mpsc::{self, Receiver};

/// The last page of the guide, shared with the view.
pub const LAST_STEP: usize = 2;

enum Event {
    Report(Box<Report>),
    Started(Box<Result<RunningService, String>>),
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
    service: Option<RunningService>,
    events: Option<Receiver<Event>>,
}

impl SetupGuide {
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
                "OpenDraw started the local service on 127.0.0.1:{} (pid {}). No configuration was changed.",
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
            Some(ServiceReachability::Authenticated { server_name }) => format!(
                "{server_name} answered an authenticated MCP handshake on 127.0.0.1:{port}; the token was accepted."
            ),
            Some(ServiceReachability::TokenRejected) => format!(
                "127.0.0.1:{port} rejected the token in this computer's token file. The service may run with a different one."
            ),
            Some(ServiceReachability::AuthenticationUnverified { .. }) => format!(
                "A program is listening on 127.0.0.1:{port} and requires a token; its identity was not verified. Use Verify with token if it is your OpenDraw service."
            ),
            Some(ServiceReachability::NotListening) => {
                format!("Nothing is listening on 127.0.0.1:{port} yet.")
            }
            Some(ServiceReachability::PortOccupiedUnverified { reason }) => format!(
                "127.0.0.1:{port} is used by something that did not identify as OpenDraw. {reason}"
            ),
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
        let Some(paths) = self.paths() else {
            return String::new();
        };
        let port = self
            .report
            .as_ref()
            .and_then(|report| report.preview.as_ref())
            .map(|preview| preview.external_port)
            .unwrap_or(setup_assistant::DEFAULT_EXTERNAL_PORT);
        format!(
            "The token in {} will be sent to whatever program is listening on 127.0.0.1:{port}. Continue only if that is your OpenDraw service.",
            paths.token_path.display()
        )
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
        let Some(paths) = self.paths() else {
            return String::new();
        };
        let port = self
            .preview()
            .map(|preview| preview.external_port)
            .unwrap_or(setup_assistant::DEFAULT_EXTERNAL_PORT);
        format!(
            "Create the token file {} if it does not exist (owner-only, mode 0600; an existing safe token is reused, never replaced), then start\n{} --serve --port {port} --token-file {} --data-dir {}\nas a child of this window. No OpenCode configuration is written and nothing starts at login. Closing OpenDraw leaves the service running.",
            paths.token_path.display(),
            paths.executable.display(),
            paths.token_path.display(),
            paths.data_dir.display()
        )
    }

    /// The whole setup as clipboard text: instructions, the fragment and the notes.
    /// It refers to the token file and never contains the token itself.
    pub fn copy_text(&self) -> Option<String> {
        let preview = self.preview()?;
        let mut text =
            String::from("OpenDraw: connect a chat app to the local headless MCP service.\n\n");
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

impl AppState {
    /// Open the optional guide from Help, Settings, or the idle canvas.
    pub fn open_setup_guide(&mut self) {
        if self.gesture.is_some()
            || !matches!(self.modal, Modal::None | Modal::Help | Modal::Settings)
        {
            return;
        }
        self.setup.reset_for_visit();
        self.settings_model = TextEdit::new(self.settings.model.clone());
        self.settings_server = TextEdit::new(self.settings.server.clone());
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
        self.modal = Modal::None;
    }

    pub fn setup_next_page(&mut self) {
        self.setup.step = (self.setup.step + 1).min(LAST_STEP);
    }

    pub fn setup_previous_page(&mut self) {
        self.setup.step = self.setup.step.saturating_sub(1);
    }

    pub fn setup_skip(&mut self) {
        self.close_setup_guide();
    }

    pub fn setup_refresh_models(&mut self) {
        self.refresh_models();
    }

    /// Save the model and server but keep the guide open, reporting the result on its page.
    pub fn setup_save_settings(&mut self) {
        let previous = self.error.take();
        self.apply_settings();
        match self.error.take() {
            Some(error) => {
                self.error = previous;
                self.setup.message = Some(error);
            }
            None => {
                self.error = previous;
                self.setup.message = Some("Model and server saved.".into());
            }
        }
        if self.modal == Modal::None {
            self.modal = Modal::Setup;
        }
    }

    pub fn setup_default_model(&mut self) {
        self.settings_model = TextEdit::new("");
    }

    pub fn setup_select_model(&mut self) {
        self.choose_model();
    }

    pub fn setup_previous_model(&mut self) {
        self.model_index = self.model_index.saturating_sub(1);
    }

    pub fn setup_next_model(&mut self) {
        if self.model_index + 1 < self.models.len() {
            self.model_index += 1;
        }
    }

    pub fn setup_next_variant(&mut self) {
        self.next_variant();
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
            .name("opendraw-setup-check".into())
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
            .name("opendraw-setup-start".into())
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::state;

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
    fn pages_clamp_at_both_ends() {
        let mut s = state();
        s.setup_previous_page();
        assert_eq!(s.setup.step, 0);
        for _ in 0..10 {
            s.setup_next_page();
        }
        assert_eq!(s.setup.step, LAST_STEP);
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
}
