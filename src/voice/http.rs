//! OpenAI-compatible speech server engine: `POST {base_url}/audio/speech`.
//!
//! Narration text is only sent to a non-loopback host after the person allows that host.

use super::{SpeechRequest, VoiceError, VoiceResult};
use crate::ai::HttpVoice;
use reqwest::Url;
use reqwest::blocking::Client;
use reqwest::redirect::Policy;
use serde_json::{Value, json};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
const VOICES_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_RESPONSE_BYTES: u64 = 64 * 1024 * 1024;

pub struct HttpEngine {
    base_url: String,
    model: String,
    key_env: Option<String>,
    key_file: Option<PathBuf>,
    allowed_host: Option<String>,
    default_voice: Option<String>,
    host: String,
    loopback: bool,
}

impl HttpEngine {
    pub(crate) fn from_settings(
        settings: &HttpVoice,
        default_voice: Option<String>,
    ) -> VoiceResult<Self> {
        let base_url = settings.base_url.trim().trim_end_matches('/').to_owned();
        if base_url.is_empty() {
            return Err(VoiceError::new(
                "No speech server URL is set. Enter one in Settings > AI & models.",
            ));
        }
        let url = Url::parse(&base_url).map_err(|error| {
            VoiceError::new(format!(
                "The speech server URL \"{base_url}\" is not valid: {error}"
            ))
        })?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(VoiceError::new(
                "The speech server URL must start with http:// or https://.",
            ));
        }
        let host = url
            .host_str()
            .ok_or_else(|| VoiceError::new("The speech server URL has no host."))?
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_ascii_lowercase();
        let model = settings.model.trim().to_owned();
        if model.is_empty() {
            return Err(VoiceError::new(
                "No speech model is set. Enter a model in Settings > AI & models.",
            ));
        }
        Ok(Self {
            base_url,
            model,
            key_env: settings
                .key_env
                .clone()
                .map(|name| name.trim().to_owned())
                .filter(|name| !name.is_empty()),
            key_file: settings.key_file.clone(),
            allowed_host: settings
                .allowed_host
                .clone()
                .map(|host| host.trim().to_ascii_lowercase()),
            default_voice,
            loopback: host_is_loopback(&host),
            host,
        })
    }

    fn check_host_allowed(&self) -> VoiceResult<()> {
        if self.loopback {
            return Ok(());
        }
        match &self.allowed_host {
            Some(allowed) if allowed.eq_ignore_ascii_case(&self.host) => Ok(()),
            _ => Err(VoiceError::new(format!(
                "Narration text would be sent to {}, which is not allowed. Allow sending narration text to {} in Settings > AI & models first.",
                self.host, self.host
            ))),
        }
    }

    fn api_key(&self) -> VoiceResult<Option<String>> {
        if let Some(file) = &self.key_file {
            let key = fs::read_to_string(file).map_err(|error| {
                VoiceError::new(format!(
                    "Cannot read the speech server key file {}: {error}",
                    file.display()
                ))
            })?;
            let key = key.trim().to_owned();
            if key.is_empty() {
                return Err(VoiceError::new(format!(
                    "The speech server key file {} is empty.",
                    file.display()
                )));
            }
            return Ok(Some(key));
        }
        if let Some(name) = &self.key_env {
            let key = std::env::var(name).map_err(|_| {
                VoiceError::new(format!(
                    "The environment variable {name} is not set. Set it to the speech server key, or leave the key field empty for a server without a key."
                ))
            })?;
            let key = key.trim().to_owned();
            if key.is_empty() {
                return Err(VoiceError::new(format!(
                    "The environment variable {name} is empty."
                )));
            }
            return Ok(Some(key));
        }
        Ok(None)
    }

    fn client(timeout: Duration) -> VoiceResult<Client> {
        Client::builder()
            .timeout(timeout)
            .redirect(Policy::none())
            .build()
            .map_err(|error| {
                VoiceError::new(format!("Cannot prepare the speech server request: {error}"))
            })
    }
}

fn host_is_loopback(host: &str) -> bool {
    if host.eq_ignore_ascii_case("localhost") || host.eq_ignore_ascii_case("localhost.") {
        return true;
    }
    host.parse::<std::net::IpAddr>()
        .is_ok_and(|address| address.is_loopback())
}

impl super::Engine for HttpEngine {
    fn id(&self) -> String {
        let voice = self.default_voice.as_deref().unwrap_or("");
        format!("http:{}:{}:{voice}", self.base_url, self.model)
    }

    fn synthesize(&self, req: &SpeechRequest, out: &Path) -> VoiceResult<()> {
        // Consent is checked before reading the key or touching the network.
        self.check_host_allowed()?;
        let key = self.api_key()?;
        let voice = req.voice.clone().or_else(|| self.default_voice.clone());
        let mut payload = json!({
            "model": self.model,
            "input": req.text,
            "speed": req.effective_rate(),
            "response_format": "wav",
        });
        if let Some(voice) = voice {
            payload["voice"] = json!(voice);
        }
        let url = format!("{}/audio/speech", self.base_url);
        let client = Self::client(REQUEST_TIMEOUT)?;
        let mut request = client.post(&url).json(&payload);
        if let Some(key) = key {
            request = request.bearer_auth(key);
        }
        let response = request.send().map_err(|error| {
            if error.is_timeout() {
                VoiceError::new(format!(
                    "Speech server {} timed out after {:.0} s.",
                    self.host,
                    REQUEST_TIMEOUT.as_secs_f64()
                ))
            } else {
                VoiceError::new(format!(
                    "Speech server {} could not be reached: {error}",
                    self.host
                ))
            }
        })?;
        let status = response.status();
        if !status.is_success() {
            let mut text = String::new();
            let _ = response.take(2048).read_to_string(&mut text);
            let detail = text.trim();
            let detail: String = detail.chars().take(200).collect();
            return Err(VoiceError::new(if detail.is_empty() {
                format!("Speech server {} returned HTTP {status}.", self.host)
            } else {
                format!(
                    "Speech server {} returned HTTP {status}: {detail}",
                    self.host
                )
            }));
        }
        let mut bytes = Vec::new();
        response
            .take(MAX_RESPONSE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| {
                VoiceError::new(format!(
                    "Cannot read the speech server {} response: {error}",
                    self.host
                ))
            })?;
        if bytes.len() as u64 > MAX_RESPONSE_BYTES {
            return Err(VoiceError::new(
                "The speech server returned more than 64 MiB of audio.",
            ));
        }
        if bytes.is_empty() {
            return Err(VoiceError::new("The speech server returned empty audio."));
        }
        if let Some(parent) = out.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|error| {
                VoiceError::new(format!(
                    "Cannot create the voice output folder {}: {error}",
                    parent.display()
                ))
            })?;
        }
        fs::write(out, &bytes).map_err(|error| {
            VoiceError::new(format!(
                "Cannot save the speech server audio {}: {error}",
                out.display()
            ))
        })?;
        Ok(())
    }

    fn voices(&self) -> VoiceResult<Vec<String>> {
        // Voice listings carry no narration text, but the key must not go to an unallowed host either.
        self.check_host_allowed()?;
        let key = self.api_key()?;
        let client = Self::client(VOICES_TIMEOUT)?;
        let url = format!("{}/audio/voices", self.base_url);
        let mut request = client.get(&url);
        if let Some(key) = key {
            request = request.bearer_auth(key);
        }
        let response = request.send().map_err(|error| {
            if error.is_timeout() {
                VoiceError::new(format!(
                    "Speech server {} timed out when listing voices.",
                    self.host
                ))
            } else {
                VoiceError::new(format!(
                    "Speech server {} could not be reached: {error}",
                    self.host
                ))
            }
        })?;
        let status = response.status();
        if !status.is_success() {
            return Err(VoiceError::new(format!(
                "Speech server {} returned HTTP {status} when listing voices.",
                self.host
            )));
        }
        let mut text = String::new();
        response
            .take(1024 * 1024)
            .read_to_string(&mut text)
            .map_err(|error| {
                VoiceError::new(format!(
                    "Cannot read the speech server {} voice list: {error}",
                    self.host
                ))
            })?;
        let value: Value = serde_json::from_str(&text).map_err(|error| {
            VoiceError::new(format!(
                "Speech server {} returned an invalid voice list: {error}",
                self.host
            ))
        })?;
        Ok(parse_voice_list(&value))
    }

    fn leaves_machine(&self) -> Option<String> {
        (!self.loopback).then(|| self.host.clone())
    }
}

fn parse_voice_list(value: &Value) -> Vec<String> {
    let array = value
        .get("voices")
        .and_then(Value::as_array)
        .or_else(|| value.get("data").and_then(Value::as_array))
        .or_else(|| value.as_array());
    array
        .into_iter()
        .flatten()
        .filter_map(|item| match item {
            Value::String(text) => Some(text.clone()),
            Value::Object(map) => map
                .get("id")
                .or_else(|| map.get("name"))
                .or_else(|| map.get("voice"))
                .and_then(Value::as_str)
                .map(str::to_owned),
            _ => None,
        })
        .map(|voice| voice.trim().to_owned())
        .filter(|voice| !voice.is_empty())
        .collect()
}
