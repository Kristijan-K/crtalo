# Scene slides: scenes without the pen, and a PDF page per scene

Proposal, 2026-12-09; decisions confirmed the same day (section 12). Based on `main` at `a10056a`.

## 1. What exists today

| Surface | With scenes today | What is missing |
|---|---|---|
| MP4/GIF export (`camera: scenes`) | For each scene: glide, **draw its ink with the pen**, hold (`hold`, 0.6 s default), next. | A way to skip the drawing: show the finished drawing, glide, wait, glide. |
| In-app replay bar | Same `ScenePlan`, camera follows, scene ticks, speed presets, Hold stepper. | The same "no pen" choice. |
| Presentation (`F5`) | Already shows the **finished** drawing. Slides advance only by hand (arrows, Space, click). `R` replays the slide with the pen. | **Auto-advance**: after the transition lands, wait *n* seconds, then go on by itself. Optionally loop. |
| PDF export | **Always one page.** `pdf::assemble` hard-codes `/Kids [3 0 R] /Count 1` (`src/export/pdf.rs:747`). `scope: scenes` puts every scene's elements on **one** page, framed together. `crop: "<scene id>"` gives one scene per export call. | **One page per scene.** Today you would need N exports and a PDF merge tool. |

So the answer to "does PDF support one page per scene" is **no**. You can export a single scene, or all scenes' content on one page, but not a page per scene.

## 2. The idea

There is one new replay choice, **Style: Draw | Slides**, used by the video export, the replay bar and the
presentation's auto-advance:

- **Draw** works as it does today: glide, draw, hold.
- **Slides** shows the finished drawing from the first frame. For each scene the camera **glides (or cuts)
  to it, then waits** for the scene's slide time. Nothing is drawn.

```
Draw:    glide ─ ✎ draw ink ─ hold 0.6s ─ glide ─ ✎ draw ink ─ hold ─ … ─ overview
Slides:  [scene 1 shown] wait 5s ─ glide ─ wait 5s ─ glide ─ wait 5s ─ … ─ overview
```

PDF gains **Pages: One | Per scene**. "Per scene" writes one page for each presentation slide, in scene
order. It is the printed form of the presentation.

## 3. Model

### Per-scene slide time

`SceneSettings.hold` means "pause after the pen finishes" (0.6 s by default; 0.5–2 s is typical). A slide
needs "how long the slide stays on screen", which is typically 4–10 s. Using one field for both would give
an auto-advancing presentation a 0.6 s slide whenever someone tuned a video hold. So slides get their own
optional field:

```jsonc
"scene": { "order": 2, "hold": 0.6, "speed": 1.5, "transition": "glide",
           "show_for": 6 }          // new: seconds on screen in Slides style and auto-advance
```

- `show_for`: `Option<f32>`, 0.5–120 s. If absent, the drawing's default applies.
- Serde `default` + `skip_serializing_if`. Older builds ignore unknown fields here because `scene.rs` has no
  `deny_unknown_fields`. Expect the usual mechanical `show_for: None` pass over the `SceneSettings`
  literals in the tests.

### Drawing-level presentation settings (in `Meta`)

```jsonc
"meta": { …, "slides": { "show_for": 5, "auto_advance": false, "loop": false } }
```

These are saved with the drawing, so a kiosk or booth setup survives a reopen and the MCP can set them. The
whole object is optional. Defaults: `show_for` 5 s, `auto_advance` off, `loop` off.

`Scene::effective_show_for(override)` resolves the time like `effective_hold`: the replay-level override
first, then the scene's `show_for`, then `meta.slides.show_for`, then 5 s.

## 4. Timing (one plan for all three surfaces)

`ScenePlan::new` gets a `style: Style` argument (`enum Style { Draw, Slides }`). In `build_beats`:

- **Slides** produces no `Beat::draw`. Every beat is `Beat::frozen` with `ink = replay.ink_duration()`, so
  `moment()` returns the finished drawing on every frame. The ink plan is still built because the overview
  framing and `ink_duration` come from it.
- For each scene: `Move` (glide `move_seconds`, or 0 for a cut), then `Hold(show_for)`. The first scene
  starts framed, as it does now.
- `rest` keeps its meaning as "where the elements that are in no scene appear", which in Slides becomes an
  **overview slide**: `overview` gives a closing glide out to the whole drawing and holds it for
  `show_for`; `first` opens on the whole drawing; `skip` has no overview.
- **Pace:** `speed` only changes how fast ink is drawn, so it does nothing in Slides and is **refused**
  ("Slides draw nothing; set scene_hold or seconds"). A given `seconds` sets the total length by scaling
  every slide's time in proportion, with each kept at 0.5 s or more. If the glides alone are longer than
  `seconds`, it is refused and the error names the shortest length that works.
- `scene_hold` (MCP) / `--replay-hold` (CLI) stays the single replay-level knob. In Draw it overrides
  `hold`; in Slides it overrides `show_for`. The schema text becomes "seconds each scene rests: after
  drawing (draw) or on screen (slides)".
- Captions work unchanged: they run from the start of a scene's move to the end of its wait.

**Presentation uses the same resolution.** In presentation, a slide's wait is
`effective_show_for(None)`, and the transition length is the existing `MOVE` (500 ms) or 0 for a cut.
One unit test checks that the plan and the presentation agree on each slide's wait.

## 5. Video export (MP4 / GIF)

- New option **`style: "draw" | "slides"`**, `draw` by default. Through the layers:
  - `spec::Motion.style`, passed to the child renderer as `--replay-style slides`.
  - `Checks.style`. `validate` refuses `slides` without scenes (with the fixed camera the video would be one
    still frame, so it suggests PNG), and refuses it together with `speed`.
- **Rendering cost.** During a hold, every frame in Slides is the same picture. The segment renderer
  (`canvas_api/segments.rs`) should render a hold **once** and repeat it:
  - MP4: write the frame and repeat it (the encoder compresses a static run to almost nothing).
  - GIF: one frame with a long delay, instead of `fps × seconds` copies. A ten-scene GIF stays small.

  The same shortcut speeds up Draw holds, so it is worth building on its own merits.

  **Status: blocked on the renderer (measured 2026-12-09, not built).** The frame loop is Rune's
  headless host (`rune` rev 22c732e, `tooling/headless/frame.rs`). It draws, reads back and writes
  every frame in the range: `gate()` is hard-wired to `Gate::Draw`, and nothing lets the app say
  "this frame equals the last one". The replay clock is Rune's accumulated `self.clock + dt`, so
  crtalo cannot make the child skip frames either. Measured on a three-scene fixture (360 frames
  at 30 fps, 640×400), using lossless `--out` PNG dumps:
  - Slides: 293 of 360 frames repeat the previous frame (four holds of 74–75 frames, 67 distinct
    runs). Draw: 180 of 360 repeat (short pauses, 2–36 frames). Repeats in the H.264 output are
    not a reliable count; decoded MP4 frames differ by encoder noise, so count from PNGs.
  - The renderer is deterministic: two Slides runs produced identical PNG hashes for all 360 frames.
  - Baseline MP4 (four segment jobs): 4.5 s wall. Baseline GIF from that MP4: 1.1 s, 782 KB, 180
    frames at 15 fps, 12.0 s long. `mpdecimate` removes the repeats but drops 0.86 s of duration
    and does not shrink the file (ffmpeg already stores a repeated GIF frame almost for free), so
    it is not the fix.

  Two routes, both needing a decision:
  1. **Renderer change (preferred):** in Rune's headless host, let the app report that a frame's
     picture is unchanged (for replays, a key from `ScenePlan`), and re-deliver the previous
     readback for that frame instead of drawing it. Keeps one frame clock and one encode.
  2. **crtalo-only:** render each unique frame index with `--out`, map the child's clock to
     the timeline of unique frames, then expand to CFR with ffmpeg from PNGs (exact pixels, one
     encode). It touches `segments.rs` (part files become PNG directories), the replay `poll`
     mapping in `app/mod.rs`, and the parent's plan construction in `render.rs`.
- Export dialog: under Camera, a **Style: Draw / Slides** toggle, shown only when the camera follows scenes.
  In Slides the **Speed** control is replaced by **Slide time** (the override; empty uses each scene's
  own), and the duration preview counts glides and slide times.

## 6. In-app replay bar

- Add a **Draw / Slides** chip next to the speed presets. Slides hides the speed presets; the Hold stepper
  becomes "Slide time".
- Scrubbing, the scene ticks, `[` `]` and 1–9 work unchanged, since they read `ScenePlan`.
- The chip's state is session-only, like the speed presets.

## 7. Presentation: auto-advance

Presentation already skips the pen. What it lacks is a timer.

**Presenter bar modes.** The bar has three modes, cycled with **H** or the **▾** button: Full; Pages (only ◀,
the counter, ▶ and the cycle button); and Hidden (nothing drawn, a click still advances, and a hint says H shows
it). `Presenting.controls` starts from `meta.slides.controls` and cycles for that presentation only: no undo step,
nothing saved, and the clock is unaffected.

- **Turning it on:** File ▸ Present ▸ *Auto-advance* (sets `meta.slides.auto_advance`, one undo step), a
  **⏵/⏸** button on the HUD, and the **`P`** key while presenting. The HUD also shows the slide time (`5 s`
  with − / + steppers that change `meta.slides.show_for`) and a **Loop** toggle.
- **The clock:** the wait starts when the transition **lands**, which is `moved_at + MOVE` for a glide and
  the moment of the change for a cut. When it runs out, `present_next()` runs. On the last slide it goes back
  to slide 1 with a cut if Loop is on, and otherwise stops and shows "End · Esc to exit" on the HUD.
- **No busy loop:** at the start of each wait, call `tx.wake_after(remaining)`; this exists in rune and is
  already used by the lease ticker. `presentation_busy()` stays false while waiting, so an idle slide costs
  no frames. The HUD has a thin progress bar that is drawn only while the HUD is visible, so it never keeps
  the window busy on its own.
- **People win over the timer:**
  - A manual move (arrow, click, 1–9, Home/End) goes to that slide and restarts the clock there.
  - `R` (replay this slide with the pen) pauses the clock until the replay closes, then restarts it.
  - Using the laser pauses the clock and resumes it 2 s after the last laser point.
  - **Space stays "next"**, as it is today. Only `P` and the HUD button pause.
- `Presenting` gets `wait_from: Option<Instant>`, `paused: bool` and `remaining: Option<Duration>` (kept so a
  resume continues where the pause left off). `camera()` does not change.

**Built (present.rs, `tick_presentation`).** The clock is one `sync_clock(now)` that starts, stops or resumes
the wait from what the presentation wants at `now`. Every event (move, P, R, laser) only changes state and
syncs. Where the build differs from the plan above:

- **P with auto-advance off** turns `meta.slides.auto_advance` on (one undo step) and plays. With it on, P
  pauses or resumes. The HUD play button does the same.
- **The last slide's time runs.** With Loop off the show stops when that time ends: "End · Esc to exit", and
  the play button is disabled, and the HUD stays fully shown (no fade) until the person moves on or leaves.
  It does not stop on arrival at the last slide.
- **The HUD's time is the current slide's effective time.** A slide with its own `show_for` shows "8 s · slide"
  and − / + change that scene; otherwise − / + change `meta.slides.show_for`. One undo step per press.
- **Loop on a single slide** restarts it in place.
- The HUD is 660 points wide, and the progress line is part of it. It is drawn only while the HUD is visible.

## 8. PDF: one page per scene

**Behaviour**

- Option **`pages: "one" | "scenes"`** (MCP `export`; CLI `--pdf-pages scenes`; Export dialog **Pages: One
  / Per scene**, shown for PDF when the drawing has scenes or frames).
- Each page is what the presentation shows for that slide: the scene rectangle grown by `PRESENT_MARGIN`
  (3%), with **everything** inside it drawn (not only the elements assigned to that scene) and clipped at
  the page edge. Each page keeps its scene's own proportions; PDF allows a different `MediaBox` per page.
  `size` and `scale` apply to every page as they do to a single page now.
- Pages are in scene order, and frames stand in when there are no scenes (the same `scenes::scenes`).
- No overview page in v1: the PDF matches the presentation, which has none. If some elements lie in no
  scene, the result says so ("3 elements are on no page"). `rest` is refused for PDF.
- Each page gets a **bookmark** named after the scene label (`/Outlines`), falling back to "Scene n", so
  the PDF reader's sidebar lists the slides.
- `pages: "scenes"` is refused together with `scope` other than `everything`, with `crop`, and with
  `chrome`, each with a clear message.

**Implementation**

- `pdf::from_svgs(&[(String, Option<String>)]) -> Result<Vec<u8>, String>`. It parses each SVG into a
  `Page` with the existing code, which is the body of `from_svg` moved into `fn page(svg) -> Page`.
  `from_svg(svg)` becomes `from_svgs(&[(svg, None)])`, so the single-page path has no separate code.
- `assemble(pages)` numbers objects as it goes, instead of the fixed 1–5 layout:
  - The catalog, the `Pages` tree with `/Kids [...] /Count n`, and optional `/Outlines`.
  - Per page: the page object, its content stream and its own resource dictionary (its ExtGStates,
    images and forms; form `/Resources` points to that page's dictionary, not `5 0 R`).
  - Shared: the 12 base fonts, and **one subset per bundled face**, built from the union of the glyphs every
    page uses. So a 20-page deck embeds each face once.
  - Identical alpha states are shared too, keyed as now.
- Renderer: one child process writes the whole file, so the time does not grow by N spawns. The headless
  `vector()` passes `--pdf-pages scenes`. The child renders one SVG per slide rectangle (the same code as
  `crop: <scene id>`, but with the full element set) and calls `from_svgs`. The window's Export dialog calls
  the same function in-process.
- Timeouts: `PICTURE_TIMEOUT` is scaled by the page count, with a cap of 30 pages × the single-page timeout,
  or "export fewer scenes" beyond that.

**Later (not in this proposal):** PNG/SVG "per scene" as a ZIP or numbered files, and a "handout" layout
with several slides per page.

## 9. MCP, CLI and docs

| Where | Change |
|---|---|
| `export` schema | `style: draw\|slides` (mp4/gif); `pages: one\|scenes` (pdf); update the `scene_hold` description. |
| `scenes` tool | Per-scene `show_for`; top-level `slides: {show_for, auto_advance, loop}` writing `meta.slides`. The returned list shows each scene's effective slide time. |
| `get_state` | Its scene summary includes `show_for`. |
| CLI | `--replay-style slides`, `--pdf-pages scenes`. |
| Skill (`export-and-replay.md`, `function-reference.md`) | Two recipes: "slideshow video": `scenes` → `export mp4 style:slides scene_hold:4`; "slide deck PDF": `export pdf pages:scenes`. |
| `README.md`, `CHANGELOG.md` | Describe the user-visible behaviour. |

## 10. Build order

Each step is its own worktree, branch and `git-mq` item.

1. **Plan core.** `Style` in `ScenePlan`, `show_for` + `meta.slides` (model and serde), `effective_show_for`,
   `seconds` scaling, `spec` validation, the CLI flag and MCP `style`. Prove it on the tour drawing.
2. **Static-run rendering.** Render each hold once and repeat it (MP4), and use frame delays for GIF.
3. **PDF pages.** `from_svgs`, numbered `assemble`, a shared font subset, outlines, `pages` through the
   dialog, headless and CLI.
4. **Presentation auto-advance.** The timer with `wake_after`, the HUD controls, `P`, Loop, the pause rules,
   and the File ▸ Present toggle.
5. **Editor UI.** The replay-bar chip, the Export dialog Style/Slide time, and "Show for" in the Scenes
   panel rows.

## 11. How we know it worked

- In a Slides video, every frame equals the finished drawing under that frame's camera. No frame shows
  partial ink (decode the MP4 and compare against `look` renders of each scene).
- During a hold, consecutive frames are byte-identical, and a 10-scene GIF with 5 s holds is under 10% of
  the size of the same GIF rendered frame by frame.
- `seconds: 40` in Slides gives a 40 s ± 1 frame video. `speed` together with `slides` is refused with
  field `speed`.
- In presentation with auto-advance at 2 s, the slide changes 2 s after the glide lands (500 ms + 2 s after
  the key press), and no frames are requested in between (count the view runs in a test).
- A manual arrow restarts the clock, `R` pauses it, Loop wraps with a cut, and without Loop it stops on the
  last slide.
- `pdf pages:scenes` on a 4-scene drawing gives `/Count 4`. Each `MediaBox` has its scene's aspect, the
  outline has 4 entries, and each bundled face's font program appears once. `pdftoppm` renders every
  page, and qpdf `--check` passes.
- A drawing without scenes is unchanged everywhere. `pages: one` produces the same bytes as today.

## 12. Decisions (confirmed 2026-12-09)

1. **A separate `show_for` field** instead of reusing `hold`. Recommended: the two times differ by roughly
   10×.
2. **Default slide time 5 s**, with a maximum of 120 s (`hold` stays capped at 30 s).
3. **PDF pages show everything inside the scene rectangle**, like the presentation, not only the elements
   assigned to the scene. Recommended: a page should look like its slide.
4. **No overview page in the PDF** in v1, and `rest` is refused for PDF.
5. **Auto-advance and Loop are saved in the drawing** (`meta.slides`) rather than as app preferences.
   Recommended, so the drawing carries its kiosk setup and the MCP can prepare it.
