//! Settings > AI & models (Narration voice), the presentation-settings voice picker and the narration voice preview.
//!
//! The draft edited in Settings lives here until Save settings writes it to `ai::Settings`.
//! Network engines only run after the person allowed the host; every check happens before a
//! worker thread starts, so a refused host never reaches the network.
use super::AppState;
use crate::ai::{VoiceEngine, VoiceSettings};
use crate::voice::{self, SpeechRequest};
use rune::TextEdit;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};

pub const VOICE_TEST_TEXT: &str = "Crtalo voice test";

/// Result of one asynchronous operation started from the voice UI.
enum VoiceUiEvent {
    Test {
        seq: u64,
        result: Result<(f32, PathBuf), String>,
    },
    SettingsVoices {
        seq: u64,
        result: Result<Vec<String>, String>,
    },
    PresentationVoices {
        seq: u64,
        result: Result<Vec<String>, String>,
    },
    Preview {
        seq: u64,
        result: Result<PreviewClip, String>,
    },
}

struct PreviewClip {
    seconds: f32,
    path: PathBuf,
    playing: bool,
    note: Option<String>,
    playback_attempted: bool,
}

/// Per-window voice UI state: Settings draft fields, presentation voice list and preview status.
pub struct VoiceUi {
    /// The Settings draft is live (Settings is open and its edits have not been discarded).
    open: bool,
    /// The voice settings draft edited in Settings > AI & models.
    pub draft: VoiceSettings,
    pub program: TextEdit,
    pub args: TextEdit,
    pub base_url: TextEdit,
    pub model: TextEdit,
    pub key_env: TextEdit,
    pub default_voice: TextEdit,
    /// True while the Test button's synthesis runs.
    pub testing: bool,
    pub test_status: Option<String>,
    pub test_ok: bool,
    /// Voices listed asynchronously for Settings > AI & models.
    pub settings_voices: Vec<String>,
    pub settings_voices_loading: bool,
    pub settings_voices_message: Option<String>,
    /// Voices listed asynchronously for Presentation settings.
    pub presentation_voices: Vec<String>,
    pub presentation_voices_loading: bool,
    pub presentation_voices_message: Option<String>,
    /// True while the Preview voice button's synthesis runs.
    pub preview_busy: bool,
    pub preview_status: Option<String>,
    pub preview_ok: bool,
    tx: Sender<VoiceUiEvent>,
    rx: Receiver<VoiceUiEvent>,
    test_seq: u64,
    settings_voices_seq: u64,
    voices_seq: u64,
    preview_seq: u64,
    /// Tests can point synthesis at a temporary cache folder.
    pub(crate) cache_dir_override: Option<PathBuf>,
    /// Tests can suppress launching ffplay.
    pub(crate) allow_playback: bool,
}

impl VoiceUi {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            open: false,
            draft: VoiceSettings::default(),
            program: TextEdit::new(""),
            args: TextEdit::new(""),
            base_url: TextEdit::new(""),
            model: TextEdit::new(""),
            key_env: TextEdit::new(""),
            default_voice: TextEdit::new(""),
            testing: false,
            test_status: None,
            test_ok: false,
            settings_voices: Vec::new(),
            settings_voices_loading: false,
            settings_voices_message: None,
            presentation_voices: Vec::new(),
            presentation_voices_loading: false,
            presentation_voices_message: None,
            preview_busy: false,
            preview_status: None,
            preview_ok: false,
            tx,
            rx,
            test_seq: 0,
            settings_voices_seq: 0,
            voices_seq: 0,
            preview_seq: 0,
            cache_dir_override: None,
            allow_playback: true,
        }
    }

    /// Loads the saved voice settings into the Settings draft when Settings opens.
    pub fn open_from(&mut self, settings: &VoiceSettings) {
        self.open = true;
        self.draft = settings.clone();
        self.program = TextEdit::new(self.draft.command.program.clone());
        self.args = TextEdit::new(args_to_text(&self.draft.command.args));
        self.base_url = TextEdit::new(self.draft.http.base_url.clone());
        self.model = TextEdit::new(self.draft.http.model.clone());
        self.key_env = TextEdit::new(self.draft.http.key_env.clone().unwrap_or_default());
        self.default_voice = TextEdit::new(self.draft.default_voice.clone().unwrap_or_default());
        self.testing = false;
        self.test_status = None;
        self.test_ok = false;
        self.test_seq = self.test_seq.wrapping_add(1);
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn close(&mut self) {
        self.open = false;
        self.testing = false;
        self.test_seq = self.test_seq.wrapping_add(1);
    }

    fn sync_edits_from_draft(&mut self) {
        self.program = TextEdit::new(self.draft.command.program.clone());
        self.args = TextEdit::new(args_to_text(&self.draft.command.args));
        self.base_url = TextEdit::new(self.draft.http.base_url.clone());
        self.model = TextEdit::new(self.draft.http.model.clone());
        self.key_env = TextEdit::new(self.draft.http.key_env.clone().unwrap_or_default());
        self.default_voice = TextEdit::new(self.draft.default_voice.clone().unwrap_or_default());
    }

    /// The draft with the current text fields folded in. A host change resets `allowed_host`.
    pub fn settings_from_edits(&mut self) -> VoiceSettings {
        let mut next = self.draft.clone();
        next.command.program = self.program.text.trim().to_owned();
        next.command.args = parse_args(&self.args.text);
        next.http.base_url = self.base_url.text.trim().to_owned();
        next.http.model = self.model.text.trim().to_owned();
        let key = self.key_env.text.trim();
        next.http.key_env = (!key.is_empty()).then(|| key.to_owned());
        let default_voice = self.default_voice.text.trim();
        next.default_voice = (!default_voice.is_empty()).then(|| default_voice.to_owned());
        next.http.allowed_host = allowed_host_for(&next.http.base_url, next.http.allowed_host);
        self.draft = next.clone();
        next
    }

    /// The non-loopback host of the draft's base URL, when there is one.
    pub fn consent_host(&self) -> Option<String> {
        base_url_host(&self.base_url.text).and_then(|(host, loopback)| (!loopback).then_some(host))
    }

    /// Whether the draft has allowed the host currently in its base URL.
    pub fn allowed_host_matches(&self) -> bool {
        match (self.consent_host(), self.draft.http.allowed_host.as_deref()) {
            (Some(host), Some(allowed)) => host.eq_ignore_ascii_case(allowed.trim()),
            _ => false,
        }
    }

    /// Whether a preset matches what the draft fields currently say.
    pub fn preset_active(&self, preset: &voice::presets::VoicePreset) -> bool {
        if let Some(program) = preset.program {
            self.draft.engine == VoiceEngine::Command
                && self.program.text.trim() == program
                && parse_args(&self.args.text)
                    == preset
                        .args
                        .iter()
                        .map(|arg| (*arg).to_owned())
                        .collect::<Vec<_>>()
        } else {
            self.draft.engine == VoiceEngine::Http
                && self.base_url.text.trim() == preset.base_url.unwrap_or_default()
                && self.model.text.trim() == preset.model.unwrap_or_default()
        }
    }
}

impl Default for VoiceUi {
    fn default() -> Self {
        Self::new()
    }
}

impl AppState {
    pub fn voice_ui_set_engine(&mut self, engine: VoiceEngine) {
        if self.voice_ui.draft.engine != engine {
            self.voice_ui.draft.engine = engine;
            self.voice_ui.test_status = None;
            self.voice_ui.test_ok = false;
        }
    }

    pub fn apply_voice_preset(&mut self, id: &str) {
        let Some(preset) = voice::presets::find(id) else {
            return;
        };
        if !preset.available() {
            self.status = format!("{} is not installed.", preset.name);
            return;
        }
        preset.apply(&mut self.voice_ui.draft);
        self.voice_ui.sync_edits_from_draft();
        self.voice_ui.test_status = None;
        self.voice_ui.test_ok = false;
    }

    /// Checks or unchecks the explicit permission for the draft's non-loopback speech host.
    pub fn toggle_voice_allow_host(&mut self) {
        let host = self.voice_ui.consent_host();
        self.voice_ui.draft.http.allowed_host = match (host, self.voice_ui.allowed_host_matches()) {
            (Some(host), false) => Some(host),
            _ => None,
        };
        self.voice_ui.test_status = None;
        self.voice_ui.test_ok = false;
    }

    /// Speaks "Crtalo voice test" with the current draft and reports seconds or the error.
    pub fn test_voice_settings(&mut self) {
        if self.voice_ui.testing {
            return;
        }
        let settings = self.voice_ui.settings_from_edits();
        let cache = self
            .voice_ui
            .cache_dir_override
            .clone()
            .unwrap_or_else(voice::cache_dir);
        let engine = match voice::engine(&settings) {
            Ok(engine) => engine,
            Err(error) => {
                self.voice_ui.test_status = Some(format!("Voice test failed: {error}"));
                self.voice_ui.test_ok = false;
                return;
            }
        };
        if let Some(error) = consent_error(&settings) {
            self.voice_ui.test_status = Some(format!("Voice test failed: {error}"));
            self.voice_ui.test_ok = false;
            return;
        }
        self.voice_ui.test_seq = self.voice_ui.test_seq.wrapping_add(1);
        let seq = self.voice_ui.test_seq;
        self.voice_ui.testing = true;
        self.voice_ui.test_status = Some("Testing voice\u{2026}".into());
        self.voice_ui.test_ok = false;
        let tx = self.voice_ui.tx.clone();
        let waker = self.waker.clone();
        std::thread::spawn(move || {
            let request = SpeechRequest {
                text: VOICE_TEST_TEXT.to_owned(),
                voice: settings.default_voice.clone(),
                rate: 1.0,
            };
            let result = voice::speak_in(&cache, engine.as_ref(), &request, true)
                .map(|clip| (clip.seconds, clip.path))
                .map_err(|error| error.to_string());
            let _ = tx.send(VoiceUiEvent::Test { seq, result });
            crate::ai::wake(&waker);
        });
    }

    /// Updates the draft's default voice id from the Settings chip list or Clear button.
    pub fn set_settings_default_voice(&mut self, voice: Option<&str>) {
        let cleaned = voice.map(str::trim).filter(|v| !v.is_empty());
        self.voice_ui.draft.default_voice = cleaned.map(str::to_owned);
        self.voice_ui.default_voice = TextEdit::new(cleaned.unwrap_or_default());
        self.voice_ui.test_status = None;
        self.voice_ui.test_ok = false;
    }

    /// Fills the Settings voice picker from the draft engine asynchronously.
    pub fn refresh_settings_voices(&mut self) {
        let settings = self.voice_ui.settings_from_edits();
        let engine = match voice::engine(&settings) {
            Ok(engine) => engine,
            Err(error) => {
                self.voice_ui.settings_voices_seq =
                    self.voice_ui.settings_voices_seq.wrapping_add(1);
                self.voice_ui.settings_voices.clear();
                self.voice_ui.settings_voices_loading = false;
                self.voice_ui.settings_voices_message =
                    Some(if settings.engine == VoiceEngine::None {
                        "Voice is off. Choose an engine above, or type a voice id.".to_owned()
                    } else {
                        format!("Voices unavailable: {error}")
                    });
                return;
            }
        };
        if let Some(error) = consent_error(&settings) {
            self.voice_ui.settings_voices_seq = self.voice_ui.settings_voices_seq.wrapping_add(1);
            self.voice_ui.settings_voices.clear();
            self.voice_ui.settings_voices_loading = false;
            self.voice_ui.settings_voices_message = Some(error);
            return;
        }
        // A headless render and the tests never run voice-list programs or network calls.
        if self.snapshot_only {
            return;
        }
        self.voice_ui.settings_voices_seq = self.voice_ui.settings_voices_seq.wrapping_add(1);
        let seq = self.voice_ui.settings_voices_seq;
        self.voice_ui.settings_voices.clear();
        self.voice_ui.settings_voices_loading = true;
        self.voice_ui.settings_voices_message = Some("Loading voices\u{2026}".into());
        let tx = self.voice_ui.tx.clone();
        let waker = self.waker.clone();
        std::thread::spawn(move || {
            let result = engine.voices().map_err(|error| error.to_string());
            let _ = tx.send(VoiceUiEvent::SettingsVoices { seq, result });
            crate::ai::wake(&waker);
        });
    }

    /// Fills the Presentation settings voice picker from the configured engine asynchronously.
    pub fn refresh_presentation_voices(&mut self) {
        let settings = (*self.settings.voice).clone();
        let engine = match voice::engine(&settings) {
            Ok(engine) => engine,
            Err(error) => {
                self.voice_ui.voices_seq = self.voice_ui.voices_seq.wrapping_add(1);
                self.voice_ui.presentation_voices.clear();
                self.voice_ui.presentation_voices_loading = false;
                self.voice_ui.presentation_voices_message =
                    Some(if settings.engine == VoiceEngine::None {
                        "Voice is off. Choose an engine in Settings > AI & models, or type a voice id."
                            .to_owned()
                    } else {
                        format!("Voices unavailable: {error}")
                    });
                return;
            }
        };
        if let Some(error) = consent_error(&settings) {
            self.voice_ui.voices_seq = self.voice_ui.voices_seq.wrapping_add(1);
            self.voice_ui.presentation_voices.clear();
            self.voice_ui.presentation_voices_loading = false;
            self.voice_ui.presentation_voices_message = Some(error);
            return;
        }
        // A headless render and the tests never run voice-list programs or network calls.
        if self.snapshot_only {
            return;
        }
        self.voice_ui.voices_seq = self.voice_ui.voices_seq.wrapping_add(1);
        let seq = self.voice_ui.voices_seq;
        self.voice_ui.presentation_voices.clear();
        self.voice_ui.presentation_voices_message = None;
        self.voice_ui.presentation_voices_loading = true;
        self.voice_ui.presentation_voices_message = Some("Loading voices\u{2026}".into());
        let tx = self.voice_ui.tx.clone();
        let waker = self.waker.clone();
        std::thread::spawn(move || {
            let result = engine.voices().map_err(|error| error.to_string());
            let _ = tx.send(VoiceUiEvent::PresentationVoices { seq, result });
            crate::ai::wake(&waker);
        });
    }

    /// Speaks the first narrated scene to the cache and plays it with ffplay when present.
    pub fn start_narration_preview(&mut self) {
        if self.voice_ui.preview_busy {
            return;
        }
        let first = crate::scenes::scenes(&self.store.document)
            .into_iter()
            .find_map(|scene| {
                scene.narration.and_then(|text| {
                    let text = text.trim().to_owned();
                    (!text.is_empty()).then_some((scene.id, text))
                })
            });
        let Some((_scene_id, text)) = first else {
            self.voice_ui.preview_status = None;
            self.status = "Add narration to a scene before previewing the voice.".into();
            return;
        };
        let settings = (*self.settings.voice).clone();
        if settings.engine == VoiceEngine::None {
            self.voice_ui.preview_status = None;
            self.status =
                "Voice preview needs a configured voice engine. Choose one in Settings > AI & models."
                    .into();
            return;
        }
        let engine = match voice::engine(&settings) {
            Ok(engine) => engine,
            Err(error) => {
                let message = format!("Voice preview: {error}");
                self.voice_ui.preview_status = Some(message.clone());
                self.voice_ui.preview_ok = false;
                self.status = message;
                return;
            }
        };
        if let Some(error) = consent_error(&settings) {
            self.voice_ui.preview_status = Some(format!("Voice preview: {error}"));
            self.voice_ui.preview_ok = false;
            self.status = format!("Voice preview: {error}");
            return;
        }
        let narration = self.narration_settings();
        let request = SpeechRequest {
            text,
            voice: narration.voice.clone(),
            rate: narration.rate,
        };
        let cache = self
            .voice_ui
            .cache_dir_override
            .clone()
            .unwrap_or_else(voice::cache_dir);
        let playback = self.voice_ui.allow_playback && !self.snapshot_only;
        self.voice_ui.preview_seq = self.voice_ui.preview_seq.wrapping_add(1);
        let seq = self.voice_ui.preview_seq;
        self.voice_ui.preview_busy = true;
        self.voice_ui.preview_ok = false;
        let speaking = "Speaking voice preview\u{2026}".to_string();
        self.voice_ui.preview_status = Some(speaking.clone());
        self.status = speaking;
        let tx = self.voice_ui.tx.clone();
        let waker = self.waker.clone();
        std::thread::spawn(move || {
            let result = voice::speak_in(&cache, engine.as_ref(), &request, true)
                .map(|clip| {
                    let mut playing = false;
                    let mut note = None;
                    let mut playback_attempted = false;
                    if playback {
                        playback_attempted = true;
                        match crate::setup_assistant::find_program(
                            std::env::var_os("PATH").as_deref(),
                            "ffplay",
                        ) {
                            Some(ffplay) => {
                                let mut command = std::process::Command::new(ffplay);
                                command
                                    .arg("-nodisp")
                                    .arg("-autoexit")
                                    .arg("-loglevel")
                                    .arg("error")
                                    .arg(&clip.path);
                                crate::process::hide_console(&mut command);
                                match command.spawn() {
                                    Ok(mut child) => {
                                        playing = true;
                                        std::thread::spawn(move || {
                                            let _ = child.wait();
                                        });
                                    }
                                    Err(error) => {
                                        note = Some(format!("ffplay could not start: {error}"));
                                    }
                                }
                            }
                            None => {
                                note = Some("ffplay was not found on PATH".into());
                            }
                        }
                    }
                    PreviewClip {
                        seconds: clip.seconds,
                        path: clip.path,
                        playing,
                        note,
                        playback_attempted,
                    }
                })
                .map_err(|error| error.to_string());
            let _ = tx.send(VoiceUiEvent::Preview { seq, result });
            crate::ai::wake(&waker);
        });
    }

    /// Applies finished voice workers to the window state. Returns whether anything changed.
    pub(crate) fn poll_voice_ui(&mut self) -> bool {
        let mut changed = false;
        while let Ok(event) = self.voice_ui.rx.try_recv() {
            changed = true;
            match event {
                VoiceUiEvent::Test { seq, result } => {
                    if seq != self.voice_ui.test_seq {
                        continue;
                    }
                    self.voice_ui.testing = false;
                    match result {
                        Ok((seconds, _path)) => {
                            self.voice_ui.test_ok = true;
                            self.voice_ui.test_status = Some(format!("Voice test: {seconds:.1} s"));
                        }
                        Err(error) => {
                            self.voice_ui.test_ok = false;
                            self.voice_ui.test_status = Some(format!("Voice test failed: {error}"));
                        }
                    }
                }
                VoiceUiEvent::SettingsVoices { seq, result } => {
                    if seq != self.voice_ui.settings_voices_seq {
                        continue;
                    }
                    self.voice_ui.settings_voices_loading = false;
                    match result {
                        Ok(voices) => {
                            self.voice_ui.settings_voices = voices;
                            self.voice_ui.settings_voices_message =
                                if self.voice_ui.settings_voices.is_empty() {
                                    Some("This engine has no voice list; type a voice id.".into())
                                } else {
                                    None
                                };
                        }
                        Err(error) => {
                            self.voice_ui.settings_voices_message =
                                Some(format!("Voices unavailable: {error}"));
                        }
                    }
                }
                VoiceUiEvent::PresentationVoices { seq, result } => {
                    if seq != self.voice_ui.voices_seq {
                        continue;
                    }
                    self.voice_ui.presentation_voices_loading = false;
                    match result {
                        Ok(voices) => {
                            self.voice_ui.presentation_voices = voices;
                            self.voice_ui.presentation_voices_message =
                                if self.voice_ui.presentation_voices.is_empty() {
                                    Some("This engine has no voice list; type a voice id.".into())
                                } else {
                                    None
                                };
                        }
                        Err(error) => {
                            self.voice_ui.presentation_voices_message =
                                Some(format!("Voices unavailable: {error}"));
                        }
                    }
                }
                VoiceUiEvent::Preview { seq, result } => {
                    if seq != self.voice_ui.preview_seq {
                        continue;
                    }
                    self.voice_ui.preview_busy = false;
                    match result {
                        Ok(clip) => {
                            self.voice_ui.preview_ok = true;
                            let status = preview_status(&clip);
                            self.voice_ui.preview_status = Some(status.clone());
                            self.status = status;
                        }
                        Err(error) => {
                            self.voice_ui.preview_ok = false;
                            let status = format!("Voice preview failed: {error}");
                            self.voice_ui.preview_status = Some(status.clone());
                            self.status = status;
                        }
                    }
                }
            }
        }
        changed
    }
}

fn preview_status(clip: &PreviewClip) -> String {
    let path = clip.path.display();
    if clip.playing {
        format!(
            "Playing voice preview ({:.1} s) from {}",
            clip.seconds, path
        )
    } else if clip.playback_attempted {
        match &clip.note {
            Some(note) => format!(
                "Voice preview ready ({:.1} s): {}. {note}; open the WAV to hear it.",
                clip.seconds, path
            ),
            None => format!("Voice preview ready ({:.1} s): {}", clip.seconds, path),
        }
    } else {
        format!("Voice preview ready ({:.1} s): {}", clip.seconds, path)
    }
}

/// Parses a base URL's host and whether it is loopback, matching the HTTP voice engine.
pub fn base_url_host(base_url: &str) -> Option<(String, bool)> {
    let base_url = base_url.trim().trim_end_matches('/');
    let url = reqwest::Url::parse(base_url).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url
        .host_str()?
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    let loopback = host.eq_ignore_ascii_case("localhost")
        || host.eq_ignore_ascii_case("localhost.")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    Some((host, loopback))
}

fn allowed_host_for(base_url: &str, allowed: Option<String>) -> Option<String> {
    let (host, loopback) = base_url_host(base_url)?;
    if loopback {
        return None;
    }
    let allowed = allowed?;
    allowed.trim().eq_ignore_ascii_case(&host).then_some(host)
}

/// Refuses a non-loopback speech server before any request or synthesis starts.
pub fn consent_error(settings: &VoiceSettings) -> Option<String> {
    if settings.engine != VoiceEngine::Http {
        return None;
    }
    let (host, loopback) = base_url_host(&settings.http.base_url)?;
    if loopback {
        return None;
    }
    let allowed = settings
        .http
        .allowed_host
        .as_deref()
        .map(str::trim)
        .is_some_and(|allowed| allowed.eq_ignore_ascii_case(&host));
    if allowed {
        None
    } else {
        Some(format!(
            "Narration text would be sent to {host}, which is not allowed. Allow sending narration text to {host} in Settings > AI & models first."
        ))
    }
}

fn args_to_text(args: &[String]) -> String {
    args.join("\n")
}

fn parse_args(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests;
