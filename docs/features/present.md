# Presentation settings, scenes and speaker notes

The agent-facing craft guidance for building decks is in
[presentations.md](../../skills/crtalo/presentations.md); the exact `scenes` and
`export` arguments are in [function-reference.md](../../skills/crtalo/function-reference.md) and
[export-and-replay.md](../../skills/crtalo/export-and-replay.md). This page documents the
presentation settings panel, speaker notes, scene narration and their file format.

## Presentation settings UI

All slide/presentation controls live in one dedicated **Presentation settings** panel:

- **File menu → Presentation settings…** (`menu-presentation-settings`)
- **Scenes panel → Settings** (`scenes-presentation-settings`, next to Present)
- **Scenes panel → Speaker notes** on a scene row (`scene-notes-<n>`) opens it on that slide

The File menu itself is streamlined to document actions (New/Open/Recent/Save/Save as,
Show scenes, Replay drawing, History, Present F5, Presentation settings…, Export).
F5, Replay (Ctrl+R) and the other shortcuts are unchanged.

Stable keys in the panel (`presentation-settings-dialog`, scrolling body
`presentation-settings-scroll`):

| Area | Keys | Effect (each one undo step, saved in the drawing) |
|---|---|---|
| Live preview | `presentation-live-preview`, `presentation-preview-play`, `presentation-motion-play`, `presentation-motion-status`, `presentation-present` | A real miniature of the chosen slide (see below) that repaints after edits; Replay motion plays its transition and intro inline at the saved timings; Preview slide presents from it, Present (F5) from slide 1 |
| Timing | `presentation-slide-time-less/more/reset`, `presentation-slide-time` | Drawing default slide time (Auto = 5 s) |
| Timing | `presentation-auto-advance`, `presentation-loop` | Auto-advance on/off; loop back to slide 1 |
| Presenter bar | `presentation-controls-full/pages/none` | Saved starting bar (Full / Pages / Hidden); H still cycles it live, unsaved |
| Deck transition | `presentation-transition-slide/fade/glide/cut` | Saved deck default transition (`Slide`, `Fade`, `Glide` or `Cut`); updates every scene |
| Direction | `presentation-direction-left/right/up/down` | Forward `Slide` push direction (`Left`, `Right`, `Up` or `Down`; default `Left`) |
| Speed | `presentation-transition-duration-0.2s/0.35s/0.55s` | Transition duration preset (`0.2s`, `0.35s` or `0.55s`; default `0.35s` for Slide/Fade, `0.5s` for Glide) |
| Intro | `presentation-intro`, `presentation-intro-duration`, `presentation-intro-speed`, `presentation-intro-pencil` | Draw each slide's elements on entry, target length (1.5/3/6 s), pace (0.5/1/2x), animated pencil |
| This slide | `presentation-selected-transition` | Cycles `Slide`, `Fade`, `Glide`, `Cut` for the previewed slide |
| Slides list | `presentation-slide-<n>`, `presentation-slide-preview-<n>`, `presentation-slide-up-<n>`, `presentation-slide-down-<n>`, `presentation-slide-present-<n>` | Real miniature thumbnail (`scene-thumb-<id>`), name, transition/time/author/notes summary, reorder, present from here |
| Notes | `presentation-show-notes`, `presentation-notes-input`, `presentation-notes-save`, `presentation-notes-clear` | Saved show-by-default toggle and the per-slide notes editor |
| Narration | `presentation-narration-status`, `presentation-narration-voice`, `presentation-narration-voice-save`, `presentation-narration-voice-status`, `presentation-narration-voice-list`, `presentation-narration-voice-option-<n>`, `presentation-narration-rate-0.9`, `presentation-narration-rate-1.0`, `presentation-narration-rate-1.15`, `presentation-narration-preview`, `presentation-narration-preview-status`, `presentation-narration-input`, `presentation-narration-save`, `presentation-narration-from-notes`, `presentation-narration-clear` | Drawing voice, rate chips, async voice chips and preview, and the previewed slide's narration editor (spoken in narrated videos and exported, unlike notes) |
| Close | `presentation-settings-close`, Esc, click outside | Close (scrim) |

Slide miniatures are real renderings, not schematics: each scene's assigned elements are drawn
by the same renderer as the canvas (text, pictures with their redactions, ink, charts,
connectors and cards), fitted to the scene's rectangle with the presentation's own framing, on
the drawing's paper. They are bounded and cached: a miniature rebuilds only when the drawing,
the scene rectangle, the box size, the theme or a picture's decoded state changes, never on
pan, hover or scroll, and a panel of them shares one assignment pass. They update live after
edits and are never saved, painted or exported, and they never show speaker notes (only
assigned elements are drawn, and a scene element itself is never painted).
`presentation-motion-play` (`presentation-motion-status`) replays the previewed slide's actual
transition and intro inline in the live preview box at the saved timings: **Slide** pushes the
incoming slide over or beside the previous slide in the chosen direction, **Fade** cross-dissolves
between the two slide renders, and **Glide** moves the framing from the previous slide on the
canvas — each rendered as a canvas-independent stage effect for Slide/Fade — then the intro draws
the slide on from the same per-slide replay plan a presentation builds (honouring intro length,
speed and pencil); a **Cut**, or a first slide, lands at once and rests briefly. An edit, choosing
another slide or closing the panel stops it. The existing Preview slide button still presents for
real.
The Scenes panel rows show the same miniature (`scene-thumb-<id>`), the author (by you / by AI /
imported), and a Speaker notes button.

## Speaker notes

- One notes text per scene/slide, up to 4000 characters. Empty clears it.
- **Private by default.** Notes are stored on the (never painted) scene element. They are
  excluded from slide output and from every export (PNG/SVG/PDF/MP4/GIF) and from replays.
- During a presentation they are shown only when the presenter deliberately turns them on:
  the saved **Show notes on this screen while presenting** default, or for that presentation
  only with **N** (or the HUD **Notes** button, `present-notes-toggle`). Shown notes appear on
  the presenting screen itself, so everyone on that screen — the audience included — can see
  them; the card (`present-notes`) and the panel say so, and N hides it again. The
  per-presentation toggle is never saved. Notes still never enter the slide picture, the
  miniatures, any export or any recording of the slide.
- The presenter HUD keeps every control inside its panel down to narrow windows (900 px wide
  and below): the slide label gives way to the counter first, the controls never overflow.
- Editing notes in the panel (Save notes, or Enter in the field) is one undo step.

## Narration (spoken in videos)

Narration is the text a voice speaks over a scene in a **narrated video** (MP4, or burned captions in a GIF). It is a separate field from speaker notes:

- **Speaker notes are never exported.** Narration is saved in the drawing and exported: it is spoken, burned as captions when chosen, and written to `.srt`/`.vtt` subtitle files when asked. Writing narration never copies notes implicitly; **Copy from notes** is an explicit button (one undo step) and narration then lives on its own.
- One narration text per scene/slide, up to 4000 characters; empty clears it. In the panel's **NARRATION** section (below the notes for the previewed slide) the status line says "Spoken in narrated videos · exported" in contrast to the private notes, and the editor has **Save narration**, **Copy from notes** (enabled when the slide has notes) and **Clear**. Saving is one undo step.
- The drawing-level row in the same section sets **Voice** (a free-text engine voice id, with "Engine default" when empty; Save voice is one undo step), **Rate** chips 0.9×, 1.0× and 1.15× (one undo step each), and **Preview voice**. Voices are listed asynchronously from the configured engine when it offers a list (a speech server can); when it has none the panel says to type a voice id. **Preview voice** speaks the first narrated scene with the drawing's voice and rate into the clip cache, then plays it with `ffplay -nodisp -autoexit` when `ffplay` is on PATH; without `ffplay` the status names the cached WAV file.
- `lead_in` (silence before a scene's speech starts, 0–5 s, default 0.4) and `tail` (silence kept after it ends, 0–5 s, default 0.6) are drawing narration settings; the panel exposes voice and rate, and a program sets all four with `canvas.scenes({slides: {narration: {...}}})`.

### Voice settings

**Settings > AI & models** picks the engine every narrated export uses on this computer. Settings are per machine and are never saved in a drawing, so a drawing never chooses which program runs. You can also save a machine-level default voice id (`default_voice`), which MCP exports use when `voice: "default"` is requested (or when the drawing has no voice set).

- **None** is the default: narration is silent and no program runs or network request is made until an engine is chosen.
- **Local program** runs a program on this computer. Presets fill the program and arguments and stay editable; a command preset appears only when the program is found on PATH: **Piper** (`piper --model {voice} --length_scale {inv_rate} --output_file {out}`, text on stdin), **espeak-ng**, **macOS say** (writing AIFF, converted by ffmpeg) and **Windows SAPI**. Arguments are one per line and are passed without a shell. Placeholders: `{out}` (WAV path to write), `{out_aiff}` (the same path with `.aiff`), `{voice}`, `{rate}`, `{inv_rate}` (`1/rate`), `{wpm}` (`round(175*rate)`) and `{text_file}`; the text is also written to stdin.
- **Speech server** is an OpenAI-compatible `POST {base_url}/audio/speech` endpoint (OpenAI, Kokoro-FastAPI, LocalAI and similar). Presets: **Kokoro (local server)** at `http://127.0.0.1:8880/v1` and **OpenAI** (`gpt-4o-mini-tts`, key variable `OPENAI_API_KEY`). Fields are the server URL, model and key environment variable (the key itself is never saved). A non-loopback host shows "Narration text is sent to &lt;host&gt;" and is refused until **Allow sending narration text to &lt;host&gt;** is ticked; changing the host in the URL clears the permission. Loopback servers (`localhost`, `127.0.0.1`, `::1`) need no permission.
- **Test** speaks "Crtalo voice test" with the current settings and reports the clip length or the error. Every clip is normalized through local `ffmpeg` to 48 kHz mono 16-bit WAV and cached under `<data>/voice-cache` (default `~/.local/share/crtalo/voice-cache`; on first use of the cache the least-recently-used clips are pruned to 1 GiB and clips older than 60 days are removed). `ffmpeg` is needed for voice tests, previews, clip normalization and narrated exports.

### Exporting a narrated video

For MP4 and GIF of a drawing with narrated scenes, the Export dialog adds a **NARRATION** row with **Off / On** (`export-narration`, on by default when an engine is configured and off when none is), a summary such as "Narration: 5 scenes · about 1:12" (15 characters/second until clips are cached, exact once cached), and **Subtitles**: **Burned** (default on), **Track** and **.srt/.vtt** toggles (`export-subtitles-burned`, `export-subtitles-track`, `export-subtitles-files`). With a non-loopback speech server the dialog shows "Narration text is sent to &lt;host&gt;" in the warning colour. Starting an export with narration checks the voice settings and host permission, and requires the camera to follow **Scenes** ("Narration needs the camera on the scenes. Choose camera Scenes."); headless `crtalo.export` refuses a fixed camera the same way before any speech is synthesized or speech server contacted. Synthesis runs in the export worker before rendering, with progress "Speaking scene 3 of 5…".

- **Timing fits the speech.** A narrated scene's spoken span is the lead-in, its clip, and the tail. In Draw the hold after drawing is extended so the scene lasts at least that span (capped at 300 s, not at the ordinary 30 s hold); if a paced replay's drawing already takes longer, it is kept and the voice simply starts when its clip is placed. In Slides a narrated slide's time is the longer of its slide time and its speech; when a total length is requested, narrated slides keep their time and only the others are scaled. A requested total `seconds` is a minimum: if narration needs longer, the video is longer and no speech is cut, and the finished job's `notes` says so (for example `Narration needs 74 s; the video is 74 s, not 60 s.`). Each clip starts when the camera has arrived on its scene plus the lead-in (not mid-glide). The audio track is 48 kHz mono; clips are placed sample-accurately and encoded as AAC in the MP4.
- **Subtitles.** Narration is split into sentences, wrapped into lines of at most 42 characters and at most two lines per cue, timed in proportion to the characters of each cue within its clip. **Burned** draws the active cue as a centred lower-third dark box (70% black, larger text, at most 80% width) in the rendered frames; when scene `captions` are also on, the scene label moves to the top-left so they do not overlap. **Track** muxes a `mov_text` subtitle stream into the MP4. **.srt/.vtt** writes `<video name>.srt` and `<video name>.vtt` beside the MP4 with the same stem. Track and files apply to MP4; a GIF has no sound and skips them, and burned captions still appear if selected. The export notes that a GIF has no sound and narration is shown as captions only if burned.
- **Programmatic export.** `crtalo.export` takes `narration` (`true`/`false`), `subtitles` (a list of `burned`, `track`, `files`; `burned` when omitted and narration is on; `[]` for none) and `voice` (an override id). A fixed camera is refused with "Narration needs the camera on the scenes. Choose camera Scenes." before any synthesis or speech server contact. The job reports `progress: "speaking n/N"` while synthesizing, then its answer adds `narration: {scenes, seconds, engine, leaves_machine}` and, with files, `srt_path` and `vtt_path`; its `notes` carries the longer-length sentence when narration pushed the video past `seconds`. `crtalo.voices()` lists the engine, its voices and `leaves_machine`; `crtalo.narration_plan({id})` previews per-scene characters, cached or estimated seconds and starts. A remote speech server that is not allowed is refused before any request.
- **Caching.** A clip's cache key is the engine identity, voice, rate and text, so re-exporting the same video, changing other scenes, or switching styles does not speak again.

## File format and compatibility

- `SlideSettings.transition`, `SlideSettings.transition_direction` and
  `SlideSettings.transition_duration` are optional drawing-level fields for the deck transition
  (`slide`, `fade`, `glide` or `cut`), forward Slide push direction (`left`, `right`, `up` or
  `down`; default `left`) and transition duration in seconds (`0.15`–`1.5`; default `0.35` for
  Slide/Fade and `0.5` for Glide). Using `Slide` or `Fade` (or these fields) adds the feature tag
  **`scene-slide-transitions`** to `requires`, so older builds open the file read-only instead of
  dropping transition settings.
- `SceneSettings.notes` (`"notes"`, omitted when absent) and `SlideSettings.show_notes`
  (omitted when false) are new optional fields: older files load with no notes, defaults off.
- Either field in use adds the feature tag **`scene-speaker-notes`** to `requires`, so an older
  Crtalo refuses to edit (and thus cannot silently drop the notes) instead of losing data.
  Viewing/exporting a notes file in an older build still works. This build knows the tag.
- Narration is saved as `SceneSettings.narration` (`"narration"` on a scene, omitted when absent,
  up to 4000 characters) and `Meta.narration` (`"voice"`, `"rate"`, `"lead_in"`, `"tail"`, omitted
  when absent or at its default). These optional fields round-trip with the drawing and take
  their defaults when absent; `rate` is validated to 0.5–2.0 and `lead_in`/`tail` to 0–5 seconds.
  Voice settings (the engine and program or server) are in the per-machine settings file, not in
  the drawing.

## Script (`canvas.scenes`)

```json
{"set": [{"id": "intro", "label": "Opening", "transition": "slide"}]}
{"set": [{"id": "intro", "label": "Opening", "notes": "Welcome, then the agenda"}]}
{"set": [{"id": "intro", "notes": ""}]}            // clear notes
{"set": [{"id": "intro", "narration": "Welcome. Today we open the new line."}]}
{"set": [{"id": "intro", "narration": ""}]}        // clear narration
{"slides": {"transition": "slide", "transition_direction": "left", "transition_duration": 0.35}}
{"slides": {"show_notes": true, "auto_advance": true, "controls": "pages"}}
{"slides": {"narration": {"voice": "af_heart", "rate": 1.15, "lead_in": 0.4, "tail": 0.6}}}
{"slides": {"narration": {"voice": ""}}}           // back to the engine's default voice
```

`set[].transition` accepts `"slide"`, `"fade"`, `"glide"` or `"cut"`. `slides.transition` sets the
deck default and updates every existing scene (an explicit `set[].transition` in the same call
overrides it for that scene), `slides.transition_direction` (alias `direction`) accepts `"left"`,
`"right"`, `"up"` or `"down"` (default `"left"`), and `slides.transition_duration` accepts `0.15`–`1.5`
seconds (default `0.35` for Slide/Fade, `0.5` for Glide). New scenes without an explicit transition
inherit the deck's `slides.transition`. `set[].notes` (aliases `note`, `speaker_notes`) sets/clears
a scene's notes; omitting it keeps them. `set[].narration` (aliases `voiceover`, `voice_over`)
sets/clears its narration the same way. Listings return `notes` and `narration` (null when empty)
and `author` per scene, and `slides.transition`, `slides.transition_direction`,
`slides.transition_duration`, `slides.show_notes` and `slides.narration` (`voice`, `rate`,
`lead_in`, `tail`) for the drawing. Only the fields given in `slides.narration` change. Each call
is one revision and one undo step.

```js
// Service-level run: check the timing plan before exporting a narrated video.
return crtalo.narration_plan({id: '<drawing>'})
```

## Limitations

- Miniatures render a slide's assigned elements only; content that merely overlaps the scene
  rectangle from outside belongs to another slide (or none) and is not drawn, exactly as the
  slide assignment that drives intros assigns it. At the smallest row size, fine text is of
  course only a texture: judge words in the large live preview or the slide itself.
- **Slide** and **Fade** transitions render as canvas-independent stage effects between slide
  images in live presentations and the inline motion preview (MP4/GIF video exports currently treat
  them as cuts).
- The inline motion preview plays one slide's transition and intro; it is not a dress rehearsal
  of the whole deck (Preview slide / Present still do that). Slide, Fade and Glide transitions
  are shown from the previous slide; a cut or first slide lands at once and rests briefly.
- Notes are plain text (no formatting), shown on the presenting screen only during a live
  presentation, visible to everyone on that screen while shown; they never appear in slide
  pictures, miniatures, exports or recordings of the slide.
- Narration is plain text, spoken only when a narrated video is exported (live presenting has no
  audio playback) and saved in the drawing. There are no per-word timestamps, no recorded human
  voice and no background music; caption cue timing is proportional to character counts.
- Notes and narration only exist on real `scene` elements; a frames-only drawing presents as
  before with no per-slide notes or narration.
