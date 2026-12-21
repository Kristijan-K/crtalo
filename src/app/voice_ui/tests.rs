use super::*;
use crate::ai::{CommandVoice, HttpVoice, VoiceEngine, VoiceSettings};
use crate::app::tests::state;
use crate::scene::{Element, NarrationSettings, SceneSettings};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn temp_root(label: &str) -> PathBuf {
    let path = crate::test_folders::visible_root("voice-ui-tests")
        .join(format!("{label}-{}", uuid::Uuid::new_v4().simple()));
    fs::create_dir_all(&path).expect("temp folder");
    path
}

fn write_fixture(dir: &Path) -> PathBuf {
    let path = dir.join("fixture.wav");
    let sample_rate = 22_050u32;
    let frames = (sample_rate as f32 * 0.4).round() as usize;
    let data_bytes = frames * 2;
    let mut bytes = Vec::with_capacity(44 + data_bytes);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&((36 + data_bytes) as u32).to_le_bytes());
    bytes.extend_from_slice(b"WAVE");
    bytes.extend_from_slice(b"fmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&sample_rate.to_le_bytes());
    bytes.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(data_bytes as u32).to_le_bytes());
    for frame in 0..frames {
        let t = frame as f32 / sample_rate as f32;
        let sample = ((t * 440.0 * std::f32::consts::TAU).sin() * 8000.0) as i16;
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    fs::write(&path, bytes).expect("fixture");
    path
}

#[cfg(unix)]
fn write_script(dir: &Path, name: &str, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    fs::write(&path, format!("#!/bin/sh\n{body}")).expect("script");
    let mut permissions = fs::metadata(&path).unwrap().permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&path, permissions).unwrap();
    path
}

fn sh_quote(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"))
}

fn wait_until(s: &mut AppState, mut done: impl FnMut(&AppState) -> bool) {
    let start = Instant::now();
    loop {
        if done(s) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "async voice work did not finish"
        );
        std::thread::sleep(Duration::from_millis(20));
        s.poll_voice_ui();
    }
}

#[test]
fn default_voice_round_trips_through_voice_ui_draft_and_setter() {
    let mut s = state();
    s.voice_ui.open_from(&VoiceSettings {
        engine: VoiceEngine::Http,
        default_voice: Some("af_heart".into()),
        ..Default::default()
    });
    assert_eq!(s.voice_ui.default_voice.text, "af_heart");
    assert_eq!(
        s.voice_ui.settings_from_edits().default_voice.as_deref(),
        Some("af_heart")
    );

    // Whitespace is trimmed when reading edits.
    s.voice_ui.default_voice = TextEdit::new("  af_bella  ");
    assert_eq!(
        s.voice_ui.settings_from_edits().default_voice.as_deref(),
        Some("af_bella")
    );

    // Empty or whitespace-only clears default_voice to None.
    s.voice_ui.default_voice = TextEdit::new("   ");
    assert_eq!(s.voice_ui.settings_from_edits().default_voice, None);

    // set_settings_default_voice updates both draft and text field.
    s.set_settings_default_voice(Some("  am_adam "));
    assert_eq!(s.voice_ui.default_voice.text, "am_adam");
    assert_eq!(s.voice_ui.draft.default_voice.as_deref(), Some("am_adam"));
    s.set_settings_default_voice(None);
    assert_eq!(s.voice_ui.default_voice.text, "");
    assert_eq!(s.voice_ui.draft.default_voice, None);
}

#[test]
fn host_and_consent_rules_match_the_speech_engine() {
    assert_eq!(
        base_url_host("http://127.0.0.1:8880/v1"),
        Some(("127.0.0.1".into(), true))
    );
    assert_eq!(
        base_url_host("http://localhost:8880/v1/"),
        Some(("localhost".into(), true))
    );
    assert_eq!(
        base_url_host("http://[::1]:8880/v1"),
        Some(("::1".into(), true))
    );
    assert_eq!(
        base_url_host("https://api.openai.com/v1"),
        Some(("api.openai.com".into(), false))
    );
    assert_eq!(base_url_host("not a url"), None);

    let mut settings = VoiceSettings {
        engine: VoiceEngine::Http,
        http: HttpVoice {
            base_url: "https://api.openai.com/v1".into(),
            model: "gpt-4o-mini-tts".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    let refused = consent_error(&settings).expect("remote host is refused");
    assert!(refused.contains("api.openai.com"), "{refused}");
    assert!(refused.contains("not allowed"), "{refused}");
    settings.http.allowed_host = Some("api.openai.com".into());
    assert_eq!(consent_error(&settings), None);

    settings.http.base_url = "http://127.0.0.1:8880/v1".into();
    settings.http.allowed_host = None;
    assert_eq!(
        consent_error(&settings),
        None,
        "a loopback server needs no consent"
    );
}

#[test]
fn settings_draft_resets_consent_when_the_base_url_host_changes() {
    let mut s = state();
    s.voice_ui.open_from(&VoiceSettings {
        engine: VoiceEngine::Http,
        http: HttpVoice {
            base_url: "https://api.openai.com/v1".into(),
            model: "gpt-4o-mini-tts".into(),
            ..Default::default()
        },
        ..Default::default()
    });
    assert_eq!(s.voice_ui.consent_host().as_deref(), Some("api.openai.com"));
    assert!(!s.voice_ui.allowed_host_matches());
    s.toggle_voice_allow_host();
    assert!(s.voice_ui.allowed_host_matches());
    assert_eq!(
        s.voice_ui
            .settings_from_edits()
            .http
            .allowed_host
            .as_deref(),
        Some("api.openai.com")
    );
    // A different host starts unallowed.
    s.voice_ui.base_url = TextEdit::new("https://speech.example.com/v1");
    assert_eq!(
        s.voice_ui.consent_host().as_deref(),
        Some("speech.example.com")
    );
    assert!(!s.voice_ui.allowed_host_matches());
    assert_eq!(s.voice_ui.settings_from_edits().http.allowed_host, None);
    // A loopback server never keeps an allowance.
    s.voice_ui.base_url = TextEdit::new("http://127.0.0.1:8880/v1");
    assert_eq!(s.voice_ui.consent_host(), None);
    assert_eq!(s.voice_ui.settings_from_edits().http.allowed_host, None);
}

#[test]
fn applying_a_preset_fills_the_draft_fields_and_clears_a_stale_consent() {
    let mut s = state();
    s.voice_ui.open_from(&VoiceSettings {
        engine: VoiceEngine::Http,
        http: HttpVoice {
            base_url: "https://api.openai.com/v1".into(),
            model: "old-model".into(),
            key_env: Some("OLD_KEY".into()),
            allowed_host: Some("api.openai.com".into()),
            ..Default::default()
        },
        ..Default::default()
    });
    s.apply_voice_preset("openai");
    assert_eq!(s.voice_ui.draft.engine, VoiceEngine::Http);
    assert_eq!(s.voice_ui.base_url.text, "https://api.openai.com/v1");
    assert_eq!(s.voice_ui.model.text, "gpt-4o-mini-tts");
    assert_eq!(s.voice_ui.key_env.text, "OPENAI_API_KEY");
    assert_eq!(s.voice_ui.draft.http.allowed_host, None);
    assert!(!s.voice_ui.allowed_host_matches());
    let settings = s.voice_ui.settings_from_edits();
    assert_eq!(settings.http.base_url, "https://api.openai.com/v1");
    assert_eq!(settings.http.model, "gpt-4o-mini-tts");
    assert_eq!(settings.http.key_env.as_deref(), Some("OPENAI_API_KEY"));
    assert_eq!(settings.http.allowed_host, None);

    // Hosted server preset is always available; a missing local program is not applied.
    s.apply_voice_preset("kokoro");
    assert_eq!(s.voice_ui.base_url.text, "http://127.0.0.1:8880/v1");
    assert_eq!(s.voice_ui.model.text, "kokoro");
    assert_eq!(s.voice_ui.key_env.text, "");
    let before = s.voice_ui.draft.clone();
    s.apply_voice_preset("crtalo-no-such-preset");
    assert_eq!(s.voice_ui.draft, before);
}

#[test]
fn a_disallowed_host_is_refused_before_a_test_or_voice_list_thread_starts() {
    let mut s = state();
    s.snapshot_only = false;
    *s.settings.voice = VoiceSettings {
        engine: VoiceEngine::Http,
        http: HttpVoice {
            base_url: "https://speech.example.test/v1".into(),
            model: "voice-model".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    s.voice_ui.open_from(&s.settings.voice);
    s.test_voice_settings();
    assert!(
        !s.voice_ui.testing,
        "no worker may start for an unallowed host"
    );
    let status = s.voice_ui.test_status.clone().unwrap_or_default();
    assert!(status.contains("not allowed"), "{status}");
    assert!(status.contains("speech.example.test"), "{status}");

    s.refresh_presentation_voices();
    assert!(!s.voice_ui.presentation_voices_loading);
    let message = s
        .voice_ui
        .presentation_voices_message
        .clone()
        .unwrap_or_default();
    assert!(message.contains("not allowed"), "{message}");
    assert!(message.contains("speech.example.test"), "{message}");

    let mut scene = Element::new("scene", 0.0, 0.0);
    scene.id = "a".into();
    scene.scene = Some(SceneSettings {
        order: 1,
        narration: Some("Spoken line".into()),
        ..Default::default()
    });
    s.store.document.elements.push(scene);
    s.preview_narration_voice();
    assert!(!s.voice_ui.preview_busy);
    assert!(s.status.contains("not allowed"), "{}", s.status);
}

#[test]
fn preview_without_narration_or_engine_explains_what_is_missing() {
    let mut s = state();
    s.preview_narration_voice();
    assert!(s.status.contains("Add narration"), "{}", s.status);
    let mut scene = Element::new("scene", 0.0, 0.0);
    scene.id = "a".into();
    scene.scene = Some(SceneSettings {
        order: 1,
        narration: Some("Hello".into()),
        ..Default::default()
    });
    s.store.document.elements.push(scene);
    s.preview_narration_voice();
    assert!(s.status.contains("voice engine"), "{}", s.status);
}

#[cfg(unix)]
#[test]
fn settings_test_speaks_and_reports_seconds_from_the_cache() {
    let root = temp_root("test-button");
    let fixture = write_fixture(&root);
    let counter = root.join("runs.txt");
    let script = write_script(
        &root,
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
    let mut s = state();
    s.voice_ui.cache_dir_override = Some(root.join("cache"));
    s.voice_ui.open_from(&VoiceSettings {
        engine: VoiceEngine::Command,
        command: CommandVoice {
            program: script.to_string_lossy().into_owned(),
            args: vec!["--out".into(), "{out}".into()],
            list_voices: None,
            preset: None,
        },
        ..Default::default()
    });
    s.test_voice_settings();
    assert!(s.voice_ui.testing);
    wait_until(&mut s, |s| !s.voice_ui.testing);
    assert!(s.voice_ui.test_ok, "{:?}", s.voice_ui.test_status);
    let status = s.voice_ui.test_status.clone().unwrap();
    assert!(status.starts_with("Voice test:"), "{status}");
    assert!(status.contains("0."), "{status}");
    assert_eq!(fs::read_to_string(&counter).unwrap().lines().count(), 1);
    // The same test line comes from the cache without running the program again.
    s.test_voice_settings();
    wait_until(&mut s, |s| !s.voice_ui.testing);
    assert!(s.voice_ui.test_ok);
    assert_eq!(fs::read_to_string(&counter).unwrap().lines().count(), 1);
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn presentation_voices_load_asynchronously_from_the_engine() {
    let root = temp_root("voices");
    let script = write_script(
        &root,
        "fake-voice",
        "if [ \"$1\" = '--voices' ]; then printf 'af_heart\\naf_bella\\n'; exit 0; fi\nexit 1\n",
    );
    let mut s = state();
    s.snapshot_only = false;
    *s.settings.voice = VoiceSettings {
        engine: VoiceEngine::Command,
        command: CommandVoice {
            program: script.to_string_lossy().into_owned(),
            args: vec!["--out".into(), "{out}".into()],
            list_voices: Some(vec![
                script.to_string_lossy().into_owned(),
                "--voices".into(),
            ]),
            preset: None,
        },
        ..Default::default()
    };
    s.refresh_presentation_voices();
    assert!(s.voice_ui.presentation_voices_loading);
    wait_until(&mut s, |s| !s.voice_ui.presentation_voices_loading);
    assert_eq!(
        s.voice_ui.presentation_voices,
        vec!["af_heart".to_owned(), "af_bella".to_owned()]
    );
    assert_eq!(s.voice_ui.presentation_voices_message, None);
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn preview_speaks_the_first_narrated_scene_with_its_voice_and_rate() {
    let root = temp_root("preview");
    let fixture = write_fixture(&root);
    let log = root.join("args.txt");
    let script = write_script(
        &root,
        "fake-voice",
        &format!(
            "printf '%s\\n' \"$@\" > {}\n\
             out=''\n\
             while [ $# -gt 0 ]; do\n\
               if [ \"$1\" = '--out' ]; then out=\"$2\"; shift 2; continue; fi\n\
               shift\n\
             done\n\
             cp {} \"$out\"\n",
            sh_quote(&log),
            sh_quote(&fixture)
        ),
    );
    let mut s = state();
    s.voice_ui.cache_dir_override = Some(root.join("cache"));
    *s.settings.voice = VoiceSettings {
        engine: VoiceEngine::Command,
        command: CommandVoice {
            program: script.to_string_lossy().into_owned(),
            args: vec![
                "--voice".into(),
                "{voice}".into(),
                "--rate".into(),
                "{rate}".into(),
                "--out".into(),
                "{out}".into(),
            ],
            list_voices: None,
            preset: None,
        },
        ..Default::default()
    };
    let mut scene = Element::new("scene", 0.0, 0.0);
    scene.id = "a".into();
    scene.scene = Some(SceneSettings {
        order: 1,
        narration: Some("Hello from the first scene".into()),
        ..Default::default()
    });
    s.store.document.elements.push(scene);
    s.store.document.meta.narration = Some(NarrationSettings {
        voice: Some("af_heart".into()),
        rate: 1.15,
        ..Default::default()
    });
    s.preview_narration_voice();
    assert!(s.voice_ui.preview_busy, "preview starts in the background");
    wait_until(&mut s, |s| !s.voice_ui.preview_busy);
    assert!(s.voice_ui.preview_ok, "{:?}", s.voice_ui.preview_status);
    let status = s.voice_ui.preview_status.clone().unwrap();
    assert!(status.contains("Voice preview ready"), "{status}");
    let args = fs::read_to_string(&log).unwrap();
    assert!(args.contains("af_heart"), "{args}");
    assert!(args.contains("1.15"), "{args}");
    let cache = root.join("cache");
    let wavs: Vec<PathBuf> = fs::read_dir(&cache)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("wav"))
        .collect();
    assert_eq!(wavs.len(), 1);
    assert!(wavs[0].exists());
    assert!(
        status.contains(wavs[0].to_string_lossy().as_ref()),
        "the status names the cached WAV: {status}"
    );
    let _ = fs::remove_dir_all(&root);
}
