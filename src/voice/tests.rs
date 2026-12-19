//! Voice module tests: a fake local program (a temporary script) and a local HTTP listener stand in
//! for real engines; no test makes an outbound network connection.

use super::presets;
use super::*;
use crate::ai::{CommandVoice, HttpVoice, Settings, VoiceEngine, VoiceSettings};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime};

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let path = crate::test_folders::visible_root("voice-tests")
            .join(format!("{label}-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&path).expect("create temp folder");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn sh_quote(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"))
}

#[cfg(unix)]
fn write_script(dir: &Path, name: &str, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    fs::write(&path, format!("#!/bin/sh\n{body}")).expect("write script");
    let mut permissions = fs::metadata(&path).unwrap().permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&path, permissions).unwrap();
    path
}

fn make_wav(sample_rate: u32, channels: u16, seconds: f32, frequency: f32) -> Vec<u8> {
    let frames = (sample_rate as f32 * seconds).round() as usize;
    let data_bytes = frames * channels as usize * 2;
    let mut bytes = Vec::with_capacity(44 + data_bytes);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&((36 + data_bytes) as u32).to_le_bytes());
    bytes.extend_from_slice(b"WAVE");
    bytes.extend_from_slice(b"fmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&channels.to_le_bytes());
    bytes.extend_from_slice(&sample_rate.to_le_bytes());
    bytes.extend_from_slice(&(sample_rate * u32::from(channels) * 2).to_le_bytes());
    bytes.extend_from_slice(&(channels * 2).to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(data_bytes as u32).to_le_bytes());
    for frame in 0..frames {
        let t = frame as f32 / sample_rate as f32;
        let sample = ((t * frequency * std::f32::consts::TAU).sin() * 8000.0) as i16;
        for _ in 0..channels {
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
    }
    bytes
}

fn write_fixture(dir: &Path) -> PathBuf {
    let path = dir.join("fixture.wav");
    fs::write(&path, make_wav(22_050, 2, 0.4, 440.0)).expect("write fixture");
    path
}

fn command_settings(program: &Path, args: &[&str]) -> VoiceSettings {
    VoiceSettings {
        engine: VoiceEngine::Command,
        command: CommandVoice {
            program: program.to_string_lossy().into_owned(),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            list_voices: None,
            preset: None,
        },
        ..VoiceSettings::default()
    }
}

#[cfg(unix)]
#[test]
fn placeholders_are_expanded_per_argument_and_a_semicolon_never_reaches_a_shell() {
    let dir = TempDir::new("placeholders");
    let fixture = write_fixture(dir.path());
    let recorded_args = dir.path().join("args.txt");
    let recorded_stdin = dir.path().join("stdin.txt");
    let marker = dir.path().join("marker");
    let script = write_script(
        dir.path(),
        "fake-voice",
        &format!(
            "printf '%s\\n' \"$@\" > {}\n\
             cat > {}\n\
             out=''\n\
             aiff=''\n\
             while [ $# -gt 0 ]; do\n\
               case \"$1\" in\n\
                 --out) out=\"$2\"; shift 2 ;;\n\
                 --aiff) aiff=\"$2\"; shift 2 ;;\n\
                 *) shift ;;\n\
               esac\n\
             done\n\
             if [ -n \"$aiff\" ]; then cp {} \"$aiff\"; else cp {} \"$out\"; fi\n",
            sh_quote(&recorded_args),
            sh_quote(&recorded_stdin),
            sh_quote(&fixture),
            sh_quote(&fixture)
        ),
    );
    let mut settings = command_settings(
        &script,
        &[
            "--out",
            "{out}",
            "--aiff",
            "{out_aiff}",
            "--voice",
            "{voice}",
            "--rate",
            "{rate}",
            "--inv-rate",
            "{inv_rate}",
            "--wpm",
            "{wpm}",
            "--text-file",
            "{text_file}",
            "--literal",
            "{unknown}",
        ],
    );
    settings.default_voice = Some("unused-default".into());
    let engine = super::engine(&settings).expect("engine");
    assert_eq!(engine.leaves_machine(), None);
    let voice = format!("v; touch {}", marker.display());
    let text = format!("Hello; touch {}", marker.display());
    let req = SpeechRequest {
        text: text.clone(),
        voice: Some(voice.clone()),
        rate: 2.0,
    };
    let out = dir.path().join("clip.wav");
    let aiff = out.with_extension("aiff");
    engine.synthesize(&req, &out).expect("synthesize");
    assert!(out.exists(), "AIFF output is moved to the WAV path");
    assert!(!aiff.exists());
    assert_eq!(fs::read(&out).unwrap(), fs::read(&fixture).unwrap());
    assert!(
        !marker.exists(),
        "a semicolon in an argument or text is not a shell command"
    );
    assert_eq!(fs::read_to_string(&recorded_stdin).unwrap(), text);
    let args: Vec<String> = fs::read_to_string(&recorded_args)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(args[0], "--out");
    assert_eq!(args[1], out.to_string_lossy());
    assert_eq!(args[2], "--aiff");
    assert_eq!(args[3], aiff.to_string_lossy());
    assert_eq!(args[4], "--voice");
    assert_eq!(args[5], voice);
    assert_eq!(args[6], "--rate");
    assert_eq!(args[7], "2");
    assert_eq!(args[8], "--inv-rate");
    assert_eq!(args[9], "0.5");
    assert_eq!(args[10], "--wpm");
    assert_eq!(args[11], "350");
    assert_eq!(args[12], "--text-file");
    assert!(args[13].ends_with(".txt"));
    assert!(
        !Path::new(&args[13]).exists(),
        "the text file is removed afterwards"
    );
    assert_eq!(args[14], "--literal");
    assert_eq!(args[15], "{unknown}");
}

#[cfg(unix)]
#[test]
fn default_voice_is_used_when_the_request_names_none() {
    let dir = TempDir::new("default-voice");
    let fixture = write_fixture(dir.path());
    let recorded = dir.path().join("voice.txt");
    let script = write_script(
        dir.path(),
        "fake-voice",
        &format!(
            "voice=''\n\
             out=''\n\
             while [ $# -gt 0 ]; do\n\
               case \"$1\" in\n\
                 --voice) voice=\"$2\"; shift 2 ;;\n\
                 --out) out=\"$2\"; shift 2 ;;\n\
                 *) shift ;;\n\
               esac\n\
             done\n\
             printf '%s' \"$voice\" > {}\n\
             cp {} \"$out\"\n",
            sh_quote(&recorded),
            sh_quote(&fixture)
        ),
    );
    let mut settings = command_settings(&script, &["--voice", "{voice}", "--out", "{out}"]);
    settings.default_voice = Some("default-speaker".into());
    let engine = super::engine(&settings).expect("engine");
    let req = SpeechRequest::new("Default voice please");
    let out = dir.path().join("clip.wav");
    engine.synthesize(&req, &out).expect("synthesize");
    assert_eq!(fs::read_to_string(&recorded).unwrap(), "default-speaker");
}

#[cfg(unix)]
#[test]
fn the_cache_hit_skips_the_program_and_normalizes_to_48khz_mono() {
    let dir = TempDir::new("cache");
    let fixture = write_fixture(dir.path());
    let counter = dir.path().join("runs.txt");
    let script = write_script(
        dir.path(),
        "fake-voice",
        &format!(
            "echo run >> {}\n\
             out=''\n\
             while [ $# -gt 0 ]; do\n\
               if [ \"$1\" = '--out' ]; then out=\"$2\"; shift 2; continue; fi\n\
               shift\n\
             done\n\
             cp {} \"$out\"\n",
            sh_quote(&counter),
            sh_quote(&fixture)
        ),
    );
    let settings = command_settings(&script, &["--out", "{out}"]);
    let engine = super::engine(&settings).expect("engine");
    let cache = dir.path().join("cache");
    let req = SpeechRequest::new("Cache me");
    let first = speak_in(&cache, engine.as_ref(), &req, false).expect("first speak");
    let info = normalize::wav_info(&first.path).expect("normalized WAV header");
    assert_eq!(info.sample_rate, 48_000);
    assert_eq!(info.channels, 1);
    assert_eq!(info.bits, 16);
    assert_eq!(first.sample_rate, 48_000);
    assert!((first.seconds - 0.4).abs() < 0.02, "{}", first.seconds);
    assert_eq!(counter_lines(&counter), 1);
    assert!(cached_clip_in(&cache, &engine.id(), &req).is_some());

    let second = speak_in(&cache, engine.as_ref(), &req, false).expect("cached speak");
    assert_eq!(second.path, first.path);
    assert_eq!(first.seconds, second.seconds);
    assert_eq!(
        counter_lines(&counter),
        1,
        "a cache hit must not run the program"
    );

    let mut changed_rate = req.clone();
    changed_rate.rate = 1.2;
    speak_in(&cache, engine.as_ref(), &changed_rate, false).expect("rate change speaks");
    assert_eq!(counter_lines(&counter), 2);
    let mut changed_text = req.clone();
    changed_text.text = "Different words".into();
    speak_in(&cache, engine.as_ref(), &changed_text, false).expect("text change speaks");
    assert_eq!(counter_lines(&counter), 3);
}

#[cfg(unix)]
fn counter_lines(path: &Path) -> usize {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.is_empty())
        .count()
}

#[test]
fn the_voice_cache_is_pruned_by_age_and_least_recently_used() {
    let dir = TempDir::new("prune");
    let now = SystemTime::now();
    let day = Duration::from_secs(24 * 60 * 60);
    let old = dir.path().join("old.wav");
    let recent = dir.path().join("recent.wav");
    let oldest_kept = dir.path().join("oldest-kept.wav");
    let newer = dir.path().join("newer.wav");
    let other = dir.path().join("notes.txt");
    for path in [&old, &recent, &oldest_kept, &newer, &other] {
        fs::write(path, vec![0u8; 100]).unwrap();
    }
    set_age(&old, now - 61 * day);
    set_age(&recent, now - day);
    set_age(&oldest_kept, now - 3 * day);
    set_age(&newer, now - 2 * day);
    prune_cache(dir.path(), now, 200, 60 * day);
    assert!(!old.exists(), "files older than 60 days are removed");
    assert!(
        !oldest_kept.exists(),
        "least recently used files are removed over the cap"
    );
    assert!(recent.exists());
    assert!(newer.exists());
    assert!(other.exists(), "non-WAV files are left alone");
}

fn set_age(path: &Path, modified: SystemTime) {
    let file = fs::OpenOptions::new().write(true).open(path).unwrap();
    file.set_modified(modified).unwrap();
}

#[test]
fn cues_split_sentences_wrap_lines_and_run_proportionally() {
    let text = "First sentence. Second one is here! Third?";
    let cues = cues(text, 10.0, 6.0);
    assert_eq!(cues.len(), 3);
    assert_eq!(cues[0].text, "First sentence.");
    assert_eq!(cues[1].text, "Second one is here!");
    assert_eq!(cues[2].text, "Third?");
    assert!((cues[0].start - 10.0).abs() < 1e-5);
    assert!((cues[2].end - 16.0).abs() < 1e-5);
    for pair in cues.windows(2) {
        assert!((pair[0].end - pair[1].start).abs() < 1e-5);
    }
    assert!(cues[0].end < cues[1].end && cues[1].end < cues[2].end);
    // Timing is proportional to character counts within the clip.
    let total: f32 = cues.iter().map(|cue| cue.text.chars().count() as f32).sum();
    for cue in &cues {
        let expected = 6.0 * cue.text.chars().count() as f32 / total;
        assert!((cue.end - cue.start - expected).abs() < 1e-4);
    }
}

#[test]
fn long_narration_wraps_to_42_character_lines_with_at_most_two_per_cue() {
    let words: Vec<String> = (0..60).map(|index| format!("word{index}")).collect();
    let text = words.join(" ");
    let cues = cues(&text, 0.0, 12.0);
    assert!(cues.len() > 1);
    let mut rebuilt = Vec::new();
    for cue in &cues {
        let lines: Vec<&str> = cue.text.split('\n').collect();
        assert!(
            (1..=2).contains(&lines.len()),
            "at most two lines: {lines:?}"
        );
        for line in lines {
            assert!(line.chars().count() <= 42, "line too long: {line}");
            rebuilt.extend(line.split_whitespace().map(str::to_owned));
        }
    }
    assert_eq!(rebuilt, words);
    assert!(cues.iter().all(|cue| cue.end > cue.start));
    assert!((cues.last().unwrap().end - 12.0).abs() < 1e-4);
}

#[test]
fn very_long_words_and_empty_text_are_handled() {
    assert!(cues("   \n\t ", 0.0, 5.0).is_empty());
    assert!(cues("Some text.", 0.0, 0.0).is_empty());
    let long_word = "a".repeat(100);
    let cues = cues(&long_word, 0.0, 4.0);
    assert!(!cues.is_empty());
    for cue in &cues {
        for line in cue.text.split('\n') {
            assert!(line.chars().count() <= 42);
        }
    }
    let joined: String = cues
        .iter()
        .flat_map(|cue| cue.text.chars().filter(|ch| *ch != '\n'))
        .collect();
    assert_eq!(joined, long_word);
    assert!((cues.last().unwrap().end - 4.0).abs() < 1e-4);
}

#[test]
fn narration_length_is_estimated_at_15_characters_per_second() {
    assert!((estimate_seconds(&"a".repeat(150)) - 10.0).abs() < 1e-4);
    assert_eq!(estimate_seconds(""), 0.0);
}

#[test]
fn missing_program_and_off_engine_name_what_to_fix() {
    let mut settings = VoiceSettings {
        engine: VoiceEngine::None,
        ..VoiceSettings::default()
    };
    let error = match super::engine(&settings) {
        Ok(_) => panic!("off engine must not build"),
        Err(error) => error.to_string(),
    };
    assert!(error.contains("Voice is off"), "{error}");

    settings.engine = VoiceEngine::Command;
    settings.command.program = "crtalo-no-such-voice-program".into();
    let error = match super::engine(&settings) {
        Ok(_) => panic!("missing program must not build"),
        Err(error) => error.to_string(),
    };
    assert!(error.contains("crtalo-no-such-voice-program"), "{error}");
    assert!(error.contains("not found"), "{error}");
}

#[cfg(unix)]
#[test]
fn empty_audio_from_a_program_is_an_error() {
    let dir = TempDir::new("empty");
    let script = write_script(
        dir.path(),
        "empty-voice",
        "out=''\n\
         while [ $# -gt 0 ]; do\n\
           if [ \"$1\" = '--out' ]; then out=\"$2\"; shift 2; continue; fi\n\
           shift\n\
         done\n\
         : > \"$out\"\n",
    );
    let settings = command_settings(&script, &["--out", "{out}"]);
    let engine = super::engine(&settings).expect("engine");
    let cache = dir.path().join("cache");
    let error = speak_in(&cache, engine.as_ref(), &SpeechRequest::new("quiet"), false)
        .expect_err("empty output must fail")
        .to_string();
    assert!(error.contains("empty audio"), "{error}");
}

#[cfg(unix)]
#[test]
fn a_timed_out_program_is_killed_and_reported() {
    let dir = TempDir::new("timeout");
    let pid_file = dir.path().join("pid");
    let script = write_script(
        dir.path(),
        "slow-voice",
        &format!("echo $$ > {}\nexec sleep 5\n", sh_quote(&pid_file)),
    );
    let stdin_path = dir.path().join("text.txt");
    fs::write(&stdin_path, "hello").unwrap();
    let stdin = fs::File::open(&stdin_path).unwrap();
    let start = Instant::now();
    let error = command::invoke(
        &script,
        &[],
        "slow-voice",
        stdin,
        Duration::from_millis(300),
    )
    .expect_err("slow program must time out")
    .to_string();
    assert!(error.contains("timed out"), "{error}");
    assert!(start.elapsed() < Duration::from_secs(3));
    let pid: u32 = fs::read_to_string(&pid_file)
        .expect("child wrote its pid")
        .trim()
        .parse()
        .expect("pid number");
    assert!(
        !crate::process::running(pid),
        "timed out child is killed and reaped"
    );
    let timeout = command::timeout_for(&"x".repeat(10));
    assert!((timeout.as_secs_f64() - 32.0).abs() < 1e-6);
}

#[test]
fn voices_are_listed_from_the_optional_program() {
    #[cfg(unix)]
    {
        let dir = TempDir::new("voices");
        let script = write_script(dir.path(), "list-voices", "printf 'alloy\\nnova\\n\\n'");
        let mut settings = command_settings(&script, &[]);
        settings.command.list_voices =
            Some(vec![script.to_string_lossy().into_owned(), "--list".into()]);
        let engine = super::engine(&settings).expect("engine");
        assert_eq!(engine.voices().unwrap(), vec!["alloy", "nova"]);
        settings.command.list_voices = None;
        let engine = super::engine(&settings).expect("engine");
        assert!(engine.voices().unwrap().is_empty());
    }
}

#[test]
fn presets_fill_the_settings_and_only_found_programs_are_available() {
    let ids: Vec<&str> = presets::presets().iter().map(|preset| preset.id).collect();
    assert_eq!(
        ids,
        vec![
            "piper",
            "espeak-ng",
            "say",
            "windows-sapi",
            "kokoro",
            "openai"
        ]
    );
    let mut settings = VoiceSettings::default();
    assert!(presets::apply("piper", &mut settings));
    assert_eq!(settings.engine, VoiceEngine::Command);
    assert_eq!(settings.command.program, "piper");
    assert_eq!(settings.command.preset.as_deref(), Some("piper"));
    assert!(settings.command.args.contains(&"{inv_rate}".to_owned()));
    assert!(settings.command.args.contains(&"{out}".to_owned()));

    assert!(presets::apply("openai", &mut settings));
    assert_eq!(settings.engine, VoiceEngine::Http);
    assert_eq!(settings.http.base_url, "https://api.openai.com/v1");
    assert_eq!(settings.http.model, "gpt-4o-mini-tts");
    assert_eq!(settings.http.key_env.as_deref(), Some("OPENAI_API_KEY"));
    assert_eq!(settings.http.allowed_host, None);

    assert!(presets::apply("kokoro", &mut settings));
    assert_eq!(settings.http.base_url, "http://127.0.0.1:8880/v1");
    assert!(!presets::apply("no-such-preset", &mut settings));

    for preset in presets::presets() {
        let expected = match preset.program {
            Some(program) => command::resolve_program(program).is_some(),
            None => true,
        };
        assert_eq!(preset.available(), expected, "{}", preset.id);
    }
}

#[test]
fn settings_gain_voice_defaults_and_round_trip() {
    let old: Settings = serde_json::from_str(r#"{"server":"local"}"#).unwrap();
    assert_eq!(old.voice.engine, VoiceEngine::None);
    assert!(old.voice.command.program.is_empty());
    assert_eq!(old.voice.default_voice, None);

    let partial: VoiceSettings = serde_json::from_str(
        r#"{"engine":"http","http":{"base_url":"http://127.0.0.1:8880/v1","model":"kokoro"},"default_voice":"af_heart"}"#,
    )
    .expect("partial voice settings load");
    assert_eq!(partial.engine, VoiceEngine::Http);
    assert_eq!(partial.default_voice.as_deref(), Some("af_heart"));
    assert_eq!(partial.http.model, "kokoro");
    assert_eq!(partial.command.preset, None);

    let mut full = Settings {
        voice: Box::new(partial),
        ..Settings::default()
    };
    full.voice.command.program = "piper".into();
    full.voice.command.args = vec!["--model".into(), "{voice}".into()];
    let text = serde_json::to_string(&full).unwrap();
    let back: Settings = serde_json::from_str(&text).unwrap();
    assert_eq!(back.voice, full.voice);
    assert_eq!(
        serde_json::to_value(VoiceEngine::Command).unwrap(),
        serde_json::json!("command")
    );
    assert_eq!(
        serde_json::to_value(VoiceEngine::None).unwrap(),
        serde_json::json!("none")
    );
}

#[test]
fn http_refuses_a_non_allowed_host_before_any_request() {
    let accepted = Arc::new(AtomicBool::new(false));
    let flag = accepted.clone();
    let (address_tx, address_rx) = mpsc::channel();
    let listener_thread = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .enable_time()
            .build()
            .expect("tokio runtime");
        runtime.block_on(async move {
            let listener = tokio::net::TcpListener::bind("0.0.0.0:0")
                .await
                .expect("bind local listener");
            address_tx.send(listener.local_addr().unwrap()).unwrap();
            if tokio::time::timeout(Duration::from_millis(350), listener.accept())
                .await
                .is_ok()
            {
                flag.store(true, Ordering::SeqCst);
            }
        });
    });
    let address = address_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let settings = VoiceSettings {
        engine: VoiceEngine::Http,
        http: HttpVoice {
            base_url: format!("http://0.0.0.0:{}/v1", address.port()),
            model: "tts-test".into(),
            ..HttpVoice::default()
        },
        ..VoiceSettings::default()
    };
    let engine = super::engine(&settings).expect("engine");
    assert_eq!(engine.leaves_machine().as_deref(), Some("0.0.0.0"));
    let dir = TempDir::new("http-refuse");
    let out = dir.path().join("out.wav");
    let error = engine
        .synthesize(&SpeechRequest::new("private narration"), &out)
        .expect_err("unallowed host must refuse")
        .to_string();
    assert!(error.contains("not allowed"), "{error}");
    assert!(error.contains("0.0.0.0"), "{error}");
    assert!(!out.exists());
    listener_thread.join().unwrap();
    assert!(
        !accepted.load(Ordering::SeqCst),
        "refused narration must not connect to the host"
    );
}

#[test]
fn http_loopback_posts_the_request_with_its_key_and_normalizes_the_reply() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind listener");
    let address = listener.local_addr().unwrap();
    let (request_tx, request_rx) = mpsc::channel();
    let server = std::thread::spawn(move || {
        use std::io::{Read, Write};
        let (mut stream, _) = listener.accept().expect("accept");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut buffer = Vec::new();
        let mut chunk = [0u8; 4096];
        let header_end = loop {
            let read = stream.read(&mut chunk).expect("read request");
            assert!(read > 0, "client closed before sending headers");
            buffer.extend_from_slice(&chunk[..read]);
            if let Some(position) = buffer.windows(4).position(|bytes| bytes == b"\r\n\r\n") {
                break position + 4;
            }
        };
        let headers = String::from_utf8_lossy(&buffer[..header_end]).to_string();
        let content_length = headers
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())
                    .flatten()
            })
            .unwrap_or(0);
        while buffer.len() < header_end + content_length {
            let read = stream.read(&mut chunk).expect("read body");
            assert!(read > 0, "client closed before sending the body");
            buffer.extend_from_slice(&chunk[..read]);
        }
        let body = buffer[header_end..header_end + content_length].to_vec();
        request_tx.send((headers, body)).unwrap();
        let wav = make_wav(22_050, 2, 0.3, 440.0);
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            wav.len()
        );
        stream.write_all(head.as_bytes()).unwrap();
        stream.write_all(&wav).unwrap();
        stream.flush().unwrap();
    });

    let dir = TempDir::new("http-loopback");
    let key_file = dir.path().join("key.txt");
    fs::write(&key_file, "s3cret-key\n").unwrap();
    let settings = VoiceSettings {
        engine: VoiceEngine::Http,
        http: HttpVoice {
            base_url: format!("http://127.0.0.1:{}/v1", address.port()),
            model: "tts-test".into(),
            key_file: Some(key_file),
            ..HttpVoice::default()
        },
        ..VoiceSettings::default()
    };
    let engine = super::engine(&settings).expect("engine");
    assert_eq!(
        engine.leaves_machine(),
        None,
        "loopback stays on this machine"
    );
    let cache = dir.path().join("cache");
    let req = SpeechRequest {
        text: "Hello there".into(),
        voice: Some("nova".into()),
        rate: 1.25,
    };
    let clip = speak_in(&cache, engine.as_ref(), &req, false).expect("speak over loopback");
    let info = normalize::wav_info(&clip.path).expect("normalized WAV header");
    assert_eq!(info.sample_rate, 48_000);
    assert_eq!(info.channels, 1);
    assert_eq!(info.bits, 16);
    assert!((clip.seconds - 0.3).abs() < 0.05, "{}", clip.seconds);
    server.join().unwrap();
    let (headers, body) = request_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let lower = headers.to_ascii_lowercase();
    assert!(lower.starts_with("post /v1/audio/speech "), "{headers}");
    assert!(
        lower.contains("authorization: bearer s3cret-key"),
        "{headers}"
    );
    let payload: serde_json::Value = serde_json::from_slice(&body).expect("JSON payload");
    assert_eq!(payload["model"], "tts-test");
    assert_eq!(payload["input"], "Hello there");
    assert_eq!(payload["voice"], "nova");
    assert_eq!(payload["response_format"], "wav");
    assert!((payload["speed"].as_f64().unwrap() - 1.25).abs() < 1e-6);
}
