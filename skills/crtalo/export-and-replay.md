# Export and replay

Use this reference to get a drawing out of Crtalo: a picture, an SVG, a replay video or GIF, and where the files are. Each export is a service-level run, `return crtalo.export({id, format, ...})`, on the drawing's `id`. Copy from the `crtalo.export` and `crtalo.wait` programs at the end of the examples.

A replay is reconstructed from the drawing's elements and recorded strokes. It is not a screen recording, a window capture or a recording of anyone's pointer or keyboard. An export renders the editable drawing itself (a PNG preview is a picture *of* the drawing, not a newly generated raster image): `canvas.generate_image` is available only to the editor Ask AI run, never to a headless chat, and sharing a saved drawing is `crtalo.share.create({id})` in a service-level run (view-only by default; browser guests always view-only and local-only until explicitly published with `tunnel: true` alongside `web: true` — OpenTunnel is available by default with zero setup, and nothing is exposed before that opt-in).

## Formats

| `format` | Call | What comes back |
|---|---|---|
| `png` | `crtalo.export` | At once. `export.path` is the absolute path of the file. |
| `svg` | `crtalo.export` | At once, the same shape. |
| `pdf` | `crtalo.export` | At once, the same shape: the same drawing as `svg`, as a PDF file. |
| `mp4` | `crtalo.export`, then `crtalo.wait` | `status` `running` at first. `crtalo.wait` until it is `succeeded`, then read `mp4_path`. |
| `gif` | `crtalo.export`, then `crtalo.wait` | The same, with `gif_path`. |

```js
// Service-level run: a picture of the whole drawing.
return crtalo.export({id: '<drawing>', format: 'png', crop: 'page'})

// Service-level run: a replay video. The export is a job on the drawing's id: poll it with crtalo.wait.
return crtalo.export({id: '<drawing>', format: 'mp4', seconds: 12, show_tip: true})

// A later service-level run: poll for up to 60 seconds; call again while it still says running.
return crtalo.wait({id: '<drawing>', seconds: 60})
```

## Options

- `crop`: `drawing` (the default: the ink, with padding), `all` (the same as `drawing`), `page` (the whole canvas), or an element id or group name (that element's bounds). A video cropped to an element includes the pen's travel to it. A scene id frames that scene's rectangle exactly; a scene has no ink, so the ink is not used.
- `scope`: `everything` (the default), `scenes`, `outside`, or a scene id. `scenes` draws only the elements the scenes hold, which is what a presentation shows; `outside` draws only the elements no scene holds, the closing overview; a scene id draws only that scene's elements and frames its own rectangle. A picture of a presentation is `{format: 'pdf', scope: 'scenes'}`; everything on one large picture is the default `{format: 'png'}`.
- `scale`: pixels per world unit, from 0.05 to 8. Without it the longer side of a video is 1600 pixels, and of a picture 1600 or, for a wide or tall drawing such as a row of slides, enough to give the short side about 540 pixels (at most 4096); pictures are framed up to 8:1 before the short side is padded; the answer's `frame.pixels` shows the size. Do not combine it with `width`, `height` or `chrome`.
- `width`, `height`: an exact output size, 16 to 4096 pixels on each side; give both. The crop is fitted into the output, centred and never distorted. A portrait video is `width` smaller than `height`. The answer's `frame.pixels` shows the result.
- `theme`: `light` or `dark`. Pass it explicitly when the result must repeat.
- `paper`: a colour such as `'#fbf8f1'`, or `'none'` for a transparent background (the PNG is RGBA).
- `seconds`: the length of a replay, from 2 to 300 (default 8), for `mp4` and `gif`.
- `speed`: for `mp4` and `gif`, a drawing speed from 0.25 to 10 where 1 is natural hand pace. The length follows the drawing; give either `seconds` or `speed`, not both. A short drawing at a high speed can be under 2 seconds. A paced replay that runs past 60 seconds says so in its answer's `notes`, with the speed and the length, and that `seconds` gives a fixed length.
- `scene_hold`: with scenes, seconds each scene rests: after drawing (`style` draw) or on screen (`style` slides). In draw it is 0 to 30 and replaces each scene's own `hold`. When given without `seconds` or `speed`, the replay runs at natural pace (`speed: 1`) so the hold is the only timing change.
- `style`: `draw` (the default) or `slides`, for `mp4` and `gif` with scenes. `draw` shows the pen drawing each scene. `slides` shows the finished drawing from the first frame: the camera glides (or cuts) to each scene and waits there for its slide time, with nothing drawn (`slide`/`fade` transitions currently render as cuts, 0 s, in MP4/GIF video export). In slides, `scene_hold` is the time on screen (0.5 to 120), overriding each scene's `show_for`; `seconds` sets the total length by scaling every slide in proportion (each stays at least 0.5 s, and a length shorter than the glides plus those minimums is refused with the shortest length that works); `speed` is refused, since nothing is drawn. Without `seconds`, the length is the sum of the moves and the slide times.
- `flow`: `mp4` and `gif` only (default `true`): animate connector flows and element effects. `false` turns them off. PNG, SVG and PDF never draw flows or effects and refuse `flow` with "flow only moves in videos".
- `camera`: `auto`, `fixed` or `scenes`. `auto` (the default) uses the scenes when the drawing has any, or its frames, and otherwise a fixed camera. `fixed` frames the whole drawing (or `crop`) for the whole replay. `scenes` moves the camera between scenes in order.
- `captions`: `true` shows the scene's label as a small lower-third while that scene is on screen. Off by default. A label that already starts with the scene's number (`1. Intro`) is shown as it is, and the number is not doubled.
- `rest`: `overview` (the default), `first` or `skip`. Elements outside every scene are drawn during the closing overview, at the start, or not at all.
- With scenes, `crop` does not set the framing; the scenes do.
- `show_tip`: shows the moving pen in a replay, and widens the crop to take it in.
- `chrome`: **off by default.** `true` draws the app window frame, with its toolbar and panels around the drawing, instead of the canvas alone. It works for `png`, `mp4` and `gif`, at 1280×800, with the drawing fitted to the free part of the window (the answer's `frame` gives the zoom and view). It always shows the whole drawing: use `crop: 'drawing'` and no `scale` or size. The frame is drawn, not captured; an `mp4` replays the drawing inside it. Without `ui_script` it is not a recording of what someone did in the app.
- `ui_script`: with `chrome`, a list of synthetic clicks, drags and key presses replayed on a copy of the app, so the video shows how an option is chosen. The pointer ripples where it presses and keys show as keycaps. This is scripted playback for a demo, not a recording of a person using the app. The video is as long as the script (up to 60 seconds) and `seconds` is ignored. See [UI scripts](#ui-scripts).
- `narration`: `mp4` and `gif` only. `true` speaks each narrated scene; `false` leaves the video silent. Default: on when the drawing has scene narration and Settings > AI & models has an engine configured (or when `voice` is passed), otherwise off (and a video of a narrated drawing is silent with a note in the export answer saying why). Asking for `narration: true` on a drawing with no narration fails with "no scene has narration to speak"; with no engine, or an unallowed remote speech host, the export is refused before rendering. Stills refuse `narration: true` and any `subtitles`.
- `subtitles`: for narrated `mp4` and `gif`: a list containing any of `burned`, `track` and `files`. `burned` draws the active caption cue into the frames (the default when narration is on); `track` adds a `mov_text` subtitle stream to the MP4; `files` writes `.srt` and `.vtt` files beside the MP4. Pass `[]` to turn subtitles off. Track and files apply to MP4 only; a GIF has no sound and shows burned captions only, with a note in the answer.
- `voice`: which voice speaks this export, understood by the engine configured in Settings > AI & models. Omit (or pass `""`) to inherit the drawing's voice, else the saved `default_voice`, else the engine default. Pass `"default"` (case-insensitive) to explicitly use the saved `default_voice` (ignoring any drawing-level override). Pass a specific voice id to override both. Refused on stills and with `narration: false`.

## UI scripts

Each event has `t` (seconds from the start) and `type`:

| `type` | Fields |
|---|---|
| `mark` | `name` |
| `click`, `double-click`, `secondary-click`, `move` | where: `key` (a control, such as `tool-region`, `region-tidy`, `region-ai`, `tool-pen`, `ai-mode-tidy`), or `x` and `y` (window points), or `element` (the id of a drawing element) with `anchor` (`center` by default, `top-left`, `top-right`, `bottom-left`, `bottom-right`) and `pad` (0 to 200 points outward from a corner) |
| `drag` | the same start, then `dx` and `dy`, or `to_element` with `to_anchor` and `to_pad`; `dur` seconds (default 0.4) |
| `key` | `name` (one letter or digit, or Escape, Enter, Tab, Space, Backspace, Delete, Left, Right, Up, Down, Home, End) and the flags `shift`, `ctrl`, `alt`, `cmd` |
| `type` | `text` (up to 200 characters), `every` (seconds per character, default 0.05) |

Up to 300 events. Anything else (files, dialogs, paste) is refused, and the AI is never started in the window. No display, pointer, keyboard or desktop data is read: the events are a script, not a capture. Example, marking the region around `a` and `b` and tidying only that:

```js
return crtalo.export({id: '<drawing>', format: 'mp4', chrome: true, ui_script: [
  {t: 1, type: 'click', key: 'tool-region'},
  {t: 2, type: 'drag', element: 'a', anchor: 'top-left', pad: 20, to_element: 'b', to_anchor: 'bottom-right', to_pad: 20, dur: 1.2},
  {t: 4, type: 'click', key: 'region-tidy'},
]})
```

## Waiting for a video

`crtalo.wait` takes `id`, `seconds` (up to 60; default 20) and `preview` (default true). It returns the job as soon as it is no longer `queued` or `running`, or when `seconds` runs out. Check its fields:

- `status`: `queued`, `running`, `succeeded` or `failed`. On `failed`, read `error`.
- `stage`: where the job is (`exporting`, then `complete`).
- `png_path`, `mp4_path`, `gif_path`, `document_path`: absolute paths of the files that exist.
- `narration`: on a narrated video, `{scenes, seconds, engine, voice, leaves_machine}` — how many scenes were spoken, the total spoken seconds, the engine (`command` or `http`), the resolved voice id (`null` for the engine built-in) and the remote host narration text went to (`null` for a local program or loopback server). `srt_path` and `vtt_path` give the subtitle files when `files` was requested for an MP4.
- `progress`: `"speaking 2/5"` while scene narration is being synthesized; absent otherwise (script background jobs use a progress object instead).
- `notes`: when present, extra export notes. A GIF says it has no sound; a narrated video that had to run longer than the requested `seconds` says so, for example `Narration needs 3 s; the video is 3 s, not 2 s.`

Rendering takes time and can be longer than one wait. A 12-second replay of the 63-stroke fox took about 5 seconds on a release build on a 16-core machine, where long replays are drawn in parallel segments, and about 50 seconds on a debug build. A long replay or a slow machine can still need a second wait. Call `crtalo.wait` again while `status` is `running`, and shorten `seconds` if the render is too slow for you.

## Where files go

A drawing made from a chat with `folder` (the chat's working directory) is saved in that project:

- `<folder>/.crtalo/drawings/<name>.rune-canvas.json`: the editable drawing, with its images inside it. The person can open it in the app. There is no `<name>.assets/` folder; a legacy version 2 drawing keeps its `<name>.assets/` folder until its next save writes the images into the file.
- `<folder>/.crtalo/drawings/export/<name>-<label>-<nnn>.<ext>`: every export, such as `fox-drawing-001.png` or `fox-intro-001.mp4`. A narrated MP4 with `subtitles: ['files']` also writes `<name>-<label>-<nnn>.srt` and `.vtt` beside it with the same stem.

`<name>` comes from the title: lowercase letters and digits, with any other run of characters as one `-`. A name already in use gets `-2`, `-3` and so on. `<label>` is the export's crop, with its scope when the scope is not `everything`. `<nnn>` counts up from `001`, so an export is never overwritten. Renaming the drawing later does not rename its files.

A drawing made without `folder` stays in Crtalo's private job folder, `jobs/<id>/`, inside the service's data folder. The default data folder is `$XDG_DATA_HOME/crtalo` (usually `~/.local/share/crtalo`); `--data-dir` changes it for the service. The result warns that you should pass `folder`. In that job folder:

- `drawing.rune-canvas.json`: the document.
- `export-<label>-<nnn>.<ext>` (`png`, `svg`, `pdf`, `mp4` or `gif`): one file per export, numbered in the same way. A scoped export names the scope too, as in `export-drawing-scenes-001.pdf`.
- `preview.png`: the last picture that `canvas.look` made.
- `job.json`, `canvas.json`, the review record and the baselines: bookkeeping. A drawing with a `folder` keeps this bookkeeping here too, with a `location.json` that names its project folder, and its document and exports are in the project instead.
- For a `crtalo.create_drawing` plan with `video`: `replay.mp4` and `preview.png`.

Results give absolute paths. Report the path you were given. Do not build one yourself. For a project export, the result also gives `relative_path`, counted from `folder`.

## Replays

- In the live replay bar, **Pencil on/off** toggles the moving pencil independently of the animated strokes. It remains in effect while seeking or changing replay settings; an export opened from the bar starts with the same choice. The replay bar offers speeds through 10×.
- A replay plays the strokes in the order they were drawn. Shapes appear as their outline first and then as their final form. Plain labels (text, sticky notes, shape labels and pins) are written a character at a time; code, Markdown and table cards replay as a plain outline and then their finished card.
- The last frame is the finished drawing. A timeline's clock and milestone pauses are part of the replay, not extra frames. With flowing connectors the particles keep moving during the finished hold and closing overview until the video ends; stills never show them.
- Connector **flow** and element **effects** follow the replay clock: in a document replay each connector's particles and element's effects start when its pen reveal finishes, plus its `delay`; in a scene replay and slideshow their `scenes` and `delay` run them only during those scenes, starting `delay` seconds after the scene's cue (without `scenes`, they run for the whole video after their `delay`). The app's live replay bar animates flow and effects too. `flow: false` on `crtalo.export` (or `--replay-flow off` / alias `--replay-effects off` on the renderer command line) leaves them static; particles and effects use absolute video time, so segmented renders (`--replay-from`) join without a jump. The app's **Animate connector flow** setting only stills the editor and live presentations; it never changes live replays, MP4/GIF exports or `--replay-flow on` renders. Still exports (PNG, SVG, PDF) never draw flows or effects.
- Choose `seconds` for the length of the drawing: 8–12 for a short hand drawing is a reasonable start.
- `crop: 'page'` gives the whole picture; a crop to one element gives a close replay of that element.

## Replay a tour with scenes

Use scenes when a drawing has chapters that should each fill the frame, such as a feature tour or a slide deck. Each scene is an invisible numbered area. The replay glides (or cuts) to it, draws the elements inside it at its pace, holds, then moves on. Nothing is painted for a scene, and it never appears in a PNG, SVG, PDF or replay. Copy from `examples/feature-tour-scenes.json`.

1. Lay the chapters out apart on the canvas, with empty space between them.
2. `canvas.scenes({suggest: 'preview'})` proposes one area per uncovered chapter (content already inside an existing scene is skipped, and suggested frames shift clear of existing scenes). Check the proposals, then `canvas.scenes({suggest: 'apply'})` to add them, or use `set` (`at`, `box`, `label`, `hold`, `speed`, `transition`: `glide`, `cut`, `slide` or `fade`; video exports render `slide`/`fade` as cuts) and `order` to place and time them by hand.
3. `canvas.look({crop: '<scene id>'})` to check that each area frames what it should — or one `canvas.look({contact_sheet: true})` for the whole deck at once (every scene in replay order, at most 12, `columns` 1–6, `scenes` for a subset), then look at a problem scene on its own. The label of a scene is only for the editor, presentation HUD and video captions.
4. `return crtalo.export({id, format: 'mp4', camera: 'scenes'})`, then `crtalo.wait`. Add `captions: true` for the labels, `speed` (or `seconds`) and `scene_hold` for timing, and `rest: 'skip'` to leave out anything outside the scenes. The default draws unassigned elements in the closing overview.

An element belongs to the lowest-numbered scene that contains its centre. A connector belongs to the latest of its own scene and its two ends' scenes, so it is never drawn before both ends. A scene with no elements is a camera move only.

## Slideshow video

A slideshow shows the finished drawing and moves between scenes without drawing anything. It is the video form of a presentation.

1. Frame the scenes with `canvas.scenes` as in the recipe above, and set how long each stays on screen: `show_for: 6` on a scene, or for every scene at once `canvas.scenes({slides: {show_for: 5}})` (the drawing's default, 5 seconds when unset).
2. `return crtalo.export({id, format: 'mp4', camera: 'scenes', style: 'slides', scene_hold: 4})`, then `crtalo.wait`. `scene_hold: 4` puts every slide on screen for 4 seconds; leave it out to use each scene's own time. Add `captions: true` for the labels. For a fixed length, add `seconds: 40`; each slide is then scaled to fit it.
3. Check the first and last frames with `canvas.look` if the framing matters. The `canvas.scenes` answer lists each scene's `show_for` and speaker `notes` (and its author), and its `slides` object shows the drawing's default, auto-advance, loop and `show_notes` settings. Speaker notes never appear in a slideshow video or any other export, even when `show_notes` is on — they are only ever shown on the presenting screen during a live presentation. Connector flow with `scenes` and `delay` runs on each slide's cue in a slideshow video too; `flow: false` keeps the video static.

A GIF works the same way with `format: 'gif'`. Slides need scenes or frames and an mp4 or gif that follows them; for one still picture of the whole drawing, use `png`.

## Narrated video

A narrated video speaks a scene's narration text over the picture. Narration is separate from speaker notes (notes are never exported); write narration as spoken language (see `presentations.md`, "Narrated video").

1. Set the text per scene: `canvas.scenes({set: [{id: 's1', narration: 'First we open the valve. Then water flows to the tank.'}]})` (aliases `voiceover`, `voice_over`; `""` clears). Drawing settings are `canvas.scenes({slides: {narration: {voice, rate, lead_in, tail}}})` — voice id (`""` or `"default"` clears back to the saved default voice), rate 0.5 to 2.0 (1.0), lead-in 0 to 5 s (0.4) and tail 0 to 5 s (0.6).
2. Check what the machine can speak with `crtalo.voices()`: `{engine, default_voice, voices, leaves_machine}` (`engine` is `none`, `command` or `http`; `default_voice` is the saved default voice or `null`; `leaves_machine` is the remote host or `null`). The person configures the engine in Settings > AI & models on their computer; Crtalo starts with no engine, so exports are silent until one is set. A non-loopback speech server is refused until the person allows its host. Put a voice id from `voices` in the narration settings or the export's `voice`; pass `voice: 'default'` to explicitly use `default_voice` and ignore a drawing override.
3. Check timing with `crtalo.narration_plan({id, voice?})`: per narrated scene `{id, order, label, chars, seconds, cached, start}`, resolved `voice` and `default_voice`, and totals `count`, `chars`, `seconds`, `cached`, `duration` (natural Draw plan length) and `starts`. `seconds` is the cached clip length when the clip is cached and an estimate at 15 characters per second otherwise. It speaks nothing and sends nothing.
4. Export with `crtalo.export`, then `crtalo.wait`:

```js
// Service-level run: speak the narrated scenes and burn subtitles, add a track, write .srt/.vtt.
return crtalo.export({
  id: '<drawing>',
  format: 'mp4',
  camera: 'scenes',
  style: 'slides',
  narration: true,
  subtitles: ['burned', 'track', 'files'],
})
// Later: poll with crtalo.wait({id: '<drawing>', seconds: 60}); the answer carries narration,
// srt_path and vtt_path. Progress reads "speaking 2/5" while clips are synthesized.
```

Narration is on by default when the drawing has narration and a voice engine is configured, off otherwise with a note; `narration: false` keeps a video silent. `subtitles` is any of `burned` (the default when narration is on), `track` (a `mov_text` subtitle stream in the MP4) and `files` (`.srt` and `.vtt` beside the MP4 with the same stem); `[]` turns subtitles off. `voice` overrides the drawing's voice for this export. Use `camera: 'scenes'` (or the default `auto` on a drawing with scenes) so the camera follows the scenes: speech is placed at each scene's arrival plus the lead-in. Both the app's Export dialog and `crtalo.export` refuse narration unless the camera follows scenes (a fixed camera is refused before any synthesis or speech-server contact).

Timing fits the speech: in Draw, a narrated scene's hold is extended so move, drawing and hold last at least the lead-in + clip + tail (up to 300 s); in Slides the slide lasts at least that span, and narrated slides keep their time when a total length is requested while the others are scaled. A requested `seconds` is a minimum that grows if the speech needs longer; speech is never cut, and the finished job's `notes` says so (for example `Narration needs 74 s; the video is 74 s, not 60 s.`). When a drawing already takes longer than the speech, the voice waits in silence or finishes early and the scene keeps its own time.

Clips are normalized to 48 kHz mono WAV through `ffmpeg` and cached under `<data>/voice-cache` (keyed by engine, voice, rate and text; least-recently-used clips pruned to 1 GiB, clips older than 60 days removed), so re-exporting or editing other scenes does not speak again. The MP4 gets an AAC audio track (160 kbit/s) with clips placed sample-accurately; burned captions draw the active cue as a centred lower-third dark box and keep scene label captions clear at the top-left. A GIF has no sound: it skips track and files and shows burned captions only, and the answer notes it. The finished job adds `narration: {scenes, seconds, engine, voice, leaves_machine}` and, with files, `srt_path` and `vtt_path`; while speaking, `progress` is `"speaking 2/5"`.

## Presentation mode

The same scenes power Crtalo's full-screen Presentation mode in the desktop app (start with `F5`, View → Present, or Present in the Scenes panel).

- Each scene (or `frame` when there are no scenes; otherwise the whole drawing as one slide) is fitted tightly to the full-screen window in order.
- A soft focus matte dims everything outside the active scene so the slide stands out; a whole-drawing slide has no matte.
- Slides follow each scene's `transition` (`slide`, `fade`, `glide` or `cut`) and show its `label` in the auto-hiding presenter HUD at the bottom.
- Connector flow and element effects with `scenes` and `delay` run on the slide's cue (after the transition lands); without `scenes`, they run from the presentation start after their `delay`. The editor ignores `scenes` and `delay`.
- Controls: `Right`, `Down`, `PageDown`, `Enter`, `Space` or a click on empty space to advance; `Left`, `Up`, `PageUp` or `Backspace` to go back; `Home`, `End` or `1`–`9` to jump; `r` to replay the current slide's strokes in place; `q` to toggle the laser pointer; `C` to cycle click highlights (`pulse`, `glow`, `pin_glow`, `off`; also **Presentation settings → Click on element** and the HUD button), `Shift+C` to clear pinned glows; clicking a content element fires its highlight (and cascades a pulse along outgoing flowing connectors) without advancing the slide; `Esc` to exit (restoring the editor viewport exactly).
- To build a presentation from a program, lay out each slide on the canvas, frame them in order with `canvas.scenes`, verify each scene with `canvas.look` (`crop` set to the scene id), and use `crtalo.open_in_editor({id})` if the person wants to present it right away.
- Configure a drawing with `canvas.scenes({slides: {intro: true, intro_duration: 3, intro_speed: 2, intro_pencil: true, transition: 'slide', transition_direction: 'left', transition_duration: 0.35}})`. Intro playback uses only elements assigned to the active scene; its effective duration is `intro_duration / intro_speed`, clamped to 0.35–12 seconds. The base duration defaults to 3 seconds, speed to 1×, and pencil visibility to true; intro itself defaults off. Auto-advance starts the full normal slide hold after the intro finishes; empty slides do not wait. Manual `r` replay also picks up the saved intro speed and pencil visibility. The presenter-bar setting is `slides.controls` (`full`, `pages` or `none`); `H` cycles it during a presentation.
- All of these settings — plus the default slide time, auto-advance, loop, **Deck transition** (`Slide`, `Fade`, `Glide`, `Cut`), Slide **Direction**, **Speed**, the starting presenter bar, the previewed slide's transition and the slides list with real slide miniatures — live in the app's **Presentation settings** panel (**File → Presentation settings…**, or **Settings** in the Scenes panel). It also holds the per-slide **Speaker notes** editor, the **Narration** section (voice, rate, preview and the previewed slide's narration text, which is exported and spoken in narrated videos), and the saved **Show notes on this screen while presenting** default (`slides.show_notes`, off by default): notes set with the `canvas.scenes` function's `notes` are private, never enter the slide picture, the panel miniatures, or any export or recording, and during a live presentation are shown only when turned on — that saved default, or **N** or the HUD's **Notes** button for that presentation only (unsaved). Shown on the presenting screen, they are visible to everyone who can see that screen, audience included. See `presentations.md`.

## Slide deck PDF

`crtalo.export({id, format: 'pdf', pages: 'scenes'})` writes one PDF page per scene, in scene order (the frames stand in when there are no scene elements), with no overview page. Each page is what presentation mode shows for its scene: the scene's rectangle with the same 3% margin, and everything inside that rectangle drawn, clipped at the page edge. Each page keeps its scene's own proportions. `width` and `height` fit every scene inside that size, and `scale` gives pixels per unit on each page. A page's bookmark is the scene's label, or `Scene n` when it has none.

Rules: PDF only; the drawing needs scenes or frames; the scope must stay `everything` (`scenes` means the same here) with the default crop; not with `chrome`; at most 30 scenes, so a longer tour is exported in parts. `rest` does not apply to a PDF. Content that no scene holds is on no page, and the answer's `notes` says how many elements that is. The app's Export dialog offers the same choice as **Pages: One page / Per scene** for a PDF of a drawing with scenes.

## Opening in the app

`crtalo.open_in_editor({id})` starts Crtalo on the drawing (it runs `crtalo --file <path>`). It needs a desktop session, which the service does not have. Call it only when the person asks to see or edit the drawing. The answer is `{opened: true, pid, path}`.

## Checking before you report

- `canvas.look` at the drawing, or open the exported picture with your client's image viewer, before you say it is finished.
- Check the size and crop against the request: a page export shows the whole canvas, including empty space; a drawing export shows only the ink.
- For a narrated video, check `crtalo.narration_plan` first, then report the `narration` summary and the `srt_path`/`vtt_path` when files were written; do not claim audio is present in a GIF.
