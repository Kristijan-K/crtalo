# Presentations and slide decks

Use this reference to turn a drawing into a presentation people can follow: scene-framed slides, a presenter view in the app, a slideshow video, or a PDF with one page per scene. Mechanics (every `canvas.scenes` and `crtalo.export` argument) are in `export-and-replay.md`; this reference is the craft on top of them, including the app's Presentation settings panel and speaker notes. A worked four-slide build is in `scripting.md` under "Worked examples".

## Structure

- One message per slide. The title states the message ("Pilot costs a fixed fee"), the body carries the evidence. If a slide needs a second message, it is two slides.
- Three to five body lines per slide at most. Each line is one claim, a short clause, not a paragraph. Detail that does not fit goes in a speaker note, a following slide, or an appendix scene — not in smaller text.
- Keep the same layout on every slide: frame at the same size, title in the same slot, body starting at the same height, same margins. The audience should never have to find where the words are.
- Order scenes so each title alone tells the story when read in sequence. Number nothing by hand in the title text; scene order and the HUD do that.
- Leave elements outside every scene only on purpose: they appear in the closing overview of a replay (or the first slide, or not at all — `rest` in `crtalo.export`). A stray label outside a scene is a defect, not a bonus slide.

## Framing each scene

1. Lay chapters apart on the canvas with empty space between them. On a wide page, 1280×720 frames with a gap between them are a reliable slide size.
2. Frame with `canvas.scenes({set})` (or its `suggest` preview and apply for chapters that already exist), one scene per slide, in order. Give each scene a short `label`: it is the caption and HUD text, so write it for an audience, not as an id.
3. `canvas.look` with `crop` set to each scene id. A scene rectangle that cuts a title, crops a chart axis or includes the neighbouring slide's edge will fail in presentation even if the whole-canvas look was fine. For a quick pass over the whole deck, one `canvas.look({contact_sheet: true})` returns every scene (at most 12, replay order; frames when there are no scenes) as one labelled grid — set `columns` (1–6) and `scenes` for a subset — then look at any problem scene on its own.
4. An element belongs to the lowest-numbered scene containing its centre. Keep centres well inside the intended scene.

Example — one scene per frame, timed as slides:

```js
canvas.scenes({ set: [
  { id: 'scene0', at: [0, 0], box: [1280, 720], label: 'Why now', show_for: 6 },
  { id: 'scene1', at: [1440, 0], box: [1280, 720], label: 'The plan', show_for: 6 },
] });
```

## Timing and transitions

- `show_for` per scene (0.5–120 s) or one default for all scenes with `slides.show_for` (5 s when unset). Rehearsal beats export settings: a slide that needs a chart explained needs longer than a divider.
- `transition` is `glide` (the default feel), `cut`, `slide` or `fade`. Set a deck-wide default with `slides.transition` (plus `transition_direction` / alias `direction`: `left`, `right`, `up`, `down`, default `left`; `transition_duration`: `0.15–1.5` s, default `0.35` Slide/Fade, `0.5` Glide), or override per scene in `set[].transition`. Use cut between unrelated chapters and glide/slide/fade within one argument; do not alternate randomly. MP4/GIF exports currently render `slide`/`fade` as cuts.
- Slide intros are off by default and stay off unless the presenter asked for a draw-in: `slides.intro`, with `intro_duration` (default 3), `intro_speed` (default 1) and `intro_pencil` (default true), effective length clamped to 0.35–12 s. An intro plays only that scene's elements. Configure with `canvas.scenes({slides: {...}})` in a program, or in the app's Presentation settings panel (below).
- `hold` (0–30 s) paces a drawing replay; `show_for` paces a presentation and a slideshow. Do not set both expecting them to add up — see `export-and-replay.md`.

## Sequencing flows & effects by scene

Connector flow is a style property of an arrow or line: `dots` (default), `dashes`, `comet`, `pulse`, `surge`, `beam`, `chevrons`, `tracer`, or `glow`, with optional `end_color` gradient and `width_pulse` (`0`–`1`). Use it on the few connectors that carry the story, not on every arrow. Non-scene elements also support attachable `effect` (Tier A overlays: `orbit`, `ripple`, `glow`, `sheen`, `vortex`, `highlight`; Tier B live transforms: `trace`, `boil`, `breathe`, `float`) with triggers `always`, `enter`, `arrival` (reacts to incoming flowing connector pulses), or `click`. Set both on `canvas.shapes`/`canvas.draw` or with `canvas.revise` `style` (see `architecture.md` and `function-reference.md` for all fields).

- **Scene cues.** A flow or effect with `scenes: ['s2']` runs only while one of those scenes is the current slide in a presentation, or on screen in a scene replay or slideshow video. It starts `delay` seconds after the slide lands (a glide, slide or fade lands before the delay starts; a `cut` lands at once). Without `scenes`, it runs for the whole presentation or video after its `delay`, regardless of the current slide.
- **Order on one stage.** Give the first arrow a flow on the first slide and the next arrow a flow on the next scene with a short delay, so A→B is seen before B→C. Keep `delay` short (0.5–1.5 s) and make sure `show_for` (or the slideshow slide time) leaves time for the flow during the slide.
- **Assigning flows to scenes in the app.** Select a scene row in the Scenes panel and choose **Flows in this scene…**. The dialog lists the flowing connectors and ticks which ones run on that slide, writing `flow.scenes` as one undo step. A flow with no scenes listed runs in every scene; unticking one scene makes its list explicit, and a flow always names at least one scene (remove its flow in the style panel to stop it entirely). Deleting a scene removes its id from flows automatically.
- **Preview.** The editor animates every flow and effect and ignores `scenes` and `delay`, and `canvas.look` never draws them. Check cues in Present mode or in a slideshow MP4/GIF, and use `canvas.query({has_flow: true})`, `canvas.query({has_effect: true, effect_kind: '...'})`, or `canvas.get_state` to confirm which elements have them. **Settings → Drawing & input → Animate connector flow** freezes flow in the editor and in live presentations; replays and MP4/GIF videos keep animating.
- **Click highlights in live presentations.** Clicking a content element triggers ephemeral feedback controlled by **Click on element** (`click_highlight`: `pulse` default, `glow`, `pin_glow`, or `off`) without advancing the slide or dirtying the document, cascading a pulse along outgoing flowing connectors. Press **`C`** to cycle modes live, **`Shift+C`** to clear pinned glows, or use the presenter HUD button and **Presentation settings** row.
- **Stills vs video.** PNG, SVG and PDF (including deck PDFs) never draw flows or effects. Slideshow MP4/GIF animate flows and effects on their cues; pass `flow: false` to `crtalo.export` for a still-looking video.

```js
canvas.revise({ style: [
  { ids: ['web-api'], flow: { look: 'comet', scenes: ['s1'] } },
  { ids: ['api-db'], flow: { look: 'comet', scenes: ['s2'], delay: 0.5 } },
] });
```

## The Presentation settings panel and speaker notes

In the app, all slide controls live in one **Presentation settings** panel — **File → Presentation settings…**, the Scenes panel's **Settings** button, or **Speaker notes** on a scene row. It shows a live, real miniature of the chosen slide (`presentation-live-preview`) that repaints after edits, a **Replay motion** preview of that slide's transition and intro at the saved timings, and a slides list with a miniature thumbnail, name, transition, time, author (by you, by AI or imported) and whether the slide has notes, with reorder and present-from-here. The same panel carries the drawing's default slide time, auto-advance and loop, **Deck transition** (`Slide`, `Fade`, `Glide`, `Cut`), Slide **Direction** (`Left`, `Right`, `Up`, `Down`), transition **Speed** (`0.2 s`, `0.35 s`, `0.55 s`), the presenter bar a presentation starts with (Full, Pages or Hidden; `H` still cycles it live, unsaved), the intro settings, the previewed slide's transition, the notes editor, and the **Narration** section (drawing voice and rate chips, async voice list, **Preview voice**, and the previewed slide's narration editor). Every change is one undo step saved in the drawing; Esc or clicking outside closes the panel. The miniatures are real renderings of each scene's assigned elements only — they are never saved, painted or exported, and never show speaker notes or narration.

Speaker notes are one plain-text note per scene (up to 4000 characters; empty clears it), written for the presenter, not the audience:

- **Private by default.** Notes are stored on the never-painted scene element and are excluded from slide pictures, miniatures, every export (PNG, SVG, PDF, MP4 and GIF) and recordings of a slide — even when notes are being shown live.
- They appear during a presentation only when the presenter deliberately turns them on: the saved **Show notes on this screen while presenting** default (`slides.show_notes`), or for that presentation only with **N** or the HUD's **Notes** button. That per-presentation toggle is never saved. Shown notes appear on the presenting screen itself, so everyone who can see that screen — audience included — can see them. Never enable them by accident.
- From a program, set them with `canvas.scenes` `set[].notes` (aliases `note` and `speaker_notes`): a string sets, `""` clears, omitting it keeps it. Listings return each scene's `notes` and `author`, and `slides.show_notes`. Notes only exist on real scenes; a frames-only drawing presents as before, with no per-slide notes.

## Narrated video

Narration is separate from speaker notes: it is the words **spoken over the finished video**, saved in the drawing, exported as audio/captions/subtitles. Never copy speaker notes into narration unless the person asked; **Copy from notes** in the panel is an explicit action, not a default. Narration is plain text up to 4000 characters per scene; it is not played in the live presentation, only in exported narrated videos.

- **Write for the ear.** Use spoken language: short sentences, contractions, one idea per scene, 60–160 words per scene (about 20–60 seconds at the 15 characters-per-second estimate). Do not use bullet syntax, markdown, paths or symbols the voice would read aloud; spell out abbreviations and write numbers and units the way they should be said ("twenty-five percent", "March third"). Say what the audience should notice on this slide instead of reading every label verbatim.
- **Set narration per scene** with `canvas.scenes({set: [{id, narration: '...'}]})` (aliases `voiceover`, `voice_over`; `""` clears) or the **Narration** editor in Presentation settings. Set the drawing's voice, rate, lead-in and tail with `canvas.scenes({slides: {narration: {voice, rate, lead_in, tail}}})`; defaults are the engine's voice, rate 1.0, lead-in 0.4 s and tail 0.6 s (`rate` 0.5–2.0, `lead_in`/`tail` 0–5 s). The person configures the engine itself in **Settings > AI & models** on their computer (with an optional saved `default_voice`, selectable in exports as `voice: "default"`); a drawing never chooses the program. Narration text can be written before an engine is set up, but export stays silent until one is configured.
- **Check before exporting.** `crtalo.voices()` reports the configured engine, its voice ids and whether narration leaves the machine (`leaves_machine`, a hostname for a non-loopback speech server). `crtalo.narration_plan({id})` reports each narrated scene's characters, cached or estimated seconds and start, plus total seconds, duration and the natural Draw-plan starts — check it before rendering a long video. Spoken clips are cached by engine, voice, rate and text, so re-export does not re-speak. A remote speech server needs the person's explicit permission in Settings > AI & models and is refused before any request until allowed.
- **Export** with `crtalo.export({id, format: 'mp4', camera: 'scenes', narration: true, subtitles: ['burned', 'track', 'files']})` (or `format: 'gif'`; a GIF has no sound and shows burned captions only). Narration is on by default when the drawing has narration and an engine is configured; `narration: false` leaves the video silent. `subtitles` is any of `burned` (default when narration is on), `track` (a `mov_text` subtitle stream in the MP4) and `files` (`.srt` and `.vtt` beside the MP4); `[]` turns all subtitles off. `voice` overrides the drawing's voice for this export. The export must follow scenes for narration to be timed and placed: both the app dialog and `crtalo.export` refuse a fixed camera before any synthesis or speech-server request. Use `camera: 'scenes'` or the default `auto` on a drawing with scenes.
- **Timing and audio.** A narrated scene lasts at least its lead-in, spoken clip and tail. Draw style extends the scene's hold after drawing (up to 300 s) so speech is never cut; Slides style keeps each narrated slide at least as long as its speech, and a requested total `seconds` is a minimum that grows when the narration needs longer; the finished job's `notes` reports the longer length (`Narration needs 3 s; the video is 3 s, not 2 s.`). Speech starts when the camera has arrived plus the lead-in. The exported MP4 carries an AAC audio track (48 kHz mono clips placed sample-accurately) and, with `track`, a subtitle stream; **burned** draws the active cue as a centred lower-third box, moving any scene label captions to the top-left. Cues split at sentence ends into lines of at most 42 characters, two lines per cue, timed proportionally to characters. `crtalo.wait` reports progress `speaking n/N` while synthesizing and the finished job adds `narration: {scenes, seconds, engine, voice, leaves_machine}` plus `srt_path`/`vtt_path` when files were written.
- **Privacy.** A local voice program runs on this computer and receives the narration text; a speech server receives only the narration text of the scenes being exported (and voice-list requests), only after its host is allowed unless it is loopback. Speaker notes are never sent or exported. Spoken clips are cached in `<data>/voice-cache` and can be deleted.

## Presenting and exporting

- In the app, presentation is F5, View → Present, or Present in the Scenes panel, and all its settings are in the Presentation settings panel above (File → Presentation settings…). Each scene (or frame, when there are no scenes) fills the window in order, with the scene label in the presenter HUD. To show a drawing you made headlessly to the person, `crtalo.open_in_editor({id})` only when they asked to see or present it.
- Slideshow video: `crtalo.export({id, format: 'mp4'})` (or `'gif'`) with `camera: 'scenes'`, `style: 'slides'`, an optional `scene_hold` for one hold for all slides, `captions: true` for labels, and `seconds` for a fixed total length. Then poll with `crtalo.wait` until `succeeded`.
- Deck PDF: `crtalo.export({id, format: 'pdf', pages: 'scenes'})` — one page per scene, in order, bookmarked by scene label. Needs scenes or frames, at most 30 scenes, and the default crop; content in no scene is on no page. Export long decks in parts.
- A single still picture of the whole deck is the default `png` export with `scope: 'everything'`; a picture of only what a presentation shows is `scope: 'scenes'`.

## Rehearsal checklist

Before you report a deck as finished:

1. `canvas.look` every scene by id — no clipped titles, no neighbouring-slide edges, no empty slide. A single `contact_sheet` look covers a deck of at most 12 scenes first; look closer at any scene it flags.
2. Read the scene labels in order: do they form the argument without the body?
3. Check each slide at presentation size: body text legible, chart axes not cut, nothing important in the dimmed matte outside the frame in presenter view.
4. Confirm timing: a slideshow's total length, a PDF's page count and bookmarks, and that nothing sits outside all scenes unless `rest` was chosen deliberately.
5. Confirm the notes settings are deliberate: `slides.show_notes` is off unless the presenter knowingly wants notes on the presenting screen, and no note the audience must not see is relied on being hidden in an export (exports never carry notes, but a live screen shows them to everyone watching it).
6. If the deck has narration: read each scene's narration aloud for spoken language (no bullet syntax, abbreviations spelled out), run `crtalo.narration_plan({id})` to check per-scene and total timing, and export with `narration: true` and the subtitles the person asked for; confirm the returned `narration` summary and, for files, `srt_path`/`vtt_path`.
7. `return canvas.finish({summary})`, then export the format asked for in a service-level run and report its path (see `quality-review.md`).
