# Narrated explainer videos with a configurable voice (TTS)

Low-level design, 2026-12-19, `main` at `dc8c3ec`. Index and handoff contract: [five-features.md](five-features.md).

## 1. What and why

Crtalo already makes an explainer video's pictures: scenes, a camera that glides between them,
replay that draws each one, captions and slide timing. What is missing is the voice. This adds
**narration text per scene**, spoken by a **text-to-speech engine the person configures**, with the
video's timing **stretched to fit the speech**, and **subtitles** (burned into the picture, as a
soft track, and as `.srt`/`.vtt` files).

Constraints found in the code that shape the design:

- **Speaker notes are promised never to be exported** (`scene.rs:220-222`, `docs/features/present.md:56-57`,
  `src/view/presentation_settings.rs:7-8,179`). Narration is therefore a **separate field**. A
  one-click **Copy notes to narration** exists, but notes are never spoken implicitly.
- **Nothing leaves the machine by default** (`docs/privacy.md:5,15`). The default engine is a local
  program. A network engine is opt-in, named, and disclosed on every export that uses it.
- **There is no audio anywhere today.** Rune's `--video` writes video only (libx264, no audio input,
  `rune/src/tooling/record.rs:221`). Audio is added **after** the frames are rendered, by an
  ffmpeg mux in Crtalo.
- **Two processes must agree on timing.** The parent computes the length and frame count; the
  render child rebuilds `ScenePlan` from flags (`src/app/mod.rs:604-643`). Narration lengths reach
  the child through a file named by a new flag.

## 2. Data model

### 2.1 In the drawing (`src/scene.rs`)

`SceneSettings` (`:204`) gains:

```rust
/// Words spoken over this scene in a narrated video. Exported (unlike `notes`).
#[serde(default, skip_serializing_if = "Option::is_none")]
pub narration: Option<String>,
```

`Meta` gains `#[serde(default, skip_serializing_if = "Option::is_none")] pub narration: Option<NarrationSettings>`:

```rust
pub struct NarrationSettings {
    /// Voice id for this drawing, understood by the configured engine. Absent = engine default.
    pub voice: Option<String>,
    /// Speaking rate multiplier, 0.5..=2.0, default 1.0.
    pub rate: f32,
    /// Silence before a scene's narration starts, seconds, 0..=5, default 0.4.
    pub lead_in: f32,
    /// Silence kept after it ends before the next scene moves, seconds, 0..=5, default 0.6.
    pub tail: f32,
}
```

- `MAX_SCENE_NARRATION = 4000` chars (same as notes). Validation in `validate_element` for scene
  elements; numbers in range.
- **Feature tag** `SCENE_NARRATION_FEATURE = "scene-narration"` when any scene has non-blank
  narration or `meta.narration` is set. `drawing-fields.txt` lines; `merge/references.rs`
  `TEXT_PATHS`: `scene.narration`, `meta.narration.voice`.
- Runtime `scenes::Scene` (`src/scenes.rs:35`) gains `narration: Option<String>`; `scene_of` (`:140`)
  drops blank narration like notes; frames standing in for scenes have none.

### 2.2 In the person's settings (`src/ai.rs`, `ai::Settings` `:77`)

Settings are per machine, never in drawings (a drawing should not choose which program runs).

```rust
#[serde(default)]
pub voice: VoiceSettings,

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct VoiceSettings {
    /// "none" (default), "command", or "http".
    pub engine: VoiceEngine,
    pub command: CommandVoice,
    pub http: HttpVoice,
    /// Voice used when a drawing names none.
    pub default_voice: Option<String>,
}
pub struct CommandVoice {
    /// Program, resolved on PATH with `setup_assistant::find_program` (`setup_assistant.rs:2205`).
    pub program: String,
    /// Arguments. Placeholders: {out} (WAV path to write), {voice}, {rate}, {text_file}.
    /// Text is also written to stdin. No shell is involved.
    pub args: Vec<String>,
    /// Optional program+args that print one voice id per line (for the voice picker).
    pub list_voices: Option<Vec<String>>,
    /// Which preset filled this in, for the UI only.
    pub preset: Option<String>,
}
pub struct HttpVoice {
    /// OpenAI-compatible `POST {base_url}/audio/speech` (OpenAI, Kokoro-FastAPI, LocalAI, ...).
    pub base_url: String,
    pub model: String,
    /// Name of an environment variable or a file path holding the key. Never the key itself.
    pub key_env: Option<String>,
    pub key_file: Option<PathBuf>,
    /// Person confirmed that narration text is sent to this host. Reset when `base_url`'s host changes.
    pub allowed_host: Option<String>,
}
```

**Presets** (fill `CommandVoice`, editable afterwards; shown only when the program is found):

| Preset | program | args |
|---|---|---|
| Piper | `piper` | `--model {voice} --length_scale {inv_rate} --output_file {out}` (text on stdin) |
| espeak-ng | `espeak-ng` | `-v {voice} -s {wpm} -w {out} -f {text_file}` |
| macOS say | `say` | `-v {voice} -r {wpm} -o {out_aiff} -f {text_file}` (converted to WAV, below) |
| Windows SAPI | `powershell` | a fixed `-Command` script using `System.Speech` writing `{out}` |
| Kokoro (local server) | – | http engine with `base_url = http://127.0.0.1:8880/v1` |
| OpenAI | – | http engine, `model = gpt-4o-mini-tts`, `key_env = OPENAI_API_KEY` |

Derived placeholders: `{inv_rate} = 1/rate`, `{wpm} = round(175*rate)`, `{out_aiff}` = `{out}` with
`.aiff`.

## 3. The voice module (`src/voice/`, new)

```rust
pub trait Engine: Send + Sync {
    fn id(&self) -> String;                       // stable, for the cache key: "command:piper:<hash of args>"
    fn synthesize(&self, req: &SpeechRequest, out: &Path) -> Result<(), VoiceError>;
    fn voices(&self) -> Result<Vec<String>, VoiceError>;
    fn leaves_machine(&self) -> Option<String>;    // Some(host) for a non-loopback http engine
}
pub struct SpeechRequest { pub text: String, pub voice: Option<String>, pub rate: f32 }
pub struct Clip { pub path: PathBuf, pub seconds: f32, pub sample_rate: u32 }

pub fn engine(settings: &VoiceSettings) -> Result<Box<dyn Engine>, VoiceError>;
/// Synthesizes (or reuses from the cache) and normalizes to 48 kHz mono s16 WAV.
pub fn speak(engine: &dyn Engine, req: &SpeechRequest) -> Result<Clip, VoiceError>;
```

- `command.rs`: build `Command` from `program` + expanded `args` (placeholder expansion per argument,
  never a shell string), `process::hide_console`, text to stdin and to `{text_file}`, run with
  `ai::output_with_timeout` (`ai.rs:1253`), timeout `30 s + 0.2 s per character`, stderr into the
  error. The child's environment is the person's; no secrets are added.
- `http.rs`: `reqwest::blocking` (already a dependency), `POST {base_url}/audio/speech` with
  `{model, input, voice, speed: rate, response_format: "wav"}`, key from env/file into a bearer
  header, 60 s timeout, body capped at 64 MiB. **Refuses** when the host is not loopback and
  `allowed_host` is not that host.
- `normalize.rs`: every engine's output goes through
  `ffmpeg -v error -y -i IN -ac 1 -ar 48000 -c:a pcm_s16le OUT.wav` (ffmpeg is already required for
  MP4), then `seconds` is read from the WAV header (no ffprobe). Adds one `fn ffmpeg()` helper
  (PATH lookup via `find_program`, used by the new code; the existing bare `Command::new("ffmpeg")`
  sites stay as they are).
- **Cache**: `<data>/voice-cache/<sha256(engine.id, voice, rate, text)>.wav`, LRU-pruned to 1 GiB at
  start, files older than 60 days removed. Re-exports and edits to other scenes do not re-speak.
- `VoiceError` names what to fix: program missing, timeout, empty audio, HTTP status, host not
  allowed.

Tests (`src/voice/tests.rs`): a fake engine (`command` = the test binary itself in a hidden mode, or
`ffmpeg -f lavfi -i sine=duration={len}` where `{len}` is derived from the text length), asserting:
placeholders are expanded per argument and a `;` in text never reaches a shell; the cache hit skips
the program; the normalized WAV is 48 kHz mono; `http` refuses a non-allowed host before any
request (use a local `tokio` listener to prove no connection is made); timeouts kill the child.

## 4. Timing: fitting the video to the speech (`src/scene_plan.rs`)

- New input to `ScenePlan::new` (`:96`): `narration: &BTreeMap<String /*scene id*/, f32 /*seconds*/>`
  = `lead_in + clip.seconds + tail` per scene with narration.
- **Draw style** (`build_beats` `:295`): for a narrated scene, after computing move + draw + hold,
  extend the **hold** so `move + draw + hold >= narration`. If `ReplayPace::Duration` would make the
  draw longer than the narration, keep it (the voice waits in silence). `MAX_HOLD` (30 s) does not
  cap a narrated hold; cap at `MAX_NARRATED_SCENE = 300 s`.
- **Slides style** (`build_slides` `:409`, `allocate_slides` `:451`): slide time =
  `max(show_for, narration)`; under `Duration`, narrated slides are fixed and only the others are
  scaled.
- **`seconds` with narration** becomes a minimum: if the narration needs more, the video is longer
  and the answer says so ("Narration needs 74 s; the video is 74 s, not 60 s."). Never cut speech.
- **The child gets the same numbers**: the parent writes `narration-timing.json`
  `{scenes: {id: seconds}, cues: [...]}` beside the part file and passes
  `--replay-narration <path>`; `Headless::parse` (`src/app/headless.rs:57`) reads it into
  `Headless.narration`, and `app/mod.rs:604-643` passes it to `ScenePlan::new`.
  `segments::shared_arguments` must keep the flag (segment renders rebuild the same plan).
- `ScenePlan::scene_starts()` (`:239`) gives each scene's start; the clip for scene i starts at
  `start_i + move_i + lead_in` (narration begins when the camera has arrived, not mid-glide). Add
  `ScenePlan::narration_starts() -> Vec<(String, f32)>` returning exactly that, used by the mux and
  the captions.
- **Fix in passing**: `export_orch.rs:577` hard-codes `Style::Draw` in the speed path; use
  `motion.style`. Test `a_slides_export_by_speed_uses_the_slides_plan`.

Tests: `a_narrated_hold_is_stretched_to_the_speech`,
`a_narrated_slide_lasts_at_least_its_speech`, `seconds_is_a_minimum_when_narration_is_longer`,
`narration_starts_after_the_camera_arrives`, `the_child_plan_matches_the_parent_plan_with_narration`
(build both from the same flags; compare `duration()` and `scene_starts()`).

## 5. Audio track and mux (`src/canvas_api/render.rs`)

In `video()` (`:346`) **after** `run()` and **before** `fs::rename(&part, out)` (`:388-390`); same
for `chrome::video` (`render/chrome.rs:132`) and the segmented path (after `segments::concat`):

1. **Build the track in Rust**: allocate `duration * 48000` samples of silence (i16 mono), copy each
   normalized clip's samples in at `narration_starts`, clamp, write `narration.wav`. No ffmpeg
   filter graph, exact sample placement, trivially testable.
2. **Mux**:
   `ffmpeg -v error -y -i part.mp4 -i narration.wav [-i cues.srt] -map 0:v -map 1:a [-map 2:s]
   -c:v copy -c:a aac -b:a 160k [-c:s mov_text -metadata:s:s:0 language=und] -movflags +faststart
   -shortest muxed.mp4`, then rename over `part.mp4`. Timeout 120 s, like `segments::JOIN_TIMEOUT`.
3. **GIF** (`gif()` `:398`): renders the MP4 without audio (skip steps 1–2), burned captions still
   apply; the answer carries a note "GIF has no sound; narration is shown as captions only if
   captions are burned."

Test (`tests/headless_render.rs`): `a_narrated_mp4_has_an_audio_stream_aligned_to_its_scenes`
(fake engine; `ffmpeg -i out.mp4 -map 0:a -f s16le -` and find the first non-silent sample within
±1 frame of the expected scene start).

## 6. Captions and subtitles

`NarrationCaptions { Off, Burned, Track, Files }` (combinable as flags: `burned`, `track`, `files`).

- **Cues** (`src/voice/cues.rs`): split each narration into sentences, then into lines of ≤ 42
  characters, at most 2 lines per cue; cue time is proportional to characters within the clip
  (good enough without word timestamps; an engine that returns timestamps can replace it later).
  `fn cues(text, start, seconds) -> Vec<Cue { start, end, text }>`.
- **Burned**: the child reads the cues from `narration-timing.json` and `scene_frame::frame`
  (`src/scene_frame.rs:25`) draws the active cue as a centred lower-third box (dark 70% backdrop,
  `CAPTION_PX * 1.1`, max 80% width), using the same element pushing as scene captions (`:~70`).
  When scene captions are also on, the scene caption moves to the top-left.
- **Track**: `mov_text` stream (step 5.2). **Files**: `<name>.srt` and `<name>.vtt` written beside
  the MP4 with the same stem; the export answer lists `srt_path` and `vtt_path`.

## 7. Editor UI

- **Presentation settings** (`src/view/presentation_settings.rs`, notes section `:418-480`): a
  **Narration** section per slide under the notes: a multi-line input
  (`presentation-narration-input`), **Save** (`presentation-narration-save`), **Copy from notes**
  (`presentation-narration-from-notes`, enabled when notes exist), and a status line
  "Spoken in narrated videos · exported" in contrast to "never exported" for notes.
  App side next to `save_scene_notes_edit` (`src/app/scene_edit.rs:544`).
- **Drawing-level row**: Voice (picker filled by `engine.voices()` asynchronously, or free text),
  Rate chips 0.9 · 1.0 · 1.15, and a **Preview voice** button that speaks the first narrated scene
  to the cache and plays it with `ffplay -nodisp -autoexit` when present (Crtalo has no audio
  output of its own; without `ffplay` the button says where the WAV is).
- **Export dialog** (`src/view/export.rs`, `camera_row` `:424`, `style_row` `:475`): for MP4/GIF
  when any scene has narration, a **NARRATION** row: **Off · On** (key `export-narration`), and
  Subtitles: **Burned · Track · .srt/.vtt** toggles. Before export the dialog shows
  "Narration: 5 scenes · about 1:12" (estimate at 15 chars/s until clips are cached, then exact).
  With an http engine whose host is not loopback, the row shows "Narration text is sent to
  api.openai.com" in the warning colour.
  State in `ExportState` (`src/app/export.rs:55`), into `request()` (`:835`); synthesis runs in
  `export_worker` (`:932`) before the render starts, with progress "Speaking scene 3 of 5…".
- **Settings** (`src/view/modal.rs`): a new section **Voice** in `SETTINGS_SECTIONS` (`:782`, the
  array grows 7 → 8; update the jump keys at `:1893`, `:2103` and `src/tutorial_demo.rs:2021`):
  engine radio (None · Local program · Speech server), preset picker (only found programs),
  program/args fields, base URL/model/key-env fields, **Test** (speaks "Crtalo voice test" and
  reports seconds or the error), and for a non-loopback server an explicit
  **Allow sending narration text to <host>** checkbox that writes `allowed_host`.

## 8. Script / MCP

- `canvas.scenes` (`src/canvas_api/scenes.rs`): `set[].narration` (aliases `voiceover`,
  `voice_over`) beside `notes` (`SET_FIELDS` `:31-42`, apply at `:376-403`, listing at `:568`);
  `slides`-level `narration: {voice, rate, lead_in, tail}` in `SLIDES_FIELDS` (`:43-53`).
- `crtalo.export` (`headless/export_orch.rs:180-204`): `narration: true|false` (default: true when
  the drawing has narration **and** the service's settings have an engine; otherwise false with a
  note), `subtitles: ['burned','track','files']`, `voice` (override). The job (`:690-757`) runs the
  synthesis inside the worker thread; `crtalo.wait` reports `progress: "speaking 2/5"`; the answer
  adds `narration: {scenes, seconds, engine, leaves_machine}` and `srt_path`/`vtt_path`.
- New service function `crtalo.voices()` → `{engine, voices, leaves_machine}` and
  `crtalo.narration_plan({id})` → per scene `{id, label, chars, seconds (cached or estimated),
  starts}` and the total: lets an agent check timing without rendering. Registry + both engines +
  `functions.md` example + service-level test (handoff rule 5).
- Skill `skills/crtalo/presentations.md`: a "Narrated video" section: write narration as spoken
  language (short sentences, no bullet syntax, spell out abbreviations), one idea per scene,
  60–160 words per scene, never copy speaker notes unless asked, check with
  `crtalo.narration_plan` before exporting.

## 9. Privacy and docs

- `docs/privacy.md`: new bullet **Narration**: local program by default (runs on this computer; its
  own behaviour is its own); a speech server on another host receives the narration text of the
  scenes being exported, only after the person allowed that host in Settings; the key is read from
  the named environment variable or file and never saved by Crtalo; spoken audio is cached in
  `<data>/voice-cache` and can be deleted.
- `docs/features/present.md`: notes vs narration (notes still never exported).
- `docs/cli.md`: document `--replay-narration` with the other replay flags (and the ones the
  research found undocumented: `--replay-camera`, `--replay-style`, `--replay-captions`,
  `--replay-rest`, `--replay-hold`).

## 10. Not in this change

- Recording your own voice; background music; per-word timestamps; lip-synced avatars.
- Narration playback in the live presentation (Rune has no audio output).
- An AI "write narration" button: an Ask AI prompt already does it with the skill guidance.

## 11. Work packages

| Id | Title | Owns | Depends | Size |
|---|---|---|---|---|
| **NV1** | Narration data + `canvas.scenes` + presentation-settings UI | `src/scene.rs` (field, meta, tag, validation), `src/scenes.rs`, `src/canvas_api/scenes.rs`, `src/view/presentation_settings.rs`, `src/app/scene_edit.rs`, `drawing-fields.txt`, `merge/references.rs` paths | – | medium |
| **NV2** | Voice module: engines, presets, normalize, cache, cues | `src/voice/` (new), `src/ai.rs` (`VoiceSettings` only) | – | hard |
| **NV3** | Settings → Voice section, Test, host consent | `src/view/modal.rs`, `src/app/settings*` handlers, `src/tutorial_demo.rs` jump key | NV2 | medium |
| **NV4** | Timing + child flag + audio track + mux + burned captions + srt/vtt | `src/scene_plan.rs`, `src/scene_frame.rs`, `src/app/headless.rs`, `src/app/mod.rs` (plan construction only), `src/canvas_api/render.rs`, `render/chrome.rs`, `segments.rs`, `tests/headless_render.rs`, the `export_orch.rs:577` fix | NV1, NV2 | hard |
| **NV5** | Export dialog + `crtalo.export` args + `crtalo.voices` / `narration_plan` | `src/view/export.rs`, `src/app/export.rs`, `src/canvas_api/headless/export_orch.rs`, `registry.rs`, `schema.rs`, `functions_doc.rs`, service tests | NV4 | medium |
| **NV6** | Docs, privacy, skill | `docs/privacy.md`, `docs/features/present.md`, `docs/features.md` (Replay section), `docs/cli.md`, `skills/crtalo/{presentations,export-and-replay,function-reference}.md`, `CHANGELOG.md` | NV3, NV5 | mechanical |

NV1 and NV2 start together. Acceptance: a five-scene drawing with narration exports with Piper to
an MP4 whose audio starts within one frame of each scene's arrival, with burned captions and
`.srt`/`.vtt` files; re-export is instant from the cache; with an OpenAI-compatible server on
`127.0.0.1` it works without consent and on a remote host it refuses until the host is allowed.
