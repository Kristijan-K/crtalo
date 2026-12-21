//! Text-to-speech for narrated videos: engines, presets, normalization, cache and caption cues.
//!
//! Nothing leaves the machine by default. The command engine runs a local program; the HTTP engine
//! only talks to a non-loopback host after the person explicitly allowed that host in Settings.
pub mod command;
pub mod cues;
pub mod http;
pub mod normalize;
pub mod presets;

use crate::ai::{VoiceEngine, VoiceSettings};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

#[allow(unused_imports)]
pub use cues::{Cue, cues};

/// Voice cache cap; least recently used clips are removed at start when it is exceeded.
pub const CACHE_MAX_BYTES: u64 = 1024 * 1024 * 1024;
/// Voice cache clips unused for this long are removed at start.
pub const CACHE_MAX_AGE: Duration = Duration::from_secs(60 * 60 * 24 * 60);
/// Every normalized clip is 48 kHz mono signed 16-bit PCM.
pub const NORMALIZED_SAMPLE_RATE: u32 = 48_000;
/// Used to estimate narration length before clips are synthesized.
pub const ESTIMATED_CHARS_PER_SECOND: f32 = 15.0;

/// A voice error whose message names what to fix.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceError(pub String);

impl VoiceError {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for VoiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for VoiceError {}

impl From<io::Error> for VoiceError {
    fn from(error: io::Error) -> Self {
        Self(error.to_string())
    }
}

impl From<String> for VoiceError {
    fn from(message: String) -> Self {
        Self(message)
    }
}

impl From<&str> for VoiceError {
    fn from(message: &str) -> Self {
        Self(message.to_owned())
    }
}

pub type VoiceResult<T> = Result<T, VoiceError>;

/// One utterance: the text, the optional voice id and the speaking rate multiplier.
#[derive(Clone, Debug, PartialEq)]
pub struct SpeechRequest {
    pub text: String,
    pub voice: Option<String>,
    pub rate: f32,
}

impl SpeechRequest {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            voice: None,
            rate: 1.0,
        }
    }

    /// The speaking rate clamped to the supported 0.5..=2.0 range; invalid values use 1.0.
    pub fn effective_rate(&self) -> f32 {
        if self.rate.is_finite() && self.rate > 0.0 {
            self.rate.clamp(0.5, 2.0)
        } else {
            1.0
        }
    }
}

/// A normalized clip on disk.
#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub path: PathBuf,
    pub seconds: f32,
    pub sample_rate: u32,
}

/// A text-to-speech engine. Implementations are safe to share between threads.
pub trait Engine: Send + Sync {
    /// Stable identity for the cache key, for example `command:piper:<hash of args>`.
    fn id(&self) -> String;
    /// Synthesizes the request into `out`; normalization happens afterwards in [`speak`].
    fn synthesize(&self, req: &SpeechRequest, out: &Path) -> VoiceResult<()>;
    /// Lists available voice ids, if the engine can.
    fn voices(&self) -> VoiceResult<Vec<String>>;
    /// The remote host narration text would reach, or `None` for local engines and loopback servers.
    fn leaves_machine(&self) -> Option<String>;
}

/// Builds the configured engine. Settings are per machine; drawings never choose the program.
pub fn engine(settings: &VoiceSettings) -> VoiceResult<Box<dyn Engine>> {
    match settings.engine {
        VoiceEngine::None => Err(VoiceError::new(
            "Voice is off. Choose a local program or speech server in Settings > AI & models.",
        )),
        VoiceEngine::Command => Ok(Box::new(command::CommandEngine::from_settings(
            &settings.command,
            settings.default_voice.clone(),
        )?)),
        VoiceEngine::Http => Ok(Box::new(http::HttpEngine::from_settings(
            &settings.http,
            settings.default_voice.clone(),
        )?)),
    }
}

/// The folder where normalized speech clips are cached.
pub fn cache_dir() -> PathBuf {
    crate::paths::data_dir().join("voice-cache")
}

/// The cache file name stem for an engine identity and request.
pub fn cache_key(engine_id: &str, req: &SpeechRequest) -> String {
    let rate = format!("{:.4}", req.effective_rate());
    let voice = req.voice.as_deref().unwrap_or("");
    let parts: [&[u8]; 4] = [
        engine_id.as_bytes(),
        voice.as_bytes(),
        rate.as_bytes(),
        req.text.as_bytes(),
    ];
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update((part.len() as u64).to_le_bytes());
        hasher.update(part);
    }
    hex_from_digest(hasher.finalize())
}

pub(crate) fn hex_from_digest(digest: impl AsRef<[u8]>) -> String {
    let mut out = String::with_capacity(64);
    for byte in digest.as_ref() {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Estimated narration length in seconds before a clip is cached (15 characters per second).
pub fn estimate_seconds(text: &str) -> f32 {
    text.chars().count() as f32 / ESTIMATED_CHARS_PER_SECOND
}

/// Returns the cached normalized clip for a request, if one exists and is valid.
pub fn cached_clip(engine: &dyn Engine, req: &SpeechRequest) -> Option<Clip> {
    cached_clip_in(&cache_dir(), &engine.id(), req)
}

pub(crate) fn cached_clip_in(dir: &Path, engine_id: &str, req: &SpeechRequest) -> Option<Clip> {
    let path = dir.join(format!("{}.wav", cache_key(engine_id, req)));
    let info = normalize::wav_info(&path).ok()?;
    if info.sample_rate != NORMALIZED_SAMPLE_RATE
        || info.channels != 1
        || info.bits != 16
        || info.seconds <= 0.0
    {
        return None;
    }
    Some(Clip {
        path,
        seconds: info.seconds,
        sample_rate: info.sample_rate,
    })
}

/// Synthesizes (or reuses from the cache) and normalizes to 48 kHz mono s16 WAV.
pub fn speak(engine: &dyn Engine, req: &SpeechRequest) -> VoiceResult<Clip> {
    speak_in(&cache_dir(), engine, req, true)
}

pub(crate) fn speak_in(
    dir: &Path,
    engine: &dyn Engine,
    req: &SpeechRequest,
    prune: bool,
) -> VoiceResult<Clip> {
    if req.text.trim().is_empty() {
        return Err(VoiceError::new(
            "Narration text is empty; there is nothing to speak.",
        ));
    }
    fs::create_dir_all(dir).map_err(|error| {
        VoiceError::new(format!(
            "Cannot create the voice cache folder {}: {error}",
            dir.display()
        ))
    })?;
    if prune {
        prune_once(dir);
    }
    let engine_id = engine.id();
    let key = cache_key(&engine_id, req);
    let final_path = dir.join(format!("{key}.wav"));
    if let Some(clip) = cached_clip_in(dir, &engine_id, req) {
        touch(&final_path);
        return Ok(clip);
    }
    let _ = fs::remove_file(&final_path);
    let nonce = uuid::Uuid::new_v4().simple().to_string();
    let raw = dir.join(format!(".{key}.{nonce}.raw.wav"));
    let normalized = dir.join(format!(".{key}.{nonce}.norm.wav"));
    let result = (|| -> VoiceResult<Clip> {
        engine.synthesize(req, &raw)?;
        let metadata = fs::metadata(&raw).map_err(|_| {
            VoiceError::new("Voice engine produced empty audio (no file was written).")
        })?;
        if metadata.len() == 0 {
            return Err(VoiceError::new("Voice engine produced empty audio."));
        }
        let clip = normalize::normalize(&raw, &normalized)?;
        if clip.seconds <= 0.0 {
            return Err(VoiceError::new("Voice engine produced empty audio."));
        }
        fs::rename(&normalized, &final_path).map_err(|error| {
            VoiceError::new(format!(
                "Cannot save the voice clip {}: {error}",
                final_path.display()
            ))
        })?;
        Ok(Clip {
            path: final_path.clone(),
            seconds: clip.seconds,
            sample_rate: clip.sample_rate,
        })
    })();
    let _ = fs::remove_file(&raw);
    let _ = fs::remove_file(&normalized);
    result
}

fn touch(path: &Path) {
    if let Ok(file) = fs::OpenOptions::new().write(true).open(path) {
        let _ = file.set_modified(SystemTime::now());
    }
}

fn prune_once(dir: &Path) {
    static PRUNED: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    let pruned = PRUNED.get_or_init(|| Mutex::new(HashSet::new()));
    if let Ok(mut set) = pruned.lock()
        && !set.insert(dir.to_path_buf())
    {
        return;
    }
    prune_cache(dir, SystemTime::now(), CACHE_MAX_BYTES, CACHE_MAX_AGE);
}

/// Removes cached clips older than `max_age` and then the least recently used ones until the
/// remaining `.wav` files fit in `max_bytes`.
pub(crate) fn prune_cache(dir: &Path, now: SystemTime, max_bytes: u64, max_age: Duration) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut kept: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
    let mut total: u64 = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|extension| extension.to_str()) != Some("wav") {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        let modified = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        let age = now.duration_since(modified).unwrap_or(Duration::ZERO);
        if age > max_age {
            let _ = fs::remove_file(&path);
            continue;
        }
        let size = metadata.len();
        total += size;
        kept.push((modified, size, path));
    }
    if total > max_bytes {
        kept.sort_by_key(|(modified, _, _)| *modified);
        for (_, size, path) in kept {
            if total <= max_bytes {
                break;
            }
            if fs::remove_file(&path).is_ok() {
                total = total.saturating_sub(size);
            }
        }
    }
}

#[cfg(test)]
mod tests;
