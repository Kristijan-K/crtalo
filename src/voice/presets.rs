//! Built-in voice presets. Command presets only appear when their program is found; HTTP presets
//! point at an OpenAI-compatible `/audio/speech` server.

use crate::ai::{CommandVoice, HttpVoice, VoiceEngine, VoiceSettings};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoicePreset {
    pub id: &'static str,
    pub name: &'static str,
    pub program: Option<&'static str>,
    pub args: &'static [&'static str],
    pub base_url: Option<&'static str>,
    pub model: Option<&'static str>,
    pub key_env: Option<&'static str>,
}

impl VoicePreset {
    /// Whether this preset can be offered here: command presets need their program on PATH;
    /// HTTP presets are always listed (the server is configured by the person).
    pub fn available(&self) -> bool {
        match self.program {
            Some(program) => super::command::resolve_program(program).is_some(),
            None => true,
        }
    }

    /// Fills the voice settings from this preset, leaving them editable afterwards.
    pub fn apply(&self, settings: &mut VoiceSettings) {
        if let Some(program) = self.program {
            settings.engine = VoiceEngine::Command;
            settings.command = CommandVoice {
                program: program.to_owned(),
                args: self.args.iter().map(|arg| (*arg).to_owned()).collect(),
                list_voices: None,
                preset: Some(self.id.to_owned()),
            };
        } else {
            settings.engine = VoiceEngine::Http;
            settings.http = HttpVoice {
                base_url: self.base_url.unwrap_or_default().to_owned(),
                model: self.model.unwrap_or_default().to_owned(),
                key_env: self.key_env.map(str::to_owned),
                key_file: None,
                allowed_host: None,
            };
        }
    }
}

const SAPI_SCRIPT: &str = "Add-Type -AssemblyName System.Speech; $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; $text = [System.IO.File]::ReadAllText('{text_file}'); if ('{voice}' -ne '') { $s.SelectVoice('{voice}') }; $s.SetOutputToWaveFile('{out}'); $s.Speak($text); $s.Dispose()";

const PRESETS: &[VoicePreset] = &[
    VoicePreset {
        id: "piper",
        name: "Piper",
        program: Some("piper"),
        args: &[
            "--model",
            "{voice}",
            "--length_scale",
            "{inv_rate}",
            "--output_file",
            "{out}",
        ],
        base_url: None,
        model: None,
        key_env: None,
    },
    VoicePreset {
        id: "espeak-ng",
        name: "espeak-ng",
        program: Some("espeak-ng"),
        args: &[
            "-v",
            "{voice}",
            "-s",
            "{wpm}",
            "-w",
            "{out}",
            "-f",
            "{text_file}",
        ],
        base_url: None,
        model: None,
        key_env: None,
    },
    VoicePreset {
        id: "say",
        name: "macOS say",
        program: Some("say"),
        args: &[
            "-v",
            "{voice}",
            "-r",
            "{wpm}",
            "-o",
            "{out_aiff}",
            "-f",
            "{text_file}",
        ],
        base_url: None,
        model: None,
        key_env: None,
    },
    VoicePreset {
        id: "windows-sapi",
        name: "Windows SAPI",
        program: Some("powershell"),
        args: &["-Command", SAPI_SCRIPT],
        base_url: None,
        model: None,
        key_env: None,
    },
    VoicePreset {
        id: "kokoro",
        name: "Kokoro (local server)",
        program: None,
        args: &[],
        base_url: Some("http://127.0.0.1:8880/v1"),
        model: Some("kokoro"),
        key_env: None,
    },
    VoicePreset {
        id: "openai",
        name: "OpenAI",
        program: None,
        args: &[],
        base_url: Some("https://api.openai.com/v1"),
        model: Some("gpt-4o-mini-tts"),
        key_env: Some("OPENAI_API_KEY"),
    },
];

/// Every built-in preset, in picker order.
pub fn presets() -> &'static [VoicePreset] {
    PRESETS
}

/// Looks up one preset by id.
pub fn find(id: &str) -> Option<&'static VoicePreset> {
    PRESETS.iter().find(|preset| preset.id == id)
}

/// Applies a preset by id; returns false when the id is unknown.
pub fn apply(id: &str, settings: &mut VoiceSettings) -> bool {
    match find(id) {
        Some(preset) => {
            preset.apply(settings);
            true
        }
        None => false,
    }
}
