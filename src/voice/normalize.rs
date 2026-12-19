//! Audio normalization: every engine's output becomes a 48 kHz mono signed 16-bit WAV through
//! ffmpeg, and durations are read from the WAV header (no ffprobe).

use super::{Clip, NORMALIZED_SAMPLE_RATE, VoiceError, VoiceResult};
use crate::setup_assistant::find_program;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

const NORMALIZE_TIMEOUT: Duration = Duration::from_secs(120);

/// Finds ffmpeg on PATH, the same way the rest of Crtalo looks for helper programs.
pub(crate) fn ffmpeg() -> VoiceResult<PathBuf> {
    find_program(std::env::var_os("PATH").as_deref(), "ffmpeg").ok_or_else(|| {
        VoiceError::new(
            "ffmpeg was not found on PATH. Crtalo needs ffmpeg for narrated video and voice audio.",
        )
    })
}

/// Converts `input` to 48 kHz mono s16 WAV at `output` and returns its clip details.
pub(crate) fn normalize(input: &Path, output: &Path) -> VoiceResult<Clip> {
    let program = ffmpeg()?;
    let mut command = Command::new(&program);
    command
        .arg("-v")
        .arg("error")
        .arg("-y")
        .arg("-i")
        .arg(input)
        .arg("-ac")
        .arg("1")
        .arg("-ar")
        .arg(NORMALIZED_SAMPLE_RATE.to_string())
        .arg("-c:a")
        .arg("pcm_s16le")
        .arg(output)
        .stdin(Stdio::null());
    let result =
        crate::ai::output_with_timeout(&mut command, NORMALIZE_TIMEOUT).map_err(|error| {
            VoiceError::new(format!("ffmpeg could not convert the voice audio: {error}"))
        })?;
    if !result.status.success() {
        let stderr = String::from_utf8_lossy(&result.stderr);
        let detail = stderr
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or("ffmpeg failed");
        return Err(VoiceError::new(format!(
            "ffmpeg could not convert the voice audio: {detail}"
        )));
    }
    let info = wav_info(output)?;
    if info.data_bytes == 0 || info.seconds <= 0.0 {
        return Err(VoiceError::new("Voice engine produced empty audio."));
    }
    Ok(Clip {
        path: output.to_path_buf(),
        seconds: info.seconds,
        sample_rate: info.sample_rate,
    })
}

/// The parts of a WAV header the voice code needs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct WavInfo {
    pub sample_rate: u32,
    pub channels: u16,
    pub bits: u16,
    pub data_bytes: u32,
    pub seconds: f32,
}

/// Reads sample rate, channel count, bits per sample and duration from a WAV header.
pub(crate) fn wav_info(path: &Path) -> VoiceResult<WavInfo> {
    let mut file = File::open(path).map_err(|error| {
        VoiceError::new(format!(
            "Cannot read voice audio {}: {error}",
            path.display()
        ))
    })?;
    let file_len = file
        .metadata()
        .map_err(|error| {
            VoiceError::new(format!(
                "Cannot read voice audio {}: {error}",
                path.display()
            ))
        })?
        .len();
    let mut header = [0u8; 12];
    file.read_exact(&mut header).map_err(|_| {
        VoiceError::new(format!(
            "Voice audio {} is not a WAV file (header is short).",
            path.display()
        ))
    })?;
    if &header[0..4] != b"RIFF" || &header[8..12] != b"WAVE" {
        return Err(VoiceError::new(format!(
            "Voice audio {} is not a WAV file.",
            path.display()
        )));
    }
    let mut format: Option<(u16, u32, u16)> = None;
    let mut data_bytes: Option<u32> = None;
    loop {
        let mut chunk = [0u8; 8];
        match file.read_exact(&mut chunk) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(error) => {
                return Err(VoiceError::new(format!(
                    "Cannot read voice audio {}: {error}",
                    path.display()
                )));
            }
        }
        let size = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
        match &chunk[0..4] {
            b"fmt " => {
                if !(16..=1024).contains(&size) {
                    return Err(VoiceError::new(format!(
                        "Voice audio {} has an invalid WAV format chunk.",
                        path.display()
                    )));
                }
                let mut buffer = vec![0u8; size as usize];
                file.read_exact(&mut buffer).map_err(|_| {
                    VoiceError::new(format!(
                        "Voice audio {} has a truncated WAV format chunk.",
                        path.display()
                    ))
                })?;
                let channels = u16::from_le_bytes([buffer[2], buffer[3]]);
                let sample_rate = u32::from_le_bytes([buffer[4], buffer[5], buffer[6], buffer[7]]);
                let bits = u16::from_le_bytes([buffer[14], buffer[15]]);
                format = Some((channels, sample_rate, bits));
            }
            b"data" => {
                let position = file.stream_position().unwrap_or(0);
                let remaining = file_len.saturating_sub(position);
                let actual = u64::from(size).min(remaining) as u32;
                data_bytes = Some(actual);
                if format.is_some() {
                    break;
                }
                let skip = u64::from(size) + u64::from(size % 2);
                if file.seek(SeekFrom::Current(skip as i64)).is_err() {
                    break;
                }
            }
            _ => {
                let skip = u64::from(size) + u64::from(size % 2);
                if file.seek(SeekFrom::Current(skip as i64)).is_err() {
                    break;
                }
            }
        }
    }
    let Some((channels, sample_rate, bits)) = format else {
        return Err(VoiceError::new(format!(
            "Voice audio {} has no WAV format chunk.",
            path.display()
        )));
    };
    let Some(data_bytes) = data_bytes else {
        return Err(VoiceError::new(format!(
            "Voice audio {} has no WAV audio data.",
            path.display()
        )));
    };
    if channels == 0 || sample_rate == 0 || bits == 0 {
        return Err(VoiceError::new(format!(
            "Voice audio {} has an invalid WAV format.",
            path.display()
        )));
    }
    let bytes_per_frame = f32::from(channels) * (f32::from(bits) / 8.0);
    let seconds = if bytes_per_frame > 0.0 {
        data_bytes as f32 / (sample_rate as f32 * bytes_per_frame)
    } else {
        0.0
    };
    Ok(WavInfo {
        sample_rate,
        channels,
        bits,
        data_bytes,
        seconds,
    })
}
