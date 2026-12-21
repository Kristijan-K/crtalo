//! Local program speech engine. Arguments are expanded per argument and passed without a shell.

use super::{SpeechRequest, VoiceError, VoiceResult, hex_from_digest};
use crate::ai::CommandVoice;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

const BASE_TIMEOUT_SECONDS: f64 = 30.0;
const SECONDS_PER_CHAR: f64 = 0.2;
const VOICES_TIMEOUT: Duration = Duration::from_secs(15);

pub struct CommandEngine {
    program: String,
    args: Vec<String>,
    list_voices: Option<Vec<String>>,
    default_voice: Option<String>,
    resolved_program: PathBuf,
}

impl CommandEngine {
    pub(crate) fn from_settings(
        settings: &CommandVoice,
        default_voice: Option<String>,
    ) -> VoiceResult<Self> {
        let program = settings.program.trim();
        if program.is_empty() {
            return Err(VoiceError::new(
                "No voice program is set. Choose a preset or enter a program in Settings > AI & models.",
            ));
        }
        let resolved_program = resolve_program(program).ok_or_else(|| {
            VoiceError::new(format!(
                "Voice program \"{program}\" was not found. Install it or choose another program in Settings > AI & models."
            ))
        })?;
        Ok(Self {
            program: program.to_owned(),
            args: settings.args.clone(),
            list_voices: settings.list_voices.clone(),
            default_voice,
            resolved_program,
        })
    }

    fn effective_voice(&self, req: &SpeechRequest) -> String {
        req.voice
            .clone()
            .or_else(|| self.default_voice.clone())
            .unwrap_or_default()
    }
}

impl super::Engine for CommandEngine {
    fn id(&self) -> String {
        let mut hasher = Sha256::new();
        for arg in &self.args {
            hasher.update((arg.len() as u64).to_le_bytes());
            hasher.update(arg.as_bytes());
        }
        if let Some(voice) = &self.default_voice {
            hasher.update(b"default-voice");
            hasher.update((voice.len() as u64).to_le_bytes());
            hasher.update(voice.as_bytes());
        }
        let hash = hex_from_digest(hasher.finalize());
        format!("command:{}:{}", self.program, &hash[..16])
    }

    fn synthesize(&self, req: &SpeechRequest, out: &Path) -> VoiceResult<()> {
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
        let text_path = std::env::temp_dir().join(format!(
            "crtalo-voice-{}.txt",
            uuid::Uuid::new_v4().simple()
        ));
        let _text_guard = TempFile(text_path.clone());
        fs::write(&text_path, req.text.as_bytes()).map_err(|error| {
            VoiceError::new(format!(
                "Cannot write the narration text for the voice program: {error}"
            ))
        })?;
        let out_aiff = out.with_extension("aiff");
        let values = Placeholders {
            out: out.to_path_buf(),
            out_aiff: out_aiff.clone(),
            voice: self.effective_voice(req),
            rate: req.effective_rate(),
            text_file: text_path.clone(),
        };
        let args: Vec<String> = self
            .args
            .iter()
            .map(|argument| expand_argument(argument, &values))
            .collect();
        let stdin = fs::File::open(&text_path).map_err(|error| {
            VoiceError::new(format!(
                "Cannot open the narration text for the voice program: {error}"
            ))
        })?;
        invoke(
            &self.resolved_program,
            &args,
            &self.program,
            stdin,
            timeout_for(&req.text),
        )?;
        if !out.exists() && out_aiff.exists() {
            fs::rename(&out_aiff, out).map_err(|error| {
                VoiceError::new(format!(
                    "Cannot convert the voice program's AIFF output: {error}"
                ))
            })?;
        } else if out.exists() {
            let _ = fs::remove_file(&out_aiff);
        }
        let metadata = fs::metadata(out).map_err(|_| {
            VoiceError::new(format!(
                "Voice program \"{}\" produced no audio. Check its arguments in Settings > AI & models.",
                self.program
            ))
        })?;
        if metadata.len() == 0 {
            return Err(VoiceError::new(format!(
                "Voice program \"{}\" produced empty audio.",
                self.program
            )));
        }
        Ok(())
    }

    fn voices(&self) -> VoiceResult<Vec<String>> {
        let Some(list) = &self.list_voices else {
            return Ok(Vec::new());
        };
        let Some((program, args)) = list.split_first() else {
            return Ok(Vec::new());
        };
        if program.trim().is_empty() {
            return Ok(Vec::new());
        }
        let resolved = resolve_program(program).ok_or_else(|| {
            VoiceError::new(format!(
                "Voice list program \"{program}\" was not found. Check the voice settings."
            ))
        })?;
        let mut command = Command::new(&resolved);
        command.args(args);
        let output =
            crate::ai::output_with_timeout(&mut command, VOICES_TIMEOUT).map_err(|error| {
                VoiceError::new(format!("Cannot list voices with \"{program}\": {error}"))
            })?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let detail = stderr
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .unwrap_or("no error output");
            return Err(VoiceError::new(format!(
                "Voice list program \"{program}\" failed ({}): {detail}",
                output.status
            )));
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        Ok(stdout
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect())
    }

    fn leaves_machine(&self) -> Option<String> {
        None
    }
}

/// Resolves a configured program: a path with a separator is used directly, otherwise PATH is
/// searched with the same lookup the installer uses.
pub(crate) fn resolve_program(program: &str) -> Option<PathBuf> {
    let program = program.trim();
    if program.is_empty() {
        return None;
    }
    if Path::new(program).is_absolute()
        || program.contains('/')
        || program.contains('\\')
        || Path::new(program).components().count() > 1
    {
        let path = PathBuf::from(program);
        return path.is_file().then_some(path);
    }
    crate::setup_assistant::find_program(std::env::var_os("PATH").as_deref(), program)
}

struct TempFile(PathBuf);
impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

struct Placeholders {
    out: PathBuf,
    out_aiff: PathBuf,
    voice: String,
    rate: f32,
    text_file: PathBuf,
}

impl Placeholders {
    fn lookup(&self, name: &str) -> Option<String> {
        match name {
            "out" => Some(self.out.to_string_lossy().into_owned()),
            "out_aiff" => Some(self.out_aiff.to_string_lossy().into_owned()),
            "voice" => Some(self.voice.clone()),
            "rate" => Some(format_number(self.rate)),
            "inv_rate" => Some(format_number(1.0 / self.rate)),
            "wpm" => Some(format!("{}", (175.0 * self.rate).round() as i64)),
            "text_file" => Some(self.text_file.to_string_lossy().into_owned()),
            _ => None,
        }
    }
}

/// Expands `{name}` placeholders in one argument in a single pass; unknown placeholders stay as
/// written and values are never re-scanned for placeholders.
fn expand_argument(template: &str, values: &Placeholders) -> String {
    let mut expanded = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        expanded.push_str(&rest[..open]);
        let after = &rest[open..];
        if let Some(close) = after.find('}') {
            let name = &after[1..close];
            if let Some(value) = values.lookup(name) {
                expanded.push_str(&value);
                rest = &after[close + 1..];
                continue;
            }
        }
        expanded.push('{');
        rest = &after[1..];
    }
    expanded.push_str(rest);
    expanded
}

fn format_number(value: f32) -> String {
    let rounded = (value * 10000.0).round() / 10000.0;
    if (rounded.fract()).abs() < 0.00005 {
        format!("{}", rounded.round() as i64)
    } else {
        let mut text = format!("{rounded:.4}");
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
        text
    }
}

/// Local synthesis gets 30 seconds plus 0.2 seconds per character of narration.
pub(super) fn timeout_for(text: &str) -> Duration {
    Duration::from_secs_f64(BASE_TIMEOUT_SECONDS + SECONDS_PER_CHAR * text.chars().count() as f64)
}

pub(super) fn invoke(
    program: &Path,
    args: &[String],
    display_name: &str,
    stdin: fs::File,
    timeout: Duration,
) -> VoiceResult<()> {
    let mut command = Command::new(program);
    command.args(args);
    command.stdin(Stdio::from(stdin));
    let output = crate::ai::output_with_timeout(&mut command, timeout).map_err(|error| {
        if error.contains("timed out") {
            VoiceError::new(format!(
                "Voice program \"{display_name}\" timed out after {:.0} s. Check why it is slow or choose another voice engine.",
                timeout.as_secs_f64()
            ))
        } else {
            VoiceError::new(format!(
                "Cannot run voice program \"{display_name}\": {error}"
            ))
        }
    })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or("no error output");
        let detail: String = detail.chars().take(300).collect();
        return Err(VoiceError::new(format!(
            "Voice program \"{display_name}\" failed ({}): {detail}",
            output.status
        )));
    }
    Ok(())
}
